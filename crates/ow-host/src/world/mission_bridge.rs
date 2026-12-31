//! Live `MissionScript` & `BehaviorProvider` bridge for `ow-host`'s `World` and `LoadedLevelPackages`
//! (`ParityMode::Off` primary host path; `UNVERIFIED` host orchestration layer).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Wires `ow_mission::tracker::MissionSystem`, `ow_mission::bridge::MissionScript`, and
//! `ow_behavior::kernel::Provider` cleanly onto `ow-host` worlds so cooked `MissionDefinition` assets and
//! interactive `BehaviorProviderDefinition` sequences (`WillowInteractiveObject` `UsedBy`,
//! `Behavior_ChangeInstanceDataSwitch`, `Behavior_TriggerKismetEvent`, audio/VFX cues) run natively without
//! map-hardcoded campaign state machines.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use ow_behavior::kernel::{BehaviorId, PayloadElement, Provider};
use ow_behavior::provider::{provider_path_leaf, stock_path};
use ow_behavior::registry::Handler;
use ow_core::{DetMap, DetSet, PackageName};
use ow_mission::bridge::MissionScript;
use ow_mission::tracker::{Effect, EffectKind, MISSION_CLASS, MissionSystem, Status};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::package::Package;
use ow_vm::api::Vm;
use ow_world::world::World;

use super::LoadedLevelPackages;

/// Upper bound on registered missions retained simultaneously by one [`WorldMissionBridge`] (`UNVERIFIED` cap).
pub const MAX_REGISTERED_MISSIONS: usize = 128;

/// Upper bound on buffered [`MissionBridgeEvent`]s retained between drains (`UNVERIFIED` cap).
pub const MAX_BRIDGE_EVENTS: usize = 512;

/// Upper bound on buffered [`BehaviorDispatchEffect`]s retained per dispatch or between drains (`UNVERIFIED` cap).
pub const MAX_BEHAVIOR_EFFECTS: usize = 256;

/// Upper bound on cached interactive actor [`Provider`]s held by one [`WorldMissionBridge`] (`UNVERIFIED` cap).
pub const MAX_BEHAVIOR_PROVIDERS: usize = 256;

/// Upper bound on `MissionDefinition` assets returned by a single package/world discovery pass (`UNVERIFIED` cap).
pub const MAX_DISCOVERED_MISSIONS: usize = 256;

/// Upper bound on individual `(mission_full_path, reason)` sample strings retained in
/// [`MissionDiscoveryReport::skipped`]; exact per-reason totals are always recorded in
/// [`MissionDiscoveryReport::skipped_by_reason`] without truncation (`UNVERIFIED` cap).
pub const MAX_SKIPPED_SAMPLES: usize = 64;

/// Structured reason why a discovered `MissionDefinition` asset was skipped during
/// [`WorldMissionBridge::register_from_loaded_packages`] (`UNVERIFIED` host diagnostic taxonomy).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MissionBridgeSkipReason {
    /// Bridge already reached [`MAX_REGISTERED_MISSIONS`].
    RegistryCapReached,
    /// Owning package name failed [`PackageName::parse`].
    InvalidPackageName,
    /// Package or export could not be found/loaded when instantiating `MissionSystem`.
    PackageOrExportMissing,
    /// `MissionSystem` failed decoding or initializing the mission asset.
    DecodeOrInitFailed,
}

/// One cooked `WillowGame.MissionDefinition` asset discovered in a loaded level package (either an export
/// inside the package itself, such as `Startup.upk`, or an imported mission reference inside a map sublevel
/// such as `Glacial_Dynamic.upk`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredMissionAsset {
    /// Package name where the mission asset or reference was discovered (e.g. `"Glacial_Dynamic"` or `"Startup"`).
    pub package: String,
    /// Object path inside its owning package (e.g. `"GD_Episode01.M_Ep1_Champion"`).
    pub export_path: String,
    /// Full object path (`"<package>.<export_path>"` for exports, or the canonical import path for imports).
    pub full_path: String,
    /// 1-based positive export index, or negative 1-based import index when [`Self::is_import`] is `true`.
    pub export_index: i32,
    /// `true` when discovered from the package's import table (referencing a mission cooked in `Startup.upk`
    /// or another core package); `false` when exported directly by `package`.
    pub is_import: bool,
}

impl DiscoveredMissionAsset {
    /// Constructs a [`DiscoveredMissionAsset`] descriptor.
    pub fn new(
        package: impl Into<String>,
        export_path: impl Into<String>,
        full_path: impl Into<String>,
        export_index: i32,
        is_import: bool,
    ) -> Self {
        Self {
            package: package.into(),
            export_path: export_path.into(),
            full_path: full_path.into(),
            export_index,
            is_import,
        }
    }
}

/// Result of scanning [`LoadedLevelPackages`] and registering discovered `MissionDefinition` assets.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MissionDiscoveryReport {
    pub discovered: Vec<DiscoveredMissionAsset>,
    pub registered: usize,
    /// Bounded sample of `(mission_full_path, reason)` pairs for missions that could not be registered cleanly
    /// (capped at [`MAX_SKIPPED_SAMPLES`]; see [`Self::skipped_by_reason`] for exact untruncated totals).
    pub skipped: Vec<(String, String)>,
    /// Exact per-reason skip counts across all skipped missions in this discovery pass (fixed enum key space,
    /// bounded memory, never silently truncated).
    pub skipped_by_reason: BTreeMap<MissionBridgeSkipReason, usize>,
}

impl MissionDiscoveryReport {
    /// Records one skipped mission under `reason`, updating exact per-reason totals while keeping
    /// [`Self::skipped`] sample diagnostics bounded by [`MAX_SKIPPED_SAMPLES`].
    pub fn record_skip(&mut self, reason: MissionBridgeSkipReason, full_path: String, detail: String) {
        let count = self.skipped_by_reason.entry(reason).or_insert(0);
        *count = count.saturating_add(1);
        if self.skipped.len() < MAX_SKIPPED_SAMPLES {
            self.skipped.push((full_path, detail));
        }
    }

    /// Exact total number of skipped missions across every [`MissionBridgeSkipReason`].
    pub fn total_skipped(&self) -> usize {
        self.skipped_by_reason
            .values()
            .fold(0usize, |acc, &n| acc.saturating_add(n))
    }

    /// Exact skip count recorded for `reason`.
    pub fn skipped_count(&self, reason: MissionBridgeSkipReason) -> usize {
        self.skipped_by_reason.get(&reason).copied().unwrap_or(0)
    }

    /// Number of skipped missions whose detailed `(path, reason)` strings were omitted because
    /// [`Self::skipped`] reached [`MAX_SKIPPED_SAMPLES`] (their counts remain exact in [`Self::skipped_by_reason`]).
    pub fn skipped_samples_omitted(&self) -> usize {
        self.total_skipped().saturating_sub(self.skipped.len())
    }
}

/// Snapshot of one objective in an active mission's current set (`Send` across threads for HUD/play consumers).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectiveProgressSnapshot {
    pub name: String,
    pub message: String,
    pub progress: i32,
    pub required: i32,
    pub complete: bool,
    pub optional: bool,
}

/// Snapshot of a tracked mission and its active objectives (`Send` across threads for HUD/play consumers).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMissionSnapshot {
    pub path: String,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub status: Status,
    pub active_set: String,
    pub objectives: Vec<ObjectiveProgressSnapshot>,
    pub plot_critical: bool,
}

/// Structured lifecycle events emitted by [`WorldMissionBridge`] (`Send` across threads).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissionBridgeEvent {
    MissionRegistered {
        mission_path: String,
        mission_name: String,
    },
    MissionStarted {
        mission_path: String,
        mission_name: String,
    },
    ObjectiveSetActivated {
        mission_path: String,
        set_name: String,
    },
    ObjectiveUpdated {
        mission_path: String,
        objective_name: String,
        progress: i32,
        required: i32,
    },
    ObjectiveCompleted {
        mission_path: String,
        objective_name: String,
    },
    MissionReadyToTurnIn {
        mission_path: String,
        mission_name: String,
    },
    MissionCompleted {
        mission_path: String,
        mission_name: String,
    },
    RemoteEvent {
        mission_path: String,
        event_name: String,
    },
    Dialog {
        mission_path: String,
        tag: String,
        group: String,
        talker: String,
        detail: String,
    },
    SequenceStateChanged {
        mission_path: String,
        provider_leaf: String,
        sequence: String,
        action: String,
    },
}

/// Bounded structured effect produced when evaluating an interactive actor's `BehaviorProviderDefinition`
/// (`WillowInteractiveObject` `UsedBy`, `Behavior_ChangeInstanceDataSwitch`, `Behavior_TriggerKismetEvent`,
/// audio/VFX cues; `UNVERIFIED` host dispatch layer).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BehaviorDispatchEffect {
    KismetRemoteEvent {
        actor_path: String,
        event_name: String,
    },
    InstanceDataSwitch {
        actor_path: String,
        switch_name: String,
        new_value: i32,
    },
    AudioCue {
        actor_path: String,
        event_name: String,
    },
    VfxCue {
        actor_path: String,
        template_path: String,
    },
    DialogEvent {
        actor_path: String,
        group_path: String,
        tag_path: String,
    },
    MissionObjectiveUpdate {
        actor_path: String,
        objective_path: String,
    },
    RemoteSequenceState {
        actor_path: String,
        provider_leaf: String,
        sequence_name: String,
        action: String,
    },
}

/// Queue capacity and eviction telemetry for [`WorldMissionBridge`] (`UNVERIFIED` host telemetry).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MissionBridgeQueueStats {
    pub pending_events: usize,
    pub pending_effects: usize,
    pub events_pushed_total: u64,
    pub events_dropped_total: u64,
    pub effects_pushed_total: u64,
    pub effects_dropped_total: u64,
}

#[derive(Debug, Default)]
struct EffectSink {
    effects: VecDeque<BehaviorDispatchEffect>,
    dropped: u64,
}

struct MissionEntry {
    key: String,
    export_path: String,
    system: MissionSystem,
}

/// Attaches `ow-mission` (`MissionSystem` / `MissionScript`) and `ow-behavior` (`Provider`) onto a live
/// `ow-host` [`World`] / [`LoadedLevelPackages`] with bounded queues, explicit eviction drop counters, and
/// zero panics (`UNVERIFIED`).
pub struct WorldMissionBridge {
    missions: DetMap<String, MissionEntry>,
    completed_missions: DetSet<String>,
    active_mission_key: Option<String>,
    adopted_script: Option<(String, MissionScript)>,
    behavior_providers: DetMap<String, Provider>,
    effect_sink: Rc<RefCell<EffectSink>>,
    pending_events: VecDeque<MissionBridgeEvent>,
    pending_effects: VecDeque<BehaviorDispatchEffect>,
    events_pushed_total: u64,
    events_dropped_total: u64,
    effects_pushed_total: u64,
    effects_dropped_total: u64,
}

impl std::fmt::Debug for WorldMissionBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldMissionBridge")
            .field("missions", &self.missions.len())
            .field("active_mission_key", &self.active_mission_key)
            .field("behavior_providers", &self.behavior_providers.len())
            .field("pending_events", &self.pending_events.len())
            .field("pending_effects", &self.pending_effects.len())
            .field("events_dropped_total", &self.events_dropped_total)
            .field("effects_dropped_total", &self.effects_dropped_total)
            .finish_non_exhaustive()
    }
}

impl Default for WorldMissionBridge {
    fn default() -> Self {
        Self::new()
    }
}

/// Strips an optional case-insensitive `"Startup."` package prefix so `Startup.<path>` exports and
/// `<path>` map-sublevel imports canonicalize to the same mission key.
fn strip_startup_prefix(path: &str) -> &str {
    let trimmed = path.trim();
    if trimmed.len() > 8 && trimmed[..8].eq_ignore_ascii_case("startup.") {
        &trimmed[8..]
    } else {
        trimmed
    }
}

/// Canonical ASCII-lowercase deduplication key for a [`DiscoveredMissionAsset`] that folds
/// `Startup.<path>` and `<path>` to one entry while keeping distinct non-`Startup` packages separate.
fn canonical_mission_dedup_key(asset: &DiscoveredMissionAsset) -> String {
    strip_startup_prefix(&asset.full_path).to_ascii_lowercase()
}

/// Canonical ASCII-lowercase lookup key for cached interactive actor [`Provider`]s.
fn canonical_actor_key(actor_key: &str) -> String {
    actor_key.trim().to_ascii_lowercase()
}

/// Classifies a `register_mission` error string into a bounded [`MissionBridgeSkipReason`] bucket.
fn classify_register_error(reason: &str) -> MissionBridgeSkipReason {
    let lower = reason.to_ascii_lowercase();
    if lower.contains("registry cap") {
        MissionBridgeSkipReason::RegistryCapReached
    } else if lower.contains("not found")
        || lower.contains("no such")
        || lower.contains("missing")
        || lower.contains("not loaded")
        || lower.contains("unknown package")
        || lower.contains("cannot find")
    {
        MissionBridgeSkipReason::PackageOrExportMissing
    } else {
        MissionBridgeSkipReason::DecodeOrInitFailed
    }
}

/// Returns `true` if a `CampaignSaveState` mission identifier (canonical host ID or cooked path)
/// matches a registered [`WorldMissionBridge`] entry (`UNVERIFIED` First-Hour mission mapping).
fn campaign_mission_matches_bridge_entry(
    save_id: &str,
    key: &str,
    export_path: &str,
    system_name: &str,
    system_path: &str,
) -> bool {
    let trimmed = save_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    let leaf = export_path.rsplit('.').next().unwrap_or(export_path);
    let matches_token = |tok: &str| -> bool {
        key.eq_ignore_ascii_case(tok)
            || export_path.eq_ignore_ascii_case(tok)
            || system_name.eq_ignore_ascii_case(tok)
            || system_path.eq_ignore_ascii_case(tok)
            || leaf.eq_ignore_ascii_case(tok)
    };
    if matches_token(trimmed) {
        return true;
    }
    let aliases: &[&str] = match trimmed.to_ascii_lowercase().as_str() {
        "my_first_gun" => &[
            "M_Ep1_Champion",
            "GD_Episode01.M_Ep1_Champion",
            "My First Gun",
        ],
        "blindsided" => &[
            "M_Ep2_Henchman",
            "GD_Episode02.M_Ep2_Henchman",
            "Blindsided",
        ],
        "cleaning_up_the_berg" => &[
            "M_Ep2a_MoreGuns",
            "GD_Episode02.M_Ep2a_MoreGuns",
            "Cleaning Up the Berg",
        ],
        "best_minion_ever" => &[
            "M_Ep2c_Henchman",
            "GD_Episode02.M_Ep2c_Henchman",
            "Best Minion Ever",
        ],
        "road_to_sanctuary" => &[
            "M_Ep3_RoadToSanctuary",
            "GD_Episode03.M_Ep3_RoadToSanctuary",
            "The Road to Sanctuary",
        ],
        "welcome_to_sanctuary" => &[
            "M_Ep4_WelcomeToSanctuary",
            "GD_Episode04.M_Ep4_WelcomeToSanctuary",
            "Welcome to Sanctuary",
        ],
        "plan_b" => &["M_Ep4_PlanB", "GD_Episode04.M_Ep4_PlanB", "Plan B"],
        _ => &[],
    };
    aliases.iter().any(|alias| matches_token(alias))
}

impl WorldMissionBridge {
    /// Creates an empty [`WorldMissionBridge`].
    pub fn new() -> Self {
        Self {
            missions: DetMap::new(),
            completed_missions: DetSet::new(),
            active_mission_key: None,
            adopted_script: None,
            behavior_providers: DetMap::new(),
            effect_sink: Rc::new(RefCell::new(EffectSink::default())),
            pending_events: VecDeque::new(),
            pending_effects: VecDeque::new(),
            events_pushed_total: 0,
            events_dropped_total: 0,
            effects_pushed_total: 0,
            effects_dropped_total: 0,
        }
    }

    /// Scans a single opened [`Package`] read-only for cooked `WillowGame.MissionDefinition` exports and
    /// map-sublevel `MissionDefinition` imports (bounded by [`MAX_DISCOVERED_MISSIONS`], panic-free).
    pub fn discover_mission_definitions_in_package(pkg: &Package) -> Vec<DiscoveredMissionAsset> {
        let mut out = Vec::new();
        let mut class_cache: DetMap<i32, Option<String>> = DetMap::new();
        let mut seen: DetSet<String> = DetSet::new();

        // 1. Direct MissionDefinition exports (e.g. Startup.upk or synthetic self-contained packages).
        for (i, entry) in pkg.exports.iter().enumerate() {
            if out.len() >= MAX_DISCOVERED_MISSIONS {
                break;
            }
            if entry.class == 0 {
                continue;
            }
            let Ok(export_index) = i32::try_from(i + 1) else {
                break;
            };
            let class_path = class_cache
                .entry(entry.class)
                .or_insert_with(|| pkg.path_of(entry.class).ok());
            let is_mission = class_path
                .as_deref()
                .is_some_and(|c| c == MISSION_CLASS || c.ends_with(".MissionDefinition"));
            if !is_mission {
                continue;
            }
            let Ok(export_path) = pkg.path_of(export_index) else {
                continue;
            };
            if export_path.is_empty() {
                continue;
            }
            let full_path = format!("{}.{export_path}", pkg.name);
            let candidate = DiscoveredMissionAsset {
                package: pkg.name.clone(),
                export_path,
                full_path,
                export_index,
                is_import: false,
            };
            if seen.insert(canonical_mission_dedup_key(&candidate)) {
                out.push(candidate);
            }
        }

        // 2. Imported MissionDefinition references (how cooked BL2 map sublevels like Glacial_Dynamic.upk
        //    reference missions whose bodies are cooked in Startup.upk).
        for (i, entry) in pkg.imports.iter().enumerate() {
            if out.len() >= MAX_DISCOVERED_MISSIONS {
                break;
            }
            let is_mission = entry.class_name == "MissionDefinition"
                && (entry.class_package.is_empty() || entry.class_package == "WillowGame");
            if !is_mission {
                continue;
            }
            let Ok(pos) = i32::try_from(i + 1) else {
                break;
            };
            let import_index = -pos;
            let Ok(import_path) = pkg.path_of(import_index) else {
                continue;
            };
            if import_path.is_empty() {
                continue;
            }
            let candidate = DiscoveredMissionAsset {
                package: pkg.name.clone(),
                export_path: import_path.clone(),
                full_path: import_path,
                export_index: import_index,
                is_import: true,
            };
            if seen.insert(canonical_mission_dedup_key(&candidate)) {
                out.push(candidate);
            }
        }
        out
    }

    /// Scans every opened level/sublevel package in `packages` read-only for cooked
    /// `WillowGame.MissionDefinition` exports and map-sublevel imports (deterministic level load order,
    /// deduplicating `Startup.<path>` vs `<path>` and never re-scanning packages already visited in
    /// `level_names()`, bounded, panic-free).
    pub fn discover_mission_definitions(packages: &LoadedLevelPackages) -> Vec<DiscoveredMissionAsset> {
        let mut out = Vec::new();
        let mut seen: DetSet<String> = DetSet::new();
        let mut visited_ptrs: DetSet<usize> = DetSet::new();
        for level_name in packages.level_names() {
            if out.len() >= MAX_DISCOVERED_MISSIONS {
                break;
            }
            let Some(pkg) = packages.sublevel_package(level_name) else {
                continue;
            };
            if !visited_ptrs.insert(Arc::as_ptr(&pkg) as usize) {
                continue;
            }
            for asset in Self::discover_mission_definitions_in_package(&pkg) {
                if out.len() >= MAX_DISCOVERED_MISSIONS {
                    break;
                }
                if seen.insert(canonical_mission_dedup_key(&asset)) {
                    out.push(asset);
                }
            }
        }
        // Also scan any open packages keyed in `open_packages()` not already visited via `level_names()`.
        for pkg in packages.open_packages().values() {
            if out.len() >= MAX_DISCOVERED_MISSIONS {
                break;
            }
            if !visited_ptrs.insert(Arc::as_ptr(pkg) as usize) {
                continue;
            }
            for asset in Self::discover_mission_definitions_in_package(pkg) {
                if out.len() >= MAX_DISCOVERED_MISSIONS {
                    break;
                }
                if seen.insert(canonical_mission_dedup_key(&asset)) {
                    out.push(asset);
                }
            }
        }
        out
    }

    /// Registers one cooked `MissionDefinition` (`package`, `export_path`) onto this bridge via
    /// [`MissionSystem::new`]. Returns its canonical lookup key (`"<package>.<export_path>"`).
    pub fn register_mission(
        &mut self,
        vm: &mut Vm,
        package: &PackageName,
        export_path: &str,
    ) -> Result<String, String> {
        let key = format!("{}.{export_path}", package.as_str());
        if let Some(existing) = self.find_mission_key(&key) {
            return Ok(existing);
        }
        if self.missions.len() >= MAX_REGISTERED_MISSIONS {
            return Err(format!(
                "mission registry cap ({MAX_REGISTERED_MISSIONS}) reached while registering {key}"
            ));
        }
        let system = MissionSystem::new(vm, package, export_path).map_err(|e| e.to_string())?;
        let mission_name = if system.name().is_empty() {
            export_path.to_string()
        } else {
            system.name().to_string()
        };
        let entry = MissionEntry {
            key: key.clone(),
            export_path: export_path.to_string(),
            system,
        };
        self.missions.insert(key.clone(), entry);
        self.push_event(MissionBridgeEvent::MissionRegistered {
            mission_path: key.clone(),
            mission_name,
        });
        Ok(key)
    }

    /// Discovers all `MissionDefinition` exports and imports across `packages` and registers every decodable
    /// new one (bounded by [`MAX_REGISTERED_MISSIONS`], panic-free, never double-counting already-registered
    /// missions in [`MissionDiscoveryReport::registered`]).
    pub fn register_from_loaded_packages(
        &mut self,
        vm: &mut Vm,
        packages: &LoadedLevelPackages,
    ) -> MissionDiscoveryReport {
        let discovered = Self::discover_mission_definitions(packages);
        self.register_discovered_assets(vm, &discovered)
    }

    /// Registers a slice of [`DiscoveredMissionAsset`]s onto this bridge, aggregating every skipped asset
    /// into exact per-reason counts in [`MissionDiscoveryReport::skipped_by_reason`] while bounding the
    /// detailed [`MissionDiscoveryReport::skipped`] sample list by [`MAX_SKIPPED_SAMPLES`].
    pub fn register_discovered_assets(
        &mut self,
        vm: &mut Vm,
        discovered: &[DiscoveredMissionAsset],
    ) -> MissionDiscoveryReport {
        let mut report = MissionDiscoveryReport {
            discovered: discovered.to_vec(),
            registered: 0,
            skipped: Vec::new(),
            skipped_by_reason: BTreeMap::new(),
        };
        for asset in discovered {
            let owner_pkg_str = if asset.is_import {
                "Startup"
            } else {
                asset.package.as_str()
            };
            let clean_export_path = if asset.is_import {
                strip_startup_prefix(&asset.export_path)
            } else {
                asset.export_path.as_str()
            };
            let candidate_key = format!("{owner_pkg_str}.{clean_export_path}");
            if self.find_mission_key(&candidate_key).is_some()
                || self.find_mission_key(clean_export_path).is_some()
            {
                continue;
            }
            if self.missions.len() >= MAX_REGISTERED_MISSIONS {
                report.record_skip(
                    MissionBridgeSkipReason::RegistryCapReached,
                    asset.full_path.clone(),
                    format!("mission registry cap ({MAX_REGISTERED_MISSIONS}) reached"),
                );
                continue;
            }
            let Ok(pkg_name) = PackageName::parse(owner_pkg_str) else {
                report.record_skip(
                    MissionBridgeSkipReason::InvalidPackageName,
                    asset.full_path.clone(),
                    format!("invalid package name {owner_pkg_str}"),
                );
                continue;
            };
            let before = self.missions.len();
            match self.register_mission(vm, &pkg_name, clean_export_path) {
                Ok(_) => {
                    if self.missions.len() > before {
                        report.registered += 1;
                    }
                }
                Err(reason) => {
                    let kind = classify_register_error(&reason);
                    report.record_skip(kind, asset.full_path.clone(), reason);
                }
            }
        }
        report
    }

    /// Adopts [`MissionScript`] onto a live `ParityMode::Off` [`World`] (with `WorldInfo`/`GRI`/`MissionTracker`,
    /// local player, and globals already brought up) for a registered mission.
    pub fn attach_mission_script(&mut self, world: &mut World, mission_key: &str) -> Result<(), String> {
        let key = self
            .find_mission_key(mission_key)
            .ok_or_else(|| format!("mission not registered: {mission_key}"))?;
        let system = self
            .missions
            .get(&key)
            .map(|e| e.system.clone())
            .ok_or_else(|| format!("mission not registered: {mission_key}"))?;
        let script = MissionScript::adopt(world, &system).map_err(|e| e.to_string())?;
        self.adopted_script = Some((key, script));
        Ok(())
    }

    /// Returns the attached [`MissionScript`], if [`Self::attach_mission_script`] has been called.
    pub fn adopted_script(&self) -> Option<&MissionScript> {
        self.adopted_script.as_ref().map(|(_, s)| s)
    }

    /// Starts (accepts) a registered mission via [`MissionSystem::accept`], emitting structured
    /// [`MissionBridgeEvent`]s for status changes, initial objective set activation, and mission provider effects.
    pub fn start_mission(&mut self, vm: &mut Vm, mission_key: &str) -> Result<bool, String> {
        let key = self
            .find_mission_key(mission_key)
            .ok_or_else(|| format!("mission not registered: {mission_key}"))?;
        let (system, mission_name) = self
            .missions
            .get(&key)
            .map(|e| {
                let name = if e.system.name().is_empty() {
                    e.export_path.clone()
                } else {
                    e.system.name().to_string()
                };
                (e.system.clone(), name)
            })
            .ok_or_else(|| format!("mission not registered: {mission_key}"))?;
        let accepted = system
            .accept(vm, &self.completed_missions)
            .map_err(|e| e.to_string())?;
        let effects = system.drain();
        self.ingest_mission_effects(&key, &mission_name, &system, effects);
        if accepted {
            self.active_mission_key = Some(key);
        }
        Ok(accepted)
    }

    /// Increments (or sets bit `bit` on a bit-mask) objective `objective_name_or_path` for `mission_key`,
    /// emitting structured [`MissionBridgeEvent`]s (`ObjectiveUpdated`, `ObjectiveCompleted`,
    /// `ObjectiveSetActivated`, `MissionReadyToTurnIn`, etc.).
    pub fn update_objective(
        &mut self,
        vm: &mut Vm,
        mission_key: &str,
        objective_name_or_path: &str,
        bit: i32,
    ) -> Result<bool, String> {
        let key = self
            .find_mission_key(mission_key)
            .ok_or_else(|| format!("mission not registered: {mission_key}"))?;
        let (system, mission_name) = self
            .missions
            .get(&key)
            .map(|e| {
                let name = if e.system.name().is_empty() {
                    e.export_path.clone()
                } else {
                    e.system.name().to_string()
                };
                (e.system.clone(), name)
            })
            .ok_or_else(|| format!("mission not registered: {mission_key}"))?;
        let mut applied = system
            .update_objective(vm, objective_name_or_path, bit)
            .map_err(|e| e.to_string())?;
        if !applied && objective_name_or_path.contains('.') {
            applied = system
                .update_objective_by_path(vm, objective_name_or_path, bit)
                .map_err(|e| e.to_string())?;
        }
        let effects = system.drain();
        self.ingest_mission_effects(&key, &mission_name, &system, effects);
        Ok(applied)
    }

    /// Turns in and completes a mission that is currently [`Status::ReadyToTurnIn`], recording it in the
    /// completed set for downstream dependency checks and emitting [`MissionBridgeEvent::MissionCompleted`].
    pub fn complete_mission(&mut self, vm: &mut Vm, mission_key: &str) -> Result<bool, String> {
        let key = self
            .find_mission_key(mission_key)
            .ok_or_else(|| format!("mission not registered: {mission_key}"))?;
        let (system, mission_name, export_path) = self
            .missions
            .get(&key)
            .map(|e| {
                let name = if e.system.name().is_empty() {
                    e.export_path.clone()
                } else {
                    e.system.name().to_string()
                };
                (e.system.clone(), name, e.export_path.clone())
            })
            .ok_or_else(|| format!("mission not registered: {mission_key}"))?;
        let completed = system.turn_in_mission(vm).map_err(|e| e.to_string())?;
        let effects = system.drain();
        self.ingest_mission_effects(&key, &mission_name, &system, effects);
        if completed {
            self.completed_missions.insert(key.clone());
            self.completed_missions.insert(export_path);
            if !system.path().is_empty() {
                self.completed_missions.insert(system.path().to_string());
            }
            if self.active_mission_key.as_deref() == Some(key.as_str()) {
                self.active_mission_key = self
                    .missions
                    .values()
                    .find(|e| matches!(e.system.status(), Status::Active | Status::ReadyToTurnIn))
                    .map(|e| e.key.clone());
            }
        }
        Ok(completed)
    }

    /// Advances all active mission trackers and cached interactive behavior providers by `dt` seconds.
    pub fn tick(&mut self, vm: &mut Vm, dt: f32) -> Result<(), String> {
        if !(dt.is_finite() && dt >= 0.0) {
            return Err(format!("WorldMissionBridge::tick: dt must be finite and non-negative, got {dt}"));
        }
        let dt_f64 = f64::from(dt);
        let active_entries: Vec<(String, String, MissionSystem)> = self
            .missions
            .values()
            .filter(|e| matches!(e.system.status(), Status::Active | Status::ReadyToTurnIn))
            .map(|e| {
                let name = if e.system.name().is_empty() {
                    e.export_path.clone()
                } else {
                    e.system.name().to_string()
                };
                (e.key.clone(), name, e.system.clone())
            })
            .collect();
        for (key, name, system) in active_entries {
            system.tick(vm, dt_f64).map_err(|e| e.to_string())?;
            let effects = system.drain();
            self.ingest_mission_effects(&key, &name, &system, effects);
        }
        let provider_keys: Vec<String> = self.behavior_providers.keys().cloned().collect();
        for key in provider_keys {
            if let Some(provider) = self.behavior_providers.get_mut(&key)
                && let Err(e) = provider.tick(vm, dt_f64)
            {
                let _ = self.drain_sink();
                return Err(e.to_string());
            }
        }
        let (captured, sink_dropped) = self.drain_sink();
        self.effects_dropped_total = self.effects_dropped_total.saturating_add(sink_dropped);
        for eff in captured {
            self.push_effect(eff);
        }
        Ok(())
    }

    /// Registers (or retrieves) a cooked `BehaviorProviderDefinition` for interactive actor `actor_key`
    /// (cached ASCII case-insensitively), binding live host effect-capture handlers for
    /// `Behavior_ChangeInstanceDataSwitch`, `Behavior_TriggerKismetEvent` / `Behavior_MissionRemoteEvent`,
    /// audio/VFX/dialog/objective behaviors, and running [`Provider::register_consumer`] so `bEnabledOnSpawn`
    /// sequences are active.
    pub fn register_behavior_provider(
        &mut self,
        vm: &mut Vm,
        actor_key: &str,
        provider_def: ObjRef,
    ) -> Result<(), String> {
        let display_key = actor_key.trim();
        let cache_key = canonical_actor_key(display_key);
        if cache_key.is_empty() {
            return Err("actor_key must not be empty".to_string());
        }
        if self.behavior_providers.contains_key(&cache_key) {
            return Ok(());
        }
        if self.behavior_providers.len() >= MAX_BEHAVIOR_PROVIDERS {
            return Err(format!(
                "behavior provider cache cap ({MAX_BEHAVIOR_PROVIDERS}) reached while registering {display_key}"
            ));
        }
        let mut provider = Provider::new(vm, provider_def).map_err(|e| e.to_string())?;
        bind_interactive_effect_handlers(&mut provider, display_key, Rc::clone(&self.effect_sink));
        let _ = self.drain_sink();
        if let Err(e) = provider.register_consumer(vm) {
            let _ = self.drain_sink();
            return Err(e.to_string());
        }
        // Drain any spawn-time effects into pending_effects.
        let (spawn_effects, sink_dropped) = self.drain_sink();
        self.effects_dropped_total = self.effects_dropped_total.saturating_add(sink_dropped);
        for eff in spawn_effects {
            self.push_effect(eff);
        }
        self.behavior_providers.insert(cache_key, provider);
        Ok(())
    }

    /// Returns `true` when `actor_key` already has a cached interactive [`Provider`] (ASCII case-insensitive).
    pub fn has_behavior_provider(&self, actor_key: &str) -> bool {
        let cache_key = canonical_actor_key(actor_key);
        !cache_key.is_empty() && self.behavior_providers.contains_key(&cache_key)
    }

    /// Number of cached interactive actor [`Provider`]s currently registered.
    pub fn behavior_provider_count(&self) -> usize {
        self.behavior_providers.len()
    }

    /// Evaluates an interactive actor's `BehaviorProviderDefinition` use sequence (`WillowInteractiveObject`
    /// `"OnUsedBy"` / `"UsedBy"`), returning all bounded [`BehaviorDispatchEffect`]s produced by that use.
    pub fn evaluate_interactive_use(
        &mut self,
        vm: &mut Vm,
        actor_key: &str,
        provider_def: ObjRef,
        user: Option<ObjRef>,
    ) -> Result<Vec<BehaviorDispatchEffect>, String> {
        self.register_behavior_provider(vm, actor_key, provider_def)?;
        self.evaluate_registered_interactive_use(vm, actor_key, user)
    }

    /// Evaluates `"OnUsedBy"` / `"UsedBy"` on an interactive actor whose [`Provider`] is already cached in
    /// this bridge (ASCII case-insensitive).
    pub fn evaluate_registered_interactive_use(
        &mut self,
        vm: &mut Vm,
        actor_key: &str,
        user: Option<ObjRef>,
    ) -> Result<Vec<BehaviorDispatchEffect>, String> {
        let cache_key = canonical_actor_key(actor_key);
        let event_name = {
            let provider = self
                .behavior_providers
                .get(&cache_key)
                .ok_or_else(|| format!("behavior provider not registered for {}", actor_key.trim()))?;
            if provider.has_event("OnUsedBy") {
                "OnUsedBy"
            } else if provider.has_event("UsedBy") {
                "UsedBy"
            } else {
                "OnUsedBy"
            }
        };
        let payload = match user {
            Some(u) => vec![PayloadElement::object(Some(u))],
            None => Vec::new(),
        };
        self.fire_behavior_event(vm, actor_key, event_name, &payload)
    }

    /// Fires a named event on a registered actor's [`Provider`] (ASCII case-insensitive lookup) and returns all
    /// bounded [`BehaviorDispatchEffect`]s produced by that dispatch (also mirroring them into the bridge's
    /// drainable effect queue).
    pub fn fire_behavior_event(
        &mut self,
        vm: &mut Vm,
        actor_key: &str,
        event_name: &str,
        payload: &[PayloadElement],
    ) -> Result<Vec<BehaviorDispatchEffect>, String> {
        let cache_key = canonical_actor_key(actor_key);
        let _ = self.drain_sink();
        let provider = self
            .behavior_providers
            .get_mut(&cache_key)
            .ok_or_else(|| format!("behavior provider not registered for {}", actor_key.trim()))?;
        let typed_payload = if payload.is_empty() { None } else { Some(payload) };
        if let Err(e) = provider.fire_event_with(vm, event_name, &DetMap::new(), -1, typed_payload) {
            let _ = self.drain_sink();
            return Err(e.to_string());
        }
        let (produced, sink_dropped) = self.drain_sink();
        self.effects_dropped_total = self.effects_dropped_total.saturating_add(sink_dropped);
        for eff in &produced {
            self.push_effect(eff.clone());
        }
        Ok(produced)
    }

    /// Returns a snapshot of the currently active/tracked mission and its active objectives, if any.
    pub fn active_mission_snapshot(&self) -> Option<ActiveMissionSnapshot> {
        if let Some(key) = &self.active_mission_key
            && let Some(entry) = self.missions.get(key)
        {
            return Some(snapshot_of(entry));
        }
        self.missions
            .values()
            .find(|e| matches!(e.system.status(), Status::Active | Status::ReadyToTurnIn))
            .map(snapshot_of)
    }

    /// Returns snapshots for all currently active or ready-to-turn-in missions in deterministic order
    /// (putting the tracked `active_mission_key` first when active/ready, bounded by
    /// [`MAX_REGISTERED_MISSIONS`]).
    pub fn active_mission_snapshots(&self) -> Vec<ActiveMissionSnapshot> {
        let mut out = Vec::new();
        if let Some(key) = &self.active_mission_key
            && let Some(entry) = self.missions.get(key)
            && matches!(entry.system.status(), Status::Active | Status::ReadyToTurnIn)
        {
            out.push(snapshot_of(entry));
        }
        for (key, entry) in &self.missions {
            if out.len() >= MAX_REGISTERED_MISSIONS {
                break;
            }
            if self.active_mission_key.as_deref() == Some(key.as_str()) {
                continue;
            }
            if matches!(entry.system.status(), Status::Active | Status::ReadyToTurnIn) {
                out.push(snapshot_of(entry));
            }
        }
        out
    }

    /// Returns a snapshot of one registered mission by key, export path, or leaf suffix (case-insensitive).
    pub fn mission_snapshot(&self, mission_key: &str) -> Option<ActiveMissionSnapshot> {
        let key = self.find_mission_key(mission_key)?;
        self.missions.get(&key).map(snapshot_of)
    }

    /// All registered mission keys in deterministic order.
    pub fn registered_missions(&self) -> Vec<String> {
        self.missions.keys().cloned().collect()
    }

    /// Drains all buffered [`MissionBridgeEvent`]s in FIFO order.
    pub fn drain_events(&mut self) -> Vec<MissionBridgeEvent> {
        self.pending_events.drain(..).collect()
    }

    /// Drains all buffered [`BehaviorDispatchEffect`]s in FIFO order.
    pub fn drain_effects(&mut self) -> Vec<BehaviorDispatchEffect> {
        self.pending_effects.drain(..).collect()
    }

    /// Read-only view of buffered [`MissionBridgeEvent`]s since the last drain.
    pub fn pending_events(&self) -> &VecDeque<MissionBridgeEvent> {
        &self.pending_events
    }

    /// Read-only view of buffered [`BehaviorDispatchEffect`]s since the last drain.
    pub fn pending_effects(&self) -> &VecDeque<BehaviorDispatchEffect> {
        &self.pending_effects
    }

    /// Monotonic count of [`MissionBridgeEvent`]s pushed onto this bridge (safe across ring-buffer wraps).
    pub fn events_pushed_total(&self) -> u64 {
        self.events_pushed_total
    }

    /// Monotonic count of [`MissionBridgeEvent`]s evicted because `pending_events` reached
    /// [`MAX_BRIDGE_EVENTS`] (`UNVERIFIED` host drop counter).
    pub fn events_dropped_total(&self) -> u64 {
        self.events_dropped_total
    }

    /// Monotonic count of [`BehaviorDispatchEffect`]s pushed onto this bridge (safe across ring-buffer wraps).
    pub fn effects_pushed_total(&self) -> u64 {
        self.effects_pushed_total
    }

    /// Monotonic count of [`BehaviorDispatchEffect`]s evicted because either `pending_effects` or the
    /// per-dispatch behavior sink reached [`MAX_BEHAVIOR_EFFECTS`] (`UNVERIFIED` host drop counter).
    pub fn effects_dropped_total(&self) -> u64 {
        self.effects_dropped_total
    }

    /// Snapshot of current queue occupancy and monotonic push/drop totals (`UNVERIFIED` host telemetry).
    pub fn queue_stats(&self) -> MissionBridgeQueueStats {
        MissionBridgeQueueStats {
            pending_events: self.pending_events.len(),
            pending_effects: self.pending_effects.len(),
            events_pushed_total: self.events_pushed_total,
            events_dropped_total: self.events_dropped_total,
            effects_pushed_total: self.effects_pushed_total,
            effects_dropped_total: self.effects_dropped_total,
        }
    }

    /// Clears buffered event/effect queues without discarding registered missions or drop counters
    /// (`UNVERIFIED` host helper).
    pub fn clear_pending_queues(&mut self) {
        self.pending_events.clear();
        self.pending_effects.clear();
        let _ = self.drain_sink();
    }

    /// Returns the set of completed mission keys/paths currently recorded in the bridge.
    pub fn completed_missions(&self) -> &DetSet<String> {
        &self.completed_missions
    }

    /// Looks up the current [`Status`] of a registered mission by key, export path, mission name,
    /// or leaf name (`UNVERIFIED` host query helper).
    pub fn mission_status_for_path(&self, mission_key: &str) -> Option<Status> {
        let key = self.find_mission_key(mission_key)?;
        self.missions.get(&key).map(|entry| entry.system.status())
    }

    /// Hydrates registered cooked missions in this bridge from a saved [`ow_save::CampaignSaveState`]
    /// BEFORE the first `KismetRuntime::tick()`, setting `Complete` / `Active` / `ReadyToTurnIn` /
    /// `Failed` statuses and objective progress counts cleanly (`UNVERIFIED` host save hydration).
    ///
    /// Returns the number of registered missions whose state was hydrated.
    pub fn hydrate_from_campaign_save(
        &mut self,
        campaign: &ow_save::CampaignSaveState,
    ) -> usize {
        if campaign.is_default_empty() || self.missions.is_empty() {
            return 0;
        }
        let mut derived_records: DetMap<String, ow_save::MissionSaveRecord> =
            campaign.mission_progress.clone();

        // Synthesize monotonic completion/active records from canonical story flags when a save
        // carries flags ahead of explicit `mission_progress` entries (`UNVERIFIED`).
        let ensure_min_status = |map: &mut DetMap<String, ow_save::MissionSaveRecord>,
                                 mission_id: &str,
                                 min_status: ow_save::MissionSaveStatus| {
            let entry = map.entry(mission_id.to_string()).or_default();
            let rank = |s: ow_save::MissionSaveStatus| -> u8 {
                match s {
                    ow_save::MissionSaveStatus::NotStarted => 0,
                    ow_save::MissionSaveStatus::Active => 1,
                    ow_save::MissionSaveStatus::ReadyToTurnIn => 2,
                    ow_save::MissionSaveStatus::Completed => 3,
                    ow_save::MissionSaveStatus::Failed => 4,
                }
            };
            if rank(min_status) > rank(entry.status) {
                entry.status = min_status;
            }
        };

        let got_gun = campaign.has_story_flag("got_first_gun")
            || campaign.has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED);
        let eye_returned = campaign.has_story_flag(ow_save::campaign::FLAG_CLAPTRAP_EYE_RETURNED)
            || campaign.has_story_flag("glacial_exit_unlocked");
        let berg_cleared = campaign.has_story_flag("liars_berg_cleared")
            || campaign.has_story_flag(ow_save::campaign::FLAG_LIARS_BERG_POWER_ON)
            || campaign.has_story_flag("hammerlock_met");
        let flynt_done = campaign.is_boss_defeated("captain_flynt")
            || campaign.has_story_flag(ow_save::campaign::FLAG_CAPTAIN_FLYNT_DEFEATED)
            || campaign.has_story_flag("captain_flynt_defeated")
            || campaign.has_story_flag("southern_shelf_exit_unlocked");
        let gate_powered = campaign.has_story_flag(ow_save::campaign::FLAG_SANCTUARY_GATE_POWERED)
            || campaign.has_story_flag(ow_save::campaign::FLAG_SANCTUARY_POWER_CORE_INSTALLED)
            || campaign.has_story_flag(ow_save::campaign::FLAG_ICE_SANCTUARY_GATE_UNLOCKED);

        if got_gun || eye_returned {
            ensure_min_status(
                &mut derived_records,
                "my_first_gun",
                ow_save::MissionSaveStatus::Completed,
            );
            ensure_min_status(
                &mut derived_records,
                "blindsided",
                if eye_returned {
                    ow_save::MissionSaveStatus::Completed
                } else {
                    ow_save::MissionSaveStatus::Active
                },
            );
        }
        if berg_cleared {
            ensure_min_status(
                &mut derived_records,
                "cleaning_up_the_berg",
                ow_save::MissionSaveStatus::Completed,
            );
            ensure_min_status(
                &mut derived_records,
                "best_minion_ever",
                if flynt_done {
                    ow_save::MissionSaveStatus::Completed
                } else {
                    ow_save::MissionSaveStatus::Active
                },
            );
        } else if flynt_done {
            ensure_min_status(
                &mut derived_records,
                "best_minion_ever",
                ow_save::MissionSaveStatus::Completed,
            );
        }
        if gate_powered {
            ensure_min_status(
                &mut derived_records,
                "road_to_sanctuary",
                ow_save::MissionSaveStatus::Completed,
            );
        }

        let active_mission_hint = campaign.active_mission_id.as_deref().map(str::trim);
        let mut hydrated = 0usize;

        for (key, entry) in &self.missions {
            let matched = derived_records.iter().find(|(save_id, _)| {
                campaign_mission_matches_bridge_entry(
                    save_id,
                    key,
                    &entry.export_path,
                    entry.system.name(),
                    entry.system.path(),
                )
            });
            let Some((matched_id, rec)) = matched else {
                continue;
            };
            let target_status = match rec.status {
                ow_save::MissionSaveStatus::NotStarted => Status::NotStarted,
                ow_save::MissionSaveStatus::Active => Status::Active,
                ow_save::MissionSaveStatus::ReadyToTurnIn => Status::ReadyToTurnIn,
                ow_save::MissionSaveStatus::Completed => Status::Complete,
                ow_save::MissionSaveStatus::Failed => Status::Failed,
            };
            if target_status == Status::NotStarted
                && rec.completed_objectives.is_empty()
                && rec.objective_counts.is_empty()
            {
                continue;
            }
            let mut state_text = format!("status={}\nactive=\n", target_status.index());
            for obj in &rec.completed_objectives {
                let clean = obj.trim();
                if !clean.is_empty() && !clean.contains('\n') && !clean.contains('=') {
                    state_text.push_str("objective=");
                    state_text.push_str(clean);
                    state_text.push('\n');
                }
            }
            for (obj, &count) in &rec.objective_counts {
                let clean = obj.trim();
                if !clean.is_empty()
                    && !clean.contains('\n')
                    && !clean.contains('=')
                    && !clean.contains(':')
                {
                    let clamped = i32::try_from(count).unwrap_or(i32::MAX);
                    state_text.push_str(&format!("progress={clean}:{clamped}\n"));
                }
            }
            if entry.system.load_state(&state_text) {
                hydrated += 1;
                if target_status == Status::Complete {
                    self.completed_missions.insert(key.clone());
                    self.completed_missions.insert(entry.export_path.clone());
                    if !entry.system.path().is_empty() {
                        self.completed_missions.insert(entry.system.path().to_string());
                    }
                } else if matches!(target_status, Status::Active | Status::ReadyToTurnIn) {
                    let is_hinted = active_mission_hint.is_some_and(|h| {
                        h.eq_ignore_ascii_case(matched_id)
                            || campaign_mission_matches_bridge_entry(
                                h,
                                key,
                                &entry.export_path,
                                entry.system.name(),
                                entry.system.path(),
                            )
                    });
                    if is_hinted || self.active_mission_key.is_none() {
                        self.active_mission_key = Some(key.clone());
                    }
                }
            }
        }
        hydrated
    }

    /// Resets all mission registrations, cached behavior providers, buffered queues, and telemetry counters
    /// for a clean map reload or travel (`UNVERIFIED` host helper).
    pub fn reset_runtime_state(&mut self) {
        self.missions.clear();
        self.completed_missions.clear();
        self.active_mission_key = None;
        self.adopted_script = None;
        self.behavior_providers.clear();
        let _ = self.drain_sink();
        self.pending_events.clear();
        self.pending_effects.clear();
        self.events_pushed_total = 0;
        self.events_dropped_total = 0;
        self.effects_pushed_total = 0;
        self.effects_dropped_total = 0;
    }

    fn find_mission_key(&self, needle: &str) -> Option<String> {
        let trimmed = needle.trim();
        if trimmed.is_empty() {
            return None;
        }
        if self.missions.contains_key(trimmed) {
            return Some(trimmed.to_string());
        }
        let lower = trimmed.to_ascii_lowercase();
        for (key, entry) in &self.missions {
            if key.eq_ignore_ascii_case(trimmed)
                || entry.export_path.eq_ignore_ascii_case(trimmed)
                || entry.system.name().eq_ignore_ascii_case(trimmed)
                || entry.system.path().eq_ignore_ascii_case(trimmed)
            {
                return Some(key.clone());
            }
            let leaf = entry.export_path.rsplit('.').next().unwrap_or(&entry.export_path);
            if leaf.eq_ignore_ascii_case(&lower) {
                return Some(key.clone());
            }
        }
        None
    }

    fn push_event(&mut self, event: MissionBridgeEvent) {
        if self.pending_events.len() >= MAX_BRIDGE_EVENTS {
            self.pending_events.pop_front();
            self.events_dropped_total = self.events_dropped_total.saturating_add(1);
        }
        self.pending_events.push_back(event);
        self.events_pushed_total = self.events_pushed_total.saturating_add(1);
    }

    fn push_effect(&mut self, effect: BehaviorDispatchEffect) {
        if self.pending_effects.len() >= MAX_BEHAVIOR_EFFECTS {
            self.pending_effects.pop_front();
            self.effects_dropped_total = self.effects_dropped_total.saturating_add(1);
        }
        self.pending_effects.push_back(effect);
        self.effects_pushed_total = self.effects_pushed_total.saturating_add(1);
    }

    fn drain_sink(&self) -> (Vec<BehaviorDispatchEffect>, u64) {
        match self.effect_sink.try_borrow_mut() {
            Ok(mut guard) => {
                let effects = guard.effects.drain(..).collect();
                let dropped = std::mem::take(&mut guard.dropped);
                (effects, dropped)
            }
            Err(_) => (Vec::new(), 0),
        }
    }

    fn ingest_mission_effects(
        &mut self,
        mission_path: &str,
        mission_name: &str,
        system: &MissionSystem,
        effects: Vec<Effect>,
    ) {
        let lines = system.tracker_lines();
        for eff in effects {
            match eff.kind {
                EffectKind::StatusChanged => match eff.a.as_str() {
                    "Active" => self.push_event(MissionBridgeEvent::MissionStarted {
                        mission_path: mission_path.to_string(),
                        mission_name: mission_name.to_string(),
                    }),
                    "ReadyToTurnIn" => self.push_event(MissionBridgeEvent::MissionReadyToTurnIn {
                        mission_path: mission_path.to_string(),
                        mission_name: mission_name.to_string(),
                    }),
                    "Complete" => self.push_event(MissionBridgeEvent::MissionCompleted {
                        mission_path: mission_path.to_string(),
                        mission_name: mission_name.to_string(),
                    }),
                    _ => {}
                },
                EffectKind::ObjectiveSetActive => self.push_event(MissionBridgeEvent::ObjectiveSetActivated {
                    mission_path: mission_path.to_string(),
                    set_name: eff.a,
                }),
                EffectKind::ObjectiveUpdated => {
                    let progress = eff.b.parse::<i32>().unwrap_or_else(|_| system.objective_progress(&eff.a));
                    let required = lines
                        .iter()
                        .find(|l| l.name == eff.a)
                        .map_or(1, |l| l.count);
                    self.push_event(MissionBridgeEvent::ObjectiveUpdated {
                        mission_path: mission_path.to_string(),
                        objective_name: eff.a,
                        progress,
                        required,
                    });
                }
                EffectKind::ObjectiveComplete => self.push_event(MissionBridgeEvent::ObjectiveCompleted {
                    mission_path: mission_path.to_string(),
                    objective_name: eff.a,
                }),
                EffectKind::RemoteEvent => self.push_event(MissionBridgeEvent::RemoteEvent {
                    mission_path: mission_path.to_string(),
                    event_name: eff.a,
                }),
                EffectKind::Dialog => self.push_event(MissionBridgeEvent::Dialog {
                    mission_path: mission_path.to_string(),
                    tag: eff.a,
                    group: eff.b,
                    talker: eff.c,
                    detail: eff.detail,
                }),
                EffectKind::SetSequence => self.push_event(MissionBridgeEvent::SequenceStateChanged {
                    mission_path: mission_path.to_string(),
                    provider_leaf: eff.a,
                    sequence: eff.b,
                    action: eff.c,
                }),
                _ => {}
            }
        }
    }
}

fn snapshot_of(entry: &MissionEntry) -> ActiveMissionSnapshot {
    let system = &entry.system;
    let objectives = system
        .tracker_lines()
        .into_iter()
        .map(|line| {
            let progress = system.objective_progress(&line.name);
            ObjectiveProgressSnapshot {
                name: line.name,
                message: line.message,
                progress,
                required: line.count,
                complete: line.complete,
                optional: line.optional,
            }
        })
        .collect();
    ActiveMissionSnapshot {
        path: entry.key.clone(),
        name: if system.name().is_empty() {
            entry.export_path.clone()
        } else {
            system.name().to_string()
        },
        summary: system.summary().to_string(),
        description: system.description().to_string(),
        status: system.status(),
        active_set: system.active_set(),
        objectives,
        plot_critical: system.plot_critical(),
    }
}

fn push_sink_bounded(sink: &Rc<RefCell<EffectSink>>, effect: BehaviorDispatchEffect) {
    if let Ok(mut guard) = sink.try_borrow_mut() {
        if guard.effects.len() >= MAX_BEHAVIOR_EFFECTS {
            guard.effects.pop_front();
            guard.dropped = guard.dropped.saturating_add(1);
        }
        guard.effects.push_back(effect);
    }
}

fn read_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<Value> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    space.read(o, PropAddr::scalar(p)).ok().cloned()
}

fn read_text(space: &ObjectSpace, o: ObjRef, names: &[&str]) -> Option<String> {
    for &name in names {
        match read_prop(space, o, name) {
            Some(Value::Name(n)) => {
                let s = space.names.text(n);
                if !s.is_empty() && !s.eq_ignore_ascii_case("None") {
                    return Some(s.into_owned());
                }
            }
            Some(Value::Str(s)) => {
                let trimmed = s.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None") {
                    return Some(trimmed.to_string());
                }
            }
            _ => {}
        }
    }
    None
}

fn read_int(space: &ObjectSpace, o: ObjRef, names: &[&str]) -> Option<i32> {
    for &name in names {
        match read_prop(space, o, name) {
            Some(Value::Int(i)) => return Some(i),
            Some(Value::Byte(b)) => return Some(i32::from(b)),
            Some(Value::Bool(b)) => return Some(i32::from(b)),
            _ => {}
        }
    }
    None
}

fn read_obj_path(vm: &Vm, o: ObjRef, names: &[&str]) -> Option<String> {
    for &name in names {
        if let Some(Value::Object(Some(target))) = read_prop(&vm.space, o, name) {
            if let Ok(path) = stock_path(vm, target)
                && !path.is_empty()
            {
                return Some(path);
            }
            if let Ok(obj) = vm.space.heap.get(target) {
                let n = vm.space.names.text(obj.name);
                if !n.is_empty() {
                    return Some(n.into_owned());
                }
            }
        }
    }
    None
}

fn bind_interactive_effect_handlers(
    provider: &mut Provider,
    actor_key: &str,
    sink: Rc<RefCell<EffectSink>>,
) {
    // 1. Instance data switch (e.g. `WillowGame.Behavior_ChangeInstanceDataSwitch`)
    for cls in [
        "WillowGame.Behavior_ChangeInstanceDataSwitch",
        "GearboxFramework.Behavior_ChangeInstanceDataSwitch",
    ] {
        let actor = actor_key.to_string();
        let sink = Rc::clone(&sink);
        provider.handle(
            cls,
            Handler::run(move |vm: &mut Vm, p: &mut Provider, id: BehaviorId, _| {
                let obj = p.behavior(id).object;
                if let Some(switch_name) = read_text(&vm.space, obj, &["SwitchName", "VariableName"]) {
                    let new_value = read_int(&vm.space, obj, &["NewValue", "SwitchValue", "Value"]).unwrap_or(0);
                    push_sink_bounded(
                        &sink,
                        BehaviorDispatchEffect::InstanceDataSwitch {
                            actor_path: actor.clone(),
                            switch_name,
                            new_value,
                        },
                    );
                }
                Ok(Vec::new())
            }),
        );
    }

    // 2. Kismet / Mission remote event triggers
    for cls in [
        "GearboxFramework.Behavior_TriggerKismetEvent",
        "WillowGame.Behavior_TriggerKismetEvent",
        "Engine.Behavior_TriggerKismetEvent",
        "WillowGame.Behavior_MissionRemoteEvent",
    ] {
        let actor = actor_key.to_string();
        let sink = Rc::clone(&sink);
        provider.handle(
            cls,
            Handler::run(move |vm: &mut Vm, p: &mut Provider, id: BehaviorId, _| {
                let obj = p.behavior(id).object;
                if let Some(event_name) =
                    read_text(&vm.space, obj, &["EventName", "KismetEventName", "RemoteEventName"])
                {
                    push_sink_bounded(
                        &sink,
                        BehaviorDispatchEffect::KismetRemoteEvent {
                            actor_path: actor.clone(),
                            event_name,
                        },
                    );
                }
                Ok(Vec::new())
            }),
        );
    }

    // 3. Audio cue behaviors (`Behavior_PlayAkEvent`)
    for cls in [
        "GearboxFramework.Behavior_PlayAkEvent",
        "WillowGame.Behavior_PlayAkEvent",
        "Engine.Behavior_PlayAkEvent",
    ] {
        let actor = actor_key.to_string();
        let sink = Rc::clone(&sink);
        provider.handle(
            cls,
            Handler::run(move |vm: &mut Vm, p: &mut Provider, id: BehaviorId, _| {
                let obj = p.behavior(id).object;
                let event_name = read_obj_path(vm, obj, &["Event", "AkEvent", "SoundEvent"])
                    .or_else(|| read_text(&vm.space, obj, &["EventName", "AkEventName"]));
                if let Some(event_name) = event_name {
                    push_sink_bounded(
                        &sink,
                        BehaviorDispatchEffect::AudioCue {
                            actor_path: actor.clone(),
                            event_name,
                        },
                    );
                }
                Ok(Vec::new())
            }),
        );
    }

    // 4. VFX cue behaviors (`Behavior_SpawnParticleSystem` / `Behavior_PlayParticleSystem`)
    for cls in [
        "GearboxFramework.Behavior_SpawnParticleSystem",
        "WillowGame.Behavior_SpawnParticleSystem",
        "WillowGame.Behavior_PlayParticleSystem",
    ] {
        let actor = actor_key.to_string();
        let sink = Rc::clone(&sink);
        provider.handle(
            cls,
            Handler::run(move |vm: &mut Vm, p: &mut Provider, id: BehaviorId, _| {
                let obj = p.behavior(id).object;
                let template_path = read_obj_path(vm, obj, &["ParticleSystem", "Template", "ParticleSystemTemplate"])
                    .or_else(|| read_text(&vm.space, obj, &["TemplateName"]));
                if let Some(template_path) = template_path {
                    push_sink_bounded(
                        &sink,
                        BehaviorDispatchEffect::VfxCue {
                            actor_path: actor.clone(),
                            template_path,
                        },
                    );
                }
                Ok(Vec::new())
            }),
        );
    }

    // 5. Dialog event behavior
    {
        let actor = actor_key.to_string();
        let sink = Rc::clone(&sink);
        provider.handle(
            "GearboxFramework.Behavior_TriggerDialogEvent",
            Handler::run(move |vm: &mut Vm, p: &mut Provider, id: BehaviorId, _| {
                let obj = p.behavior(id).object;
                let group_path = read_obj_path(vm, obj, &["Group"]).unwrap_or_default();
                let tag_path = read_obj_path(vm, obj, &["EventTag"]).unwrap_or_default();
                if !group_path.is_empty() || !tag_path.is_empty() {
                    push_sink_bounded(
                        &sink,
                        BehaviorDispatchEffect::DialogEvent {
                            actor_path: actor.clone(),
                            group_path,
                            tag_path,
                        },
                    );
                }
                Ok(Vec::new())
            }),
        );
    }

    // 6. Mission objective update behavior
    {
        let actor = actor_key.to_string();
        let sink = Rc::clone(&sink);
        provider.handle(
            "WillowGame.Behavior_UpdateMissionObjective",
            Handler::run(move |vm: &mut Vm, p: &mut Provider, id: BehaviorId, _| {
                let obj = p.behavior(id).object;
                let objective_path = read_obj_path(vm, obj, &["MissionObjective"])
                    .or_else(|| read_text(&vm.space, obj, &["ObjectiveName"]));
                if let Some(objective_path) = objective_path {
                    push_sink_bounded(
                        &sink,
                        BehaviorDispatchEffect::MissionObjectiveUpdate {
                            actor_path: actor.clone(),
                            objective_path,
                        },
                    );
                }
                Ok(Vec::new())
            }),
        );
    }

    // 7. Remote behavior sequence state toggle
    {
        let actor = actor_key.to_string();
        let sink = Rc::clone(&sink);
        provider.handle(
            "GearboxFramework.Behavior_ChangeRemoteBehaviorSequenceState",
            Handler::run(move |vm: &mut Vm, p: &mut Provider, id: BehaviorId, _| {
                let obj = p.behavior(id).object;
                let provider_leaf = read_prop(&vm.space, obj, "ProviderDefinitionPathName")
                    .and_then(|v| {
                        let s = v.as_struct()?;
                        let layout = vm.space.classes.struct_layout(s.ty)?;
                        let field_id = vm.space.names.find("PathComponentNames")?;
                        let (entry, _) = layout.field(field_id)?;
                        s.fields.get(entry as usize).cloned()
                    })
                    .map(|comps| provider_path_leaf(&vm.space, Some(&comps)))
                    .unwrap_or_default();
                let sequence_name = read_text(&vm.space, obj, &["SequenceName"]).unwrap_or_default();
                let action_code = read_int(&vm.space, obj, &["Action"]).unwrap_or(1);
                let action = match action_code {
                    0 => "CHANGE_Toggle",
                    1 => "CHANGE_Enable",
                    2 => "CHANGE_Disable",
                    _ => "CHANGE_Unknown",
                }
                .to_string();
                push_sink_bounded(
                    &sink,
                    BehaviorDispatchEffect::RemoteSequenceState {
                        actor_path: actor.clone(),
                        provider_leaf,
                        sequence_name,
                        action,
                    },
                );
                Ok(Vec::new())
            }),
        );
    }
}

/// VM service wrapper holding a shared [`WorldMissionBridge`] handle on a live [`World`].
#[derive(Clone)]
pub struct WorldMissionBridgeService {
    bridge: Rc<RefCell<WorldMissionBridge>>,
}

/// Installs (or replaces) a [`WorldMissionBridge`] on `world`'s VM so live gameplay and Kismet/mission
/// callers can share one mission & behavior bridge (`ParityMode::Off` only; no-op in `ParityMode::Reference`).
pub fn install_world_mission_bridge(
    world: &mut World,
    bridge: Rc<RefCell<WorldMissionBridge>>,
) -> Result<(), String> {
    if world.vm.parity != ow_core::ParityMode::Off {
        return Ok(());
    }
    if let Some(svc) = world.vm.service::<WorldMissionBridgeService>() {
        let mut guard = svc
            .try_borrow_mut()
            .map_err(|_| "WorldMissionBridgeService is currently borrowed".to_string())?;
        guard.bridge = bridge;
        return Ok(());
    }
    world
        .vm
        .add_service(WorldMissionBridgeService { bridge })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Returns the installed [`WorldMissionBridge`] handle on `vm`, if any (always `None` in `ParityMode::Reference`).
pub fn world_mission_bridge(vm: &Vm) -> Option<Rc<RefCell<WorldMissionBridge>>> {
    if vm.parity != ow_core::ParityMode::Off {
        return None;
    }
    let svc = vm.service::<WorldMissionBridgeService>()?;
    svc.try_borrow().ok().map(|g| Rc::clone(&g.bridge))
}
