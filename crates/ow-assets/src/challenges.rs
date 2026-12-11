//! Owner: lane MENU-SM1 (`lane/menu-sm1-status-tabs-1to1-parity`).
//! Pure-Rust extractor reading `WillowGame.ChallengeDefinition` exports (with linked
//! `ChallengeCategoryDefinition` names and `ChallengeConditionDefinition` tier target goals) from
//! a loaded UE3 [`Package`] or from the player's installed `CookedPCConsole/Startup.upk`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room implementation following the tagged
//! property extraction pattern of [`crate::mission_log`]. Reads the player's own installed
//! Borderlands 2 packages at runtime; no game-derived challenge names, categories, or prose are
//! embedded in this module (`AGENTS.md` rule 1).
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Property names (`ChallengeName`, `Description`, `ChallengeCategoryDef`, `CategoryName`,
//!   `Levels`, `ConditionDefinitions`, `TargetValue`, `BadassPointReward`, `GoalValue`, `BPReward`,
//!   `BaseValueConstant`, `BaseValueScaleConstant`) were observed directly on installed `Startup.upk`
//!   exports via `ow-package`.
//! - Standalone `Package` extraction without `ow-balance` `EvalCx` and CDO-omitted default reward
//!   fallbacks (`1.0` base / scale on `BadassPointReward`) are **UNVERIFIED** in the running game.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use ow_core::install::{self, PathCaseError};
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropError, PropValue};

/// Standard UE3 property stream byte offset for ordinary definition exports (4-byte NetIndex).
pub const CHALLENGE_PROPERTY_OFFSET: usize = 4;

// ------------------------------------------------------------------------------------------------ Errors

/// Why extracting [`ExtractedChallengeDef`] entries failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChallengeExtractError {
    Package(PackageError),
    Props(PropError),
    PathCase(PathCaseError),
    Io {
        path: String,
        message: String,
    },
}

impl fmt::Display for ChallengeExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChallengeExtractError::Package(e) => write!(f, "{e}"),
            ChallengeExtractError::Props(e) => write!(f, "{e}"),
            ChallengeExtractError::PathCase(e) => write!(f, "{e}"),
            ChallengeExtractError::Io { path, message } => write!(f, "{path}: {message}"),
        }
    }
}

impl std::error::Error for ChallengeExtractError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ChallengeExtractError::Package(e) => Some(e),
            ChallengeExtractError::Props(e) => Some(e),
            ChallengeExtractError::PathCase(e) => Some(e),
            ChallengeExtractError::Io { .. } => None,
        }
    }
}

impl From<PackageError> for ChallengeExtractError {
    fn from(e: PackageError) -> Self {
        ChallengeExtractError::Package(e)
    }
}

impl From<PropError> for ChallengeExtractError {
    fn from(e: PropError) -> Self {
        ChallengeExtractError::Props(e)
    }
}

impl From<PathCaseError> for ChallengeExtractError {
    fn from(e: PathCaseError) -> Self {
        ChallengeExtractError::PathCase(e)
    }
}

// ------------------------------------------------------------------------------------------------ Public data types

/// One tier level of a [`ExtractedChallengeDef`] (`ChallengeDefinition.Levels[i]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExtractedChallengeLevel {
    pub goal_value: u32,
    pub reward_points: u32,
}

/// Pure-Rust extracted `WillowGame.ChallengeDefinition` record read at runtime from installed
/// Borderlands 2 packages (`Startup.upk`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtractedChallengeDef {
    pub object_path: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub levels: Vec<ExtractedChallengeLevel>,
}

// ------------------------------------------------------------------------------------------------ Array typer & property helpers

/// `ArrayTyper` decoding `ChallengeDefinition.Levels` (`StructProperty:ChallengeLevelData`) and
/// each level's `ConditionDefinitions` (`ObjectProperty`), leaving all other arrays untouched.
struct ChallengeArrayTyper;

impl ArrayTyper for ChallengeArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if scope.path.is_empty() && property.eq_ignore_ascii_case("Levels") {
            return Some(ElementType::Struct("ChallengeLevelData".to_string()));
        }
        if scope
            .path
            .last()
            .is_some_and(|p| p.eq_ignore_ascii_case("Levels"))
            && property.eq_ignore_ascii_case("ConditionDefinitions")
        {
            return Some(ElementType::Object);
        }
        None
    }
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropEntry> {
    entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))
}

fn entry_str<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
    match &find_prop(entries, name)?.value {
        PropValue::Str(s) | PropValue::Name(s) | PropValue::Enum(s) => Some(s.as_str()),
        _ => None,
    }
}

fn entry_i32(entries: &[PropEntry], name: &str) -> Option<i32> {
    match &find_prop(entries, name)?.value {
        PropValue::Int(v) => Some(*v),
        PropValue::Byte(v) => Some(i32::from(*v)),
        _ => None,
    }
}

fn entry_f64(entries: &[PropEntry], name: &str) -> Option<f64> {
    match &find_prop(entries, name)?.value {
        PropValue::Float(f) if f.is_finite() => Some(f64::from(*f)),
        PropValue::Int(v) => Some(f64::from(*v)),
        PropValue::Byte(v) => Some(f64::from(*v)),
        _ => None,
    }
}

fn entry_obj(entries: &[PropEntry], name: &str) -> Option<i32> {
    match &find_prop(entries, name)?.value {
        PropValue::Object(r) => Some(*r),
        _ => None,
    }
}

fn entry_struct_fields<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a [PropEntry]> {
    match &find_prop(entries, name)?.value {
        PropValue::Struct { fields, .. } => Some(fields.as_slice()),
        _ => None,
    }
}

fn entry_obj_array(entries: &[PropEntry], name: &str) -> Vec<i32> {
    let Some(entry) = find_prop(entries, name) else {
        return Vec::new();
    };
    let PropValue::Array(items) = &entry.value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| match v {
            PropValue::Object(r) => Some(*r),
            _ => None,
        })
        .collect()
}

fn export_class_name<'a>(pkg: &'a Package, export_idx: i32) -> Option<&'a str> {
    let obj = pkg.object(export_idx).ok()?;
    if obj.class == 0 {
        return Some("Class");
    }
    pkg.object(obj.class).ok().map(|c| c.name.as_str())
}

/// Decodes a UE3 `AttributeInitializationData` struct (`BadassPointReward` / `BPReward`) into
/// integer Badass Rank points (`BaseValueConstant * BaseValueScaleConstant`, defaulting omitted
/// CDO fields to `1.0`; `UNVERIFIED` standalone heuristic).
fn decode_attribute_init_points(fields: &[PropEntry]) -> Option<u32> {
    let base = entry_f64(fields, "BaseValueConstant").unwrap_or(1.0);
    let scale = entry_f64(fields, "BaseValueScaleConstant").unwrap_or(1.0);
    let raw = base * scale;
    if raw.is_finite() && raw > 0.0 {
        Some(raw.round().min(f64::from(u32::MAX)) as u32)
    } else {
        None
    }
}

fn fallback_category_from_path(object_path: &str) -> String {
    let mut parts = object_path.rsplit('.');
    let _leaf = parts.next();
    if let Some(parent) = parts.next() {
        let trimmed = parent.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "General".to_string()
}

fn decode_condition_target(pkg: &Package, cond_ref: i32, cache: &mut BTreeMap<i32, Option<u32>>) -> Option<u32> {
    if cond_ref <= 0 {
        return None;
    }
    if let Some(&cached) = cache.get(&cond_ref) {
        return cached;
    }
    let val = props::read_tagged(pkg, cond_ref, CHALLENGE_PROPERTY_OFFSET, &NoArrayTypes)
        .ok()
        .and_then(|walked| {
            entry_i32(&walked.entries, "TargetValue")
                .or_else(|| entry_i32(&walked.entries, "GoalValue"))
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&v| v > 0)
        });
    cache.insert(cond_ref, val);
    val
}

fn decode_level_entry(
    pkg: &Package,
    fields: &[PropEntry],
    cond_cache: &mut BTreeMap<i32, Option<u32>>,
) -> ExtractedChallengeLevel {
    // Primary BL2 path: `Levels[i].ConditionDefinitions[j]` -> `ChallengeConditionDefinition.TargetValue`.
    // Also supports direct `GoalValue` / `TargetValue` fields on synthetic fixtures.
    let mut goal_value = entry_i32(fields, "GoalValue")
        .or_else(|| entry_i32(fields, "TargetValue"))
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
        .unwrap_or(0);
    for cond_ref in entry_obj_array(fields, "ConditionDefinitions") {
        if let Some(target) = decode_condition_target(pkg, cond_ref, cond_cache) {
            goal_value = goal_value.max(target);
        }
    }
    if goal_value == 0 {
        goal_value = 1;
    }

    let reward_points = entry_i32(fields, "RewardPoints")
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
        .or_else(|| {
            entry_struct_fields(fields, "BadassPointReward")
                .and_then(decode_attribute_init_points)
        })
        .unwrap_or(1);

    ExtractedChallengeLevel {
        goal_value,
        reward_points,
    }
}

// ------------------------------------------------------------------------------------------------ Public extraction entry points

/// Extracts all named `WillowGame.ChallengeDefinition` exports from an already-loaded [`Package`].
///
/// Resolves category labels from linked `ChallengeCategoryDefinition` exports (`CategoryName`),
/// resolves per-tier goals from `Levels[i].ConditionDefinitions` (`ChallengeConditionDefinition.TargetValue`),
/// skips empty/unnamed definitions, and sorts deterministically by `(category, name, object_path)`.
pub fn extract_challenges_from_package(
    pkg: &Package,
) -> Result<Vec<ExtractedChallengeDef>, ChallengeExtractError> {
    // 1. Collect all `ChallengeCategoryDefinition` export names (`CategoryName` -> fallback object name).
    let mut categories: BTreeMap<i32, String> = BTreeMap::new();
    for raw_idx in 1..=pkg.exports.len() {
        let idx = raw_idx as i32;
        if export_class_name(pkg, idx) != Some("ChallengeCategoryDefinition") {
            continue;
        }
        let fallback_name = pkg.object(idx)?.name.clone();
        let cat_name = props::read_tagged(pkg, idx, CHALLENGE_PROPERTY_OFFSET, &NoArrayTypes)
            .ok()
            .and_then(|w| {
                entry_str(&w.entries, "CategoryName")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or(fallback_name);
        if !cat_name.is_empty() {
            categories.insert(idx, cat_name);
        }
    }

    // 2. Walk every `ChallengeDefinition` export.
    let mut cond_cache: BTreeMap<i32, Option<u32>> = BTreeMap::new();
    let mut out = Vec::new();
    for raw_idx in 1..=pkg.exports.len() {
        let idx = raw_idx as i32;
        if export_class_name(pkg, idx) != Some("ChallengeDefinition") {
            continue;
        }
        let object_path = pkg.path_of(idx)?;
        let Ok(walked) =
            props::read_tagged(pkg, idx, CHALLENGE_PROPERTY_OFFSET, &ChallengeArrayTyper)
        else {
            continue;
        };
        let entries = &walked.entries;

        let Some(name) = entry_str(entries, "ChallengeName")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        let description = entry_str(entries, "Description")
            .map(str::trim)
            .unwrap_or("")
            .to_string();

        let category = entry_obj(entries, "ChallengeCategoryDef")
            .filter(|&r| r != 0)
            .and_then(|cat_ref| {
                if let Some(resolved) = categories.get(&cat_ref) {
                    Some(resolved.clone())
                } else {
                    pkg.object(cat_ref)
                        .ok()
                        .map(|o| o.name.trim().to_string())
                        .filter(|s| !s.is_empty())
                }
            })
            .or_else(|| {
                entry_str(entries, "Category")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| fallback_category_from_path(&object_path));

        let mut levels = Vec::new();
        if let Some(levels_prop) = find_prop(entries, "Levels")
            && let PropValue::Array(items) = &levels_prop.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item {
                    levels.push(decode_level_entry(pkg, fields, &mut cond_cache));
                }
            }
        }

        if levels.is_empty() {
            let goal_value = entry_i32(entries, "GoalValue")
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&v| v > 0)
                .unwrap_or(1);
            let reward_points = entry_struct_fields(entries, "BPReward")
                .and_then(decode_attribute_init_points)
                .or_else(|| {
                    entry_i32(entries, "RewardPoints")
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|&v| v > 0)
                })
                .unwrap_or(1);
            levels.push(ExtractedChallengeLevel {
                goal_value,
                reward_points,
            });
        }

        out.push(ExtractedChallengeDef {
            object_path,
            name,
            description,
            category,
            levels,
        });
    }

    out.sort_by(|a, b| {
        a.category
            .to_ascii_lowercase()
            .cmp(&b.category.to_ascii_lowercase())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| {
                a.object_path
                    .to_ascii_lowercase()
                    .cmp(&b.object_path.to_ascii_lowercase())
            })
            .then_with(|| a.category.cmp(&b.category))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.object_path.cmp(&b.object_path))
    });
    Ok(out)
}

/// Extracts all named `WillowGame.ChallengeDefinition` entries from `Startup.upk` inside the
/// player's installed `CookedPCConsole` directory (`cooked`, resolved case-insensitively via
/// `ow_core::install`).
pub fn extract_challenges_from_cooked(
    cooked: &Path,
) -> Result<Vec<ExtractedChallengeDef>, ChallengeExtractError> {
    let startup_path = install::resolve_or_join(cooked, "Startup.upk")?;
    let startup = Package::load(&startup_path)?;
    extract_challenges_from_package(&startup)
}

// ------------------------------------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn synthetic_net_index_payload(
        tags: &[Vec<u8>],
        b: &mut ow_package::testkit::PackageBuilder,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0i32.to_le_bytes()); // 4-byte ordinary NetIndex prefix
        for tag in tags {
            out.extend_from_slice(tag);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn synthetic_struct_body(
        tags: &[Vec<u8>],
        b: &mut ow_package::testkit::PackageBuilder,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        for tag in tags {
            out.extend_from_slice(tag);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn synthetic_object_array_body(refs: &[i32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(refs.len() * 4);
        for &r in refs {
            out.extend_from_slice(&r.to_le_bytes());
        }
        out
    }

    #[test]
    fn synthetic_extract_challenges_decodes_categories_tiers_and_sorts_deterministically() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "SyntheticGame");
        let cls_cat = b.add_import("Core", "Class", pkg_game, "ChallengeCategoryDefinition");
        let cls_cond = b.add_import("Core", "Class", pkg_game, "ChallengeConditionDefinition");
        let cls_def = b.add_import("Core", "Class", pkg_game, "ChallengeDefinition");

        let grp_root = b.add_export(cls_pkg, "SynthChallenges", Vec::new());
        let grp_cats = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_pkg, "Categories", Vec::new())
        });
        let grp_combat = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_pkg, "CombatGroup", Vec::new())
        });

        // Category export: "Synth Category"
        let cat_payload = synthetic_net_index_payload(
            &[
                b.str_tag("CategoryName", "Synth Category"),
                b.int_tag("SortWeight", 4),
            ],
            &mut b,
        );
        let cat_export = b.add_export_with(Export {
            outer: grp_cats,
            ..Export::new(cls_cat, "Cat_Synth", cat_payload)
        });

        // Two tier condition exports: target 5 and target 25.
        let cond1_payload = synthetic_net_index_payload(
            &[
                b.str_tag("Description", "Reach tier 1 target"),
                b.int_tag("TargetValue", 5),
            ],
            &mut b,
        );
        let cond1 = b.add_export_with(Export {
            outer: grp_combat,
            ..Export::new(cls_cond, "Cond_T1", cond1_payload)
        });

        let cond2_payload = synthetic_net_index_payload(
            &[
                b.str_tag("Description", "Reach tier 2 target"),
                b.int_tag("TargetValue", 25),
            ],
            &mut b,
        );
        let cond2 = b.add_export_with(Export {
            outer: grp_combat,
            ..Export::new(cls_cond, "Cond_T2", cond2_payload)
        });

        // Multi-tier challenge with linked ChallengeCategoryDef + Levels array.
        let reward1 = synthetic_struct_body(
            &[
                b.float_tag("BaseValueConstant", 1.0),
                b.float_tag("BaseValueScaleConstant", 1.0),
            ],
            &mut b,
        );
        let level1_body = synthetic_struct_body(
            &[
                b.array_tag("ConditionDefinitions", 1, &synthetic_object_array_body(&[cond1])),
                b.struct_tag("BadassPointReward", "AttributeInitializationData", &reward1),
            ],
            &mut b,
        );
        let reward2 = synthetic_struct_body(
            &[
                b.float_tag("BaseValueConstant", 1.0),
                b.float_tag("BaseValueScaleConstant", 5.0),
            ],
            &mut b,
        );
        let level2_body = synthetic_struct_body(
            &[
                b.array_tag("ConditionDefinitions", 1, &synthetic_object_array_body(&[cond2])),
                b.struct_tag("BadassPointReward", "AttributeInitializationData", &reward2),
            ],
            &mut b,
        );
        let mut levels_bytes = Vec::new();
        levels_bytes.extend_from_slice(&level1_body);
        levels_bytes.extend_from_slice(&level2_body);

        let ch1_payload = synthetic_net_index_payload(
            &[
                b.str_tag("ChallengeName", "Synth Challenge"),
                b.str_tag("Description", "Complete synthetic drills."),
                b.object_tag("ChallengeCategoryDef", cat_export),
                b.array_tag("Levels", 2, &levels_bytes),
            ],
            &mut b,
        );
        let _ch1 = b.add_export_with(Export {
            outer: grp_combat,
            ..Export::new(cls_def, "Ch_SynthMulti", ch1_payload)
        });

        // Single-tier challenge without ChallengeCategoryDef (falls back to outer group "CombatGroup")
        // and uses direct GoalValue + BPReward.
        let bp_reward = synthetic_struct_body(
            &[
                b.float_tag("BaseValueConstant", 10.0),
                b.float_tag("BaseValueScaleConstant", 2.0),
            ],
            &mut b,
        );
        let ch2_payload = synthetic_net_index_payload(
            &[
                b.str_tag("ChallengeName", "Alpha Range Drill"),
                b.str_tag("Description", "Hit a synthetic calibration beacon."),
                b.int_tag("GoalValue", 3),
                b.struct_tag("BPReward", "AttributeInitializationData", &bp_reward),
            ],
            &mut b,
        );
        let _ch2 = b.add_export_with(Export {
            outer: grp_combat,
            ..Export::new(cls_def, "Ch_Single", ch2_payload)
        });

        // Unnamed challenge export must be skipped cleanly.
        let unnamed_payload = synthetic_net_index_payload(
            &[b.str_tag("Description", "Missing name should be skipped.")],
            &mut b,
        );
        let _ch_unnamed = b.add_export_with(Export {
            outer: grp_combat,
            ..Export::new(cls_def, "Ch_Unnamed", unnamed_payload)
        });

        let pkg = Package::from_decoded(
            PathBuf::from("SynthStartup.upk"),
            "SynthStartup".to_string(),
            b.build(),
        )
        .expect("load synthetic challenge package");

        let extracted = extract_challenges_from_package(&pkg)
            .expect("extract_challenges_from_package must succeed");
        assert_eq!(extracted.len(), 2, "unnamed export must be skipped");

        // Sorted deterministically by (category, name, object_path): "CombatGroup" < "Synth Category".
        assert_eq!(extracted[0].category, "CombatGroup");
        assert_eq!(extracted[0].name, "Alpha Range Drill");
        assert_eq!(extracted[0].object_path, "SynthChallenges.CombatGroup.Ch_Single");
        assert_eq!(
            extracted[0].levels,
            vec![ExtractedChallengeLevel {
                goal_value: 3,
                reward_points: 20,
            }]
        );

        assert_eq!(extracted[1].category, "Synth Category");
        assert_eq!(extracted[1].name, "Synth Challenge");
        assert_eq!(extracted[1].description, "Complete synthetic drills.");
        assert_eq!(extracted[1].object_path, "SynthChallenges.CombatGroup.Ch_SynthMulti");
        assert_eq!(
            extracted[1].levels,
            vec![
                ExtractedChallengeLevel {
                    goal_value: 5,
                    reward_points: 1,
                },
                ExtractedChallengeLevel {
                    goal_value: 25,
                    reward_points: 5,
                },
            ]
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Startup.upk"]
    fn real_install_startup_challenges_yields_over_100_named_entries() {
        let install_root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = install::cooked_or_join(&install_root).expect("resolve CookedPCConsole");
        assert!(
            cooked.is_dir(),
            "installed BL2 CookedPCConsole not found at {}",
            cooked.display()
        );

        let defs = extract_challenges_from_cooked(&cooked)
            .expect("extract_challenges_from_cooked must succeed on installed Startup.upk");

        let with_categories = defs.iter().filter(|d| !d.category.is_empty()).count();
        let with_levels = defs.iter().filter(|d| !d.levels.is_empty()).count();
        let multi_tier = defs.iter().filter(|d| d.levels.len() >= 2).count();
        let total_tiers: usize = defs.iter().map(|d| d.levels.len()).sum();
        let positive_goals: usize = defs
            .iter()
            .flat_map(|d| d.levels.iter())
            .filter(|l| l.goal_value > 0)
            .count();
        let positive_rewards: usize = defs
            .iter()
            .flat_map(|d| d.levels.iter())
            .filter(|l| l.reward_points > 0)
            .count();

        // Numeric counts only (AGENTS.md rule 1: never print game strings).
        println!(
            "ChallengeDefinition census: total={}, with_categories={}, with_levels={}, multi_tier={}, total_tiers={}, positive_goals={}, positive_rewards={}",
            defs.len(),
            with_categories,
            with_levels,
            multi_tier,
            total_tiers,
            positive_goals,
            positive_rewards,
        );

        assert!(
            defs.len() >= 100,
            "expected >= 100 named ChallengeDefinition exports in Startup.upk, got {}",
            defs.len()
        );
        assert_eq!(with_categories, defs.len());
        assert_eq!(with_levels, defs.len());
        assert!(multi_tier >= 50, "expected >= 50 multi-tier challenges, got {multi_tier}");
        assert_eq!(positive_goals, total_tiers);
        assert_eq!(positive_rewards, total_tiers);
    }
}
