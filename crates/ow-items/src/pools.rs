//! Owner: lane W4-POOLS. The item pool roll (architecture section 3.7): a pool, an `ItemPoolListDefinition` or an
//! `AIPawnBalanceDefinition` rolled from one generator into the balances it drops.
//!
//! **Two modes** (rule R3; the mode is [`RollCx::mode`]):
//!
//! - [`ParityMode::Reference`] reproduces the oracle, `tools/loot_pools.py`'s CrtRand path (`roll_crt` /
//!   `roll_pool_crt`, the way `tools/weapon_gen_parity.py` `pool_drops` calls them), so the 7,680 pool rolls of the
//!   lane's gate can be compared on this output. It reads values the way the tool's `Values` does: constants,
//!   `ValueFormula` definitions with their enabled range restrictions, constant and conditional value resolvers (the
//!   resolver chain, or the attribute's resolver subobjects in export order), a designer attribute's `BaseValue`, and
//!   `NumberOfPlayers` from the snapshot; anything else is unresolved and weighs nothing. Numbers keep Python's int
//!   and float kinds ([`PyNum`]), because CPython's `sum()` adds an int into a float total without compensation.
//!   The tool's rules, all UNVERIFIED as the game's:
//!   - a listed pool draws one `rand()` (none when its probability is unresolved or its tree is not eligible) and
//!     fires when the probability is at least 1 or `rand()/32767` is below it;
//!   - a pool makes `round_half_even(Quantity)` draws (a missing or zero quantity counts as 1, a negative one as 0;
//!     [`ow_core::num::round_half_even`] is the oracle's rounding, UNVERIFIED as a game rule, decision table finding
//!     17); each draw is `total * rand()/32767` over the shares of the entries with a share, and the first entry whose
//!     closed interval holds it wins (the last one when rounding leaves the draw past every interval);
//!   - a sub-pool is expanded at the caller's stage, with a cycle guard and a depth of 12, as the tool's `expand`;
//!   - eligibility: a pool is eligible when its stage gate is not false and it holds an item entry or an eligible
//!     sub-pool; an ineligible sub-pool weighs 0, and an ineligible pool spawns nothing and draws nothing.
//!
//!   The oracle draws no manufacturer and rolls no item: a drop is the balance path and the chain of pools above it.
//! - [`ParityMode::Off`] is `ItemPool.SpawnBalancedInventoryFromPool` as NATIVE_LOOT.md reads it from native code
//!   (UNVERIFIED in game), every value through the `ow-attr` evaluator with no context source (offline):
//!   - the gate: the stage requirements truncated, `(min == 0 or (min <= stage and min <= cap)) and (max == 0 or
//!     stage <= max)`, and a reachable entry (a nested pool with entries that passes the same gate, or a balance);
//!     a pool that fails it spawns nothing and draws nothing;
//!   - one flat candidate list per pool in `BalancedItems` order: a nested pool with entries is one candidate (its
//!     weight 0 unless it passes the gate at the caller's stage); a balance entry is expanded at the pool level into
//!     one candidate per manufacturer ([`crate::candidates::expand`], W4-ROLL) at `min(stage, cap)`, each weighing its
//!     grade modifier times the entry weight over the number of candidates, in single precision; a candidate at or
//!     below 1e-8 is left out, and one identical to an earlier candidate replaces its weight in place;
//!   - the caller's variance formula (`GameStageVarianceFormula`): only on a pool with `bSupportsGameStageVariance`
//!     (class default true), the balance entry's stage plus the truncated variance, at least 1 when the caller's stage
//!     is above 0 (else at least 0), then raised to the pool's minimum and lowered to its maximum when those are above
//!     0;
//!   - `Quantity` truncated draws with replacement, `r = total * (float)rand() * (1.0f / 32767.0f)` in single
//!     precision, the first closed interval holding `r`; if rounding leaves `r` strictly past every interval, that
//!     iteration spawns nothing (no last-entry fallback, no retry) and remaining iterations continue
//!     (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 8, UNVERIFIED); a picked nested pool rolls again with the same stage
//!     and variance;
//!   - `bDropOnDeath` of a drop: the entry's flag AND the flags of the entries above it ([`PoolDrop::drop_on_death`],
//!     with untagged `BalancedInventoryData.bDropOnDeath` defaulting to `true` per cooked `WillowGame.upk` struct
//!     defaults, `NATIVE_ITEM_POOL_ROLL_GAPS.md` section 9.3, UNVERIFIED);
//!   - a source's pool list: `AIPawnBalanceDefinition.SetupPawnItemPoolList` (the playthrough entry
//!     `GetPlayThroughIndex` picks, its custom lists replacing the defaults when non-empty, included lists first) and
//!     `ItemPoolListDefinition.AddToItemPoolList` (included lists first, depth first); both the death roll
//!     (`WillowPawn.DropLootOnDeath`, `bAutoReadyItems == false`) and the readied roll (`WillowPawn.AddPoolItems`,
//!     `bAutoReadyItems == true`) draw `FRand()` before evaluating `PoolProbability` and testing `chance > 0.0`,
//!     firing iff `chance > 0.0 && r <= chance` (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 7, UNVERIFIED).
//!     `DropLootOnDeath` scales `AmmoDrops_PerPlayer` by `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier`
//!     (section 6); `AddPoolItems` does not.
//!
//!   The candidate a drop carries is what [`crate::roll::roll_candidate`] rolls once the caller has the item's
//!   instance (architecture section 3.7); this module rolls no item.
//!
//! **Off mode reads an untagged field** (`Quantity`, the stage requirements, the flags, the lists) along the class's
//! default-object chain (`Default__KeyedItemPoolDefinition` / `Default__CrossDLCItemPoolDefinition`, then
//! `Default__ItemPoolDefinition`, and the like, which [`PoolData::one_file`] adds from the census), falling back to
//! the cooked `WillowGame.upk` defaults recorded in `NATIVE_ITEM_POOL_ROLL_GAPS.md` section 9 when a known class's
//! default object is absent from the scan, and to cooked struct defaults (`AttributeInitializationData = (0, None,
//! None, 1)`, `ItemPoolInfo.PoolProbability = (0, None, None, 1)`, `BalancedInventoryData.Probability = (1, None,
//! None, 1)` and `bDropOnDeath = true`). A value that is tagged but was not decoded is `BadData`, never read as
//! untagged; an unknown class outside [`DEFAULT_CHAIN`] stays `NotYet { NotRead }`.
//!
//! **Keyed pools and class mod pools in Off mode** (`NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 2–3, UNVERIFIED): both
//! roll strictly over `BalancedItems` at roll time (empty means the gate fails with zero draws and zero nested share).
//! [`PoolData::initialize_class_drops`] and [`PoolData::teardown_class_drops`] model `WillowGlobals`'s guarded
//! (`bClassDropsInitialized`) runtime fill and teardown over loaded `PlayerClassIdentifierDefinition` and
//! `DLCLegacyPlayerClassIdentifierDefinition` exports (keyed customization pools, the six `GlobalsDefinition` class
//! mod pools, and the Aster / Lobelia class mod pools). A pool, sub-pool or list that includes itself is `BadData`,
//! and so is a `Quantity` above 10,000 draws.
//!
//! **Draw order.** The native spawns each item inside the pick loop (`InitializeInventory` runs the item's roll before
//! the next pick), so the game interleaves pool draws and item draws. This shape returns the drops first and leaves
//! the item rolls to the caller, so one generator cannot reproduce the native's order through it. The game's
//! sequence is not reproduced in either case (UNVERIFIED; decision 2026-11-15-25).
//!
//! **One generator.** Both modes draw from the roll world's one generator ([`crate::roll::RollWorld`]), asked for
//! as [`CrtStream::LootPool`]: the tools' seeding, not the game's sequence (UNVERIFIED that the game's pool roll uses
//! the C runtime `rand()` directly).
//!
//! **Where values come from.** [`PoolData`] reads one package's tag streams, as the oracle reads one package
//! (`loot_pools.py --package`, `weapon_gen_parity.py` reads `Startup.upk`): [`PoolData::one_file`] keeps that
//! file's exports in export order, which orders the resolver subobjects the tool scans. Reference mode never reads
//! the class default objects (the oracle does not).

use ow_attr::api::{
    AttrError, AttrWorld, EngineQuery, EvalCx, GlobalSlots, InitData, NumForms, WorldParts,
};
use ow_attr::eval::{ensure_loaded, init_data as eval_init_data};
use ow_core::notyet::Missing;
use ow_core::num::{f32r, pow_f64, round_half_even, trunc_i32};
use ow_core::rand::{CrtStream, Rand15, frand_f32, frand_f64, weighted_draw};
use ow_core::{DetMap, DetSet, NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use std::path::Path;

use crate::ItemError;
use crate::candidates::{PoolCandidate, expand as expand_balance};
use crate::pick::{MIN_WEIGHT, py_sum};
use crate::registry::{CensusInput, Holder, PathHolders, Props, Pv, Registry, TagLookup};
use crate::roll::RollCx;

/// The record a `NotYet` of the pool roll names.
pub const RECORD: &str =
    "docs/verification/NATIVE_LOOT.md (ItemPool.SpawnBalancedInventoryFromPool)";

/// The record the Off-mode pool roll gap closures come from (`UNVERIFIED` in the running game).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_ITEM_POOL_ROLL_GAPS.md";

/// The schema lines the oracle reads with (`weapon_recipe.SCHEMA_LINES` and `loot_pools.SCHEMA_LINES`' own), plus
/// `ItemPoolIncludedLists`, which the oracle has no line for and never reads (its `source_lists` ignores a list's
/// included lists). A schema line types only the array of its own name, so the extra line changes no value the
/// oracle reads; without it the array is undecoded and Off mode could not follow `AddToItemPoolList`.
pub const SCHEMA_LINES: [&str; 17] = [
    "WeightedParts=StructProperty:WeightedPart",
    "ConsolidatedAttributeInitData=StructProperty:AttributeInitializationData",
    "Manufacturers=StructProperty:ManufacturerGradeData",
    "TitleList=ObjectProperty",
    "PrefixList=ObjectProperty",
    "Expressions=StructProperty:AttributeExpressionData",
    "ValueResolverChain=ObjectProperty",
    "DamageTypes=StructProperty:DamageTypeSelectorData",
    "BalancedItems=StructProperty:BalancedInventoryData",
    "ItemPools=StructProperty:ItemPoolInfo",
    "DefaultItemPoolList=StructProperty:ItemPoolInfo",
    "DefaultItemPoolIncludedLists=ObjectProperty",
    "CustomItemPoolList=StructProperty:ItemPoolInfo",
    "CustomItemPoolIncludedLists=ObjectProperty",
    "PlayThroughs=StructProperty:PlayThroughData",
    "ConditionalExpressionList=StructProperty:ConditionalExpression",
    "ItemPoolIncludedLists=ObjectProperty",
];

/// Internal superset of [`SCHEMA_LINES`] adding struct-array / object-array lines needed by Off-mode class-drop
/// initialization and DLC mirror resolution (`CharacterCustomizations`, `BalanceModifiers`, `BalancedItemsMirror`,
/// `ClassModDefinitions`). Because each line types only the array of its own name, no property Reference mode reads
/// changes.
const POOL_SCHEMA_LINES: [&str; 21] = [
    "WeightedParts=StructProperty:WeightedPart",
    "ConsolidatedAttributeInitData=StructProperty:AttributeInitializationData",
    "Manufacturers=StructProperty:ManufacturerGradeData",
    "TitleList=ObjectProperty",
    "PrefixList=ObjectProperty",
    "Expressions=StructProperty:AttributeExpressionData",
    "ValueResolverChain=ObjectProperty",
    "DamageTypes=StructProperty:DamageTypeSelectorData",
    "BalancedItems=StructProperty:BalancedInventoryData",
    "ItemPools=StructProperty:ItemPoolInfo",
    "DefaultItemPoolList=StructProperty:ItemPoolInfo",
    "DefaultItemPoolIncludedLists=ObjectProperty",
    "CustomItemPoolList=StructProperty:ItemPoolInfo",
    "CustomItemPoolIncludedLists=ObjectProperty",
    "PlayThroughs=StructProperty:PlayThroughData",
    "ConditionalExpressionList=StructProperty:ConditionalExpression",
    "ItemPoolIncludedLists=ObjectProperty",
    "CharacterCustomizations=StructProperty:CustomizationItemData",
    "BalanceModifiers=StructProperty:BalanceModification",
    "BalancedItemsMirror=StructProperty:BalancedInventoryDataMirror",
    "ClassModDefinitions=ObjectProperty",
];

/// `loot_pools.NUMBER_OF_PLAYERS`.
pub const NUMBER_OF_PLAYERS: &str = "D_Attributes.GameProperties.NumberOfPlayers";

/// The loot sources the oracle rolls with `roll_crt` (`weapon_gen_manifest.SOURCE_CLASSES`): unqualified class names.
pub const SOURCE_CLASSES: [&str; 2] = ["ItemPoolListDefinition", "AIPawnBalanceDefinition"];

/// The stages the parity run rolls at (`weapon_gen_parity.STAGES`).
pub const PARITY_STAGES: [i32; 6] = [1, 8, 15, 30, 50, 80];

/// The package the parity run reads (`weapon_gen_parity.py`).
pub const PARITY_PACKAGE: &str = "WillowGame/CookedPCConsole/Startup.upk";

/// The global class mod pools are below this path; the game fills them at run time (decision 2026-11-13-04;
/// `NATIVE_ITEM_POOL_ROLL_GAPS.md` section 3).
pub const CLASS_MOD_POOLS: &str = "GD_Itempools.ClassModPools.";

/// The DLC Aster global class mod pool populated by `WillowGlobals` class-drop initialization.
pub const ASTER_CLASS_MOD_POOL: &str = "GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_00_Aster";

/// The DLC Lobelia global class mod pool populated by `WillowGlobals` class-drop initialization.
pub const LOBELIA_CLASS_MOD_POOL: &str = "GD_Lobelia_Itempools.ClassModPools.Pool_ClassMod_Lobelia_All";

/// The six base class mod pool properties shared by `GlobalsDefinition` and `PlayerClassIdentifierDefinition`.
const BASE_CLASS_MOD_FIELDS: [&str; 6] = [
    "CommonClassMods",
    "UncommonClassMods",
    "RareClassMods",
    "VeryRareClassMods",
    "LegendaryClassMods",
    "SlayerOfTerramorphousClassMods",
];

/// Stock `GlobalsDefinition.ClassDropChance[0..4]` values for 1..=4 players (`NATIVE_ITEM_RULES.md` section 3).
pub const DEFAULT_CLASS_DROP_CHANCE: [f32; 4] = [0.5, 0.33, 0.25, 0.2];

/// Internal marker key on runtime-built `Probability` maps naming the `PlayerClassIdentifierDefinition` whose
/// `ClassDropInitializationDefinition` (`A * B`) supplies the weight. Never matches a package property name.
const CLASS_DROP_CLASS_KEY: &str = "<class drop class>";

/// The alias key prefix of a pool class's default object in [`PoolData`] (not a path any package exports).
const CLASS_DEFAULT_KEY: &str = "<class default>.";

/// The classes whose default objects Off mode reads (unqualified names), each with its superclass among them: the
/// class-default chain an untagged field is looked up along. Both `KeyedItemPoolDefinition` and
/// `CrossDLCItemPoolDefinition` subclass `ItemPoolDefinition` (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 9.2).
const DEFAULT_CHAIN: [(&str, Option<&str>); 5] = [
    ("ItemPoolDefinition", None),
    ("KeyedItemPoolDefinition", Some("ItemPoolDefinition")),
    ("CrossDLCItemPoolDefinition", Some("ItemPoolDefinition")),
    ("ItemPoolListDefinition", None),
    ("AIPawnBalanceDefinition", None),
];

/// What kind of value Off mode expects of a field. A tagged `None` is a null reference for an object; for every other
/// kind it is a value the walker left undecoded (the registry's reading gives `None` for it), which is `BadData`.
/// When no default object along the class chain tags the field, the chain's end gives the cooked UE3 zero/default
/// value (`Null`, `false`, `[]`, `0`, or `AttributeInitializationData = (0.0, None, None, 1.0)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Object,
    Flag,
    Array,
    Struct,
    Int,
    Str,
}

/// Cooked `Engine.AttributeInitializationDefinition.AttributeInitializationData` default struct value with the given
/// `BaseValueConstant` and `BaseValueScaleConstant = 1.0` (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 9.3, UNVERIFIED).
fn cooked_init_data(constant: f32) -> Pv {
    Pv::Map(DetMap::from([
        ("BaseValueConstant".to_string(), Pv::Float(f64::from(constant))),
        ("BaseValueAttribute".to_string(), Pv::Null),
        ("InitializationDefinition".to_string(), Pv::Null),
        ("BaseValueScaleConstant".to_string(), Pv::Float(1.0)),
    ]))
}

/// Cooked class default values from `WillowGame.upk` (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 9.2, UNVERIFIED) used
/// when a known class in [`DEFAULT_CHAIN`] has no `Default__<Class>` export in the package scan.
fn cooked_class_default(class: &str, key: &str, kind: Kind) -> Option<Pv> {
    match (class, key, kind) {
        ("ItemPoolDefinition", "Quantity", Kind::Struct) => Some(cooked_init_data(1.0)),
        ("ItemPoolDefinition", "CheatSpawnLevel", Kind::Struct) => Some(cooked_init_data(0.0)),
        ("ItemPoolDefinition", "bAutoReadyItems" | "bSupportsGameStageVariance", Kind::Flag) => {
            Some(Pv::Bool(true))
        }
        (
            "ItemPoolDefinition",
            "bDisablePhysicsDrop"
            | "bShopsHaveInfiniteQuantity"
            | "bEligibleForUncommonWeightMultiplier",
            Kind::Flag,
        ) => Some(Pv::Bool(false)),
        ("ItemPoolDefinition", "BalancedItems", Kind::Array) => Some(Pv::List(Vec::new())),
        ("ItemPoolDefinition", "MinGameStageRequirement" | "MaxGameStageRequirement", Kind::Object) => {
            Some(Pv::Null)
        }
        ("KeyedItemPoolDefinition", "Key", Kind::Int) => Some(Pv::Int(0)),
        ("CrossDLCItemPoolDefinition", "BalancedItemsMirror", Kind::Array) => {
            Some(Pv::List(Vec::new()))
        }
        ("ItemPoolListDefinition", "ItemPoolIncludedLists" | "ItemPools", Kind::Array) => {
            Some(Pv::List(Vec::new()))
        }
        ("AIPawnBalanceDefinition", "DefaultExpLevel" | "ItemGameStageOffset", Kind::Struct) => {
            Some(cooked_init_data(0.0))
        }
        (
            "AIPawnBalanceDefinition",
            "DefaultItemPoolIncludedLists" | "DefaultItemPoolList" | "PlayThroughs",
            Kind::Array,
        ) => Some(Pv::List(Vec::new())),
        _ => None,
    }
}

/// A tagged value of `props` as Off mode reads it (`Kind`); `None` when untagged.
fn tagged<'p>(
    props: &'p Pv,
    key: &str,
    kind: Kind,
    path: &str,
) -> Result<Option<&'p Pv>, ItemError> {
    match props.get(key) {
        None => Ok(None),
        Some(Pv::Null) if kind != Kind::Object => Err(bad(format!(
            "{path}: {key} is tagged but its value was not decoded"
        ))),
        Some(v) => Ok(Some(v)),
    }
}

/// The largest truncated `Quantity` Off mode draws for; above it the roll is refused (`BadData`). The data's
/// quantities are single digits; the bound only keeps bad data from looping (ours, not the game's).
const MAX_OFF_QUANTITY: i32 = 10_000;

/// Which CPython `sum()` the oracle ran on. The two differ in how an int adds into a float total: 3.12 adds it
/// plainly, 3.14 with compensation (measured on 20,000 random mixed lists with each interpreter: 0 misses for its own
/// rule, 380 for the other's). A pool total of int and float weights depends on it, so the comparison names the
/// interpreter it ran on.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PySum {
    /// CPython 3.12 (and 3.13, which the lane did not measure).
    Py312,
    /// CPython 3.14.
    Py314,
}

/// `expand`'s depth limit in the oracle (`depth > 12` is a cycle).
const MAX_TREE_DEPTH: u32 = 12;
/// How deep the reference values follow init data, and the Off mode follows nested pools and lists, before giving
/// up with `BadData`, where Python reaches its recursion limit (the tool raises; ours is a budget, UNVERIFIED as any
/// game limit: the native's list expansion has no cycle guard, NATIVE_LOOT.md).
const MAX_DEPTH: u32 = 200;

fn bad(reason: impl Into<String>) -> ItemError {
    ItemError::BadData(reason.into())
}

fn short(class: &str) -> &str {
    class.rsplit('.').next().unwrap_or(class)
}

/// The last segment of an object path.
fn object_name(path: &str) -> &str {
    path.rsplit(['.', ':']).next().unwrap_or(path)
}

/// Whether `path` names a UE3 Class Default Object (`Default__*`), which runtime `TObjectIterator` scans skip.
fn is_class_default(path: &str) -> bool {
    object_name(path).starts_with("Default__")
}

// ---- the package view -------------------------------------------------------------------------------------------

/// One package's exports as the oracle's `weapon_recipe.Package` sees them: classes by path, decoded properties
/// through a [`TagLookup`] with [`SCHEMA_LINES`] (plus Off-mode class-drop struct arrays), each attribute's resolver
/// subobjects in export order (`Values.subobjects`), and optional Off-mode runtime class-drop state mirroring
/// `WillowGlobals` initialization and teardown (`NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 2–3, UNVERIFIED).
pub struct PoolData {
    lookup: TagLookup,
    exports: Vec<(String, String)>,
    classes: DetMap<String, String>,
    resolvers: DetMap<String, Vec<String>>,
    class_drops_initialized: bool,
    player_class_identifiers: Vec<String>,
    player_name_identifiers: Vec<String>,
    legacy_player_class_identifiers: Vec<String>,
    runtime_entries: DetMap<String, Vec<Pv>>,
    runtime_inner_prob_override: DetMap<String, (f32, f32)>,
    runtime_legacy_class_mods: DetMap<String, (Option<String>, Option<String>)>,
}

impl std::fmt::Debug for PoolData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PoolData")
            .field("exports", &self.exports.len())
            .field("class_drops_initialized", &self.class_drops_initialized)
            .finish_non_exhaustive()
    }
}

impl PoolData {
    /// The view over `input`: the order of `input.paths` is the export order (use [`PoolData::one_file`]); a path's
    /// class is its first holder's (the lookup's owner).
    pub fn new(input: CensusInput) -> Result<PoolData, ItemError> {
        let mut exports = Vec::new();
        let mut classes = DetMap::new();
        let mut resolvers: DetMap<String, Vec<String>> = DetMap::new();
        for entry in &input.paths {
            let Some(holder) = entry.holders.first() else {
                continue;
            };
            if entry.path.starts_with(CLASS_DEFAULT_KEY) {
                // A class default object under its alias (PoolData::one_file): not an export of the package.
                continue;
            }
            let class = holder.class.clone();
            if !classes.contains_key(&entry.path) {
                if class.contains("ValueResolver") {
                    let parent = entry.path.rsplit_once('.').map_or("", |(p, _)| p);
                    resolvers
                        .entry(parent.to_string())
                        .or_default()
                        .push(entry.path.clone());
                }
                classes.insert(entry.path.clone(), class.clone());
                exports.push((entry.path.clone(), class));
            }
        }
        let lookup = TagLookup::new(input, &POOL_SCHEMA_LINES).map_err(bad)?;
        Ok(PoolData {
            lookup,
            exports,
            classes,
            resolvers,
            class_drops_initialized: false,
            player_class_identifiers: Vec::new(),
            player_name_identifiers: Vec::new(),
            legacy_player_class_identifiers: Vec::new(),
            runtime_entries: DetMap::new(),
            runtime_inner_prob_override: DetMap::new(),
            runtime_legacy_class_mods: DetMap::new(),
        })
    }

    /// Whether `WillowGlobals` runtime class-drop initialization (`bClassDropsInitialized`) is currently active.
    pub fn class_drops_initialized(&self) -> bool {
        self.class_drops_initialized
    }

    /// Loaded `PlayerClassIdentifierDefinition` paths populated by [`PoolData::refresh_class_identifiers`] /
    /// [`PoolData::initialize_class_drops`] (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 3.1, UNVERIFIED).
    pub fn player_class_identifiers(&self) -> &[String] {
        &self.player_class_identifiers
    }

    /// Loaded `PlayerNameIdentifierDefinition` paths populated by [`PoolData::refresh_class_identifiers`].
    pub fn player_name_identifiers(&self) -> &[String] {
        &self.player_name_identifiers
    }

    /// Loaded `DLCLegacyPlayerClassIdentifierDefinition` paths populated by [`PoolData::refresh_class_identifiers`].
    pub fn legacy_player_class_identifiers(&self) -> &[String] {
        &self.legacy_player_class_identifiers
    }

    /// Associated per-class Aster class mod pool path for `class_id`, populated by [`PoolData::initialize_class_drops`]
    /// (from legacy `AsterClassMods` or from Aster sub-pool single-balance association).
    pub fn aster_class_mods(&self, class_id: &str) -> Option<&str> {
        self.runtime_legacy_class_mods
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(class_id))
            .and_then(|(_, (aster, _))| aster.as_deref())
    }

    /// Builds a default offline [`ClassDropContext`] for `players` (`1..=4`) from the loaded
    /// [`PoolData::player_class_identifiers`] when runtime class-drop initialization has populated at least one player
    /// class identifier. Returns `None` if no class identifiers are loaded or `players` is outside `1..=4`.
    pub fn default_class_drop_context(&self, players: usize) -> Option<ClassDropContext> {
        if !self.class_drops_initialized
            || self.player_class_identifiers.is_empty()
            || !(1..=4).contains(&players)
        {
            return None;
        }
        let party: Vec<String> = (0..players)
            .map(|i| self.player_class_identifiers[i % self.player_class_identifiers.len()].clone())
            .collect();
        Some(ClassDropContext::new(party))
    }

    /// Resolves the `RequiredPlayerClass` of a class mod balance by walking its `BaseDefinition` chain (leaf-first,
    /// capped at `MAX_DEPTH`) to the first `ClassModDefinitions` entry or `InventoryDefinition`.
    fn required_class_of_class_mod_balance(&self, balance: &str) -> Result<Option<String>, ItemError> {
        let mut cursor = Some(balance.to_string());
        let mut seen: Vec<String> = Vec::new();
        while let Some(path) = cursor {
            if !self.classes.contains_key(&path) || is_class_default(&path) {
                return Ok(None);
            }
            refuse_cycle(&seen, &path, "class mod balance chain")?;
            seen.push(path.clone());
            let props = self.props(&path)?;
            let mut def_path: Option<String> = None;
            if let Some(arr) = tagged(&props, "ClassModDefinitions", Kind::Array, &path)? {
                for item in arr.items() {
                    if let Some(p) = item.as_str()
                        && !p.is_empty()
                    {
                        def_path = Some(p.to_string());
                        break;
                    }
                }
            }
            if def_path.is_none() {
                def_path = entry_path(&props, "InventoryDefinition", &path)?;
            }
            if let Some(def) = def_path {
                if !self.classes.contains_key(&def) {
                    return Ok(None);
                }
                let def_props = self.props(&def)?;
                return entry_path(&def_props, "RequiredPlayerClass", &def);
            }
            cursor = entry_path(&props, "BaseDefinition", &path)?;
        }
        Ok(None)
    }

    fn collect_class_identifiers(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let mut class_ids = Vec::new();
        let mut name_ids = Vec::new();
        let mut legacy_ids = Vec::new();
        for (path, class) in &self.exports {
            if is_class_default(path) {
                continue;
            }
            match short(class) {
                "PlayerClassIdentifierDefinition" => class_ids.push(path.clone()),
                "PlayerNameIdentifierDefinition" => name_ids.push(path.clone()),
                "DLCLegacyPlayerClassIdentifierDefinition" => legacy_ids.push(path.clone()),
                _ => {}
            }
        }
        (class_ids, name_ids, legacy_ids)
    }

    /// Refreshes `PlayerClassIdentifiers`, `PlayerNameIdentifiers`, and `LegacyPlayerClassIdentifiers` by scanning all
    /// loaded exports in memory (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 3.1, UNVERIFIED). Does not re-run the guarded
    /// `bClassDropsInitialized` pool fill.
    pub fn refresh_class_identifiers(&mut self) {
        let (class_ids, name_ids, legacy_ids) = self.collect_class_identifiers();
        self.player_class_identifiers = class_ids;
        self.player_name_identifiers = name_ids;
        self.legacy_player_class_identifiers = legacy_ids;
    }

    /// Runs `WillowGlobals`'s guarded runtime class-drop initialization (`NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 2.2
    /// and 3.2, UNVERIFIED):
    ///
    /// 1. Refreshes `PlayerClassIdentifiers`, `PlayerNameIdentifiers`, and `LegacyPlayerClassIdentifiers`.
    /// 2. If `bClassDropsInitialized` is already `true`, returns without double-populating.
    /// 3. Indexes all loaded `KeyedItemPoolDefinition` exports by `Key` and appends matching single-entry
    ///    `CharacterCustomizations` pools from `PlayerClassIdentifiers` and `LegacyPlayerClassIdentifiers` (also
    ///    attaching legacy `AsterClassMods` / `LobeliaClassMods` onto their associated player class identifier).
    /// 4. Empties and populates the six base class mod pools referenced on `globals_definition` (or the unique loaded
    ///    `GlobalsDefinition` export when `None`) for every class whose six per-class pools are all non-None, plus
    ///    [`ASTER_CLASS_MOD_POOL`] and [`LOBELIA_CLASS_MOD_POOL`] when loaded.
    /// 5. Sets `bClassDropsInitialized = true`.
    pub fn initialize_class_drops(
        &mut self,
        globals_definition: Option<&str>,
    ) -> Result<(), ItemError> {
        let (class_ids, name_ids, legacy_ids) = self.collect_class_identifiers();
        if self.class_drops_initialized {
            self.player_class_identifiers = class_ids;
            self.player_name_identifiers = name_ids;
            self.legacy_player_class_identifiers = legacy_ids;
            return Ok(());
        }

        let mut runtime_entries: DetMap<String, Vec<Pv>> = DetMap::new();
        let mut inner_overrides: DetMap<String, (f32, f32)> = DetMap::new();
        let mut legacy_mods: DetMap<String, (Option<String>, Option<String>)> = DetMap::new();

        // 1. Index loaded KeyedItemPoolDefinition exports by Key (default 0), skipping class default objects.
        let mut keyed_by_key: DetMap<i64, String> = DetMap::new();
        for (path, class) in &self.exports {
            if short(class) != "KeyedItemPoolDefinition" || is_class_default(path) {
                continue;
            }
            let key_val = self.field(path, "Key", Kind::Int)?;
            let key = match key_val {
                Pv::Int(i) => i,
                other => {
                    return Err(bad(format!(
                        "{path}: KeyedItemPoolDefinition.Key holds {}, expected integer",
                        other.to_json()
                    )));
                }
            };
            keyed_by_key.insert(key, path.clone());
            // Start keyed pools empty before appending matching customization entries (unless no build touches it).
            runtime_entries.insert(path.clone(), Vec::new());
        }

        let make_runtime_entry = |sub_pool: &str, class_id: &str, base_const: f64| -> Pv {
            Pv::Map(DetMap::from([
                ("ItmPoolDefinition".to_string(), Pv::Str(sub_pool.to_string())),
                ("InvBalanceDefinition".to_string(), Pv::Null),
                (
                    "Probability".to_string(),
                    Pv::Map(DetMap::from([
                        ("BaseValueConstant".to_string(), Pv::Float(base_const)),
                        ("BaseValueAttribute".to_string(), Pv::Null),
                        ("InitializationDefinition".to_string(), Pv::Null),
                        ("BaseValueScaleConstant".to_string(), Pv::Float(1.0)),
                        (CLASS_DROP_CLASS_KEY.to_string(), Pv::Str(class_id.to_string())),
                    ])),
                ),
                ("bDropOnDeath".to_string(), Pv::Bool(true)),
            ]))
        };

        let mut append_customizations = |owner_path: &str,
                                         assoc_class_id: &str,
                                         entries: &[Pv]|
         -> Result<(), ItemError> {
            for item in entries {
                let Some(custom_pool) = entry_path(item, "CustomizationItemPool", owner_path)? else {
                    continue;
                };
                if !self.classes.contains_key(&custom_pool) {
                    continue;
                }
                let inner_items = self.field(&custom_pool, "BalancedItems", Kind::Array)?;
                if inner_items.items().len() != 1 {
                    continue;
                }
                let key = match tagged(item, "ItemPoolKey", Kind::Int, owner_path)? {
                    Some(Pv::Int(i)) => *i,
                    None => 0,
                    Some(other) => {
                        return Err(bad(format!(
                            "{owner_path}: CharacterCustomizations.ItemPoolKey holds {}, expected integer",
                            other.to_json()
                        )));
                    }
                };
                let Some(keyed_pool) = keyed_by_key.get(&key) else {
                    continue;
                };
                inner_overrides.insert(custom_pool.clone(), (1.0, 1.0));
                runtime_entries
                    .entry(keyed_pool.clone())
                    .or_default()
                    .push(make_runtime_entry(&custom_pool, assoc_class_id, 1.0));
            }
            Ok(())
        };

        // 2. Pass 1: base PlayerClassIdentifiers.
        for class_id in &class_ids {
            let props = self.props(class_id)?;
            if let Some(customs) = tagged(&props, "CharacterCustomizations", Kind::Array, class_id)? {
                append_customizations(class_id, class_id, customs.items())?;
            }
        }

        // 3. Pass 2: DLC LegacyPlayerClassIdentifiers.
        for legacy_path in &legacy_ids {
            let props = self.props(legacy_path)?;
            let assoc_str = match tagged(
                &props,
                "AssociatedPlayerClassIdentifierPath",
                Kind::Str,
                legacy_path,
            )? {
                Some(Pv::Str(s)) if !s.is_empty() => s.as_str(),
                Some(Pv::Str(_)) | None => continue,
                Some(other) => {
                    return Err(bad(format!(
                        "{legacy_path}: AssociatedPlayerClassIdentifierPath holds {}, expected string",
                        other.to_json()
                    )));
                }
            };
            let Some(assoc_class) = class_ids
                .iter()
                .find(|c| c.eq_ignore_ascii_case(assoc_str))
                .cloned()
            else {
                continue;
            };
            if let Some(customs) =
                tagged(&props, "CharacterCustomizations", Kind::Array, legacy_path)?
            {
                append_customizations(legacy_path, &assoc_class, customs.items())?;
            }
            let aster = entry_path(&props, "AsterClassMods", legacy_path)?;
            let lobelia = entry_path(&props, "LobeliaClassMods", legacy_path)?;
            if aster.is_some() || lobelia.is_some() {
                let slot = legacy_mods.entry(assoc_class).or_insert((None, None));
                if aster.is_some() {
                    slot.0 = aster;
                }
                if lobelia.is_some() {
                    slot.1 = lobelia;
                }
            }
        }

        // 4. Class mod pool build pass: six base global pools from GlobalsDefinition + Aster + Lobelia.
        let gd_path: Option<String> = match globals_definition {
            Some(p) => Some(p.to_string()),
            None => self
                .exports
                .iter()
                .find(|(p, c)| short(c) == "GlobalsDefinition" && !is_class_default(p))
                .map(|(p, _)| p.clone()),
        };
        if let Some(gd_path) = gd_path {
            let gd_props = self.props(&gd_path)?;
            let mut global_pools: Vec<(&str, String)> = Vec::new();
            for field in BASE_CLASS_MOD_FIELDS {
                if let Some(pool_path) = entry_path(&gd_props, field, &gd_path)? {
                    runtime_entries.insert(pool_path.clone(), Vec::new());
                    global_pools.push((field, pool_path));
                }
            }
            for class_id in &class_ids {
                let props = self.props(class_id)?;
                let mut per_class: Vec<(&str, String)> = Vec::with_capacity(BASE_CLASS_MOD_FIELDS.len());
                let mut all_six = true;
                for field in BASE_CLASS_MOD_FIELDS {
                    match entry_path(&props, field, class_id)? {
                        Some(p) => per_class.push((field, p)),
                        None => {
                            all_six = false;
                            break;
                        }
                    }
                }
                if !all_six {
                    continue;
                }
                for (field, global_pool) in &global_pools {
                    if let Some((_, sub_pool)) = per_class.iter().find(|(f, _)| f == field) {
                        runtime_entries
                            .entry(global_pool.clone())
                            .or_default()
                            .push(make_runtime_entry(sub_pool, class_id, 0.0));
                    }
                }
            }
        }

        // Aster sub-pool association (§3.2): before populating `Pool_ClassMod_00_Aster`, associate loaded per-class
        // Aster sub-pools (`GD_Aster_ItemPools.ClassModPools.*`) onto each class's `AsterClassMods` through each
        // sub-pool's single class mod balance (`ClassModBalanceDefinition` -> `RequiredPlayerClass`).
        const ASTER_POOL_PREFIX: &str = "GD_Aster_ItemPools.ClassModPools.";
        if self.classes.contains_key(ASTER_CLASS_MOD_POOL) {
            for (pool_path, class) in &self.exports {
                if is_class_default(pool_path)
                    || pool_path.eq_ignore_ascii_case(ASTER_CLASS_MOD_POOL)
                    || !pool_path
                        .get(..ASTER_POOL_PREFIX.len())
                        .is_some_and(|p| p.eq_ignore_ascii_case(ASTER_POOL_PREFIX))
                    || !class.contains("ItemPoolDefinition")
                {
                    continue;
                }
                let inner_items = self.field(pool_path, "BalancedItems", Kind::Array)?;
                if inner_items.items().len() != 1 {
                    continue;
                }
                let Some(bal_path) =
                    entry_path(&inner_items.items()[0], "InvBalanceDefinition", pool_path)?
                else {
                    continue;
                };
                if short(self.class_of(&bal_path)) != "ClassModBalanceDefinition" {
                    continue;
                }
                let Some(req_class) = self.required_class_of_class_mod_balance(&bal_path)? else {
                    continue;
                };
                let Some(assoc_class) = class_ids
                    .iter()
                    .find(|c| c.eq_ignore_ascii_case(&req_class))
                    .cloned()
                else {
                    continue;
                };
                let slot = legacy_mods.entry(assoc_class).or_insert((None, None));
                if slot.0.is_none() {
                    slot.0 = Some(pool_path.clone());
                }
            }
        }

        // Aster and Lobelia global class mod pools when loaded.
        for (global_pool, field_name, legacy_slot_idx) in [
            (ASTER_CLASS_MOD_POOL, "AsterClassMods", 0usize),
            (LOBELIA_CLASS_MOD_POOL, "LobeliaClassMods", 1usize),
        ] {
            if !self.classes.contains_key(global_pool) {
                continue;
            }
            runtime_entries.insert(global_pool.to_string(), Vec::new());
            for class_id in &class_ids {
                let props = self.props(class_id)?;
                let attached = legacy_mods.get(class_id).and_then(|pair| {
                    if legacy_slot_idx == 0 {
                        pair.0.clone()
                    } else {
                        pair.1.clone()
                    }
                });
                let per_class = match attached {
                    Some(p) => Some(p),
                    None => entry_path(&props, field_name, class_id)?,
                };
                if let Some(sub_pool) = per_class {
                    runtime_entries
                        .entry(global_pool.to_string())
                        .or_default()
                        .push(make_runtime_entry(&sub_pool, class_id, 0.0));
                }
            }
        }

        self.player_class_identifiers = class_ids;
        self.player_name_identifiers = name_ids;
        self.legacy_player_class_identifiers = legacy_ids;
        self.runtime_entries = runtime_entries;
        self.runtime_inner_prob_override = inner_overrides;
        self.runtime_legacy_class_mods = legacy_mods;
        self.class_drops_initialized = true;
        Ok(())
    }

    /// Runs `WillowGlobals`'s class-drop teardown (`NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 2.2 and 3.2, UNVERIFIED):
    /// clears runtime keyed-pool and class-mod-pool entries, clears legacy class-mod attachments, and resets
    /// `bClassDropsInitialized = false` so a subsequent [`PoolData::initialize_class_drops`] can run cleanly.
    pub fn teardown_class_drops(&mut self) {
        if !self.class_drops_initialized {
            return;
        }
        self.runtime_entries.clear();
        self.runtime_inner_prob_override.clear();
        self.runtime_legacy_class_mods.clear();
        self.class_drops_initialized = false;
    }

    /// The census input of one file of a store's census (`file` relative to `root`, as `PARITY_PACKAGE`): its exports
    /// in export order, each with its holder in that file only, as the oracle reads one package; and the default
    /// objects of [`DEFAULT_CHAIN`]'s classes.
    pub fn one_file(census: &ow_defs::identity::Census, root: &Path, file: &str) -> CensusInput {
        Self::from_files(census, root, &[file])
    }

    /// The census input of several files (each relative to `root`), for callers that need pools beyond one package
    /// (W6-LOOT): a path's holders in those files only, its owner the first holder in `files_in` order, paths
    /// ordered by their owner's file in that order, then by export; and the default objects of [`DEFAULT_CHAIN`]'s
    /// classes. With one file this is [`PoolData::one_file`]. Not an oracle reading: the tool reads one package.
    pub fn from_files(
        census: &ow_defs::identity::Census,
        root: &Path,
        files_in: &[&str],
    ) -> CensusInput {
        // Each name matched exactly or ignoring case (lane LINUX-PATHS, `ow_core::install::ends_with`).
        let rank = |file: &Path| files_in.iter().position(|r| ow_core::install::ends_with(file, r));
        let mut rows: Vec<((usize, i32), PathHolders)> = Vec::new();
        let mut found: Vec<(usize, std::path::PathBuf)> = Vec::new();
        for entry in &census.entries {
            let mut holders: Vec<(usize, Holder)> = entry
                .holders
                .iter()
                .filter_map(|o| {
                    rank(&o.file)
                        .map(|r| (r, Holder::new(o.file.clone(), o.class.clone(), o.export)))
                })
                .collect();
            // Stable: the holders of one file keep their export order.
            holders.sort_by_key(|(r, _)| *r);
            if let Some((r, first)) = holders.first() {
                if !found.iter().any(|(_, f)| *f == first.file) {
                    found.push((*r, first.file.clone()));
                }
                let key = (*r, first.export);
                let holders = holders.into_iter().map(|(_, h)| h).collect();
                rows.push((key, PathHolders::new(entry.path.clone(), holders)));
            }
        }
        rows.sort_by_key(|(key, _)| *key);
        found.sort_by_key(|(r, _)| *r);
        let mut files: Vec<std::path::PathBuf> = found.into_iter().map(|(_, f)| f).collect();
        let mut input = CensusInput::new(root.to_path_buf());
        input.paths = rows.into_iter().map(|(_, p)| p).collect();
        // The pool classes' default objects (in WillowGame.upk), under an alias key: the registry's census reads
        // no `Default__` path, and Off mode reads an untagged pool field from them.
        for entry in &census.class_defaults {
            let Some(class) = entry.path.strip_prefix("Default__") else {
                continue;
            };
            if !DEFAULT_CHAIN.iter().any(|(c, _)| *c == class) {
                continue;
            }
            if let Some(o) = entry.holders.first() {
                if !files.contains(&o.file) {
                    files.push(o.file.clone());
                }
                input.paths.push(PathHolders::new(
                    format!("{CLASS_DEFAULT_KEY}{class}"),
                    vec![Holder::new(o.file.clone(), o.class.clone(), o.export)],
                ));
            }
        }
        input.files = files;
        input
    }

    /// Like [`PoolData::from_files`], also appending `Startup.upk` and every installed DLC startup package
    /// (`*_Startup_SF.upk`, sorted deterministically, with base `Startup.upk` first) not already listed in `files_in`.
    /// Used by Off-mode callers so [`PoolData::initialize_class_drops`] resolves cross-package
    /// `PlayerClassIdentifierDefinition`, `DLCLegacyPlayerClassIdentifierDefinition`, `KeyedItemPoolDefinition`, and
    /// Aster/Lobelia class mod sub-pools (`NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 3.1–3.2).
    pub fn from_files_and_startups(
        census: &ow_defs::identity::Census,
        root: &Path,
        files_in: &[&str],
    ) -> CensusInput {
        let mut owned: Vec<String> = files_in.iter().map(|s| (*s).to_string()).collect();
        let mut push_if_new = |rel: String| {
            if !owned.iter().any(|existing| {
                ow_core::install::ends_with(Path::new(&rel), existing)
                    || ow_core::install::ends_with(Path::new(existing), &rel)
            }) {
                owned.push(rel);
            }
        };
        let mut startups: Vec<String> = census
            .files
            .iter()
            .filter_map(|f| {
                let name = f.file_name()?.to_str()?;
                let lower = name.to_ascii_lowercase();
                if lower == "startup.upk" || lower.ends_with("_startup_sf.upk") {
                    let rel = f.strip_prefix(root).unwrap_or(f);
                    Some(rel.to_string_lossy().replace('\\', "/"))
                } else {
                    None
                }
            })
            .collect();
        startups.sort();
        startups.dedup();
        for s in startups.iter().filter(|s| {
            Path::new(s)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("startup.upk"))
        }) {
            push_if_new(s.clone());
        }
        for s in startups.iter().filter(|s| {
            Path::new(s)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.eq_ignore_ascii_case("startup.upk"))
        }) {
            push_if_new(s.clone());
        }
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        Self::from_files(census, root, &refs)
    }

    /// The class default object of a pool class (unqualified name), when the census held it.
    fn class_default(&self, class: &str) -> Option<Props> {
        self.lookup.get(&format!("{CLASS_DEFAULT_KEY}{class}"))
    }

    /// Off mode's read of an object's field: the tagged value (`Kind`: a tagged value that did not decode is
    /// `BadData`), else the first default object along the class-default chain ([`DEFAULT_CHAIN`]) that tags it (using
    /// cooked `WillowGame.upk` class defaults from `NATIVE_ITEM_POOL_ROLL_GAPS.md` section 9.2 when a known class's
    /// default object is absent from the scan), else the cooked chain-end default (`Null`, `false`, `[]`, `0`, or
    /// `AttributeInitializationData = (0.0, None, None, 1.0)`). A class outside [`DEFAULT_CHAIN`] stays `NotYet`.
    fn field(&self, path: &str, key: &str, kind: Kind) -> Result<Pv, ItemError> {
        let props = self.props(path)?;
        if let Some(v) = tagged(&props, key, kind, path)? {
            return Ok(v.clone());
        }
        let mut class = short(self.class_of(path)).to_string();
        loop {
            let Some((_, parent)) = DEFAULT_CHAIN.iter().find(|(c, _)| *c == class) else {
                return Err(NotYet::not_read(
                    format!(
                        "{path}: an untagged {key} (the class defaults of {class} are not read)"
                    ),
                    RECORD,
                )
                .into());
            };
            if let Some(default) = self.class_default(&class) {
                if let Some(v) = tagged(&default, key, kind, &format!("Default__{class}"))? {
                    return Ok(v.clone());
                }
            } else if let Some(v) = cooked_class_default(&class, key, kind) {
                return Ok(v);
            }
            match parent {
                Some(p) => class = (*p).to_string(),
                None => break,
            }
        }
        match kind {
            Kind::Object => Ok(Pv::Null),
            Kind::Flag => Ok(Pv::Bool(false)),
            Kind::Array => Ok(Pv::List(Vec::new())),
            Kind::Int => Ok(Pv::Int(0)),
            Kind::Str => Ok(Pv::Str(String::new())),
            Kind::Struct => Ok(cooked_init_data(0.0)),
        }
    }

    /// Every export `(path, class)` in export order.
    pub fn exports(&self) -> &[(String, String)] {
        &self.exports
    }

    /// The class of `path` (`""` for a path the package does not export).
    pub fn class_of(&self, path: &str) -> &str {
        self.classes.get(path).map_or("", String::as_str)
    }

    /// `package.props(path)`: the tool raises for a path the package does not export or does not decode.
    fn props(&self, path: &str) -> Result<Props, ItemError> {
        if !self.classes.contains_key(path) {
            return Err(bad(format!("{path} is not an export of the pool package")));
        }
        self.lookup
            .props(path)
            .map_err(|e| bad(format!("{path}: {e}")))
    }

    /// The pools and lists the parity run rolls (`weapon_gen_parity.py`): every pool class below `.WeaponPools.` and
    /// every `ItemPoolListDefinition`, sorted.
    pub fn parity_pools(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .exports
            .iter()
            .filter(|(p, c)| {
                (c.contains("ItemPoolDefinition") && p.contains(".WeaponPools."))
                    || short(c) == "ItemPoolListDefinition"
            })
            .map(|(p, _)| p.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

// ---- Python numbers ---------------------------------------------------------------------------------------------

/// A Python number as the tool holds it: a value the C++ printer writes without `.` or an exponent is an `int`
/// after `json.loads`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PyNum {
    Int(i64),
    Float(f64),
}

impl PyNum {
    pub fn f(self) -> f64 {
        match self {
            // Data integers are small; the conversion is exact below 2^53, as Python's int-to-float comparison is.
            PyNum::Int(i) => i as f64,
            PyNum::Float(x) => x,
        }
    }

    fn truthy(self) -> bool {
        self.f() != 0.0
    }

    /// A Python number, `None` for `None`; anything else is where the tool's arithmetic raises.
    fn from_pv(v: &Pv) -> Result<Option<PyNum>, ItemError> {
        Ok(Some(match v {
            Pv::Null => return Ok(None),
            Pv::Int(i) => PyNum::Int(*i),
            Pv::Bool(b) => PyNum::Int(i64::from(*b)),
            Pv::Float(x) => PyNum::Float(*x),
            other => return Err(bad(format!("a number expected, got {}", other.to_json()))),
        }))
    }

    fn mul(self, other: PyNum) -> Result<PyNum, ItemError> {
        match (self, other) {
            (PyNum::Int(a), PyNum::Int(b)) => a
                .checked_mul(b)
                .map(PyNum::Int)
                .ok_or_else(|| bad("an integer product out of range")),
            (a, b) => Ok(PyNum::Float(a.f() * b.f())),
        }
    }
}

/// CPython's `sum()` from the integer 0: ints add exactly while every item is an int; the first float is a plain add;
/// then floats add with Neumaier compensation, and ints add plainly under 3.12 (`f_result += (double)value`) or with
/// the same compensation under 3.14 ([`PySum`]); the compensation is added at the end when non-zero and finite.
/// [`py_sum`] is the all-float case (the same under both).
///
/// CPython adds those ints in a C `long` and an int item into a float total only while the item fits a `long`;
/// beyond it, it switches to big ints and a generic loop that adds later floats with no compensation, which this
/// does not emulate. The oracle runs on Windows, where `long` is 32 bits, so an int item, or the running total of the
/// leading ints, outside the `i32` range is refused (`BadData`); within it the match holds (on a 64-bit-`long`
/// platform it holds at least there).
fn py_sum_mixed(items: impl IntoIterator<Item = PyNum>, rule: PySum) -> Result<PyNum, ItemError> {
    let in_long = |v: i64| i32::try_from(v).is_ok();
    let refuse = || {
        bad(
            "an int in a Python sum() outside a 32-bit C long (CPython's generic path is not emulated)",
        )
    };
    let mut items = items.into_iter();
    let mut int_total: i64 = 0;
    let mut sum;
    loop {
        match items.next() {
            None => return Ok(PyNum::Int(int_total)),
            Some(PyNum::Int(i)) => {
                int_total = int_total.checked_add(i).ok_or_else(refuse)?;
                if !in_long(i) || !in_long(int_total) {
                    return Err(refuse());
                }
            }
            Some(PyNum::Float(x)) => {
                sum = PyNum::Int(int_total).f() + x;
                break;
            }
        }
    }
    let mut c = 0.0f64;
    for item in items {
        if let PyNum::Int(i) = item
            && !in_long(i)
        {
            return Err(refuse());
        }
        match item {
            PyNum::Float(x) => {
                let t = sum + x;
                if sum.abs() >= x.abs() {
                    c += (sum - t) + x;
                } else {
                    c += (x - t) + sum;
                }
                sum = t;
            }
            PyNum::Int(i) if rule == PySum::Py312 => sum += PyNum::Int(i).f(),
            PyNum::Int(i) => {
                let x = PyNum::Int(i).f();
                let t = sum + x;
                if sum.abs() >= x.abs() {
                    c += (sum - t) + x;
                } else {
                    c += (x - t) + sum;
                }
                sum = t;
            }
        }
    }
    if c != 0.0 && c.is_finite() {
        sum += c;
    }
    Ok(PyNum::Float(sum))
}

// ---- the reference values (loot_pools.Values) -------------------------------------------------------------------

const SETS_BASE_VALUE: &str = "BASEVALUE_InitializationDefSetsBaseValue";

/// `loot_pools.Values` (not editor-like): init data to a number, `None` (recorded in `unresolved`) where the tool
/// has no value.
pub struct Values<'d> {
    data: &'d PoolData,
    context: Vec<(String, PyNum)>,
    sum: PySum,
    /// The definitions and attributes that had no value.
    pub unresolved: DetSet<String>,
}

impl<'d> Values<'d> {
    /// `Values(package, {NUMBER_OF_PLAYERS: players})` on the interpreter `sum` names.
    pub fn new(data: &'d PoolData, players: f64, sum: PySum) -> Values<'d> {
        Values {
            data,
            context: vec![(NUMBER_OF_PLAYERS.to_string(), PyNum::Float(players))],
            sum,
            unresolved: DetSet::new(),
        }
    }

    /// `Values.init`.
    pub fn init(&mut self, data: &Pv) -> Result<Option<PyNum>, ItemError> {
        self.init_at(data, 0)
    }

    fn init_at(&mut self, data: &Pv, depth: u32) -> Result<Option<PyNum>, ItemError> {
        if depth > MAX_DEPTH {
            return Err(bad("init data nested too deep"));
        }
        let definition = data.at("InitializationDefinition");
        let attribute = data.at("BaseValueAttribute");
        let base = if definition.truthy() {
            let path = definition
                .as_str()
                .ok_or_else(|| bad("an InitializationDefinition that is not a path"))?;
            self.definition(path, depth + 1)?
        } else if attribute.truthy() {
            let path = attribute
                .as_str()
                .ok_or_else(|| bad("a BaseValueAttribute that is not a path"))?;
            self.attribute(path, depth + 1)?
        } else {
            match PyNum::from_pv(data.at("BaseValueConstant"))? {
                Some(n) if n.truthy() => Some(n),
                _ => Some(PyNum::Float(0.0)),
            }
        };
        let Some(base) = base else {
            return Ok(None);
        };
        let scale = PyNum::from_pv(data.at("BaseValueScaleConstant"))?.unwrap_or(PyNum::Float(1.0));
        base.mul(scale).map(Some)
    }

    fn definition(&mut self, path: &str, depth: u32) -> Result<Option<PyNum>, ItemError> {
        let props = self.data.props(path)?;
        let mode = props.at("BaseValueMode");
        let sets = !mode.truthy() || mode.as_str() == Some(SETS_BASE_VALUE);
        if !sets
            || props
                .at("ConditionalInitialization")
                .at("bEnabled")
                .truthy()
        {
            self.unresolved.insert(path.to_string());
            return Ok(None);
        }
        let formula = props.at("ValueFormula");
        if !formula.at("bEnabled").truthy() {
            self.unresolved.insert(path.to_string());
            return Ok(None);
        }
        let mut terms = [None; 4];
        for (slot, key) in terms
            .iter_mut()
            .zip(["Multiplier", "Level", "Power", "Offset"])
        {
            *slot = self.init_at(formula.at(key), depth + 1)?;
        }
        let [Some(m), Some(l), Some(p), Some(o)] = terms else {
            return Ok(None);
        };
        let mut value = PyNum::Float(formula_value(m.f(), l.f(), p.f(), o.f())?);
        let clamp = props.at("RangeRestriction");
        if clamp.at("bEnableMinValueRestriction").truthy()
            && let Some(low) = self.init_at(clamp.at("MinValue"), depth + 1)?
            && low.f() > value.f()
        {
            // Python's max(value, low) keeps the first of equal values.
            value = low;
        }
        if clamp.at("bEnableMaxValueRestriction").truthy()
            && let Some(high) = self.init_at(clamp.at("MaxValue"), depth + 1)?
            && high.f() < value.f()
        {
            value = high;
        }
        Ok(Some(value))
    }

    /// `Values.attribute`.
    pub fn attribute(&mut self, path: &str, depth: u32) -> Result<Option<PyNum>, ItemError> {
        if depth > MAX_DEPTH {
            return Err(bad("init data nested too deep"));
        }
        if let Some((_, v)) = self.context.iter().find(|(k, _)| k == path) {
            return Ok(Some(*v));
        }
        let data = self.data;
        if data.class_of(path).ends_with("DesignerAttributeDefinition") {
            // The runtime may set a designer attribute; its default is BaseValue (the tool's reading).
            let props = data.props(path)?;
            return self.init_at(props.at("BaseValue"), depth + 1);
        }
        let props = data.props(path)?;
        let chain: Vec<Pv> = if props.at("ValueResolverChain").truthy() {
            props.at("ValueResolverChain").items().to_vec()
        } else {
            data.resolvers
                .get(path)
                .map(|v| v.iter().map(|p| Pv::Str(p.clone())).collect())
                .unwrap_or_default()
        };
        for resolver in &chain {
            let resolver = resolver
                .as_str()
                .ok_or_else(|| bad(format!("{path}: a resolver that is not a path")))?;
            let kind = data.class_of(resolver).to_string();
            let rp = data.props(resolver)?;
            if kind.ends_with(".ConstantAttributeValueResolver") {
                // The tool returns ConstantValue as it is: an untagged one is None, not recorded as unresolved.
                return PyNum::from_pv(rp.at("ConstantValue"));
            }
            if kind.ends_with(".ConditionalAttributeValueResolver")
                && let Some(v) = self.conditional(rp.at("ValueExpressions"), depth + 1)?
            {
                return Ok(Some(v));
            }
        }
        self.unresolved.insert(path.to_string());
        Ok(None)
    }

    fn conditional(&mut self, expressions: &Pv, depth: u32) -> Result<Option<PyNum>, ItemError> {
        for case in expressions.at("ConditionalExpressionList").items() {
            let mut verdicts = Vec::new();
            for e in case.at("Expressions").items() {
                verdicts.push(self.expression(e, depth + 1)?);
            }
            if verdicts.contains(&None) {
                return Ok(None);
            }
            if verdicts.iter().all(|v| *v == Some(true)) {
                return self.init_at(case.at("BaseValueIfTrue"), depth + 1);
            }
        }
        let default = expressions.at("DefaultBaseValue");
        if default.truthy() {
            self.init_at(default, depth + 1)
        } else {
            Ok(None)
        }
    }

    fn expression(&mut self, e: &Pv, depth: u32) -> Result<Option<bool>, ItemError> {
        let operand = |v: &Pv| -> Result<Option<String>, ItemError> {
            if !v.truthy() {
                return Ok(None);
            }
            v.as_str()
                .map(|s| Some(s.to_string()))
                .ok_or_else(|| bad("an attribute operand that is not a path"))
        };
        let left = match operand(e.at("AttributeOperand1"))? {
            Some(a) => self.attribute(&a, depth + 1)?,
            None => None,
        };
        let right = match operand(e.at("AttributeOperand2"))? {
            Some(a) => self.attribute(&a, depth + 1)?,
            None => match PyNum::from_pv(e.at("ConstantOperand2"))? {
                Some(n) if n.truthy() => Some(n),
                _ => Some(PyNum::Float(0.0)),
            },
        };
        let test: Option<fn(f64, f64) -> bool> = match e.at("ComparisonOperator").as_str() {
            Some("OPERATOR_EqualTo") => Some(|a, b| a == b),
            Some("OPERATOR_NotEqualTo") => Some(|a, b| a != b),
            Some("OPERATOR_GreaterThan") => Some(|a, b| a > b),
            Some("OPERATOR_GreaterThanOrEqualTo") => Some(|a, b| a >= b),
            Some("OPERATOR_LessThan") => Some(|a, b| a < b),
            Some("OPERATOR_LessThanOrEqualTo") => Some(|a, b| a <= b),
            _ => None,
        };
        Ok(match (left, right, test) {
            (Some(l), Some(r), Some(t)) => Some(t(l.f(), r.f())),
            _ => None,
        })
    }
}

/// `weapon_recipe.formula_value`: `Multiplier * (Level ^ Power + Offset)` with each step rounded to single, the power
/// skipped when it is 1. Where Python raises (zero to a negative power, a negative base to a fractional power, an
/// overflow) this is `BadData`.
fn formula_value(multiplier: f64, level: f64, power: f64, offset: f64) -> Result<f64, ItemError> {
    let raised = if power == 1.0 {
        level
    } else {
        if level == 0.0 && power < 0.0 {
            return Err(bad("zero to a negative power in a ValueFormula"));
        }
        if level < 0.0 && power.fract() != 0.0 {
            return Err(bad(
                "a negative level to a fractional power in a ValueFormula",
            ));
        }
        let r = pow_f64(level, power);
        if r.is_infinite() && level.is_finite() && power.is_finite() {
            return Err(bad("a ValueFormula power that overflows"));
        }
        f32r(r)
    };
    Ok(f32r(multiplier * f32r(raised + offset)))
}

// ---- the reference tree (loot_pools.expand) ---------------------------------------------------------------------

/// What a pool entry names.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Pool,
    Item,
}

/// One entry of an expanded pool (`expand`'s children).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: EntryKind,
    pub path: String,
    pub weight: Option<PyNum>,
    /// `False` only for a sub-pool that is not eligible.
    pub eligible: bool,
    /// The share among the eligible entries, 0 for the others.
    pub share: f64,
    pub pool: Option<Box<Tree>>,
}

/// An expanded pool (`expand`'s result).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    pub path: String,
    /// The tool's cycle marker (a pool already above, or deeper than 12): no entries, eligibility unset.
    pub cycle: bool,
    pub quantity: Option<PyNum>,
    /// The stage gate: `None` when a requirement has no value.
    pub gate: Option<bool>,
    /// `None` for a cycle (the tool's missing key, read as eligible by the parent).
    pub eligible: Option<bool>,
    pub entries: Vec<Node>,
}

/// `loot_pools.pool_gate`.
fn pool_gate(values: &mut Values, pool: &str, stage: i32) -> Result<Option<bool>, ItemError> {
    let props = values.data.props(pool)?;
    let s = f64::from(stage);
    for (key, at_least) in [
        ("MinGameStageRequirement", true),
        ("MaxGameStageRequirement", false),
    ] {
        let v = props.at(key);
        if !v.truthy() {
            continue;
        }
        let path = v
            .as_str()
            .ok_or_else(|| bad(format!("{pool}: {key} is not a path")))?;
        let Some(bound) = values.attribute(path, 0)? else {
            return Ok(None);
        };
        let holds = if at_least {
            s >= bound.f()
        } else {
            s <= bound.f()
        };
        if !holds {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

/// `loot_pools.expand` at `stage`.
pub fn expand(values: &mut Values, pool: &str, stage: i32) -> Result<Tree, ItemError> {
    expand_at(values, pool, stage, 0, &mut Vec::new())
}

fn expand_at(
    values: &mut Values,
    pool: &str,
    stage: i32,
    depth: u32,
    seen: &mut Vec<String>,
) -> Result<Tree, ItemError> {
    if seen.iter().any(|p| p == pool) || depth > MAX_TREE_DEPTH {
        return Ok(Tree {
            path: pool.to_string(),
            cycle: true,
            quantity: None,
            gate: None,
            eligible: None,
            entries: Vec::new(),
        });
    }
    let gate = pool_gate(values, pool, stage)?;
    let props = values.data.props(pool)?;
    let quantity = match props.at("Quantity") {
        q if q.truthy() => values.init(q)?,
        _ => Some(PyNum::Float(1.0)),
    };
    // pool_entries: every weight first, in data order.
    let mut children = Vec::new();
    for entry in props.at("BalancedItems").items() {
        let sub = entry.at("ItmPoolDefinition");
        let child = if sub.truthy() {
            sub
        } else {
            entry.at("InvBalanceDefinition")
        };
        if !child.truthy() {
            continue;
        }
        let path = child
            .as_str()
            .ok_or_else(|| bad(format!("{pool}: an entry that is not a path")))?
            .to_string();
        let weight = values.init(entry.at("Probability"))?;
        let kind = if sub.truthy() {
            EntryKind::Pool
        } else {
            EntryKind::Item
        };
        children.push(Node {
            kind,
            path,
            weight,
            eligible: true,
            share: 0.0,
            pool: None,
        });
    }
    seen.push(pool.to_string());
    for node in &mut children {
        if node.kind == EntryKind::Pool {
            let tree = expand_at(values, &node.path, stage, depth + 1, seen)?;
            if tree.eligible == Some(false) {
                node.eligible = false;
            }
            node.pool = Some(Box::new(tree));
        }
    }
    seen.pop();
    let counted = |c: &Node| c.eligible && c.weight.is_some_and(|w| w.truthy());
    let total = py_sum_mixed(
        children
            .iter()
            .filter(|c| counted(c))
            .filter_map(|c| c.weight),
        values.sum,
    )?;
    for c in &mut children {
        if total.f() > 0.0 && counted(c) {
            // Python's true division: exact operands below 2^53, so one correctly rounded quotient.
            c.share = c.weight.map_or(0.0, |w| w.f()) / total.f();
        }
    }
    let eligible = gate != Some(false)
        && children
            .iter()
            .any(|c| c.kind == EntryKind::Item || c.eligible);
    Ok(Tree {
        path: pool.to_string(),
        cycle: false,
        quantity,
        gate,
        eligible: Some(eligible),
        entries: children,
    })
}

/// One listed pool of a source (`loot_pools.table`'s pools).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub pool: String,
    pub probability: Option<PyNum>,
    pub tree: Tree,
}

/// `loot_pools.source_lists`: `(pool, probability init)` pairs in data order.
fn source_lists(data: &PoolData, source: &str, depth: u32) -> Result<Vec<(Pv, Pv)>, ItemError> {
    if depth > MAX_DEPTH {
        return Err(bad(format!("{source}: pool lists nested too deep")));
    }
    let class = data.class_of(source).to_string();
    let props = data.props(source)?;
    let pairs_of = |list: &Pv| -> Vec<(Pv, Pv)> {
        list.items()
            .iter()
            .map(|e| (e.at("ItemPool").clone(), e.at("PoolProbability").clone()))
            .collect()
    };
    let listed = |v: &Pv| -> Result<String, ItemError> {
        v.as_str()
            .map(str::to_string)
            .ok_or_else(|| bad(format!("{source}: an included list that is not a path")))
    };
    if class.ends_with("ItemPoolListDefinition") {
        return Ok(pairs_of(props.at("ItemPools")));
    }
    if class.ends_with("AIPawnBalanceDefinition") {
        let mut pairs = pairs_of(props.at("DefaultItemPoolList"));
        for l in props.at("DefaultItemPoolIncludedLists").items() {
            pairs.extend(source_lists(data, &listed(l)?, depth + 1)?);
        }
        let first = props
            .at("PlayThroughs")
            .items()
            .first()
            .cloned()
            .unwrap_or(Pv::Null);
        pairs.extend(pairs_of(first.at("CustomItemPoolList")));
        for l in first.at("CustomItemPoolIncludedLists").items() {
            pairs.extend(source_lists(data, &listed(l)?, depth + 1)?);
        }
        return Ok(pairs);
    }
    if class.contains("ItemPoolDefinition") {
        let one = Pv::Map(DetMap::from([(
            "BaseValueConstant".to_string(),
            Pv::Float(1.0),
        )]));
        return Ok(vec![(Pv::Str(source.to_string()), one)]);
    }
    Err(bad(format!(
        "{source}: unsupported loot source class {class}"
    )))
}

/// `loot_pools.table`'s pools: each listed pool with its probability and tree.
pub fn table(values: &mut Values, source: &str, stage: i32) -> Result<Vec<Listed>, ItemError> {
    let mut out = Vec::new();
    for (pool, probability) in source_lists(values.data, source, 0)? {
        if !pool.truthy() {
            continue;
        }
        let pool = pool
            .as_str()
            .ok_or_else(|| bad(format!("{source}: a listed pool that is not a path")))?
            .to_string();
        let probability = values.init(&probability)?;
        let tree = expand(values, &pool, stage)?;
        out.push(Listed {
            pool,
            probability,
            tree,
        });
    }
    Ok(out)
}

// ---- drops ------------------------------------------------------------------------------------------------------

/// One balance a pool roll drops.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PoolDrop {
    /// The balance (`InvBalanceDefinition`).
    pub balance: String,
    /// The pools above the drop, outermost first (the oracle's `chain`).
    pub chain: Vec<String>,
    /// Off mode: the pool-level candidate the draw picked, for [`crate::roll::roll_candidate`]. `None` in
    /// Reference mode (the oracle draws no manufacturer).
    pub candidate: Option<PoolCandidate>,
    /// Off mode: the entry's `bDropOnDeath` AND those of the entries above it; `None` when an untagged flag
    /// decides it (the struct default of `BalancedInventoryData.bDropOnDeath` is not read) and in Reference mode.
    pub drop_on_death: Option<bool>,
}

impl PoolDrop {
    fn reference(balance: &str, chain: Vec<String>) -> PoolDrop {
        PoolDrop {
            balance: balance.to_string(),
            chain,
            candidate: None,
            drop_on_death: None,
        }
    }
}

/// `loot_pools.crt_choice`: one draw among entries with a share.
fn crt_choice<'t>(entries: &[&'t Node], rng: &mut dyn Rand15) -> &'t Node {
    let total = py_sum(entries.iter().map(|e| e.share));
    let r = weighted_draw(rng, total);
    let mut running = 0.0f64;
    for e in entries {
        if running <= r && r <= running + e.share {
            return e;
        }
        running += e.share;
    }
    // r == total after float rounding: the last entry (entries is never empty here).
    entries[entries.len() - 1]
}

/// `max(0, int(round(quantity or 1)))`.
fn reference_quantity(q: Option<PyNum>) -> Result<u32, ItemError> {
    let n = match q {
        Some(PyNum::Int(i)) if i != 0 => i as f64,
        Some(PyNum::Float(x)) if x != 0.0 => {
            if !x.is_finite() {
                return Err(bad("a pool Quantity that is not finite"));
            }
            round_half_even(x)
        }
        _ => 1.0,
    };
    if n <= 0.0 {
        return Ok(0);
    }
    // Range-checked: a whole number in 1..=u32::MAX converts exactly; beyond it the tool would loop for hours.
    if n > f64::from(u32::MAX) {
        return Err(bad("a pool Quantity out of range"));
    }
    Ok(n as u32)
}

/// `loot_pools.roll_pool_crt`: one firing of an expanded pool.
pub fn roll_tree(tree: &Tree, rng: &mut dyn Rand15) -> Result<Vec<PoolDrop>, ItemError> {
    let mut drops = Vec::new();
    roll_tree_into(tree, rng, &[], &mut drops)?;
    Ok(drops)
}

fn roll_tree_into(
    tree: &Tree,
    rng: &mut dyn Rand15,
    chain: &[String],
    drops: &mut Vec<PoolDrop>,
) -> Result<(), ItemError> {
    let eligible: Vec<&Node> = tree.entries.iter().filter(|e| e.share > 0.0).collect();
    if eligible.is_empty() || tree.eligible == Some(false) {
        return Ok(());
    }
    let mut here = chain.to_vec();
    here.push(tree.path.clone());
    for _ in 0..reference_quantity(tree.quantity)? {
        let entry = crt_choice(&eligible, rng);
        match (&entry.kind, &entry.pool) {
            (EntryKind::Item, _) => drops.push(PoolDrop::reference(&entry.path, here.clone())),
            (EntryKind::Pool, Some(sub)) => roll_tree_into(sub, rng, &here, drops)?,
            (EntryKind::Pool, None) => return Err(bad("a sub-pool entry without its tree")),
        }
    }
    Ok(())
}

/// `loot_pools.roll_crt`: a source's listed pools, each fired with its probability.
pub fn roll_table(listed: &[Listed], rng: &mut dyn Rand15) -> Result<Vec<PoolDrop>, ItemError> {
    let mut drops = Vec::new();
    for l in listed {
        let Some(chance) = l.probability else {
            continue;
        };
        if l.tree.eligible == Some(false) {
            continue;
        }
        let draw = frand_f64(rng);
        if chance.f() >= 1.0 || draw < chance.f() {
            roll_tree_into(&l.tree, rng, &[], &mut drops)?;
        }
    }
    Ok(drops)
}

/// `weapon_gen_parity.pool_drops`: a source (an `ItemPoolListDefinition` or `AIPawnBalanceDefinition`) through
/// [`table`] and [`roll_table`], anything else through [`expand`] and [`roll_tree`].
pub fn reference_drops(
    values: &mut Values,
    source: &str,
    stage: i32,
    rng: &mut dyn Rand15,
) -> Result<Vec<PoolDrop>, ItemError> {
    if SOURCE_CLASSES.contains(&short(values.data.class_of(source))) {
        let listed = table(values, source, stage)?;
        return roll_table(&listed, rng);
    }
    let tree = expand(values, source, stage)?;
    roll_tree(&tree, rng)
}

// ---- the request ------------------------------------------------------------------------------------------------

/// Which listed pools of a source a roll fires.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    /// Every listed pool: the oracle's reading (Reference mode only).
    Every,
    /// The death roll (`WillowPawn.DropLootOnDeath`): pools whose `bAutoReadyItems` is false (Off mode).
    OnDeath,
    /// The readied roll (`WillowPawn.AddPoolItems`): pools whose `bAutoReadyItems` is true (Off mode,
    /// `NATIVE_ITEM_POOL_ROLL_GAPS.md` section 7, UNVERIFIED).
    Readied,
}

/// Party composition and optional controller context for evaluating runtime `ClassDropInitializationDefinition`
/// weights (`A * B`, `NATIVE_ITEM_RULES.md` section 3 and `NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 2–3,
/// UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ClassDropContext {
    /// `PlayerClassIdentifierDefinition` paths of the active party players (`n` in `1..=4`).
    pub party_classes: Vec<String>,
    /// When rolling under a player-controller context (e.g. mission reward), that player's class identifier path
    /// (`A = 1` for this class, `0` for all others). `None` for non-controller contexts (e.g. enemy death roll, where
    /// `A = 1` for every class).
    pub controller_class: Option<String>,
    /// `GlobalsDefinition.ClassDropChance[0..4]` (defaults to [`DEFAULT_CLASS_DROP_CHANCE`]).
    pub class_drop_chance: [f32; 4],
}

impl ClassDropContext {
    /// A party of `party_classes` under a non-controller context (such as an enemy death roll) using stock
    /// [`DEFAULT_CLASS_DROP_CHANCE`].
    pub fn new(party_classes: Vec<String>) -> Self {
        ClassDropContext {
            party_classes,
            controller_class: None,
            class_drop_chance: DEFAULT_CLASS_DROP_CHANCE,
        }
    }

    /// Evaluates under a player controller of `class_id` (`A = 1` only for `class_id`, `0` for all other classes).
    pub fn with_controller_class(mut self, class_id: impl Into<String>) -> Self {
        self.controller_class = Some(class_id.into());
        self
    }

    /// Overrides `GlobalsDefinition.ClassDropChance[0..4]`.
    pub fn with_class_drop_chance(mut self, chances: [f32; 4]) -> Self {
        self.class_drop_chance = chances;
        self
    }
}

/// Evaluates the runtime `ClassDropInitializationDefinition` weight `A * B` for `class_id`
/// (`NATIVE_ITEM_RULES.md` section 3; `NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 2–3 and 10.2, UNVERIFIED in game):
///
/// - `A`: `1.0` when `ctx.controller_class` is `None` or equals `class_id`, else `0.0`.
/// - `B`: let `n = ctx.party_classes.len()`, `C = loaded_class_count`. If `n` is outside `1..=4`, `B = 0.0`.
///   Otherwise let `f = ctx.class_drop_chance[n - 1]` and `k` be the number of party players matching `class_id`:
///   - `k >= 1`: `B = k * f`
///   - `k == 0`: `B = (1 - n * f) / C` (`0.0` when `C == 0`).
pub fn class_drop_weight(
    class_id: &str,
    loaded_class_count: usize,
    ctx: &ClassDropContext,
) -> Result<f32, ItemError> {
    let a = match ctx.controller_class.as_deref() {
        None => 1.0f32,
        Some(ctrl) if ctrl.eq_ignore_ascii_case(class_id) => 1.0f32,
        Some(_) => 0.0f32,
    };
    let n = ctx.party_classes.len();
    if !(1..=4).contains(&n) {
        return Ok(0.0);
    }
    let f = ctx.class_drop_chance[n - 1];
    if !f.is_finite() {
        return Err(bad(format!(
            "ClassDropChance[{}] is non-finite ({f})",
            n - 1
        )));
    }
    let k = ctx
        .party_classes
        .iter()
        .filter(|c| c.eq_ignore_ascii_case(class_id))
        .count();
    let b = if k >= 1 {
        (k as f32) * f
    } else if loaded_class_count == 0 {
        0.0
    } else {
        (1.0f32 - (n as f32) * f) / (loaded_class_count as f32)
    };
    let w = a * b;
    if !w.is_finite() {
        return Err(bad(format!(
            "class drop weight for {class_id} is non-finite ({w})"
        )));
    }
    Ok(w)
}

/// What a caller passes besides the pool and the roll context.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PoolRequest {
    pub listing: Listing,
    /// The caller's `GameStageVarianceFormula` as init data (an interactive object's; enemy drops pass none). Off
    /// mode only.
    pub variance: Option<Pv>,
    /// The interpreter whose `sum()` the oracle ran on (Reference mode only; default [`PySum::Py314`]).
    pub python_sum: PySum,
    /// Optional party/controller context for runtime `ClassDropInitializationDefinition` entries created by
    /// [`PoolData::initialize_class_drops`] (Off mode only).
    pub class_drops: Option<ClassDropContext>,
    /// Optional pawn game stage (`Pawn.GetGameStage()`) passed to `GetAmmoDropsPerPlayerMultiplier` during death
    /// rolls when distinct from the spawned-inventory stage (`GetGameStageForSpawnedInventory()`, `cx.balance.stage`;
    /// `NATIVE_ITEM_POOL_ROLL_GAPS.md` section 6, UNVERIFIED). Off mode only; defaults to `cx.balance.stage`.
    pub pawn_game_stage: Option<i32>,
    /// Optional controller context (`Pawn.Controller`) passed to `GetAmmoDropsPerPlayerMultiplier` and listed-pool
    /// `PoolProbability` evaluation (`NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 6–7, UNVERIFIED). Off mode only.
    pub controller_context: Option<ObjRef>,
}

impl PoolRequest {
    /// The request each mode serves by default: every listed pool in Reference mode, the death roll in Off mode.
    pub fn for_mode(mode: ParityMode) -> PoolRequest {
        PoolRequest {
            listing: if mode == ParityMode::Reference {
                Listing::Every
            } else {
                Listing::OnDeath
            },
            variance: None,
            python_sum: PySum::Py314,
            class_drops: None,
            pawn_game_stage: None,
            controller_context: None,
        }
    }

    pub fn with_python_sum(mut self, rule: PySum) -> Self {
        self.python_sum = rule;
        self
    }

    pub fn with_variance(mut self, variance: Pv) -> Self {
        self.variance = Some(variance);
        self
    }

    pub fn with_listing(mut self, listing: Listing) -> Self {
        self.listing = listing;
        self
    }

    pub fn with_class_drops(mut self, class_drops: ClassDropContext) -> Self {
        self.class_drops = Some(class_drops);
        self
    }

    pub fn with_pawn_game_stage(mut self, stage: i32) -> Self {
        self.pawn_game_stage = Some(stage);
        self
    }

    pub fn with_controller_context(mut self, controller: ObjRef) -> Self {
        self.controller_context = Some(controller);
        self
    }
}

/// Counting wrapper over an [`AttrWorld`] used during Off-mode pool rolls to detect whether any RNG stream was
/// accessed before a later refusal, so `NotYet` refusals after committed draws/loads/writes are tagged with
/// [`NotYet::after_partial_writes`].
struct CountingWorld<'a> {
    inner: &'a mut dyn AttrWorld,
    rng_calls: u64,
}

impl AttrWorld for CountingWorld<'_> {
    fn parts(&mut self) -> WorldParts<'_> {
        self.inner.parts()
    }
    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        self.inner.globals()
    }
    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        self.inner.game_info()
    }
    fn engine_query(
        &mut self,
        q: EngineQuery,
        source: ObjRef,
    ) -> Result<Option<ObjRef>, AttrError> {
        self.inner.engine_query(q, source)
    }
    fn script_context(
        &mut self,
        resolver: ObjRef,
        attribute: ObjRef,
        source: Option<ObjRef>,
    ) -> Result<Option<ObjRef>, AttrError> {
        self.inner.script_context(resolver, attribute, source)
    }
    fn time_seconds(&mut self) -> Result<Option<f32>, AttrError> {
        self.inner.time_seconds()
    }
    fn currency_on_hand(&mut self, info: ObjRef, form: u8) -> Result<i32, AttrError> {
        self.inner.currency_on_hand(info, form)
    }
    fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
        self.inner.globals_object()
    }
    fn globals_definition(&mut self) -> Result<Option<ObjRef>, AttrError> {
        self.inner.globals_definition()
    }
    fn global_slots(&mut self) -> &mut GlobalSlots {
        self.inner.global_slots()
    }
    fn attribute_changed(
        &mut self,
        owner: ObjRef,
        value_prop: PropId,
        forms: NumForms,
    ) -> Result<(), AttrError> {
        self.inner.attribute_changed(owner, value_prop, forms)
    }
    fn rng(&mut self, s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        let r = self.inner.rng(s)?;
        self.rng_calls = self.rng_calls.saturating_add(1);
        Ok(r)
    }
}

fn world_counters(world: &mut dyn AttrWorld) -> (u64, u64) {
    let WorldParts { space, defs, .. } = world.parts();
    (
        space.heap.committed_writes(),
        defs.as_ref().map_or(0, |d| d.load_transitions()),
    )
}

/// The pool roll (module documentation): `source` is a pool, an `ItemPoolListDefinition` or an
/// `AIPawnBalanceDefinition`, rolled at the snapshot's stage from the roll world's one generator. Reference mode
/// needs no registry; Off mode expands balances from `reg`'s records and refuses a request it does not serve.
pub fn roll_pool(
    pools: &PoolData,
    reg: Option<&Registry>,
    source: &ObjectPath,
    request: &PoolRequest,
    cx: &mut RollCx,
) -> Result<Vec<PoolDrop>, ItemError> {
    let stage = cx.balance.stage.0;
    match cx.mode {
        ParityMode::Reference => {
            if request.listing != Listing::Every
                || request.variance.is_some()
                || request.class_drops.is_some()
                || request.pawn_game_stage.is_some()
                || request.controller_context.is_some()
            {
                return Err(ItemError::WrongMode {
                    call: "roll_pool with a death or readied listing, variance formula, class drop context, pawn \
                           stage, or controller context",
                    mode: cx.mode,
                });
            }
            let players = f64::from(cx.balance.players.get());
            let mut values = Values::new(pools, players, request.python_sum);
            let rng = cx.eval.world.rng(CrtStream::LootPool)?;
            reference_drops(&mut values, source.as_str(), stage, rng)
        }
        _ => {
            if request.listing == Listing::Every {
                return Err(ItemError::WrongMode {
                    call: "roll_pool with every listed pool (the oracle's reading)",
                    mode: cx.mode,
                });
            }
            let Some(reg) = reg else {
                return Err(NotYet::layer_absent(
                    "the Off-mode pool roll without the item registry",
                    "ow-items registry",
                    RECORD,
                )
                .into());
            };
            let snap = cx.balance;
            let cap =
                ow_balance::cap::item_stage_cap(snap.playthrough, snap.op, snap.level_cap_packs)?.0;
            let before = world_counters(cx.eval.world);
            let forms = cx.eval.forms;
            let mut counting = CountingWorld {
                inner: cx.eval.world,
                rng_calls: 0,
            };
            let result = {
                let mut inner_cx = RollCx {
                    balance: cx.balance,
                    eval: EvalCx::new(&mut counting).with_forms(forms),
                    sys: cx.sys,
                    data: cx.data,
                    mode: cx.mode,
                    item: cx.item,
                    manufacturer: cx.manufacturer.clone(),
                    known: cx.known.clone(),
                };
                let mut off = Off {
                    pools,
                    reg,
                    cx: &mut inner_cx,
                    cap,
                    class_drops: request.class_drops.as_ref(),
                };
                off.source(source.as_str(), stage, request)
            };
            let rng_calls = counting.rng_calls;
            let after = world_counters(cx.eval.world);
            match result {
                Err(ItemError::NotYet(n)) if after != before || rng_calls > 0 => {
                    Err(ItemError::NotYet(n.after_partial_writes()))
                }
                other => other,
            }
        }
    }
}

// ---- Off mode (NATIVE_LOOT.md) -----------------------------------------------------------------------------------

/// One Off-mode candidate of a pool's list.
#[derive(Debug, Clone)]
enum Candidate {
    Pool {
        path: String,
        drop: Option<bool>,
    },
    Balance {
        balance: String,
        candidate: PoolCandidate,
        drop: Option<bool>,
    },
}

impl Candidate {
    fn same(&self, other: &Candidate) -> bool {
        match (self, other) {
            (Candidate::Pool { path: a, .. }, Candidate::Pool { path: b, .. }) => a == b,
            (
                Candidate::Balance {
                    balance: a,
                    candidate: x,
                    ..
                },
                Candidate::Balance {
                    balance: b,
                    candidate: y,
                    ..
                },
            ) => {
                a == b
                    && x.manufacturer == y.manufacturer
                    && x.definition == y.definition
                    && x.grade_or_level == y.grade_or_level
                    && x.stage == y.stage
            }
            _ => false,
        }
    }
}

/// `a AND b` of two flags, `None` when an unknown flag decides it.
fn and_flags(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

/// A tagged bool, `None` when untagged.
fn flag(v: &Pv) -> Option<bool> {
    match v {
        Pv::Null => None,
        other => Some(other.truthy()),
    }
}

struct Off<'r, 'c, 'a> {
    pools: &'r PoolData,
    reg: &'r Registry,
    cx: &'c mut RollCx<'a>,
    cap: i32,
    class_drops: Option<&'r ClassDropContext>,
}

/// An entry's tagged value of `kind`, `Null` when untagged.
fn entry_value(entry: &Pv, key: &str, kind: Kind, pool: &str) -> Result<Pv, ItemError> {
    Ok(tagged(entry, key, kind, pool)?.cloned().unwrap_or(Pv::Null))
}

/// An entry's `Probability` (`BalancedInventoryData`): cooked struct default `(1.0, None, None, 1.0)` when untagged
/// (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 9.3, UNVERIFIED). A tagged-but-undecoded value stays `BadData`.
fn entry_probability(entry: &Pv, key: &str, pool: &str) -> Result<Pv, ItemError> {
    match tagged(entry, key, Kind::Struct, pool)? {
        Some(v) => Ok(v.clone()),
        None => Ok(cooked_init_data(1.0)),
    }
}

/// An entry's `bDropOnDeath` (`BalancedInventoryData`): cooked struct default `true` when untagged
/// (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 9.3, UNVERIFIED). A tagged-but-undecoded value stays `BadData`.
fn entry_drop_on_death(entry: &Pv, pool: &str) -> Result<Option<bool>, ItemError> {
    match tagged(entry, "bDropOnDeath", Kind::Flag, pool)? {
        Some(v) => Ok(Some(v.truthy())),
        None => Ok(Some(true)),
    }
}

const WILLOW_GLOBALS_CLASS: &str = "WillowGame.WillowGlobals";
const BALANCE_MODIFIER_CLASS: &str = "WillowGame.BalanceModifierDefinition";
const DOWNLOADABLE_BALANCE_MODIFIER_CLASS: &str = "WillowGame.DownloadableBalanceModifierDefinition";

fn is_skipped(defs: Option<&DefStore>, space: &ObjectSpace, obj: ObjRef, prop: PropId) -> bool {
    defs.is_some_and(|d| d.is_skipped_or_inherited(space, obj, prop))
}

fn is_class_child_of(space: &ObjectSpace, class: ClassId, ancestor_path: &str) -> bool {
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if steps >= 256 {
            return false;
        }
        steps += 1;
        let Some(layout) = space.classes.get_layout(c) else {
            return false;
        };
        if layout.path().as_str().eq_ignore_ascii_case(ancestor_path) {
            return true;
        }
        cursor = layout.super_class();
    }
    false
}

fn with_partial_writes<T>(
    cx: &mut RollCx<'_>,
    f: impl FnOnce(&mut RollCx<'_>) -> Result<T, ItemError>,
) -> Result<T, ItemError> {
    let before = world_counters(cx.eval.world);
    let res = f(cx);
    let after = world_counters(cx.eval.world);
    match res {
        Err(ItemError::NotYet(n)) if after != before => {
            Err(ItemError::NotYet(n.after_partial_writes()))
        }
        other => other,
    }
}

/// Resolves the 4-slot playthrough balance modifier table (`0..=3`, indexed by `PlaythroughToBalance - 1`) read-only
/// from resident objects on the heap when `WillowGlobals.PlayThroughBasedBalanceModifiers` is cold/empty
/// (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 4.1, UNVERIFIED): walks resident `DownloadableBalanceModifierDefinition`
/// entries first, then falls back to resident `BalanceModifierDefinition` entries. Performs zero loads and zero writes.
/// Propagates `NotYet { LayerAbsent("ow-defs") }` if any candidate's `BalanceModifier` or `PlaythroughToBalance`
/// property was skipped during decode so a decode skip never silently degrades to `1.0`.
fn resolve_cold_balance_modifiers(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
) -> Result<[Option<ObjRef>; 4], ItemError> {
    let mut slots: [Option<ObjRef>; 4] = [None; 4];
    let is_resident = |o: ObjRef| -> bool {
        let Ok(obj) = space.heap.get(o) else {
            return false;
        };
        let short_slots = space
            .classes
            .get_layout(obj.class)
            .map_or(true, |l| obj.slots.len() < l.slot_count() as usize);
        !short_slots && !defs.is_some_and(|d| d.is_unloaded(space, o) || d.is_failed(space, o))
    };
    let place_bm = |bm: ObjRef, slots: &mut [Option<ObjRef>; 4]| -> Result<(), ItemError> {
        if !is_resident(bm) {
            return Ok(());
        }
        let Ok(obj) = space.heap.get(bm) else {
            return Ok(());
        };
        if !is_class_child_of(space, obj.class, BALANCE_MODIFIER_CLASS) {
            return Ok(());
        }
        let Some(p_pt) = space.prop(obj.class, "PlaythroughToBalance") else {
            return Ok(());
        };
        if is_skipped(defs, space, bm, p_pt) {
            return Err(NotYet::layer_absent(
                "BalanceModifierDefinition.PlaythroughToBalance was skipped during decode",
                "ow-defs",
                RECORD_GAPS,
            )
            .into());
        }
        if let Ok(Value::Int(pt)) = space.read(bm, PropAddr::scalar(p_pt))
            && (1..=4).contains(pt)
        {
            slots[(*pt - 1) as usize] = Some(bm);
        }
        Ok(())
    };
    if let Some(dl_cls) = space.classes.by_path(DOWNLOADABLE_BALANCE_MODIFIER_CLASS) {
        for o in space.heap.live(&space.classes, dl_cls) {
            if !is_resident(o) {
                continue;
            }
            let Ok(obj) = space.heap.get(o) else {
                continue;
            };
            let Some(p_bm) = space.prop(obj.class, "BalanceModifier") else {
                continue;
            };
            if is_skipped(defs, space, o, p_bm) {
                return Err(NotYet::layer_absent(
                    "DownloadableBalanceModifierDefinition.BalanceModifier was skipped during decode",
                    "ow-defs",
                    RECORD_GAPS,
                )
                .into());
            }
            if let Ok(Value::Object(Some(bm))) = space.read(o, PropAddr::scalar(p_bm)) {
                place_bm(*bm, &mut slots)?;
            }
        }
    }
    if slots.iter().all(Option::is_none)
        && let Some(bm_cls) = space.classes.by_path(BALANCE_MODIFIER_CLASS)
    {
        for o in space.heap.live(&space.classes, bm_cls) {
            place_bm(o, &mut slots)?;
        }
    }
    Ok(slots)
}

/// `WillowGlobals` playthrough modifier table lookup (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 4.1, UNVERIFIED):
/// validates `WillowGlobals` and `PlayThroughBasedBalanceModifiers` layout (including `BalanceModifierDefinition`
/// element-class ancestry) BEFORE loading `wg`; indexes `WillowGlobals.PlayThroughBasedBalanceModifiers[playthrough]`
/// directly (or resolves the 4 cold slots by `PlaythroughToBalance - 1` when empty) with no clamping and no wrapping;
/// validates the selected `BalanceModifierDefinition` class and required field declarations BEFORE loading `bm`.
fn balance_modifier_for_playthrough(
    cx: &mut RollCx<'_>,
    playthrough: i32,
) -> Result<Option<ObjRef>, ItemError> {
    balance_modifier_for_playthrough_for(cx, playthrough, None)
}

fn balance_modifier_for_playthrough_for(
    cx: &mut RollCx<'_>,
    playthrough: i32,
    required_struct_field: Option<&str>,
) -> Result<Option<ObjRef>, ItemError> {
    if playthrough < 0 {
        return Ok(None);
    }
    with_partial_writes(cx, |cx| {
        let wg = match cx.eval.world.globals_object() {
            Ok(Some(wg)) => wg,
            Ok(None) => return Ok(None),
            Err(AttrError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_)) => {
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };

        // Validate WillowGlobals class ancestry and PlayThroughBasedBalanceModifiers layout (matching
        // `ow-balance/src/playthrough.rs:354`, requiring element class deriving from BalanceModifierDefinition)
        // strictly BEFORE calling `ensure_loaded` on `wg`.
        let prop = {
            let WorldParts { space, .. } = cx.eval.world.parts();
            let class = space.heap.get(wg).map_err(AttrError::from)?.class;
            if space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
                return Err(NotYet::not_read(
                    "WillowGlobals class is not defined (reading PlayThroughBasedBalanceModifiers)",
                    RECORD_GAPS,
                )
                .into());
            }
            if !is_class_child_of(space, class, WILLOW_GLOBALS_CLASS) {
                let path = space
                    .classes
                    .get_layout(class)
                    .map_or("<unknown>", |l| l.path().as_str());
                return Err(bad(format!(
                    "globals object is {path}, not a {WILLOW_GLOBALS_CLASS}"
                )));
            }
            let Some(prop) = space.prop(class, "PlayThroughBasedBalanceModifiers") else {
                return Ok(None);
            };
            match space.classes.decl(prop) {
                Some(d)
                    if d.array_dim == 1
                        && matches!(
                            &d.kind,
                            PropKind::Array(inner)
                                if matches!(**inner, PropKind::Object { class: elem_cls } if is_class_child_of(space, elem_cls, BALANCE_MODIFIER_CLASS))
                        ) => {}
                other => {
                    return Err(bad(format!(
                        "WillowGlobals.PlayThroughBasedBalanceModifiers has invalid layout {other:?}"
                    )));
                }
            }
            prop
        };
        ensure_loaded(&mut cx.eval, wg)?;

        let bm = {
            let WorldParts { space, defs, .. } = cx.eval.world.parts();
            if is_skipped(defs.as_deref(), space, wg, prop) {
                return Err(NotYet::layer_absent(
                    "WillowGlobals.PlayThroughBasedBalanceModifiers was skipped during decode",
                    "ow-defs",
                    RECORD_GAPS,
                )
                .into());
            }
            let val = space
                .read(wg, PropAddr::scalar(prop))
                .map_err(AttrError::from)?;
            let Some(elems) = val.elements() else {
                return Err(bad(format!(
                    "WillowGlobals.PlayThroughBasedBalanceModifiers holds {}, not an array",
                    val.kind_name()
                )));
            };
            let slot = usize::try_from(playthrough).ok();
            let selected = if elems.is_empty() {
                // Cold table (§4.1): resolve the 4 slots (0..=3) by PlaythroughToBalance - 1 without writing or loading.
                let cold = resolve_cold_balance_modifiers(space, defs.as_deref())?;
                slot.and_then(|i| cold.get(i).copied().flatten())
            } else {
                match slot.and_then(|i| elems.get(i)) {
                    None | Some(Value::Object(None)) => None,
                    Some(Value::Object(Some(obj))) => Some(*obj),
                    Some(other) => {
                        return Err(bad(format!(
                            "WillowGlobals.PlayThroughBasedBalanceModifiers[{playthrough}] holds {}, not an object",
                            other.kind_name()
                        )));
                    }
                }
            };
            // Validate BalanceModifierDefinition class layout, ancestry, AND required property declarations
            // strictly BEFORE calling `ensure_loaded` on `bm`.
            if let Some(bm) = selected {
                let bm_class = space.heap.get(bm).map_err(AttrError::from)?.class;
                if space.classes.get_layout(bm_class).is_some_and(|l| !l.is_defined()) {
                    return Err(NotYet::not_read(
                        "BalanceModifierDefinition class is not defined",
                        RECORD_GAPS,
                    )
                    .into());
                }
                if !is_class_child_of(space, bm_class, BALANCE_MODIFIER_CLASS) {
                    let path = space
                        .classes
                        .get_layout(bm_class)
                        .map_or("<unknown>", |l| l.path().as_str());
                    return Err(bad(format!(
                        "WillowGlobals.PlayThroughBasedBalanceModifiers[{playthrough}] is {path}, not a \
                         {BALANCE_MODIFIER_CLASS}"
                    )));
                }
                if let Some(field_name) = required_struct_field {
                    let Some(fp) = space.prop(bm_class, field_name) else {
                        return Err(bad(format!(
                            "BalanceModifierDefinition declares no {field_name}"
                        )));
                    };
                    match space.classes.decl(fp) {
                        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Struct(_)) => {}
                        other => {
                            return Err(bad(format!(
                                "BalanceModifierDefinition.{field_name} has invalid layout {other:?}"
                            )));
                        }
                    }
                } else {
                    let Some(bp) = space.prop(bm_class, "BalanceModifiers") else {
                        return Err(bad(
                            "BalanceModifierDefinition declares no BalanceModifiers",
                        ));
                    };
                    match space.classes.decl(bp) {
                        Some(d)
                            if d.array_dim == 1
                                && matches!(
                                    &d.kind,
                                    PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))
                                ) => {}
                        other => {
                            return Err(bad(format!(
                                "BalanceModifierDefinition.BalanceModifiers has invalid layout {other:?}"
                            )));
                        }
                    }
                }
            }
            selected
        };

        if let Some(bm) = bm {
            ensure_loaded(&mut cx.eval, bm)?;
        }
        Ok(bm)
    })
}

/// Reads a `BalanceModification.MinEffectiveLevel` field (`Core.ByteProperty` in cooked `WillowGame.upk`).
fn balance_mod_entry_level(space: &ObjectSpace, v: &Value) -> Result<i32, ItemError> {
    let s = v.as_struct().ok_or_else(|| {
        bad(format!(
            "BalanceModifiers entry is {}, not a struct",
            v.kind_name()
        ))
    })?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(format!("struct {:?} has no layout", s.ty)))?;
    let id = space.names.find("MinEffectiveLevel").ok_or_else(|| {
        bad(format!(
            "struct {} declares no MinEffectiveLevel",
            layout.path().as_str()
        ))
    })?;
    let (idx, decl) = layout.field(id).ok_or_else(|| {
        bad(format!(
            "struct {} declares no MinEffectiveLevel",
            layout.path().as_str()
        ))
    })?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Byte { .. }) {
        return Err(bad(format!(
            "MinEffectiveLevel is declared as {:?}[{}], not a scalar byte",
            decl.kind, decl.array_dim
        )));
    }
    match usize::try_from(idx).ok().and_then(|i| s.fields.get(i)) {
        Some(Value::Byte(b)) => Ok(i32::from(*b)),
        Some(other) => Err(bad(format!(
            "MinEffectiveLevel holds {}, not a byte",
            other.kind_name()
        ))),
        None => Err(bad(format!(
            "struct {} value lacks field MinEffectiveLevel",
            layout.path().as_str()
        ))),
    }
}

/// Reads an `AttributeInitializationData` struct field from a `BalanceModification` entry.
fn balance_mod_entry_init(
    space: &ObjectSpace,
    v: &Value,
    field_name: &str,
) -> Result<InitData, ItemError> {
    let s = v.as_struct().ok_or_else(|| {
        bad(format!(
            "BalanceModifiers entry is {}, not a struct",
            v.kind_name()
        ))
    })?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(format!("struct {:?} has no layout", s.ty)))?;
    let id = space.names.find(field_name).ok_or_else(|| {
        bad(format!(
            "struct {} declares no {field_name}",
            layout.path().as_str()
        ))
    })?;
    let (idx, decl) = layout.field(id).ok_or_else(|| {
        bad(format!(
            "struct {} declares no {field_name}",
            layout.path().as_str()
        ))
    })?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Struct(_)) {
        return Err(bad(format!(
            "{field_name} is declared as {:?}[{}], not a scalar struct",
            decl.kind, decl.array_dim
        )));
    }
    let Some(field_val) = usize::try_from(idx).ok().and_then(|i| s.fields.get(i)) else {
        return Err(bad(format!(
            "struct {} value lacks field {field_name}",
            layout.path().as_str()
        )));
    };
    eval_init_data(space, field_val).map_err(ItemError::from)
}

/// Evaluates a top-level `AttributeInitializationData` property on a `BalanceModifierDefinition` object.
fn eval_balance_mod_prop(
    cx: &mut RollCx<'_>,
    bm: ObjRef,
    field_name: &str,
    context: Option<ObjRef>,
) -> Result<f32, ItemError> {
    let data = {
        let WorldParts { space, defs, .. } = cx.eval.world.parts();
        let class = space.heap.get(bm).map_err(AttrError::from)?.class;
        if space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
            return Err(NotYet::not_read(
                format!("BalanceModifierDefinition class is not defined (reading {field_name})"),
                RECORD_GAPS,
            )
            .into());
        }
        let Some(prop) = space.prop(class, field_name) else {
            return Err(bad(format!(
                "BalanceModifierDefinition declares no {field_name}"
            )));
        };
        if is_skipped(defs.as_deref(), space, bm, prop) {
            return Err(NotYet::layer_absent(
                format!("BalanceModifierDefinition.{field_name} was skipped during decode"),
                "ow-defs",
                RECORD_GAPS,
            )
            .into());
        }
        match space.classes.decl(prop) {
            Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Struct(_)) => {}
            other => {
                return Err(bad(format!(
                    "BalanceModifierDefinition.{field_name} has invalid layout {other:?}"
                )));
            }
        }
        let val = space
            .read(bm, PropAddr::scalar(prop))
            .map_err(AttrError::from)?;
        eval_init_data(space, val).map_err(ItemError::from)?
    };
    let val = cx.sys.evaluate_init(&data, context, None, &mut cx.eval)?;
    if !val.is_finite() {
        return Err(bad(format!(
            "BalanceModifierDefinition.{field_name} evaluated to non-finite {val}"
        )));
    }
    Ok(val)
}

/// Scans `bm.BalanceModifiers` backwards for the first entry with `MinEffectiveLevel <= stage` and evaluates
/// `field_name` (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 4.2, UNVERIFIED).
fn eval_balance_mod_stage_entry(
    cx: &mut RollCx<'_>,
    bm: ObjRef,
    stage: i32,
    field_name: &str,
    context: Option<ObjRef>,
) -> Result<Option<f32>, ItemError> {
    let data = {
        let WorldParts { space, defs, .. } = cx.eval.world.parts();
        let class = space.heap.get(bm).map_err(AttrError::from)?.class;
        if space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
            return Err(NotYet::not_read(
                "BalanceModifierDefinition class is not defined (reading BalanceModifiers)",
                RECORD_GAPS,
            )
            .into());
        }
        let Some(prop) = space.prop(class, "BalanceModifiers") else {
            return Err(bad(
                "BalanceModifierDefinition declares no BalanceModifiers",
            ));
        };
        if is_skipped(defs.as_deref(), space, bm, prop) {
            return Err(NotYet::layer_absent(
                "BalanceModifierDefinition.BalanceModifiers was skipped during decode",
                "ow-defs",
                RECORD_GAPS,
            )
            .into());
        }
        match space.classes.decl(prop) {
            Some(d)
                if d.array_dim == 1
                    && matches!(
                        &d.kind,
                        PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))
                    ) => {}
            other => {
                return Err(bad(format!(
                    "BalanceModifierDefinition.BalanceModifiers has invalid layout {other:?}"
                )));
            }
        }
        let val = space
            .read(bm, PropAddr::scalar(prop))
            .map_err(AttrError::from)?;
        let Some(entries) = val.elements() else {
            return Err(bad(format!(
                "BalanceModifierDefinition.BalanceModifiers holds {}, not an array",
                val.kind_name()
            )));
        };
        let mut matched = None;
        for entry in entries.iter().rev() {
            let min_level = balance_mod_entry_level(space, entry)?;
            if min_level <= stage {
                matched = Some(balance_mod_entry_init(space, entry, field_name)?);
                break;
            }
        }
        matched
    };
    let Some(data) = data else {
        return Ok(None);
    };
    let val = cx.sys.evaluate_init(&data, context, None, &mut cx.eval)?;
    if !val.is_finite() {
        return Err(bad(format!(
            "BalanceModification.{field_name} evaluated to non-finite {val}"
        )));
    }
    Ok(Some(val))
}

/// `BalanceModifierDefinition.GetUncommonChestItemPoolWeightMultiplier(GameStage)`
/// (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 5, UNVERIFIED):
/// - `playthrough >= 2`: scans `PlayThroughBasedBalanceModifiers[playthrough].BalanceModifiers` backwards for
///   `MinEffectiveLevel <= stage` and evaluates `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier` with no context.
/// - `playthrough == 0` or `1`: looks up hardcoded index `2` (`BalanceMod_PT3`) and evaluates
///   `ChestItemPool_Weight_2_Uncommon_PT1_Multiplier` / `_PT2_Multiplier` with no context.
/// - Missing object, unmatched stage, negative or out-of-range playthrough, or `abs(result) < 1e-8` yields `1.0`.
fn uncommon_chest_multiplier_for(
    cx: &mut RollCx<'_>,
    playthrough: i32,
    stage: i32,
) -> Result<f32, ItemError> {
    with_partial_writes(cx, |cx| {
        let mut result = 1.0f32;
        if playthrough >= 2 {
            if let Some(bm) = balance_modifier_for_playthrough(cx, playthrough)?
                && let Some(v) = eval_balance_mod_stage_entry(
                    cx,
                    bm,
                    stage,
                    "ChestItemPool_Weight_2_Uncommon_PT3_Multiplier",
                    None,
                )?
            {
                result = v;
            }
        } else if playthrough == 0 || playthrough == 1 {
            let field = if playthrough == 0 {
                "ChestItemPool_Weight_2_Uncommon_PT1_Multiplier"
            } else {
                "ChestItemPool_Weight_2_Uncommon_PT2_Multiplier"
            };
            if let Some(bm) = balance_modifier_for_playthrough_for(cx, 2, Some(field))? {
                result = eval_balance_mod_prop(cx, bm, field, None)?;
            }
        }
        if result.abs() < 1e-8 {
            result = 1.0;
        }
        Ok(result)
    })
}

/// `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier(Context, GameStage)`
/// (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 6, UNVERIFIED):
/// - `playthrough < 2` (including negative), missing/unpopulated slot, out-of-range index, or unmatched `stage`
///   returns `1.0`.
/// - `playthrough >= 2`: scans `PlayThroughBasedBalanceModifiers[playthrough].BalanceModifiers` backwards for
///   `MinEffectiveLevel <= stage` and evaluates `AmmoDropsPerPlayerMultiplier` with `context`, returning it directly
///   with **no `1e-8` clamp**.
fn ammo_multiplier_for(
    cx: &mut RollCx<'_>,
    playthrough: i32,
    stage: i32,
    context: Option<ObjRef>,
) -> Result<f32, ItemError> {
    if playthrough < 2 {
        return Ok(1.0);
    }
    with_partial_writes(cx, |cx| {
        if let Some(bm) = balance_modifier_for_playthrough(cx, playthrough)?
            && let Some(v) =
                eval_balance_mod_stage_entry(cx, bm, stage, "AmmoDropsPerPlayerMultiplier", context)?
        {
            return Ok(v);
        }
        Ok(1.0)
    })
}

/// An entry's object path, `None` when untagged, null or empty.
fn entry_path(entry: &Pv, key: &str, pool: &str) -> Result<Option<String>, ItemError> {
    match tagged(entry, key, Kind::Object, pool)? {
        None | Some(Pv::Null) => Ok(None),
        Some(v) => match v.as_str() {
            Some("") => Ok(None),
            Some(p) => Ok(Some(p.to_string())),
            None => Err(bad(format!("{pool}: {key} is not a path"))),
        },
    }
}

/// `seen` holding `path` is a cycle: `BadData` naming it.
fn refuse_cycle(seen: &[String], path: &str, what: &str) -> Result<(), ItemError> {
    if seen.iter().any(|p| p == path) {
        return Err(bad(format!(
            "{path}: {what} include themselves (a cycle through {})",
            seen.join(" -> ")
        )));
    }
    if seen.len() > MAX_DEPTH as usize {
        return Err(bad(format!("{path}: {what} nested too deep")));
    }
    Ok(())
}

impl Off<'_, '_, '_> {
    fn find(&mut self, path: &str) -> Result<ObjRef, ItemError> {
        if let Some(o) = self.cx.known.get(path) {
            return Ok(*o);
        }
        let parsed = ObjectPath::parse(path).map_err(|e| bad(format!("{path}: {e}")))?;
        let parts = self.cx.eval.world.parts();
        let space = parts.space;
        let Some(defs) = parts.defs else {
            return Err(NotYet::layer_absent(
                format!("finding {path} (the roll's world has no definition store)"),
                "ow-defs",
                RECORD,
            )
            .into());
        };
        match defs.find(space, &parsed).map_err(ItemError::from)? {
            Some(o) => Ok(o),
            None => Err(bad(format!("{path}: no package holds it"))),
        }
    }

    fn find_opt(&mut self, v: &Pv) -> Result<Option<ObjRef>, ItemError> {
        match v.as_str() {
            Some(p) if !p.is_empty() => self.find(p).map(Some),
            _ => Ok(None),
        }
    }

    /// An `AttributeInitializationData` through the evaluator with no context source. An untagged
    /// `BaseValueScaleConstant` is the struct default 1 and an untagged constant 0 (as W4-ROLL reads them). Runtime
    /// class-drop entries created by [`PoolData::initialize_class_drops`] evaluate `A * B` via [`class_drop_weight`]
    /// when [`PoolRequest::class_drops`] is provided (or fall back to the class's `ClassDropInitializationDefinition`
    /// object in `cx.known` / `DefStore`).
    fn init(&mut self, init: &Pv) -> Result<f32, ItemError> {
        self.init_with_context(init, None)
    }

    fn init_with_context(&mut self, init: &Pv, context: Option<ObjRef>) -> Result<f32, ItemError> {
        let number = |v: &Pv, default: f32| -> Result<f32, ItemError> {
            match v {
                Pv::Null => Ok(default),
                other => other
                    .number()
                    // Single precision is the field's type; a tagged float or int converts by rounding.
                    .map(|x| x as f32)
                    .ok_or_else(|| bad(format!("a number expected, got {}", other.to_json()))),
            }
        };
        if let Some(Pv::Str(class_id)) = init.get(CLASS_DROP_CLASS_KEY) {
            let scale = number(init.at("BaseValueScaleConstant"), 1.0)?;
            if let Some(ctx) = self.class_drops {
                let w = class_drop_weight(
                    class_id,
                    self.pools.player_class_identifiers.len(),
                    ctx,
                )?;
                let out = w * scale;
                if !out.is_finite() {
                    return Err(bad(format!("scaled class drop weight is non-finite ({out})")));
                }
                return Ok(out);
            }
            let props = self.pools.props(class_id)?;
            if let Some(def_path) =
                entry_path(&props, "ClassDropInitializationDefinition", class_id)?
            {
                let base_const = number(init.at("BaseValueConstant"), 0.0)?;
                match self.find(&def_path) {
                    Ok(def_obj) => {
                        let data = InitData {
                            base_value_constant: base_const,
                            base_value_attribute: None,
                            initialization_definition: Some(def_obj),
                            base_value_scale_constant: scale,
                        };
                        let sys = self.cx.sys;
                        return Ok(sys.evaluate_init(&data, context, None, &mut self.cx.eval)?);
                    }
                    Err(ItemError::NotYet(n))
                        if matches!(n.missing, Missing::LayerAbsent(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            return Err(NotYet::layer_absent(
                format!(
                    "evaluating runtime ClassDropInitializationDefinition for {class_id} without a ClassDropContext"
                ),
                "ow-world",
                RECORD_GAPS,
            )
            .into());
        }
        // Validate numeric fields BEFORE calling `find_opt` so malformed init data never triggers a package load.
        let base_value_constant = number(init.at("BaseValueConstant"), 0.0)?;
        let base_value_scale_constant = number(init.at("BaseValueScaleConstant"), 1.0)?;
        let data = InitData {
            base_value_constant,
            base_value_attribute: self.find_opt(init.at("BaseValueAttribute"))?,
            initialization_definition: self.find_opt(init.at("InitializationDefinition"))?,
            base_value_scale_constant,
        };
        let sys = self.cx.sys;
        Ok(sys.evaluate_init(&data, context, None, &mut self.cx.eval)?)
    }

    /// An attribute's value through the evaluator, truncated; an unset requirement is 0.
    fn requirement(&mut self, v: &Pv) -> Result<i32, ItemError> {
        let Some(attr) = self.find_opt(v)? else {
            return Ok(0);
        };
        let data = InitData {
            base_value_constant: 0.0,
            base_value_attribute: Some(attr),
            initialization_definition: None,
            base_value_scale_constant: 1.0,
        };
        let sys = self.cx.sys;
        let value = sys.evaluate_init(&data, None, None, &mut self.cx.eval)?;
        Ok(trunc_i32(value))
    }

    /// `(min, max)` of a pool's stage requirements.
    fn window(&mut self, pool: &str) -> Result<(i32, i32), ItemError> {
        let min = self
            .pools
            .field(pool, "MinGameStageRequirement", Kind::Object)?;
        let max = self
            .pools
            .field(pool, "MaxGameStageRequirement", Kind::Object)?;
        let min = self.requirement(&min)?;
        let max = self.requirement(&max)?;
        Ok((min, max))
    }

    /// A pool's `BalancedItems`: runtime entries populated by [`PoolData::initialize_class_drops`] when present,
    /// otherwise the package's `BalancedItems` (with any keyed-pool inner probability override applied). Both
    /// `KeyedItemPoolDefinition` and global class mod pools roll strictly over `BalancedItems` at roll time
    /// (`NATIVE_ITEM_POOL_ROLL_GAPS.md` sections 2–3, UNVERIFIED): empty means no entries.
    fn entries(&self, pool: &str) -> Result<Vec<Pv>, ItemError> {
        let mut entries = if let Some(runtime) = self.pools.runtime_entries.get(pool) {
            runtime.clone()
        } else {
            self.pools
                .field(pool, "BalancedItems", Kind::Array)?
                .items()
                .to_vec()
        };
        if let Some(&(base_const, scale_const)) = self.pools.runtime_inner_prob_override.get(pool)
            && entries.len() == 1
            && let Some(Pv::Map(entry_map)) = entries.get_mut(0)
        {
            let prob_entry = entry_map
                .entry("Probability".to_string())
                .or_insert_with(|| cooked_init_data(1.0));
            if let Pv::Map(prob_map) = prob_entry {
                prob_map.insert("BaseValueConstant".to_string(), Pv::Float(f64::from(base_const)));
                prob_map.insert(
                    "BaseValueScaleConstant".to_string(),
                    Pv::Float(f64::from(scale_const)),
                );
            }
        }
        Ok(entries)
    }

    /// Whether `pool` has entries (`BalancedItems` non-empty).
    fn has_entries(&self, pool: &str) -> Result<bool, ItemError> {
        Ok(!self.entries(pool)?.is_empty())
    }

    /// The pool gate (window and a reachable entry) at `stage`; `seen` is the path of pools being gated above, and a
    /// pool already on it is a cycle (`BadData`).
    fn gate(&mut self, pool: &str, stage: i32, seen: &mut Vec<String>) -> Result<bool, ItemError> {
        refuse_cycle(seen, pool, "nested pools")?;
        let (min, max) = self.window(pool)?;
        let open = (min == 0 || (min <= stage && min <= self.cap)) && (max == 0 || stage <= max);
        if !open {
            return Ok(false);
        }
        seen.push(pool.to_string());
        let mut reachable = false;
        for entry in self.entries(pool)? {
            if let Some(sub) = entry_path(&entry, "ItmPoolDefinition", pool)?
                && self.has_entries(&sub)?
                && self.gate(&sub, stage, seen)?
            {
                reachable = true;
                break;
            }
            if entry_path(&entry, "InvBalanceDefinition", pool)?.is_some() {
                reachable = true;
                break;
            }
        }
        seen.pop();
        Ok(reachable)
    }

    /// The balance entry's stage with the caller's variance (module documentation).
    fn entry_stage(
        &mut self,
        pool: &str,
        stage: i32,
        variance: Option<&Pv>,
        window: (i32, i32),
    ) -> Result<i32, ItemError> {
        let Some(variance) = variance else {
            return Ok(stage);
        };
        // bSupportsGameStageVariance: class default true (NATIVE_LOOT.md; the default object holds it).
        if flag(
            &self
                .pools
                .field(pool, "bSupportsGameStageVariance", Kind::Flag)?,
        ) == Some(false)
        {
            return Ok(stage);
        }
        let v = trunc_i32(self.init(variance)?);
        let mut s = stage
            .checked_add(v)
            .ok_or_else(|| bad("a stage plus its variance out of range"))?;
        s = s.max(if stage > 0 { 1 } else { 0 });
        let (min, max) = window;
        if min > 0 {
            s = s.max(min);
        }
        if max > 0 {
            s = s.min(max);
        }
        Ok(s)
    }

    /// The pool's candidate list (module documentation), with weights. `seen` is the spawn path above the pool,
    /// the pool itself included.
    fn candidates(
        &mut self,
        pool: &str,
        stage: i32,
        variance: Option<&Pv>,
        seen: &mut Vec<String>,
    ) -> Result<Vec<(Candidate, f32)>, ItemError> {
        let window = self.window(pool)?;
        let uncommon = self
            .pools
            .field(pool, "bEligibleForUncommonWeightMultiplier", Kind::Flag)?
            .truthy();
        let mut list: Vec<(Candidate, f32)> = Vec::new();
        for entry in self.entries(pool)? {
            let drop = entry_drop_on_death(&entry, pool)?;
            // Read where it is used: an entry with neither a pool nor a balance needs none.
            let probability = || entry_probability(&entry, "Probability", pool);
            if let Some(sub) = entry_path(&entry, "ItmPoolDefinition", pool)?
                && self.has_entries(&sub)?
            {
                let probability = probability()?;
                let def = probability
                    .at("InitializationDefinition")
                    .as_str()
                    .unwrap_or("");
                let mut w = self.init(&probability)?;
                if !w.is_finite() {
                    return Err(bad(format!(
                        "{pool}: nested pool {sub} probability evaluated to non-finite weight {w}"
                    )));
                }
                if uncommon && object_name(def).eq_ignore_ascii_case("Weight_2_Uncommon") {
                    let pt = i32::from(self.cx.balance.playthrough.index());
                    w *= uncommon_chest_multiplier_for(self.cx, pt, stage)?;
                    if !w.is_finite() {
                        return Err(bad(format!(
                            "{pool}: uncommon chest multiplier produced non-finite weight {w}"
                        )));
                    }
                }
                if !self.gate(&sub, stage, seen)? {
                    w = 0.0;
                }
                add_candidate(&mut list, Candidate::Pool { path: sub, drop }, w);
                continue;
            }
            let Some(balance) = entry_path(&entry, "InvBalanceDefinition", pool)? else {
                continue;
            };
            let probability = probability()?;
            let s = self.entry_stage(pool, stage, variance, window)?;
            let w = self.init(&probability)?;
            if !w.is_finite() {
                return Err(bad(format!(
                    "{pool}: balance {balance} probability evaluated to non-finite weight {w}"
                )));
            }
            let Some(record) = self.reg.balance(&balance) else {
                return Err(bad(format!(
                    "{pool}: {balance} is not a balance the registry holds"
                )));
            };
            let record = record.clone();
            let data = self.cx.data;
            let cap = self.cap;
            let found = {
                let me = &mut *self;
                expand_balance(data, &record, s, cap, &mut |v: &Pv| me.value(v))?
            };
            // At most u16-many candidates in practice; the count converts to single exactly below 2^24.
            let n = found.len() as f32;
            for c in found {
                let weight = c.weight * w / n;
                if !weight.is_finite() {
                    return Err(bad(format!(
                        "{pool}: balance {balance} candidate weight is non-finite ({weight})"
                    )));
                }
                add_candidate(
                    &mut list,
                    Candidate::Balance {
                        balance: balance.clone(),
                        candidate: c,
                        drop,
                    },
                    weight,
                );
            }
        }
        Ok(list)
    }

    /// A registry value (a number, `{"init": ...}`, or none) through the evaluator.
    fn value(&mut self, v: &Pv) -> Result<Option<f64>, ItemError> {
        match v {
            Pv::Null => Ok(None),
            Pv::Int(_) | Pv::Float(_) | Pv::Bool(_) => Ok(v.number()),
            other => match other.get("init") {
                Some(init) => {
                    let init = init.clone();
                    self.init(&init).map(|x| Some(f64::from(x)))
                }
                None => Err(bad(format!("a registry value {}", other.to_json()))),
            },
        }
    }

    /// One draw over the list in single precision: the first closed interval holding `r`, or `None` when finite
    /// rounding leaves `r` strictly past every interval (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 8, UNVERIFIED).
    /// Returns `Err(BadData)` if the aggregate weight sum or scaled draw overflows single precision.
    fn draw(&mut self, list: &[(Candidate, f32)]) -> Result<Option<usize>, ItemError> {
        let total = list.iter().fold(0.0f32, |t, (_, w)| t + *w);
        if !total.is_finite() {
            return Err(bad(format!(
                "pool candidate weights overflowed single-precision total ({total})"
            )));
        }
        let rng = self.cx.eval.world.rng(CrtStream::LootPool)?;
        single_draw(list.iter().map(|(_, w)| *w), rng.rand15())
    }

    /// `SpawnBalancedInventoryFromPool` on `pool`. `chain` is the spawn path above it; a pool already on it is a
    /// cycle (`BadData`).
    fn pool(
        &mut self,
        pool: &str,
        stage: i32,
        variance: Option<&Pv>,
        may_drop: Option<bool>,
        chain: &[String],
        drops: &mut Vec<PoolDrop>,
    ) -> Result<(), ItemError> {
        refuse_cycle(chain, pool, "pools")?;
        // NATIVE_LOOT.md step 1: Quantity is evaluated first, before the gate, so a random quantity draws even for
        // a pool the gate then closes.
        let quantity = self.pools.field(pool, "Quantity", Kind::Struct)?;
        let quantity = trunc_i32(self.init(&quantity)?);
        if quantity > MAX_OFF_QUANTITY {
            return Err(bad(format!(
                "{pool}: a Quantity of {quantity} (above the {MAX_OFF_QUANTITY} draws this port allows)"
            )));
        }
        if !self.gate(pool, stage, &mut chain.to_vec())? {
            return Ok(());
        }
        let mut here = chain.to_vec();
        here.push(pool.to_string());
        let list = self.candidates(pool, stage, variance, &mut here.clone())?;
        for _ in 0..quantity.max(0) {
            if list.is_empty() {
                continue;
            }
            let Some(i) = self.draw(&list)? else {
                // Single-precision interval miss (NATIVE_ITEM_POOL_ROLL_GAPS.md section 8, UNVERIFIED):
                // spawns nothing for this iteration (no last-entry fallback, no retry) and continues.
                continue;
            };
            match &list[i].0 {
                Candidate::Pool { path, drop } => {
                    let flag = and_flags(*drop, may_drop);
                    self.pool(path, stage, variance, flag, &here, drops)?;
                }
                Candidate::Balance {
                    balance,
                    candidate,
                    drop,
                } => drops.push(PoolDrop {
                    balance: balance.clone(),
                    chain: here.clone(),
                    candidate: Some(candidate.clone()),
                    drop_on_death: and_flags(*drop, may_drop),
                }),
            }
        }
        Ok(())
    }

    /// `AddToItemPoolList`: included lists first (depth first), then the list's own pools. `seen` is the path of
    /// lists above; a list already on it is a cycle (`BadData`; the native has no guard, NATIVE_LOOT.md).
    fn add_list(
        &self,
        list: &str,
        seen: &mut Vec<String>,
        out: &mut Vec<(String, Pv)>,
    ) -> Result<(), ItemError> {
        refuse_cycle(seen, list, "pool lists")?;
        seen.push(list.to_string());
        for included in self
            .pools
            .field(list, "ItemPoolIncludedLists", Kind::Array)?
            .items()
        {
            let path = included
                .as_str()
                .ok_or_else(|| bad(format!("{list}: an included list that is not a path")))?;
            self.add_list(path, seen, out)?;
        }
        seen.pop();
        push_pools(
            &self.pools.field(list, "ItemPools", Kind::Array)?,
            list,
            out,
        )
    }

    /// The listed pools of a source, with their probability init data.
    fn listed(&self, source: &str) -> Result<Vec<(String, Pv)>, ItemError> {
        let class = short(self.pools.class_of(source)).to_string();
        let mut out = Vec::new();
        match class.as_str() {
            "ItemPoolListDefinition" => self.add_list(source, &mut Vec::new(), &mut out)?,
            "AIPawnBalanceDefinition" => {
                let entries = self.pools.field(source, "PlayThroughs", Kind::Array)?;
                let entries = entries.items();
                if entries.is_empty() {
                    return Ok(out);
                }
                // GetPlayThroughIndex: the player's playthrough, at most the last entry.
                let index = usize::from(self.cx.balance.playthrough.index()).min(entries.len() - 1);
                let entry = &entries[index];
                // A playthrough entry's custom list replaces the default list when it is non-empty.
                let pick = |custom: &str, default: &str| -> Result<Pv, ItemError> {
                    let c = entry_value(entry, custom, Kind::Array, source)?;
                    if c.items().is_empty() {
                        self.pools.field(source, default, Kind::Array)
                    } else {
                        Ok(c)
                    }
                };
                let included = pick(
                    "CustomItemPoolIncludedLists",
                    "DefaultItemPoolIncludedLists",
                )?;
                for l in included.items() {
                    let path = l.as_str().ok_or_else(|| {
                        bad(format!("{source}: an included list that is not a path"))
                    })?;
                    self.add_list(path, &mut vec![source.to_string()], &mut out)?;
                }
                push_pools(
                    &pick("CustomItemPoolList", "DefaultItemPoolList")?,
                    source,
                    &mut out,
                )?;
            }
            _ => {}
        }
        Ok(out)
    }

    /// `GetAmmoDropsPerPlayerMultiplier` (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 6, UNVERIFIED): 1.0 below
    /// playthrough index 2, when no matching `BalanceModifierDefinition` / stage entry exists, or when out of range;
    /// otherwise `AmmoDropsPerPlayerMultiplier` with `context` and no `1e-8` clamp.
    fn ammo_multiplier(&mut self, stage: i32, context: Option<ObjRef>) -> Result<f32, ItemError> {
        let pt = i32::from(self.cx.balance.playthrough.index());
        ammo_multiplier_for(self.cx, pt, stage, context)
    }

    fn source(
        &mut self,
        source: &str,
        stage: i32,
        request: &PoolRequest,
    ) -> Result<Vec<PoolDrop>, ItemError> {
        let mut drops = Vec::new();
        let variance = request.variance.as_ref();
        let class = self.pools.class_of(source).to_string();
        if !SOURCE_CLASSES.contains(&short(&class)) {
            if !class.contains("ItemPoolDefinition") {
                return Err(bad(format!(
                    "{source}: unsupported loot source class {class}"
                )));
            }
            self.pool(source, stage, variance, Some(true), &[], &mut drops)?;
            return Ok(drops);
        }
        let want_readied = match request.listing {
            Listing::Readied => true,
            Listing::OnDeath => false,
            Listing::Every => {
                return Err(ItemError::WrongMode {
                    call: "roll_pool with every listed pool (the oracle's reading)",
                    mode: self.cx.mode,
                });
            }
        };
        // Preflight static list entries and `bAutoReadyItems` flags before committing any RNG draw.
        let mut eligible_entries: Vec<(String, Pv)> = Vec::new();
        for (pool, probability) in self.listed(source)? {
            // bAutoReadyItems: class default true; AddPoolItems keeps true, DropLootOnDeath keeps false.
            let auto_ready = self
                .pools
                .field(&pool, "bAutoReadyItems", Kind::Flag)?
                .truthy();
            if auto_ready == want_readied {
                eligible_entries.push((pool, probability));
            }
        }
        let ammo_stage = request.pawn_game_stage.unwrap_or(stage);
        let controller_ctx = request.controller_context;
        let mut cached_ammo_mult: Option<f32> = None;
        for (pool, probability) in eligible_entries {
            let probability = if matches!(probability, Pv::Null) {
                // Cooked ItemPoolInfo.PoolProbability struct default: (0.0, None, None, 1.0) (section 9.3).
                cooked_init_data(0.0)
            } else {
                probability
            };
            // Draw FRand() BEFORE evaluating PoolProbability and checking `effective > 0.0` (matching
            // WillowPawn.AddPoolItems / DropLootOnDeath script bytecode order, section 7). Because attribute variance
            // and LootPool share one RNG stream in RollWorld, drawing first preserves exact RNG ordering when
            // PoolProbability is randomized.
            let r = {
                let rng = self.cx.eval.world.rng(CrtStream::LootPool)?;
                frand_f32(rng)
            };
            let chance = self.init_with_context(&probability, controller_ctx)?;
            let multiplier = if !want_readied {
                let def = probability
                    .at("InitializationDefinition")
                    .as_str()
                    .unwrap_or("");
                if object_name(def).eq_ignore_ascii_case("AmmoDrops_PerPlayer") {
                    match cached_ammo_mult {
                        Some(m) => m,
                        None => {
                            let m = self.ammo_multiplier(ammo_stage, controller_ctx)?;
                            cached_ammo_mult = Some(m);
                            m
                        }
                    }
                } else {
                    1.0
                }
            } else {
                // WillowPawn.AddPoolItems does NOT apply GetAmmoDropsPerPlayerMultiplier (section 7).
                1.0
            };
            let effective = chance * multiplier;
            if !effective.is_finite() {
                return Err(bad(format!(
                    "{pool}: effective pool probability is non-finite ({effective})"
                )));
            }
            if effective > 0.0 && r <= effective {
                self.pool(&pool, stage, variance, Some(true), &[], &mut drops)?;
            }
        }
        Ok(drops)
    }
}

/// Adds a candidate to a pool's list: one at or below the 1e-8 floor is left out, and one identical to an earlier
/// candidate replaces that candidate's weight in place.
fn add_candidate(list: &mut Vec<(Candidate, f32)>, c: Candidate, w: f32) {
    if !w.is_finite() || !(f64::from(w) > MIN_WEIGHT) {
        return;
    }
    match list.iter_mut().find(|(d, _)| d.same(&c)) {
        Some(slot) => slot.1 = w,
        None => list.push((c, w)),
    }
}

/// The single-precision pool draw: `r = total * (float)rand() * (1.0f / 32767.0f)`, the first closed interval
/// holding `r`; returns `Ok(None)` when finite rounding leaves `r` strictly past every interval or the candidate list
/// is empty (`NATIVE_ITEM_POOL_ROLL_GAPS.md` section 8, UNVERIFIED: no last-entry fallback and no retry), and
/// `Err(BadData)` if the weight total or scaled draw overflows single precision to non-finite.
fn single_draw(weights: impl Iterator<Item = f32> + Clone, rand: u16) -> Result<Option<usize>, ItemError> {
    let total = weights.clone().fold(0.0f32, |t, w| t + w);
    if !total.is_finite() {
        return Err(bad(format!(
            "pool candidate weights overflowed single-precision total ({total})"
        )));
    }
    let scaled = total * f32::from(rand);
    let r = scaled * (1.0f32 / 32_767.0f32);
    if !scaled.is_finite() || !r.is_finite() {
        return Err(bad(format!(
            "pool weighted draw overflowed single precision (total={total}, rand={rand}, draw={r})"
        )));
    }
    Ok(single_draw_at(weights, r))
}

fn single_draw_at(weights: impl Iterator<Item = f32>, r: f32) -> Option<usize> {
    let mut running = 0.0f32;
    for (i, w) in weights.enumerate() {
        if running <= r && r <= running + w {
            return Some(i);
        }
        running += w;
    }
    None
}

/// The `ItemPoolInfo` entries of a list with a pool, in order (Off mode: an undecoded value is `BadData`).
fn push_pools(list: &Pv, owner: &str, out: &mut Vec<(String, Pv)>) -> Result<(), ItemError> {
    for e in list.items() {
        if let Some(p) = entry_path(e, "ItemPool", owner)? {
            // Untagged stays Null here: Off::roll applies the cooked ItemPoolInfo.PoolProbability default (0.0, None, None, 1.0).
            out.push((p, entry_value(e, "PoolProbability", Kind::Struct, owner)?));
        }
    }
    Ok(())
}

/// A source's drops as the parity line `{"pool":...,"stage":...,"seed":...,"drops":[...]}` (the C++ batch header's
/// shape, `weapon_gen_parity.py`): the balance paths in drop order.
pub fn parity_line(source: &str, stage: i32, seed: u32, drops: &[PoolDrop]) -> String {
    let tree = Pv::Map(DetMap::from([
        ("pool".to_string(), Pv::Str(source.to_string())),
        ("stage".to_string(), Pv::Int(i64::from(stage))),
        ("seed".to_string(), Pv::Int(i64::from(seed))),
        (
            "drops".to_string(),
            Pv::List(drops.iter().map(|d| Pv::Str(d.balance.clone())).collect()),
        ),
    ]));
    tree.to_json()
}

/// An Off-mode drop as JSON: balance, chain, the candidate's manufacturer, definition, stage, level and weight, and
/// the drop flag (`null` when not known).
pub fn off_drop_json(d: &PoolDrop) -> Pv {
    let mut m = DetMap::new();
    m.insert("balance".to_string(), Pv::Str(d.balance.clone()));
    m.insert(
        "chain".to_string(),
        Pv::List(d.chain.iter().map(|p| Pv::Str(p.clone())).collect()),
    );
    m.insert(
        "drop_on_death".to_string(),
        d.drop_on_death.map_or(Pv::Null, Pv::Bool),
    );
    if let Some(c) = &d.candidate {
        m.insert("manufacturer".to_string(), Pv::Str(c.manufacturer.clone()));
        m.insert("definition".to_string(), Pv::Str(c.definition.clone()));
        m.insert("stage".to_string(), Pv::Int(i64::from(c.stage)));
        m.insert("level".to_string(), Pv::Int(i64::from(c.level)));
        m.insert(
            "grade_or_level".to_string(),
            Pv::Int(i64::from(c.grade_or_level)),
        );
        m.insert("weight".to_string(), Pv::Float(f64::from(c.weight)));
    }
    Pv::Map(m)
}

#[cfg(test)]
mod tests {
    //! Synthetic pools (AGENTS.md rule 9): W4-ROLL's invented package (its balances, for the Off-mode expansion)
    //! plus invented pools, lists, a pawn and attributes. Every name and number is invented; the Reference cases
    //! mirror `tests/loot_pools_test.py`'s, so the same draws give the same drops.

    use super::*;
    use crate::merge::RollData;
    use crate::registry::build_from_census;
    use crate::roll::RollWorld;
    use crate::roll::tests::{GRENADE, SHIELD, Syn, TestWorld, V, konst, package, r, snapshot};
    use ow_attr::AttributeSystem;
    use ow_attr::api::EvalCx;
    use ow_core::notyet::Missing;
    use ow_core::rand::CrtRand;
    use ow_package::package::Package;
    use std::path::PathBuf;

    const FILE: &str = "WillowGame/CookedPCConsole/Startup.upk";
    const IP: &str = "WillowGame.ItemPoolDefinition";
    const GUN: &str = "WillowGame.WeaponBalanceDefinition";
    const ATTR: &str = "Engine.AttributeDefinition";
    const CONSTANT: &str = "GearboxFramework.ConstantAttributeValueResolver";

    fn init(fields: Vec<(&'static str, V)>) -> V {
        V::Struct("AttributeInitializationData", fields)
    }

    /// A constant base and an attribute.
    fn by_attr(c: f32, attribute: &'static str) -> V {
        init(vec![
            ("BaseValueConstant", V::Float(c)),
            ("BaseValueAttribute", r(attribute)),
            ("BaseValueScaleConstant", V::Float(1.0)),
        ])
    }

    fn by_def(definition: &'static str) -> V {
        init(vec![
            ("InitializationDefinition", r(definition)),
            ("BaseValueScaleConstant", V::Float(1.0)),
        ])
    }

    fn formula(m: V, l: V, p: V, o: Option<V>) -> V {
        let mut fields = vec![
            ("bEnabled", V::Bool(true)),
            ("Multiplier", m),
            ("Level", l),
            ("Power", p),
        ];
        if let Some(o) = o {
            fields.push(("Offset", o));
        }
        V::Struct("AttributeInitializationValueFormula", fields)
    }

    fn entry(pool: Option<&'static str>, balance: Option<&'static str>, w: V) -> V {
        let mut fields = vec![];
        if let Some(p) = pool {
            fields.push(("ItmPoolDefinition", r(p)));
        }
        if let Some(b) = balance {
            fields.push(("InvBalanceDefinition", r(b)));
        }
        fields.push(("Probability", w));
        V::Struct("BalancedInventoryData", fields)
    }

    fn off_entry(balance: &'static str, w: f32, drop: Option<bool>) -> V {
        let mut fields = vec![
            ("InvBalanceDefinition", r(balance)),
            ("Probability", konst(w)),
        ];
        if let Some(d) = drop {
            fields.push(("bDropOnDeath", V::Bool(d)));
        }
        V::Struct("BalancedInventoryData", fields)
    }

    fn items(entries: Vec<V>) -> (&'static str, V) {
        ("BalancedItems", V::Array(entries))
    }

    fn listed(pool: &'static str, p: V) -> V {
        V::Struct(
            "ItemPoolInfo",
            vec![("ItemPool", r(pool)), ("PoolProbability", p)],
        )
    }

    fn condition(value: f32, op: &'static str) -> V {
        V::Struct(
            "ConditionalExpression",
            vec![
                ("BaseValueIfTrue", konst(value)),
                (
                    "Expressions",
                    V::Array(vec![V::Struct(
                        "AttributeExpressionData",
                        vec![
                            ("AttributeOperand1", r(NUMBER_OF_PLAYERS)),
                            ("ComparisonOperator", V::Enum("EComparisonOperator", op)),
                            ("ConstantOperand2", V::Float(1.0)),
                        ],
                    )]),
                ),
            ],
        )
    }

    fn reference_pools(p: &mut Syn) {
        let fdef = "Engine.AttributeInitializationDefinition";
        p.add(
            "W.Common",
            fdef,
            vec![(
                "ValueFormula",
                formula(konst(100.0), konst(1.0), konst(1.0), None),
            )],
        );
        p.add(
            "W.Rare",
            fdef,
            vec![
                (
                    "ValueFormula",
                    formula(konst(1.0), konst(1.0), konst(1.0), None),
                ),
                // Cooked data omits false flags; a disabled restriction must not clamp.
                (
                    "RangeRestriction",
                    V::Struct("Restriction", vec![("MinValue", konst(100.0))]),
                ),
            ],
        );
        p.add(
            "W.Mod",
            fdef,
            vec![(
                "ValueFormula",
                formula(
                    by_attr(0.0, "D.CommonMod"),
                    by_def("W.Common"),
                    konst(1.0),
                    None,
                ),
            )],
        );
        p.add(
            "D.CommonMod",
            "WillowGame.DesignerAttributeDefinition",
            vec![("BaseValue", konst(1.0))],
        );
        // 2 x (3^2 + 1) = 20; a max restriction of 7 clamps it.
        p.add(
            "W.Offset",
            fdef,
            vec![(
                "ValueFormula",
                formula(konst(2.0), konst(3.0), konst(2.0), Some(konst(1.0))),
            )],
        );
        p.add(
            "W.Capped",
            fdef,
            vec![
                (
                    "ValueFormula",
                    formula(konst(2.0), konst(3.0), konst(2.0), Some(konst(1.0))),
                ),
                (
                    "RangeRestriction",
                    V::Struct(
                        "Restriction",
                        vec![
                            ("bEnableMaxValueRestriction", V::Bool(true)),
                            ("MaxValue", konst(7.0)),
                        ],
                    ),
                ),
            ],
        );
        p.add("Odds", ATTR, vec![]);
        p.add(
            "Odds.Cond_0",
            "GearboxFramework.ConditionalAttributeValueResolver",
            vec![(
                "ValueExpressions",
                V::Struct(
                    "ConditionalExpressionList",
                    vec![(
                        "ConditionalExpressionList",
                        V::Array(vec![
                            condition(0.5, "OPERATOR_EqualTo"),
                            condition(0.25, "OPERATOR_GreaterThan"),
                        ]),
                    )],
                ),
            )],
        );
        p.add("Stage2", ATTR, vec![]);
        p.add(
            "Stage2.Const_0",
            CONSTANT,
            vec![("ConstantValue", V::Float(2.0))],
        );
        p.add(
            "Stage9",
            ATTR,
            vec![("ValueResolverChain", V::Array(vec![r("Stage9_Const")]))],
        );
        p.add(
            "Stage9_Const",
            CONSTANT,
            vec![("ConstantValue", V::Float(9.0))],
        );
        p.add("Unset", ATTR, vec![]);
        p.add("Unset.Const_0", CONSTANT, vec![]);
        p.add("Unknown.Attr", ATTR, vec![]);
        for gun in ["Gun.A", "Gun.B", "Gun.R", "Gun.L"] {
            p.add(gun, GUN, vec![]);
        }
        p.add(
            "Pool.WeaponPools.Guns",
            IP,
            vec![items(vec![
                entry(Some("Pool.Common"), None, by_def("W.Mod")),
                entry(Some("Pool.Rare"), None, by_def("W.Rare")),
                entry(Some("Pool.Late"), None, by_def("W.Rare")),
            ])],
        );
        p.add(
            "Pool.Common",
            IP,
            vec![
                ("MinGameStageRequirement", r("Stage2")),
                items(vec![
                    entry(None, Some("Gun.A"), konst(3.0)),
                    entry(None, Some("Gun.B"), konst(1.0)),
                ]),
            ],
        );
        p.add(
            "Pool.Rare",
            IP,
            vec![
                ("Quantity", konst(2.0)),
                items(vec![entry(None, Some("Gun.R"), konst(1.0))]),
            ],
        );
        p.add(
            "Pool.Late",
            IP,
            vec![
                ("MinGameStageRequirement", r("Stage9")),
                items(vec![entry(None, Some("Gun.L"), konst(1.0))]),
            ],
        );
        p.add(
            "Pool.Wrap",
            IP,
            vec![items(vec![entry(Some("Pool.Late"), None, konst(1.0))])],
        );
        p.add("Pool.Empty", IP, vec![]);
        p.add(
            "Pool.Outer",
            IP,
            vec![items(vec![
                entry(Some("Pool.Wrap"), None, konst(3.0)),
                entry(Some("Pool.Empty"), None, konst(5.0)),
                entry(Some("Pool.Rare"), None, konst(1.0)),
            ])],
        );
        for (pool, q) in [
            ("Pool.Half", 2.5),
            ("Pool.OddHalf", 3.5),
            ("Pool.Zero", 0.0),
            ("Pool.Negative", -2.0),
        ] {
            p.add(
                pool,
                IP,
                vec![
                    ("Quantity", konst(q)),
                    items(vec![entry(None, Some("Gun.A"), konst(1.0))]),
                ],
            );
        }
        p.add(
            "Pool.CycA",
            IP,
            vec![items(vec![entry(Some("Pool.CycB"), None, konst(1.0))])],
        );
        p.add(
            "Pool.CycB",
            IP,
            vec![items(vec![entry(Some("Pool.CycA"), None, konst(1.0))])],
        );
        p.add(
            "List",
            "WillowGame.ItemPoolListDefinition",
            vec![(
                "ItemPools",
                V::Array(vec![
                    listed("Pool.WeaponPools.Guns", by_attr(0.0, "Odds")),
                    listed("Pool.Rare", by_attr(0.0, "Unknown.Attr")),
                ]),
            )],
        );
        p.add(
            "Pawn",
            "WillowGame.AIPawnBalanceDefinition",
            vec![
                ("DefaultItemPoolIncludedLists", V::Array(vec![r("List")])),
                (
                    "PlayThroughs",
                    V::Array(vec![V::Struct(
                        "PlayThroughData",
                        vec![(
                            "CustomItemPoolList",
                            V::Array(vec![listed("Pool.Late", konst(1.0))]),
                        )],
                    )]),
                ),
            ],
        );
    }

    /// Off mode: the roll fixture's balances in pools, a gate attribute, a class mod pool left empty.
    fn off_pools(p: &mut Syn) {
        p.add(
            "Off.Gear",
            IP,
            vec![
                ("Quantity", konst(3.0)),
                items(vec![
                    off_entry(GRENADE, 2.0, Some(true)),
                    off_entry(SHIELD, 1.0, Some(false)),
                ]),
            ],
        );
        p.add(
            "Off.Untagged",
            IP,
            vec![items(vec![off_entry(SHIELD, 1.0, None)])],
        );
        p.add("Gate60", ATTR, vec![]);
        p.add(
            "Off.Gated",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                ("MinGameStageRequirement", r("Gate60")),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        p.add(
            "Off.Outer",
            IP,
            vec![
                ("Quantity", konst(2.0)),
                items(vec![
                    V::Struct(
                        "BalancedInventoryData",
                        vec![
                            ("ItmPoolDefinition", r("Off.Gear")),
                            ("Probability", konst(1.0)),
                            ("bDropOnDeath", V::Bool(true)),
                        ],
                    ),
                    V::Struct(
                        "BalancedInventoryData",
                        vec![
                            ("ItmPoolDefinition", r("Off.Gated")),
                            ("Probability", konst(5.0)),
                        ],
                    ),
                ]),
            ],
        );
        p.add("GD_Itempools.ClassModPools.Pool_Test", IP, vec![]);
        p.add(
            "Off.ClassMods",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![entry(
                    Some("GD_Itempools.ClassModPools.Pool_Test"),
                    None,
                    konst(1.0),
                )]),
            ],
        );
        p.add(
            "Off.List",
            "WillowGame.ItemPoolListDefinition",
            vec![(
                "ItemPools",
                V::Array(vec![
                    listed("Off.Gear", konst(1.0)),
                    listed("Off.Death", konst(1.0)),
                ]),
            )],
        );
        p.add(
            "Off.Death",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                ("bAutoReadyItems", V::Bool(false)),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        // Stand in for the class default objects (the alias keys below point at them): the pool default tags what the
        // installed game's tags (Quantity 1, the two flags true); the others tag nothing.
        p.add(
            "Off.Default",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                ("bAutoReadyItems", V::Bool(true)),
                ("bSupportsGameStageVariance", V::Bool(true)),
            ],
        );
        p.add("Off.KeyedDefault", KEYED, vec![]);
        p.add("Off.ListDefault", LIST_CLASS, vec![]);
        p.add("Off.PawnDefault", PAWN, vec![]);
        off_more(p);
        off_r2(p);
    }

    struct Install(PathBuf);

    impl Drop for Install {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Fx {
        _install: Install,
        pools: PoolData,
        input: CensusInput,
    }

    impl Fx {
        fn new(tag: &str) -> Fx {
            let dir =
                std::env::temp_dir().join(format!("ow-items-pools-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let path = dir.join(FILE);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut p = package();
            reference_pools(&mut p);
            off_pools(&mut p);
            std::fs::write(&path, p.build()).unwrap();
            let dir = std::path::absolute(&dir).unwrap();
            let mut input = CensusInput::new(dir.clone());
            let pkg = Package::load(&dir.join(FILE)).unwrap();
            input.files = vec![pkg.source.clone()];
            for i in 1..=pkg.exports.len() as i32 {
                let path = pkg.path_of(i).unwrap();
                let class = pkg.path_of(pkg.object(i).unwrap().class).unwrap();
                input.paths.push(PathHolders::new(
                    path,
                    vec![Holder::new(pkg.source.clone(), class, i)],
                ));
            }
            let mut with_default = input.clone();
            for (stand_in, class) in [
                ("Off.Default", "ItemPoolDefinition"),
                ("Off.KeyedDefault", "KeyedItemPoolDefinition"),
                ("Off.ListDefault", "ItemPoolListDefinition"),
                ("Off.PawnDefault", "AIPawnBalanceDefinition"),
            ] {
                let default = input
                    .paths
                    .iter()
                    .find(|e| e.path == stand_in)
                    .unwrap()
                    .clone();
                with_default.paths.push(PathHolders::new(
                    format!("{CLASS_DEFAULT_KEY}{class}"),
                    default.holders,
                ));
            }
            Fx {
                pools: PoolData::new(with_default).unwrap(),
                input,
                _install: Install(dir),
            }
        }

        fn values(&self, players: f64) -> Values<'_> {
            Values::new(&self.pools, players, PySum::Py314)
        }
    }

    fn items_of(drops: &[PoolDrop]) -> Vec<&str> {
        drops.iter().map(|d| d.balance.as_str()).collect()
    }

    fn num(v: Option<PyNum>) -> Option<f64> {
        v.map(PyNum::f)
    }

    fn pv_init_def(path: &str) -> Pv {
        Pv::Map(DetMap::from([
            (
                "InitializationDefinition".to_string(),
                Pv::Str(path.to_string()),
            ),
            ("BaseValueScaleConstant".to_string(), Pv::Float(1.0)),
        ]))
    }

    #[test]
    fn reference_values_read_as_the_tool_reads_them() {
        let fx = Fx::new("values");
        let mut v = fx.values(1.0);
        // MinValue 100 is not enabled; the designer BaseValue 1 times 100; the offset inside the multiplier.
        assert_eq!(num(v.init(&pv_init_def("W.Rare")).unwrap()), Some(1.0));
        assert_eq!(num(v.init(&pv_init_def("W.Mod")).unwrap()), Some(100.0));
        assert_eq!(num(v.init(&pv_init_def("W.Offset")).unwrap()), Some(20.0));
        assert_eq!(num(v.init(&pv_init_def("W.Capped")).unwrap()), Some(7.0));
        assert_eq!(num(v.attribute("Odds", 0).unwrap()), Some(0.5));
        // A resolver subobject, and a resolver chain.
        assert_eq!(num(v.attribute("Stage2", 0).unwrap()), Some(2.0));
        assert_eq!(num(v.attribute("Stage9", 0).unwrap()), Some(9.0));
        assert_eq!(
            num(fx.values(3.0).attribute("Odds", 0).unwrap()),
            Some(0.25)
        );
        // An unknown attribute is unresolved, never guessed; an untagged ConstantValue is None without a record.
        assert_eq!(v.attribute("Unknown.Attr", 0).unwrap(), None);
        assert_eq!(v.attribute("Unset", 0).unwrap(), None);
        assert!(v.unresolved.contains("Unknown.Attr"));
        assert!(!v.unresolved.contains("Unset"));
        // A path the package does not export is where the tool raises.
        assert!(matches!(
            v.attribute("Not.There", 0),
            Err(ItemError::BadData(_))
        ));
    }

    #[test]
    fn python_sum_adds_ints_into_a_float_total_without_compensation() {
        let big = 1e16;
        let mixed = py_sum_mixed(
            [PyNum::Float(big), PyNum::Int(1), PyNum::Int(1)],
            PySum::Py312,
        )
        .unwrap();
        assert_eq!(mixed, PyNum::Float(big));
        assert_eq!(py_sum([big, 1.0, 1.0]), big + 2.0);
        assert_eq!(
            py_sum_mixed([PyNum::Int(3), PyNum::Int(1)], PySum::Py314).unwrap(),
            PyNum::Int(4)
        );
        assert_eq!(py_sum_mixed([], PySum::Py314).unwrap(), PyNum::Int(0));
        assert!(py_sum_mixed([PyNum::Int(i64::MAX), PyNum::Int(1)], PySum::Py312).is_err());
    }

    #[test]
    fn expand_shares_gates_and_eligibility() {
        let fx = Fx::new("expand");
        let mut v = fx.values(1.0);
        let tree = expand(&mut v, "Pool.WeaponPools.Guns", 5).unwrap();
        let shares: Vec<(&str, f64)> = tree
            .entries
            .iter()
            .map(|e| (e.path.as_str(), e.share))
            .collect();
        // Late is gated off (stage 5 < 9); Common 100 vs Rare 1.
        assert_eq!(
            shares,
            [
                ("Pool.Common", 100.0 / 101.0),
                ("Pool.Rare", 1.0 / 101.0),
                ("Pool.Late", 0.0)
            ]
        );
        let late = expand(&mut v, "Pool.Late", 5).unwrap();
        assert_eq!((late.gate, late.eligible), (Some(false), Some(false)));
        // Wrap holds only the gated Late; Empty holds nothing.
        let outer = expand(&mut v, "Pool.Outer", 5).unwrap();
        let shares: Vec<f64> = outer.entries.iter().map(|e| e.share).collect();
        assert_eq!(shares, [0.0, 0.0, 1.0]);
        let wrap = expand(&mut v, "Pool.Wrap", 5).unwrap();
        assert_eq!((wrap.gate, wrap.eligible), (Some(true), Some(false)));
        let later = expand(&mut v, "Pool.Outer", 9).unwrap();
        let shares: Vec<f64> = later.entries.iter().map(|e| e.share).collect();
        assert_eq!(shares, [0.75, 0.0, 0.25]);
        // A cycle is cut where it closes, as the tool cuts it.
        let cyc = expand(&mut v, "Pool.CycA", 5).unwrap();
        let inner = cyc.entries[0].pool.as_ref().unwrap();
        assert!(inner.entries[0].pool.as_ref().unwrap().cycle);
        assert_eq!(roll_tree(&cyc, &mut CrtRand::new(1)).unwrap(), vec![]);
    }

    #[test]
    fn the_crt_pool_roll_walks_shares() {
        let fx = Fx::new("walk");
        let mut v = fx.values(1.0);
        // Gun.A 0.75, Gun.B 0.25; srand(1) draws 41: r = 0.00125 -> Gun.A.
        let tree = expand(&mut v, "Pool.Common", 5).unwrap();
        assert_eq!(
            items_of(&roll_tree(&tree, &mut CrtRand::new(1)).unwrap()),
            ["Gun.A"]
        );
        let mut rng = CrtRand::new(1);
        for _ in 0..3 {
            rng.rand15();
        }
        // The next draw is 26500: r = 0.8088 -> Gun.B.
        assert_eq!(items_of(&roll_tree(&tree, &mut rng).unwrap()), ["Gun.B"]);
        let rare = expand(&mut v, "Pool.Rare", 1).unwrap();
        let drops = roll_tree(&rare, &mut CrtRand::new(9)).unwrap();
        assert_eq!(items_of(&drops), ["Gun.R", "Gun.R"]);
        assert_eq!(drops[0].chain, ["Pool.Rare"]);
        // A gated top pool spawns nothing and draws nothing.
        let late = expand(&mut v, "Pool.Late", 5).unwrap();
        let mut rng = CrtRand::new(1);
        assert_eq!(roll_tree(&late, &mut rng).unwrap(), vec![]);
        assert_eq!(rng.rand15(), 41);
    }

    #[test]
    fn the_quantity_rounds_half_to_even_and_zero_counts_as_one() {
        let fx = Fx::new("quantity");
        let mut v = fx.values(1.0);
        for (pool, n) in [
            ("Pool.Half", 2),
            ("Pool.OddHalf", 4),
            ("Pool.Zero", 1),
            ("Pool.Negative", 0),
        ] {
            let tree = expand(&mut v, pool, 5).unwrap();
            assert_eq!(
                roll_tree(&tree, &mut CrtRand::new(3)).unwrap().len(),
                n,
                "{pool}"
            );
        }
    }

    #[test]
    fn the_crt_source_roll_fires_listed_pools() {
        let fx = Fx::new("source");
        let mut v = fx.values(1.0);
        let listed = table(&mut v, "Pawn", 10).unwrap();
        let names: Vec<&str> = listed.iter().map(|l| l.pool.as_str()).collect();
        assert_eq!(names, ["Pool.WeaponPools.Guns", "Pool.Rare", "Pool.Late"]);
        let chances: Vec<Option<f64>> = listed.iter().map(|l| num(l.probability)).collect();
        assert_eq!(chances, [Some(0.5), None, Some(1.0)]);
        // srand(1) draws 41 (0.00125 < 0.5, fires; one draw inside); Rare is unresolved (no draw); Late always fires.
        let drops = roll_table(&listed, &mut CrtRand::new(1)).unwrap();
        assert_eq!(drops.len(), 2);
        assert_eq!(drops[1].balance, "Gun.L");
        // srand(6000) starts with 19632: 0.599 >= 0.5 skips Guns.
        assert_eq!(
            items_of(&roll_table(&listed, &mut CrtRand::new(6000)).unwrap()),
            ["Gun.L"]
        );
        // weapon_gen_parity.pool_drops: a list goes through the table.
        let mut v = fx.values(1.0);
        let list = reference_drops(&mut v, "List", 10, &mut CrtRand::new(1)).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            fx.pools.parity_pools(),
            [
                "List",
                "Off.AmmoList",
                "Off.L1",
                "Off.L2",
                "Off.LShared",
                "Off.LTop",
                "Off.List",
                "Off.ListDefault",
                "Off.ListNoProb",
                "Off.ListNoProbReadied",
                "Off.ListOuter",
                "Off.ListSelf",
                "Pool.WeaponPools.Guns"
            ]
        );
        assert_eq!(
            parity_line("List", 10, 1, &list),
            "{\"drops\":[\"Gun.A\"],\"pool\":\"List\",\"seed\":1,\"stage\":10}"
        );
    }

    // ---- Off mode ----

    struct OffFx {
        fx: Fx,
        reg: Registry,
        data: RollData,
        sys: AttributeSystem,
    }

    impl OffFx {
        fn new(tag: &str) -> OffFx {
            let fx = Fx::new(tag);
            OffFx {
                reg: build_from_census(fx.input.clone(), "Game"),
                data: RollData::new(&fx.input).unwrap(),
                sys: AttributeSystem::standard().unwrap(),
                fx,
            }
        }

        fn roll(
            &self,
            source: &str,
            stage: i32,
            seed: u32,
            mode: ParityMode,
            request: &PoolRequest,
        ) -> (Result<Vec<PoolDrop>, ItemError>, CrtRand) {
            let mut world = TestWorld::new();
            let gate = world.constant_attribute(60.0);
            let snap = snapshot(stage);
            let mut rng = CrtRand::new(seed);
            let result = {
                let mut rw = RollWorld::new(&mut world, &mut rng, false);
                let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &self.sys, &self.data, mode)
                    .with_known("Gate60", gate);
                roll_pool(
                    &self.fx.pools,
                    Some(&self.reg),
                    &ObjectPath::parse(source).unwrap(),
                    request,
                    &mut cx,
                )
            };
            (result, rng)
        }

        fn off(&self, source: &str, stage: i32, seed: u32) -> Result<Vec<PoolDrop>, ItemError> {
            self.roll(
                source,
                stage,
                seed,
                ParityMode::Off,
                &PoolRequest::for_mode(ParityMode::Off),
            )
            .0
        }
    }

    #[test]
    fn off_mode_expands_balances_at_the_pool_level() {
        let fx = OffFx::new("off-expand");
        // Quantity 3, with replacement.
        let drops = fx.off("Off.Gear", 8, 7).unwrap();
        assert_eq!(drops.len(), 3);
        for d in &drops {
            let c = d.candidate.as_ref().unwrap();
            assert_eq!(d.chain, ["Off.Gear"]);
            assert_eq!((c.stage, c.level), (8, 8));
            if d.balance == GRENADE {
                assert_eq!(d.drop_on_death, Some(true));
            } else {
                assert_eq!(d.balance, SHIELD);
                assert_eq!(d.drop_on_death, Some(false));
            }
        }
        // The stage is capped (playthrough 1: 50) before the grade windows are tested.
        let high = fx.off("Off.Gear", 80, 7).unwrap();
        assert!(
            high.iter()
                .all(|d| d.candidate.as_ref().unwrap().stage == 50)
        );
        // The candidate list: the grenade's two makers share its entry weight 2, the shield's one maker weighs 1.
        let mut world = TestWorld::new();
        let snap = snapshot(8);
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(
            &snap,
            EvalCx::new(&mut rw),
            &fx.sys,
            &fx.data,
            ParityMode::Off,
        );
        let mut off = Off {
            pools: &fx.fx.pools,
            reg: &fx.reg,
            cx: &mut cx,
            cap: 50,
            class_drops: None,
        };
        let list = off
            .candidates("Off.Gear", 8, None, &mut vec!["Off.Gear".to_string()])
            .unwrap();
        let weights: Vec<f32> = list.iter().map(|(_, w)| *w).collect();
        let bolt = 0.5f32 + 7.0f32 / 10.0f32 * 0.5f32;
        assert_eq!(weights, [1.0 * 2.0 / 2.0, bolt * 2.0 / 2.0, 1.0]);
    }

    #[test]
    fn off_mode_gates_by_the_cap_and_draws_nothing_when_closed() {
        let fx = OffFx::new("off-gate");
        // Off.Gated needs stage 60 and the cap is 50: never open, so it weighs 0 in Outer and Outer always picks
        // Gear; the drop flag is Gear's entry AND Outer's.
        for seed in 1..20 {
            let drops = fx.off("Off.Outer", 70, seed).unwrap();
            assert_eq!(drops.len(), 6, "{seed}");
            assert!(drops.iter().all(|d| d.chain == ["Off.Outer", "Off.Gear"]));
        }
        let (gated, mut rng) = fx.roll(
            "Off.Gated",
            70,
            1,
            ParityMode::Off,
            &PoolRequest::for_mode(ParityMode::Off),
        );
        assert_eq!(gated.unwrap(), vec![]);
        assert_eq!(rng.rand15(), 41);
    }

    #[test]
    fn off_mode_reads_an_untagged_field_from_the_class_default() {
        let fx = OffFx::new("off-default");
        // Off.Untagged has no Quantity: the default object (here the fixture's Off.Default) gives 1.
        let drops = fx.off("Off.Untagged", 8, 3).unwrap();
        assert_eq!(drops.len(), 1);
        // Untagged BalancedInventoryData.bDropOnDeath defaults to true (NATIVE_ITEM_POOL_ROLL_GAPS.md section 9.3).
        assert_eq!(drops[0].drop_on_death, Some(true));
        // Without a Default__ItemPoolDefinition in the scan, cooked WillowGame.upk defaults apply (Quantity = 1.0).
        let bare = PoolData::new(fx.fx.input.clone()).unwrap();
        assert_eq!(
            bare.field("Off.Untagged", "Quantity", Kind::Struct).unwrap(),
            cooked_init_data(1.0)
        );
        assert_eq!(
            bare.field("Off.Gear", "Quantity", Kind::Struct).unwrap(),
            fx.fx
                .pools
                .field("Off.Gear", "Quantity", Kind::Struct)
                .unwrap()
        );
    }

    #[test]
    fn off_mode_handles_retired_gaps_and_enforces_mode_boundaries() {
        let fx = OffFx::new("off-notyet");
        // Unfilled global class mod pool is empty: gate fails, 0 drops, 0 RNG draws.
        let (cm_drops, mut cm_rng) = fx.roll(
            "Off.ClassMods",
            8,
            1,
            ParityMode::Off,
            &PoolRequest::for_mode(ParityMode::Off),
        );
        assert_eq!(cm_drops.unwrap(), vec![]);
        assert_eq!(cm_rng.rand15(), 41);
        // The readied roll keeps only pools whose bAutoReadyItems is true (Off.Gear, Quantity 3).
        let readied = PoolRequest::for_mode(ParityMode::Off).with_listing(Listing::Readied);
        let ready_drops = fx.roll("Off.List", 8, 1, ParityMode::Off, &readied).0.unwrap();
        assert_eq!(ready_drops.len(), 3);
        assert!(ready_drops.iter().all(|d| d.chain == ["Off.Gear"]));
        // The death roll keeps only the pool whose bAutoReadyItems is false.
        let death = fx.off("Off.List", 8, 1).unwrap();
        assert_eq!(death.len(), 1);
        assert_eq!(death[0].chain, ["Off.Death"]);
        // Each mode refuses the other's request.
        let every = PoolRequest::for_mode(ParityMode::Reference);
        assert!(matches!(
            fx.roll("Off.Gear", 8, 1, ParityMode::Off, &every).0,
            Err(ItemError::WrongMode { .. })
        ));
        let varied = every.clone().with_variance(Pv::Map(DetMap::new()));
        assert!(matches!(
            fx.roll("Pool.Rare", 8, 1, ParityMode::Reference, &varied).0,
            Err(ItemError::WrongMode { .. })
        ));
        // Reference mode through roll_pool is the oracle's roll.
        let (reference, _) = fx.roll("Pool.Rare", 8, 9, ParityMode::Reference, &every);
        assert_eq!(items_of(&reference.unwrap()), ["Gun.R", "Gun.R"]);
    }

    #[test]
    fn off_mode_applies_the_callers_variance_within_the_pool_window() {
        let fx = OffFx::new("off-variance");
        let variance = |v: f32| {
            Pv::Map(DetMap::from([
                ("BaseValueConstant".to_string(), Pv::Float(f64::from(v))),
                ("BaseValueScaleConstant".to_string(), Pv::Float(1.0)),
            ]))
        };
        let request = |v: f32| PoolRequest::for_mode(ParityMode::Off).with_variance(variance(v));
        // Stage 8 minus 20: at least 1 (the caller's stage is above 0).
        let low = fx
            .roll("Off.Gear", 8, 2, ParityMode::Off, &request(-20.0))
            .0
            .unwrap();
        assert!(low.iter().all(|d| d.candidate.as_ref().unwrap().stage == 1));
        // Stage 8 plus 2.9: the variance is truncated to 2.
        let up = fx
            .roll("Off.Gear", 8, 2, ParityMode::Off, &request(2.9))
            .0
            .unwrap();
        assert!(up.iter().all(|d| d.candidate.as_ref().unwrap().stage == 10));
    }

    // ---- review r1: more Off-mode cases ----

    const KEYED: &str = "WillowGame.KeyedItemPoolDefinition";
    const LIST_CLASS: &str = "WillowGame.ItemPoolListDefinition";
    const PAWN: &str = "WillowGame.AIPawnBalanceDefinition";

    fn death_pool(p: &mut Syn, path: &'static str, balance: &'static str) {
        p.add(
            path,
            IP,
            vec![
                ("Quantity", konst(1.0)),
                ("bAutoReadyItems", V::Bool(false)),
                items(vec![off_entry(balance, 1.0, Some(true))]),
            ],
        );
    }

    fn off_more(p: &mut Syn) {
        // A keyed pool with no Quantity of its own: the keyed default tags none, the pool default gives 1.
        p.add(
            "Off.Keyed",
            KEYED,
            vec![items(vec![off_entry(SHIELD, 1.0, Some(true))])],
        );
        p.add("Off.KeyedEmpty", KEYED, vec![("Key", V::Int(999))]);
        p.add("Gate10", ATTR, vec![]);
        p.add(
            "Off.Max",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                ("MaxGameStageRequirement", r("Gate10")),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        death_pool(p, "Off.Death2", GRENADE);
        death_pool(p, "Off.DeathAlt", SHIELD);
        p.add(
            "Off.ListOuter",
            LIST_CLASS,
            vec![
                ("ItemPoolIncludedLists", V::Array(vec![r("Off.List")])),
                (
                    "ItemPools",
                    V::Array(vec![listed("Off.Death2", konst(1.0))]),
                ),
            ],
        );
        p.add(
            "Off.ListSelf",
            LIST_CLASS,
            vec![("ItemPoolIncludedLists", V::Array(vec![r("Off.ListSelf")]))],
        );
        p.add(
            "Off.PoolSelf",
            IP,
            vec![
                ("Quantity", konst(2.0)),
                items(vec![entry(Some("Off.PoolSelf"), None, konst(1.0))]),
            ],
        );
        p.add(
            "Off.Pawn",
            PAWN,
            vec![
                (
                    "DefaultItemPoolIncludedLists",
                    V::Array(vec![r("Off.List")]),
                ),
                (
                    "DefaultItemPoolList",
                    V::Array(vec![listed("Off.DeathAlt", konst(1.0))]),
                ),
                (
                    "PlayThroughs",
                    V::Array(vec![V::Struct(
                        "PlayThroughData",
                        vec![(
                            "CustomItemPoolList",
                            V::Array(vec![listed("Off.Death2", konst(1.0))]),
                        )],
                    )]),
                ),
            ],
        );
        p.add(
            "Off.Huge",
            IP,
            vec![
                ("Quantity", konst(20_000.0)),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        p.add(
            "Off.Uncommon",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                ("bEligibleForUncommonWeightMultiplier", V::Bool(true)),
                items(vec![entry(
                    Some("Off.Death"),
                    None,
                    by_def("GD_PoolTest.Weight_2_Uncommon"),
                )]),
            ],
        );
        p.add(
            "Off.AmmoList",
            LIST_CLASS,
            vec![(
                "ItemPools",
                V::Array(vec![listed(
                    "Off.Death",
                    by_def("GD_PoolTest.AmmoDrops_PerPlayer"),
                )]),
            )],
        );
    }

    fn snap_uvhm(stage: i32) -> ow_balance::types::BalanceSnapshot {
        use ow_balance::types::*;
        BalanceSnapshot::new(
            Playthrough::UVHM,
            OpLevel::NONE,
            PlayerCount::SINGLE,
            ExpLevel::new(stage),
            GameStage(stage),
            AwesomeLevel::new(0),
            LevelCapUpgrades::ALL,
        )
        .unwrap()
    }

    impl OffFx {
        fn roll_snap(
            &self,
            source: &str,
            snap: &ow_balance::types::BalanceSnapshot,
            seed: u32,
        ) -> Result<Vec<PoolDrop>, ItemError> {
            let mut world = TestWorld::new();
            let gate10 = world.constant_attribute(10.0);
            let gate60 = world.constant_attribute(60.0);
            let mut rng = CrtRand::new(seed);
            let mut rw = RollWorld::new(&mut world, &mut rng, false);
            let mut cx = RollCx::new(
                snap,
                EvalCx::new(&mut rw),
                &self.sys,
                &self.data,
                ParityMode::Off,
            )
            .with_known("Gate10", gate10)
            .with_known("Gate60", gate60);
            roll_pool(
                &self.fx.pools,
                Some(&self.reg),
                &ObjectPath::parse(source).unwrap(),
                &PoolRequest::for_mode(ParityMode::Off),
                &mut cx,
            )
        }
    }

    fn chains(drops: &[PoolDrop]) -> Vec<Vec<&str>> {
        drops
            .iter()
            .map(|d| d.chain.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn python_3_12_and_3_14_add_an_int_into_a_float_sum_differently() {
        // sum([0.1, 2, 0.2, 5]): 0x1.d333333333334p+2 on CPython 3.12.10, 0x1.d333333333333p+2 on 3.14.7 (measured).
        let items = [
            PyNum::Float(0.1),
            PyNum::Int(2),
            PyNum::Float(0.2),
            PyNum::Int(5),
        ];
        let bits = |rule| match py_sum_mixed(items, rule).unwrap() {
            PyNum::Float(x) => x.to_bits(),
            other => panic!("{other:?}"),
        };
        assert_eq!(bits(PySum::Py312), 4_619_905_087_747_339_060);
        assert_eq!(bits(PySum::Py314), 4_619_905_087_747_339_059);
    }

    #[test]
    fn off_mode_follows_included_lists_first() {
        let fx = OffFx::new("off-included");
        // Off.ListOuter includes Off.List (whose death pool is Off.Death), then lists Off.Death2 itself.
        let drops = fx.off("Off.ListOuter", 8, 1).unwrap();
        assert_eq!(chains(&drops), [vec!["Off.Death"], vec!["Off.Death2"]]);
        // A list that includes itself is refused.
        assert!(matches!(
            fx.off("Off.ListSelf", 8, 1),
            Err(ItemError::BadData(_))
        ));
    }

    #[test]
    fn off_mode_custom_playthrough_lists_replace_the_defaults() {
        let fx = OffFx::new("off-pawn");
        // Included lists first (the default ones: the playthrough entry has none), then the custom pool list, which
        // replaces the default list (Off.DeathAlt never rolls).
        let drops = fx.off("Off.Pawn", 8, 1).unwrap();
        assert_eq!(chains(&drops), [vec!["Off.Death"], vec!["Off.Death2"]]);
    }

    #[test]
    fn off_mode_walks_the_class_default_chain() {
        let fx = OffFx::new("off-keyed");
        // Default__KeyedItemPoolDefinition tags no Quantity: Default__ItemPoolDefinition's 1 applies.
        assert_eq!(fx.off("Off.Keyed", 8, 1).unwrap().len(), 1);
        // An empty KeyedItemPoolDefinition has no roll-time special branch: gate fails, 0 drops, 0 RNG draws.
        let (empty_drops, mut empty_rng) = fx.roll(
            "Off.KeyedEmpty",
            8,
            1,
            ParityMode::Off,
            &PoolRequest::for_mode(ParityMode::Off),
        );
        assert_eq!(empty_drops.unwrap(), vec![]);
        assert_eq!(empty_rng.rand15(), 41);
        assert_eq!(
            fx.fx
                .pools
                .field("Off.Keyed", "Quantity", Kind::Struct)
                .unwrap(),
            fx.fx
                .pools
                .field("Off.Default", "Quantity", Kind::Struct)
                .unwrap()
        );
        // The chain's end: no object, false, an empty array, and cooked AttributeInitializationData (0, None, None, 1).
        assert_eq!(
            fx.fx
                .pools
                .field("Off.Keyed", "MaxGameStageRequirement", Kind::Object)
                .unwrap(),
            Pv::Null
        );
        assert_eq!(
            fx.fx
                .pools
                .field(
                    "Off.Keyed",
                    "bEligibleForUncommonWeightMultiplier",
                    Kind::Flag
                )
                .unwrap(),
            Pv::Bool(false)
        );
        assert_eq!(
            fx.fx
                .pools
                .field("Off.ListSelf", "ItemPools", Kind::Array)
                .unwrap(),
            Pv::List(vec![])
        );
        assert_eq!(
            fx.fx
                .pools
                .field("Off.Keyed", "Probability", Kind::Struct)
                .unwrap(),
            cooked_init_data(0.0)
        );
        // A tagged value that did not decode is BadData, never read as untagged.
        let undecoded = Pv::Map(DetMap::from([("Quantity".to_string(), Pv::Null)]));
        assert!(matches!(
            tagged(&undecoded, "Quantity", Kind::Struct, "P"),
            Err(ItemError::BadData(_))
        ));
        assert_eq!(
            tagged(&undecoded, "Quantity", Kind::Object, "P").unwrap(),
            Some(&Pv::Null)
        );
        assert_eq!(
            tagged(&undecoded, "Other", Kind::Struct, "P").unwrap(),
            None
        );
    }

    #[test]
    fn off_mode_closes_a_max_window_above_its_bound() {
        let fx = OffFx::new("off-max");
        assert_eq!(fx.roll_snap("Off.Max", &snapshot(10), 1).unwrap().len(), 1);
        assert_eq!(fx.roll_snap("Off.Max", &snapshot(11), 1).unwrap(), vec![]);
    }

    #[test]
    fn off_mode_refuses_cycles_and_runaway_quantities() {
        let fx = OffFx::new("off-cycle");
        assert!(matches!(
            fx.off("Off.PoolSelf", 8, 1),
            Err(ItemError::BadData(_))
        ));
        assert!(matches!(
            fx.off("Off.Huge", 8, 1),
            Err(ItemError::BadData(_))
        ));
    }

    #[test]
    fn off_mode_multipliers_default_to_one_without_balance_modifier() {
        let fx = OffFx::new("off-multipliers");
        let snap = snapshot(8);
        let uvhm = snap_uvhm(8);
        let mut world = TestWorld::new();
        let uncommon_def = constant_definition(&mut world, 1.0);
        let ammo_def = constant_definition(&mut world, 1.0);
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(
            &snap,
            EvalCx::new(&mut rw),
            &fx.sys,
            &fx.data,
            ParityMode::Off,
        )
        .with_known("GD_PoolTest.Weight_2_Uncommon", uncommon_def)
        .with_known("GD_PoolTest.AmmoDrops_PerPlayer", ammo_def);
        // Without a loaded BalanceMod_PT3, both uncommon chest and ammo multipliers yield 1.0.
        let drops = roll_pool(
            &fx.fx.pools,
            Some(&fx.reg),
            &ObjectPath::parse("Off.Uncommon").unwrap(),
            &PoolRequest::for_mode(ParityMode::Off),
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops.len(), 1);
        let mut off = Off {
            pools: &fx.fx.pools,
            reg: &fx.reg,
            cx: &mut cx,
            cap: 50,
            class_drops: None,
        };
        assert_eq!(off.ammo_multiplier(8, None).unwrap(), 1.0);

        // UVHM without BalanceMod_PT3 also yields 1.0 and fires Off.AmmoList.
        let mut cx_uvhm = RollCx::new(
            &uvhm,
            EvalCx::new(&mut rw),
            &fx.sys,
            &fx.data,
            ParityMode::Off,
        )
        .with_known("GD_PoolTest.AmmoDrops_PerPlayer", ammo_def);
        let ammo_drops = roll_pool(
            &fx.fx.pools,
            Some(&fx.reg),
            &ObjectPath::parse("Off.AmmoList").unwrap(),
            &PoolRequest::for_mode(ParityMode::Off),
            &mut cx_uvhm,
        )
        .unwrap();
        assert_eq!(ammo_drops.len(), 1);
    }

    #[test]
    fn off_mode_candidate_list_floor_replace_and_draw() {
        let pool = |p: &str| Candidate::Pool {
            path: p.to_string(),
            drop: None,
        };
        let mut list = Vec::new();
        add_candidate(&mut list, pool("A"), 2.0);
        add_candidate(&mut list, pool("B"), 1e-8); // at the floor: left out
        add_candidate(&mut list, pool("C"), 1.0);
        add_candidate(&mut list, pool("A"), 5.0); // identical: replaces A's weight in place
        let shown: Vec<(String, f32)> = list
            .iter()
            .map(|(c, w)| match c {
                Candidate::Pool { path, .. } => (path.clone(), *w),
                Candidate::Balance { balance, .. } => (balance.clone(), *w),
            })
            .collect();
        assert_eq!(shown, [("A".to_string(), 5.0), ("C".to_string(), 1.0)]);
        // The draw: total 6, rand 0 -> A, rand 32767 -> C (the closed last interval).
        let ws = [5.0f32, 1.0];
        assert_eq!(single_draw(ws.iter().copied(), 0), Ok(Some(0)));
        assert_eq!(single_draw(ws.iter().copied(), 32_767), Ok(Some(1)));
        // Empty list or r strictly past every accumulated interval returns Ok(None) (no last-entry fallback).
        assert_eq!(single_draw(std::iter::empty(), 0), Ok(None));
        assert_eq!(single_draw_at(ws.iter().copied(), 6.001), None);
        // Single-precision overflow on total or total * rand is rejected as BadData (never picks a bogus interval).
        let big = [1.0e35f32, 1.0e35f32];
        assert!(matches!(single_draw(big.iter().copied(), 32_767), Err(ItemError::BadData(_))));
        assert_eq!(single_draw(big.iter().copied(), 0), Ok(Some(0)));
        let sum_overflow = [2.0e38f32, 2.0e38f32];
        assert!(matches!(single_draw(sum_overflow.iter().copied(), 1), Err(ItemError::BadData(_))));
    }

    // ---- review r2 ----

    fn off_r2(p: &mut Syn) {
        // A closed gate (60 > the cap 50) with a Quantity from a random definition.
        p.add(
            "Off.RandomGated",
            IP,
            vec![
                ("Quantity", by_def("RandomQty")),
                ("MinGameStageRequirement", r("Gate60")),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        // A diamond: A -> B, A -> C, B -> D, C -> D.
        let sub = |pool: &'static str| {
            V::Struct(
                "BalancedInventoryData",
                vec![
                    ("ItmPoolDefinition", r(pool)),
                    ("Probability", konst(1.0)),
                    ("bDropOnDeath", V::Bool(true)),
                ],
            )
        };
        let one = |entries: Vec<V>| vec![("Quantity", konst(1.0)), items(entries)];
        p.add("Off.DA", IP, one(vec![sub("Off.DB"), sub("Off.DC")]));
        p.add("Off.DB", IP, one(vec![sub("Off.DD")]));
        p.add("Off.DC", IP, one(vec![sub("Off.DD")]));
        p.add("Off.DD", IP, one(vec![off_entry(SHIELD, 1.0, Some(true))]));
        // A list two lists include.
        p.add(
            "Off.LShared",
            LIST_CLASS,
            vec![("ItemPools", V::Array(vec![listed("Off.Death", konst(1.0))]))],
        );
        for l in ["Off.L1", "Off.L2"] {
            p.add(
                l,
                LIST_CLASS,
                vec![("ItemPoolIncludedLists", V::Array(vec![r("Off.LShared")]))],
            );
        }
        p.add(
            "Off.LTop",
            LIST_CLASS,
            vec![(
                "ItemPoolIncludedLists",
                V::Array(vec![r("Off.L1"), r("Off.L2")]),
            )],
        );
        // Untagged probabilities.
        p.add(
            "Off.NoProb",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![V::Struct(
                    "BalancedInventoryData",
                    vec![("InvBalanceDefinition", r(SHIELD))],
                )]),
            ],
        );
        let bare = |pool: &'static str| V::Struct("ItemPoolInfo", vec![("ItemPool", r(pool))]);
        p.add(
            "Off.ListNoProb",
            LIST_CLASS,
            vec![("ItemPools", V::Array(vec![bare("Off.Death")]))],
        );
        // A readied pool (Off.Gear) with no PoolProbability: the death roll skips it before it needs the chance.
        p.add(
            "Off.ListNoProbReadied",
            LIST_CLASS,
            vec![("ItemPools", V::Array(vec![bare("Off.Gear")]))],
        );
    }

    fn ensure_init_def_class(
        world: &mut TestWorld,
    ) -> (
        ow_object::ids::ClassId,
        ow_object::ids::StructId,
        ow_object::ids::StructId,
        ow_object::ids::StructId,
    ) {
        use ow_object::layout::{PropKind, PropertyDecl};
        let space = &mut world.space;
        let prefix = "Engine.AttributeInitializationDefinition.";
        if let Some(class) = space.classes.by_path("Engine.AttributeInitializationDefinition") {
            let aid = space
                .classes
                .struct_by_path(&format!("{prefix}AttributeInitializationData"))
                .unwrap();
            let conditional = space
                .classes
                .struct_by_path(&format!("{prefix}ConditionalInitializationExpressions"))
                .unwrap();
            let variance = space
                .classes
                .struct_by_path(&format!("{prefix}Variance"))
                .unwrap();
            return (class, aid, conditional, variance);
        }
        let object = space.classes.by_path("Core.Object").unwrap();
        let decl = |space: &mut ow_object::heap::ObjectSpace, n: &str, k: PropKind| {
            PropertyDecl::new(space.names.intern(n), k)
        };
        let st = |space: &mut ow_object::heap::ObjectSpace,
                  path: &str,
                  fields: Vec<(&str, PropKind)>| {
            let decls = fields.into_iter().map(|(n, k)| decl(space, n, k)).collect();
            space.classes.define_struct(path, None, decls).unwrap()
        };
        let aid = st(
            space,
            &format!("{prefix}AttributeInitializationData"),
            vec![
                ("BaseValueConstant", PropKind::Float),
                ("BaseValueAttribute", PropKind::Object { class: object }),
                (
                    "InitializationDefinition",
                    PropKind::Object { class: object },
                ),
                ("BaseValueScaleConstant", PropKind::Float),
            ],
        );
        let formula = st(
            space,
            &format!("{prefix}BalanceFormula"),
            vec![("bEnabled", PropKind::Bool)],
        );
        let entry = st(
            space,
            &format!("{prefix}ConditionalExpression"),
            vec![("BaseValueIfTrue", PropKind::Struct(aid))],
        );
        let conditional = st(
            space,
            &format!("{prefix}ConditionalInitializationExpressions"),
            vec![
                ("bEnabled", PropKind::Bool),
                (
                    "ConditionalExpressionList",
                    PropKind::Array(Box::new(PropKind::Struct(entry))),
                ),
                ("DefaultBaseValue", PropKind::Struct(aid)),
            ],
        );
        let variance = st(
            space,
            &format!("{prefix}Variance"),
            vec![
                ("bEnabled", PropKind::Bool),
                ("LowerBound", PropKind::Struct(aid)),
                ("UpperBound", PropKind::Struct(aid)),
                ("bUseIntegerRandomization", PropKind::Bool),
            ],
        );
        let range = st(
            space,
            &format!("{prefix}Range"),
            vec![
                ("bEnableMinValueRestriction", PropKind::Bool),
                ("bEnableMaxValueRestriction", PropKind::Bool),
            ],
        );
        let byte = || PropKind::Byte { enum_: None };
        let decls = vec![
            decl(space, "ValueFormula", PropKind::Struct(formula)),
            decl(
                space,
                "ConditionalInitialization",
                PropKind::Struct(conditional),
            ),
            decl(space, "BaseValueMode", byte()),
            decl(space, "RandomVariance", PropKind::Struct(variance)),
            decl(space, "RangeRestriction", PropKind::Struct(range)),
            decl(space, "RoundingMode", byte()),
        ];
        let class = space
            .classes
            .define(
                "Engine.AttributeInitializationDefinition",
                Some(object),
                decls,
            )
            .unwrap();
        (class, aid, conditional, variance)
    }

    fn set_struct_fields(
        space: &ow_object::heap::ObjectSpace,
        ty: ow_object::ids::StructId,
        fields: Vec<(&str, ow_object::value::Value)>,
    ) -> ow_object::value::Value {
        let mut v = space.classes.struct_defaults(ty).unwrap();
        for (n, x) in fields {
            let id = space.names.find(n).unwrap();
            let at = space.classes.struct_layout(ty).unwrap().field(id).unwrap().0;
            v.struct_mut().unwrap().fields[at as usize] = x;
        }
        v
    }

    /// An `AttributeInitializationDefinition` whose value is an integer random variance from `low` to `high` (the
    /// field names the evaluator reads; every other field at its zero value: no formula, no condition, no range).
    fn random_definition(world: &mut TestWorld, low: f32, high: f32) -> ObjRef {
        use ow_object::heap::Origin;
        use ow_object::ids::PropAddr;
        use ow_object::value::Value;
        let (class, aid, _, variance) = ensure_init_def_class(world);
        let space = &mut world.space;
        let k = |space: &ow_object::heap::ObjectSpace, x: f32| {
            set_struct_fields(
                space,
                aid,
                vec![
                    ("BaseValueConstant", Value::Float(x)),
                    ("BaseValueScaleConstant", Value::Float(1.0)),
                ],
            )
        };
        let (lo, hi) = (k(space, low), k(space, high));
        let v = set_struct_fields(
            space,
            variance,
            vec![
                ("bEnabled", Value::Bool(true)),
                ("LowerBound", lo),
                ("UpperBound", hi),
                ("bUseIntegerRandomization", Value::Bool(true)),
            ],
        );
        let o = space
            .alloc(class, "RandomQty", None, Origin::Runtime)
            .unwrap();
        let p = space.prop(class, "RandomVariance").unwrap();
        space.write(o, PropAddr::scalar(p), v).unwrap();
        o
    }

    #[test]
    fn an_int_outside_a_32_bit_long_is_refused_in_a_python_sum() {
        // The reviewer's case: CPython 3.14 gives 1.5 (its generic big-int path); refused, not emulated.
        let items = [
            PyNum::Int(-2_147_483_649),
            PyNum::Float(8.7e-17),
            PyNum::Int(2),
            PyNum::Float(9.5e-17),
            PyNum::Float(1.9e-17),
            PyNum::Int(2_147_483_647),
            PyNum::Float(0.8),
            PyNum::Float(0.7),
        ];
        for rule in [PySum::Py312, PySum::Py314] {
            assert!(matches!(
                py_sum_mixed(items, rule),
                Err(ItemError::BadData(_))
            ));
        }
        // A leading total that leaves the range, and an int after a float outside it.
        let total = [PyNum::Int(2_147_483_647), PyNum::Int(1), PyNum::Float(0.5)];
        assert!(matches!(
            py_sum_mixed(total, PySum::Py314),
            Err(ItemError::BadData(_))
        ));
        let late = [PyNum::Float(0.5), PyNum::Int(1 << 31)];
        assert!(matches!(
            py_sum_mixed(late, PySum::Py314),
            Err(ItemError::BadData(_))
        ));
        // At the range's edges the rule still applies.
        let edge = [
            PyNum::Int(-2_147_483_648),
            PyNum::Float(0.5),
            PyNum::Int(2_147_483_647),
        ];
        assert_eq!(
            py_sum_mixed(edge, PySum::Py314).unwrap(),
            PyNum::Float(-0.5)
        );
    }

    #[test]
    fn off_mode_evaluates_the_quantity_before_the_gate() {
        let fx = OffFx::new("off-quantity-first");
        let mut world = TestWorld::new();
        let gate60 = world.constant_attribute(60.0);
        let random = random_definition(&mut world, 1.0, 2.0);
        let snap = snapshot(8);
        let seed = 77;
        let mut rng = CrtRand::new(seed);
        let drops = {
            let mut rw = RollWorld::new(&mut world, &mut rng, false);
            let mut cx = RollCx::new(
                &snap,
                EvalCx::new(&mut rw),
                &fx.sys,
                &fx.data,
                ParityMode::Off,
            )
            .with_known("Gate60", gate60)
            .with_known("RandomQty", random);
            roll_pool(
                &fx.fx.pools,
                Some(&fx.reg),
                &ObjectPath::parse("Off.RandomGated").unwrap(),
                &PoolRequest::for_mode(ParityMode::Off),
                &mut cx,
            )
            .unwrap()
        };
        // The gate is closed, so nothing spawns, but the random Quantity drew exactly once.
        assert_eq!(drops, vec![]);
        let mut once = CrtRand::new(seed);
        once.rand15();
        assert_eq!(rng, once);
    }

    #[test]
    fn shared_pools_and_lists_pass_the_cycle_guards() {
        let fx = OffFx::new("off-shared");
        let mut middles = DetSet::new();
        // Spread seeds: CrtRand's first draw is small for every small seed, which would take one arm only.
        for seed in crate::roll::spread_seeds(40) {
            let drops = fx.off("Off.DA", 8, seed).unwrap();
            assert_eq!(drops.len(), 1, "{seed}");
            let chain = &drops[0].chain;
            assert_eq!(
                (chain.len(), chain[0].as_str(), chain[2].as_str()),
                (3, "Off.DA", "Off.DD")
            );
            middles.insert(chain[1].clone());
        }
        // Both arms of the diamond were taken.
        assert_eq!(middles.len(), 2);
        // A list included by two lists is expanded once for each.
        let drops = fx.off("Off.LTop", 8, 1).unwrap();
        assert_eq!(chains(&drops), [vec!["Off.Death"], vec!["Off.Death"]]);
    }

    /// An `AttributeInitializationDefinition` evaluating to constant `val` with zero RNG draws (enabled
    /// `ConditionalInitialization` with empty expression list and `DefaultBaseValue = val`).
    fn constant_definition(world: &mut TestWorld, val: f32) -> ObjRef {
        use ow_object::heap::Origin;
        use ow_object::ids::PropAddr;
        use ow_object::value::Value;
        let (class, aid, conditional, _) = ensure_init_def_class(world);
        let space = &mut world.space;
        let k = set_struct_fields(
            space,
            aid,
            vec![
                ("BaseValueConstant", Value::Float(val)),
                ("BaseValueScaleConstant", Value::Float(1.0)),
            ],
        );
        let cond = set_struct_fields(
            space,
            conditional,
            vec![
                ("bEnabled", Value::Bool(true)),
                ("DefaultBaseValue", k),
            ],
        );
        let o = space
            .alloc(class, "ConstDef", None, Origin::Runtime)
            .unwrap();
        let p = space.prop(class, "ConditionalInitialization").unwrap();
        space.write(o, PropAddr::scalar(p), cond).unwrap();
        o
    }

    #[test]
    fn untagged_entry_probabilities_use_cooked_struct_defaults() {
        let fx = OffFx::new("off-noprob");
        // BalancedInventoryData.Probability defaults to (1.0, None, None, 1.0), bDropOnDeath defaults to true.
        let drops = fx.off("Off.NoProb", 8, 1).unwrap();
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].balance, SHIELD);
        assert_eq!(drops[0].drop_on_death, Some(true));
        // ItemPoolInfo.PoolProbability defaults to (0.0, None, None, 1.0): never fires, draws 1 FRand() on match.
        let (list_drops, rng_death) = fx.roll(
            "Off.ListNoProb",
            8,
            1,
            ParityMode::Off,
            &PoolRequest::for_mode(ParityMode::Off),
        );
        assert_eq!(list_drops.unwrap(), vec![]);
        let mut once = CrtRand::new(1);
        once.rand15();
        assert_eq!(rng_death, once);
        // A readied pool skipped by the death roll consumes 0 draws; under Readied it draws 1 FRand() and does not fire.
        let (skipped_drops, mut rng_skip) = fx.roll(
            "Off.ListNoProbReadied",
            8,
            1,
            ParityMode::Off,
            &PoolRequest::for_mode(ParityMode::Off),
        );
        assert_eq!(skipped_drops.unwrap(), vec![]);
        assert_eq!(rng_skip.rand15(), 41);
        let readied = PoolRequest::for_mode(ParityMode::Off).with_listing(Listing::Readied);
        let (ready_drops, rng_ready) = fx.roll("Off.ListNoProbReadied", 8, 1, ParityMode::Off, &readied);
        assert_eq!(ready_drops.unwrap(), vec![]);
        assert_eq!(rng_ready, once);
    }

    #[path = "../../pools_gaps_tests.rs"]
    mod gaps_tests;
}
