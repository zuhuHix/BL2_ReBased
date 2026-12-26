//! Owner: lane H-WORLD (extended by lane H-WORLD-TICK1). The loaded world behind the play mode: a map's placed actors
//! in an `ow_world` [`World`] (`load_map`, plus full `ParityMode::Off` map bring-up and local-player spawn matching
//! `ow-cli`'s `combat::map_route::build`), ticked once per play step, with the placed pawns' and spawned player's
//! transforms handed back for drawing.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-11/2026-11-19-01-*`, `docs/decisions/2026-11/2026-11-19-22-*`,
//! `docs/decisions/2026-11/2026-11-19-53-*`, `docs/decisions/2026-12/2026-12-07-03-*`.
//!
//! **Where the world runs.** `World` and its `Vm` are `!Send` (D18), and the VM wants a deep stack
//! (`ow_vm::interp::STACK_SIZE`, as `ow-cli` runs every VM command). So [`WorldLink::spawn`] starts one thread with
//! that stack, builds the world *on* it from `Send` inputs (a builder closure), and serves tick requests over two
//! channels. A tick is a request and a wait for its answer: the play loop stays a function of its inputs, and the
//! world sees exactly one tick per play step, of the play step's length, whatever the frame times. Nothing but
//! [`WorldFrame`] and [`LoadSummary`] (plain data) comes back across the channel.
//!
//! **Off-mode map bring-up and player spawn** ([`build_installed`], [`bring_up_play_world`]). In `ParityMode::Off`,
//! `build_installed` mirrors `ow-cli`'s `combat::map_route::build`: it registers the Off native packs, installs the
//! `ow_vm::states::process_state` state-code step, sets up `WillowGlobals` with `GD_Globals.General.Globals` and
//! `Engine.LocalPlayer` (both logged transparently as UNVERIFIED harness inputs), runs `load_map`, runs
//! `bring_up_map_for_play` (`RouteMode::EveryActor`, `reset_time: true`) using the install's configured default game,
//! and runs `spawn_play_actor` (`NetIdAnswer::Empty`, `ROLE_SimulatedProxy`). The spawned player controller and its
//! possessed pawn (when live with a readable transform) are exposed in [`LoadSummary::player`] and
//! [`WorldFrame::player`]. In `ParityMode::Reference`, `build_installed` keeps the pre-existing `load_map`-only path
//! with no Off packs, no bring-up, and no Matinee tick hook (rule R3).
//!
//! **What a tick does.** `World::tick(dt)`, which advances the world clock and writes `WorldInfo.TimeSeconds`,
//! `RealTimeSeconds` and `DeltaSeconds`, ticks the actors (`ow_world::world`, module notes), and runs registered
//! Off-only world tick hooks (including [`matinee::MatineeRuntime`]). Afterwards the link reads back `TimeSeconds`,
//! `DeltaSeconds`, each placed pawn's `Location` and `Rotation`, and the local player's controller/pawn metadata.
//!
//! **When a tick fails** (an unread native's `NotYet`, a script error), the world is *halted*: the error is kept with
//! the tick it happened on, and no later tick runs, because a world stopped partway through its actor pass is not a
//! state the next tick should build on. Nothing is rolled back (the hub's ruling on the delta review of #436): by the
//! failure inside the actor pass the tick has advanced the clock, written the `WorldInfo` time fields and may have
//! run earlier actors' script, so the halt says it stopped after partial writes ([`Halt::partial_writes`]). A tick
//! refused before the clock advanced (a NaN delta) wrote nothing and says so (review r3 of #436). Either way the world
//! refuses every later tick itself ([`step`] on a halted frame does nothing), not only its link. The play mode goes on
//! (the pawn's movement is the host's, not the world's); [`WorldFrame::halted`] says why the world stopped, and the
//! play report prints it. No `NotYet` is turned into a value here (rule R3).
//!
//! **The physics step.** The world asks its host for the physics of every actor whose `Physics` is not `PHYS_None`.
//! - [`install_physics`] answers with the standalone static [`physics_rule`] per mode (lane H-PHYSICS-MODES, decision
//!   2026-11-19-22).
//! - [`install_physics_with_matinee`] pairs [`matinee::MatineeRuntime`] (Off-only) with the physics step:
//!   - `PHYS_None`: no-op.
//!   - `PHYS_Interpolating`: unbound actors are a no-op in Off (NotPorted in Reference); bound actors whose ops are
//!     all managed by `MatineeRuntime` do not block physics while inactive (`!bIsPlaying`) and are advanced by
//!     `MatineeRuntime::tick` when active (level-load or explicitly activated), while unread track classes/features,
//!     incomplete scans/graphs, unmanaged ops, and `Reference` remain strictly `NotYet`.
//!   - `PHYS_Rotating`, `PHYS_Walking`, `PHYS_Falling`, `PHYS_NavMeshWalking`, and every other mode remain strictly
//!     `NotYet::not_read` (rule R3: rotating physics has no own-words reading in `NATIVE_ENGINE_CORE.md`, and
//!     non-player walking / nav-mesh walking / `World::tick`'s `Base` condition remain unread).
//!
//! **Pawns.** A placed or spawned actor whose class derives from `Engine.Pawn` is reported with its object path,
//! class, archetype path (from its export's archetype, when it has one) and its `Location` / `Rotation` after each
//! tick. The drawer reads each pawn's look from the archetype through its own store (`crate::anim::pawns`), so drawing
//! never reads from, or loads into, the world's object space.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_core::units::Rotator;
use ow_core::{ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropValue};
use ow_package::store::PackageStore;
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;
use ow_world::actors::ROLE_SIMULATED_PROXY;
use ow_world::world::mapload::bringup::{BringUpOptions, MapBringUp, RouteMode, bring_up_map_for_play_with};
use ow_world::world::mapload::game_info::{GameInfoOptions, installed_default_game, installed_default_server_game};
use ow_world::world::mapload::player::{
    NetIdAnswer, PlayActor, PlayActorInput, PlayActorOutcome, make_local_player, spawn_play_actor,
};
use ow_world::world::mapload::{LEVEL_PATH, MapReport, load_map, read_level_list};
use ow_world::world::{BalanceState, World, WorldError};

/// Minimum independent sublevels before spawning scoped worker threads for parallel sublevel prewarming or
/// read-only sublevel extraction (keeps single-level maps zero-overhead sequential; host heuristic, UNVERIFIED).
pub const SUBLEVEL_PARALLEL_THRESHOLD: usize = 2;

/// Upper bound on scoped worker threads for parallel sublevel I/O and export extraction
/// (`min(work.len(), available_parallelism.min(MAX_SUBLEVEL_WORKERS))`; host heuristic, UNVERIFIED).
pub const MAX_SUBLEVEL_WORKERS: usize = 8;

/// Bounded worker count for `work_len` independent sublevel tasks.
fn sublevel_worker_count(work_len: usize, threshold: usize) -> usize {
    if work_len < threshold || work_len <= 1 {
        return 1;
    }
    let cpus = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1);
    cpus.clamp(1, MAX_SUBLEVEL_WORKERS).min(work_len)
}

/// Maps `f` over `items` sequentially below `threshold`, or across bounded `std::thread::scope` workers with
/// dynamic work-stealing above it, returning results in exact input order.
fn parallel_map_sublevels<T, R, F>(items: &[T], threshold: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    let workers = sublevel_worker_count(items.len(), threshold);
    if workers <= 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let f_ref = &f;
    let next_ref = &next;
    let per_worker: Vec<Vec<(usize, R)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= items.len() {
                            break;
                        }
                        local.push((idx, f_ref(&items[idx])));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    let mut slots: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    for batch in per_worker {
        for (idx, value) in batch {
            slots[idx] = Some(value);
        }
    }
    slots
        .into_iter()
        .map(|slot| slot.expect("every parallel sublevel work item was processed"))
        .collect()
}

/// Canonical ASCII-lowercase package stem (stripping an optional `.upk`, `.umap`, or `.u` extension).
fn canonical_package_stem(name: &str) -> String {
    let trimmed = name.trim();
    let stem = trimmed
        .rsplit_once('.')
        .and_then(|(base, ext)| {
            if ext.eq_ignore_ascii_case("upk")
                || ext.eq_ignore_ascii_case("umap")
                || ext.eq_ignore_ascii_case("u")
            {
                Some(base)
            } else {
                None
            }
        })
        .unwrap_or(trimmed);
    stem.to_ascii_lowercase()
}

/// Shareable (`Send + Sync`) snapshot of already-opened persistent + streaming sublevel `Arc<Package>` handles from a
/// loaded [`World`], allowing downstream readers (`SceneLighting`, `SceneLights`, `DrawPlan`, `CollisionWorld`,
/// `Doors`, `Loot`, `StoryCast`) to reuse decoded sublevel packages without reopening `.upk` files on disk.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct LoadedLevelPackages {
    /// Deterministic level names in load order (persistent level first, then streaming sublevels).
    levels: Vec<String>,
    /// Canonical lowercase level stem -> shared `Arc<Package>`.
    by_name: ow_core::DetMap<String, Arc<Package>>,
    /// Sorted `PackageId` -> shared `Arc<Package>`.
    by_id: ow_core::DetMap<PackageId, Arc<Package>>,
}

impl LoadedLevelPackages {
    /// Captures all already-loaded level packages named by `summary.levels` from `world` without disk I/O or panics.
    pub fn from_world(world: &World, summary: &LoadSummary) -> Self {
        let names: Vec<&str> = summary.levels.iter().map(|(name, ..)| name.as_str()).collect();
        Self::from_store(world.vm.defs.packages(), &names)
    }

    /// Captures already-loaded packages matching `level_names` (in order) from `store`, without loading from disk.
    ///
    /// Panic-free on synthetic packages and partial sublevels: missing, invalid, or unloaded names are skipped cleanly.
    pub fn from_store(store: &PackageStore, level_names: &[&str]) -> Self {
        let mut out = LoadedLevelPackages::default();
        let mut by_folded_stem: ow_core::DetMap<String, PackageId> = ow_core::DetMap::new();
        for raw_id in 0..store.loaded_count() {
            let Ok(id) = PackageId::try_from(raw_id) else {
                break;
            };
            let stem = canonical_package_stem(&store.get(id).name);
            by_folded_stem.entry(stem).or_insert(id);
        }
        let mut seen_levels: ow_core::DetSet<String> = ow_core::DetSet::new();
        for &raw_name in level_names {
            let stem = canonical_package_stem(raw_name);
            if stem.is_empty() || !seen_levels.insert(stem.clone()) {
                continue;
            }
            let found_id = PackageName::parse(raw_name)
                .ok()
                .and_then(|parsed| store.loaded_named(&parsed).ok().flatten())
                .or_else(|| by_folded_stem.get(&stem).copied());
            if let Some(id) = found_id {
                let pkg = store.shared(id);
                out.levels.push(raw_name.to_string());
                out.by_name.insert(stem, Arc::clone(&pkg));
                out.by_id.insert(id, pkg);
            }
        }
        out
    }

    /// All already-opened level/sublevel packages keyed by canonical lowercase stem (`BTreeMap` order).
    pub fn open_packages(&self) -> &ow_core::DetMap<String, Arc<Package>> {
        &self.by_name
    }

    /// Returns a shared `Arc<Package>` for sublevel `name` (ASCII case-insensitive; optional `.upk`/`.umap` suffix
    /// ignored), or `None` if that sublevel is not loaded.
    pub fn sublevel_package(&self, name: &str) -> Option<Arc<Package>> {
        let key = canonical_package_stem(name);
        self.by_name.get(&key).map(Arc::clone)
    }

    /// Deterministic level names in load order (persistent map first, then streaming sublevels).
    pub fn level_names(&self) -> &[String] {
        &self.levels
    }

    /// Already-opened level packages keyed by sorted `PackageId`.
    pub fn packages_by_id(&self) -> &ow_core::DetMap<PackageId, Arc<Package>> {
        &self.by_id
    }

    /// Consumes `self` and returns the canonical `BTreeMap` of already-opened level/sublevel `Arc<Package>` handles.
    pub fn into_loaded_packages(self) -> ow_core::DetMap<String, Arc<Package>> {
        self.by_name
    }

    /// Adopts every already-opened package with a non-empty source path into `store` in deterministic level load
    /// order so downstream readers share the decoded `Arc<Package>` buffers without reopening files. Returns how many
    /// packages were adopted cleanly.
    pub fn adopt_into(&self, store: &mut PackageStore) -> usize {
        let mut adopted = 0;
        for name in &self.levels {
            let key = canonical_package_stem(name);
            if let Some(pkg) = self.by_name.get(&key)
                && !pkg.source.as_os_str().is_empty()
                && store.adopt(Arc::clone(pkg)).is_ok()
            {
                adopted += 1;
            }
        }
        adopted
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

/// Extension helpers on `ow_world::world::World` for reusing already-opened map and streaming sublevel `Package`
/// handles without reopening `.upk` files on disk.
pub trait WorldPackageAccess {
    /// Returns every already-loaded package in the world's store keyed by canonical lowercase stem (`BTreeMap` order).
    fn open_packages(&self) -> ow_core::DetMap<String, Arc<Package>>;

    /// Returns a shared `Arc<Package>` for an already-loaded level/sublevel `name` (ASCII case-insensitive), without
    /// touching disk.
    fn sublevel_package(&self, name: &str) -> Option<Arc<Package>>;

    /// Captures the persistent and streaming sublevel packages named by `summary` as a `Send + Sync`
    /// [`LoadedLevelPackages`] handle for downstream readers.
    fn loaded_level_packages(&self, summary: &LoadSummary) -> LoadedLevelPackages;

    /// Returns a `PackageStore::preview_clone()` sharing all loaded `Arc<Package>` buffers, directory scan, and
    /// global fallback caches with zero disk I/O.
    fn shared_package_store(&self) -> PackageStore;

    /// Consumes `self` and returns all loaded packages keyed by canonical lowercase stem (`BTreeMap` order).
    fn into_loaded_packages(self) -> ow_core::DetMap<String, Arc<Package>>;
}

impl WorldPackageAccess for World {
    fn open_packages(&self) -> ow_core::DetMap<String, Arc<Package>> {
        let store = self.vm.defs.packages();
        let mut out = ow_core::DetMap::new();
        for raw_id in 0..store.loaded_count() {
            let Ok(id) = PackageId::try_from(raw_id) else {
                break;
            };
            let pkg = store.shared(id);
            let stem = canonical_package_stem(&pkg.name);
            out.entry(stem).or_insert(pkg);
        }
        out
    }

    fn sublevel_package(&self, name: &str) -> Option<Arc<Package>> {
        let store = self.vm.defs.packages();
        if let Ok(parsed) = PackageName::parse(name)
            && let Ok(Some(id)) = store.loaded_named(&parsed)
        {
            return Some(store.shared(id));
        }
        let target = canonical_package_stem(name);
        if target.is_empty() {
            return None;
        }
        for raw_id in 0..store.loaded_count() {
            let Ok(id) = PackageId::try_from(raw_id) else {
                break;
            };
            let pkg = store.get(id);
            if canonical_package_stem(&pkg.name) == target {
                return Some(store.shared(id));
            }
        }
        None
    }

    fn loaded_level_packages(&self, summary: &LoadSummary) -> LoadedLevelPackages {
        LoadedLevelPackages::from_world(self, summary)
    }

    fn shared_package_store(&self) -> PackageStore {
        self.vm.defs.packages().preview_clone()
    }

    fn into_loaded_packages(self) -> ow_core::DetMap<String, Arc<Package>> {
        self.open_packages()
    }
}

/// Zero-allocation [`ArrayTyper`] that decodes top-level `WorldInfo.StreamingLevels` (`array<Object>`).
struct StreamingLevelsTyper;

impl ArrayTyper for StreamingLevelsTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if scope.path.is_empty() && property == "StreamingLevels" {
            Some(ElementType::Object)
        } else {
            None
        }
    }
}

/// Discovers streaming sublevel package names listed on `TheWorld.PersistentLevel`'s `WorldInfo.StreamingLevels`
/// in exact `StreamingLevels` order (deduplicated by folded name). Pure read-only and 100% panic-free on partial
/// or synthetic packages.
pub fn discover_streaming_sublevels(pkg: &Package) -> Vec<String> {
    let Some(level_export) = pkg.find_export(LEVEL_PATH).ok().flatten() else {
        return Vec::new();
    };
    let Ok(list) = read_level_list(pkg, level_export) else {
        return Vec::new();
    };
    let Some(&wi_export) = list.actors.first().filter(|&&r| r > 0) else {
        return Vec::new();
    };
    let Ok(tagged) = props::read_tagged(
        pkg,
        wi_export,
        PropertyPrefix::PlacedActor.bytes(),
        &StreamingLevelsTyper,
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen: ow_core::DetSet<String> = ow_core::DetSet::new();
    for entry in &tagged.entries {
        if entry.name != "StreamingLevels" {
            continue;
        }
        let PropValue::Array(items) = &entry.value else {
            continue;
        };
        for item in items {
            let PropValue::Object(r) = *item else {
                continue;
            };
            if r <= 0 {
                continue;
            }
            let Ok(ls_tagged) =
                props::read_tagged(pkg, r, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
            else {
                continue;
            };
            for field in &ls_tagged.entries {
                if field.name == "PackageName"
                    && let PropValue::Name(name) = &field.value
                    && name != "None"
                {
                    let key = canonical_package_stem(name);
                    if !key.is_empty() && seen.insert(key) {
                        out.push(name.clone());
                    }
                }
            }
        }
    }
    out
}

/// Pre-reads and LZO-decompresses any unloaded streaming sublevel `.upk` files named by `map`'s persistent
/// `WorldInfo.StreamingLevels` concurrently via `std::thread::scope`, returning strong `Arc<Package>` handles in
/// deterministic `StreamingLevels` order so the process-wide `Package::load` weak cache serves them to `load_map`
/// with zero redundant disk reads and zero `PackageId` ordering changes.
///
/// Completely panic-free: missing, ambiguous, or unreadable packages are quietly skipped so `load_map` reports the
/// authoritative error or `missing_levels` entry.
pub fn prewarm_streaming_sublevels(store: &PackageStore, map: &PackageName) -> Vec<Arc<Package>> {
    prewarm_streaming_sublevels_with_threshold(store, map, SUBLEVEL_PARALLEL_THRESHOLD)
}

pub(crate) fn prewarm_streaming_sublevels_with_threshold(
    store: &PackageStore,
    map: &PackageName,
    threshold: usize,
) -> Vec<Arc<Package>> {
    let mut pinned: Vec<Arc<Package>> = Vec::new();
    let persistent = match store.loaded_named(map) {
        Ok(Some(id)) => store.shared(id),
        Ok(None) => {
            let paths = store.paths_named(map.as_str());
            if paths.len() != 1 {
                return pinned;
            }
            let Ok(pkg) = Package::load(&paths[0]) else {
                return pinned;
            };
            pinned.push(Arc::clone(&pkg));
            pkg
        }
        Err(_) => return pinned,
    };

    let sublevels = discover_streaming_sublevels(&persistent);
    if sublevels.is_empty() {
        return pinned;
    }

    let mut to_load: Vec<PathBuf> = Vec::new();
    let mut queued_paths: ow_core::DetSet<PathBuf> = ow_core::DetSet::new();
    for sub in &sublevels {
        let Ok(parsed) = PackageName::parse(sub) else {
            continue;
        };
        if !matches!(store.loaded_named(&parsed), Ok(None)) {
            continue;
        }
        let paths = store.paths_named(parsed.as_str());
        if paths.len() != 1 {
            continue;
        }
        if queued_paths.insert(paths[0].clone()) {
            to_load.push(paths[0].clone());
        }
    }

    if to_load.is_empty() {
        return pinned;
    }

    // Schedule largest sublevel files first (LPT, tie-broken by original StreamingLevels index) while reassembling
    // strong Arc handles in exact StreamingLevels order.
    let mut order: Vec<usize> = (0..to_load.len()).collect();
    if sublevel_worker_count(to_load.len(), threshold) > 1 {
        let sizes: Vec<u64> = to_load
            .iter()
            .map(|p| std::fs::metadata(p).map_or(0, |m| m.len()))
            .collect();
        order.sort_by(|&a, &b| sizes[b].cmp(&sizes[a]).then_with(|| a.cmp(&b)));
    }

    let loaded = parallel_map_sublevels(&order, threshold, |&orig_idx| {
        (orig_idx, Package::load(&to_load[orig_idx]).ok())
    });

    let mut slots: Vec<Option<Arc<Package>>> = (0..to_load.len()).map(|_| None).collect();
    for (orig_idx, maybe_pkg) in loaded {
        slots[orig_idx] = maybe_pkg;
    }
    for pkg in slots.into_iter().flatten() {
        pinned.push(pkg);
    }
    pinned
}

/// One placed actor entry extracted read-only from a sublevel's `TheWorld.PersistentLevel` actor list.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SublevelActorEntry {
    /// 1-based export index in the sublevel package.
    pub export: i32,
    /// Full object path (`<package>.<path>`).
    pub path: String,
    /// Export class path (`Package.Class` or `"Class"`).
    pub class: String,
    /// Optional export archetype path.
    pub archetype: Option<String>,
}

/// Pure read-only actor list extracted from one sublevel package.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SublevelActorList {
    /// Level package name as listed in [`LoadedLevelPackages::level_names`].
    pub level: String,
    /// Total entries in `TheWorld.PersistentLevel`'s actor list (nulls and item 0 included).
    pub listed: usize,
    /// Non-null actor entries in exact level list order (item 0 `WorldInfo` first).
    pub actors: Vec<SublevelActorEntry>,
    /// Present when the sublevel has no valid `TheWorld.PersistentLevel` list (never panics).
    pub error: Option<String>,
}

/// Extracts actor metadata for every sublevel in `packages` concurrently via `std::thread::scope` (gated by
/// [`SUBLEVEL_PARALLEL_THRESHOLD`]), returning results in exact deterministic sublevel and actor-list order
/// regardless of thread scheduling.
pub fn extract_sublevel_actors(packages: &LoadedLevelPackages) -> Vec<SublevelActorList> {
    extract_sublevel_actors_with_threshold(packages, SUBLEVEL_PARALLEL_THRESHOLD)
}

pub(crate) fn extract_sublevel_actors_with_threshold(
    packages: &LoadedLevelPackages,
    threshold: usize,
) -> Vec<SublevelActorList> {
    let work: Vec<(String, Arc<Package>)> = packages
        .level_names()
        .iter()
        .filter_map(|name| {
            packages
                .sublevel_package(name)
                .map(|pkg| (name.clone(), pkg))
        })
        .collect();
    parallel_map_sublevels(&work, threshold, |(level_name, pkg)| {
        extract_one_sublevel_actors(level_name, pkg)
    })
}

fn extract_one_sublevel_actors(level_name: &str, pkg: &Package) -> SublevelActorList {
    let level_export = match pkg.find_export(LEVEL_PATH) {
        Ok(Some(idx)) => idx,
        Ok(None) => {
            return SublevelActorList {
                level: level_name.to_string(),
                listed: 0,
                actors: Vec::new(),
                error: Some(format!("{level_name} holds no {LEVEL_PATH}")),
            };
        }
        Err(e) => {
            return SublevelActorList {
                level: level_name.to_string(),
                listed: 0,
                actors: Vec::new(),
                error: Some(e.to_string()),
            };
        }
    };
    let list = match read_level_list(pkg, level_export) {
        Ok(list) => list,
        Err(e) => {
            return SublevelActorList {
                level: level_name.to_string(),
                listed: 0,
                actors: Vec::new(),
                error: Some(e),
            };
        }
    };
    let mut class_cache: ow_core::DetMap<i32, String> = ow_core::DetMap::new();
    let mut actors = Vec::with_capacity(list.actors.len());
    for &export in &list.actors {
        if export <= 0 {
            continue;
        }
        let Ok(obj) = pkg.object(export) else {
            continue;
        };
        let path = format!("{}.{}", pkg.name, pkg.path_of(export).unwrap_or_default());
        let class = if obj.class == 0 {
            "Class".to_string()
        } else {
            class_cache
                .entry(obj.class)
                .or_insert_with(|| pkg.path_of(obj.class).unwrap_or_else(|_| "?".to_string()))
                .clone()
        };
        let archetype = (obj.archetype != 0)
            .then(|| pkg.path_of(obj.archetype).ok())
            .flatten();
        actors.push(SublevelActorEntry {
            export,
            path,
            class,
            archetype,
        });
    }
    SublevelActorList {
        level: level_name.to_string(),
        listed: list.actors.len(),
        actors,
        error: None,
    }
}

/// The class whose placed subclasses are reported as pawns.
pub const PAWN_CLASS: &str = "Engine.Pawn";

/// The installed globals definition (`NATIVE_WILLOW_GLOBALS.md` section 2), matching `combat::map_route`.
pub const GLOBALS_DEFINITION: &str = "GD_Globals.General.Globals";

/// The engine's local player class, matching `combat::map_route`.
pub const LOCAL_PLAYER_CLASS: &str = "Engine.LocalPlayer";

/// Key under which `ow-host` registers its Off-only [`matinee::MatineeRuntime`] per-tick hook on `ow-world`.
pub const MATINEE_TICK_HOOK_KEY: &str = "ow-host::matinee";

/// One placed or spawned pawn as the world last left it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PawnActor {
    /// The actor's full object path: its map file's package name, then its path in that file
    /// (`Sanctuary_P.TheWorld.PersistentLevel.WillowAIPawn_3`), or its runtime object name for dynamically spawned
    /// pawns, so two levels' actors of the same name stay apart.
    pub path: String,
    /// Its class path.
    pub class: String,
    /// The object path of its export's archetype, when the export names one.
    pub archetype: Option<String>,
    /// `Location`, uu.
    pub location: [f32; 3],
    /// `Rotation`.
    pub rotation: Rotator,
}

/// The local player's spawned controller and possessed pawn as the world holds them (lane H-WORLD-TICK1).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerActor {
    /// Controller class path (e.g. `WillowGame.WillowPlayerController`).
    pub controller_class: String,
    /// Controller object path or runtime name.
    pub controller_path: String,
    /// Player index in `GamePlayers` (`NetPlayerIndex` when declared, else its `local_players` index).
    pub index: u8,
    /// Possessed pawn, when `Controller.Pawn` is set, live, and has a readable transform.
    pub pawn: Option<PawnActor>,
}

/// Result of [`bring_up_play_world`]: the map bring-up report and spawned play actor.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct PlayBringUp {
    pub map_bring_up: MapBringUp,
    pub play_actor: PlayActor,
}

/// Maximum distinct keys stored in each `WorldTickDiagnostics` counter map so long 60+ minute sessions cannot
/// grow unbounded; excess keys roll into [`DIAG_OVERFLOW_KEY`].
pub const MAX_DIAG_KEYS: usize = 256;

/// Overflow bucket key used when a `WorldTickDiagnostics` map reaches [`MAX_DIAG_KEYS`].
pub const DIAG_OVERFLOW_KEY: &str = "<overflow>";

/// Inserts or increments `key` by `delta` in `map` while enforcing the [`MAX_DIAG_KEYS`] cap.
pub(crate) fn insert_capped_diag(map: &mut ow_core::DetMap<String, usize>, key: String, delta: usize) {
    if delta == 0 {
        return;
    }
    if let Some(slot) = map.get_mut(&key) {
        *slot = slot.saturating_add(delta);
    } else if map.len() + 1 < MAX_DIAG_KEYS {
        map.insert(key, delta);
    } else {
        let slot = map.entry(DIAG_OVERFLOW_KEY.to_string()).or_insert(0);
        *slot = slot.saturating_add(delta);
    }
}

/// Structured live-play tick and Matinee scan diagnostics (`ParityMode::Off` only; UNVERIFIED).
/// Every skipped/deferred Matinee variable, unresolved class, skipped track, deferred physics step, or deferred
/// actor tick is counted here explicitly (each map bounded by [`MAX_DIAG_KEYS`]) so nothing is ever silently swallowed.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorldTickDiagnostics {
    /// Total `SeqAct_Interp` ops scanned across loaded level packages.
    pub matinee_ops_scanned: usize,
    /// Distinct actors bound by decoded `SeqAct_Interp` object variables.
    pub matinee_actors_bound: usize,
    /// Total `SeqAct_Interp` activations executed by `MatineeRuntime`.
    pub matinee_activations: usize,
    /// Linked Matinee variables whose class could not be decoded (`class -> count`).
    pub skipped_unreadable_vars: ow_core::DetMap<String, usize>,
    /// Unresolved export classes encountered during the Matinee export scan (`class/reason -> count`).
    pub unresolved_classes: ow_core::DetMap<String, usize>,
    /// Matinee tracks, flags, or Kismet graph entries skipped/degraded in live play (`key -> count`).
    pub skipped_matinee_tracks: ow_core::DetMap<String, usize>,
    /// Physics steps deferred in live play (`"<mode>:<class>:<reason>" -> count`).
    pub deferred_physics: ow_core::DetMap<String, usize>,
    /// Actor ticks deferred in live play (`"<class>:<reason>" -> count`).
    pub deferred_actor_ticks: ow_core::DetMap<String, usize>,
}

impl WorldTickDiagnostics {
    pub fn record_deferred_physics(&mut self, key: impl Into<String>) {
        insert_capped_diag(&mut self.deferred_physics, key.into(), 1);
    }

    pub fn record_deferred_actor_tick(&mut self, key: impl Into<String>) {
        insert_capped_diag(&mut self.deferred_actor_ticks, key.into(), 1);
    }

    pub fn record_skipped_matinee_track(&mut self, key: impl Into<String>) {
        insert_capped_diag(&mut self.skipped_matinee_tracks, key.into(), 1);
    }

    pub fn record_skipped_unreadable_var(&mut self, key: impl Into<String>) {
        insert_capped_diag(&mut self.skipped_unreadable_vars, key.into(), 1);
    }

    pub fn record_unresolved_class(&mut self, key: impl Into<String>) {
        insert_capped_diag(&mut self.unresolved_classes, key.into(), 1);
    }

    pub fn summary_text(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(
            out,
            "diagnostics: matinee ops {}, bound actors {}, activations {}, skipped_unreadable_vars {}, \
             unresolved_classes {}, skipped_matinee_tracks {}, deferred_physics {}, deferred_actor_ticks {}",
            self.matinee_ops_scanned,
            self.matinee_actors_bound,
            self.matinee_activations,
            self.skipped_unreadable_vars.values().sum::<usize>(),
            self.unresolved_classes.values().sum::<usize>(),
            self.skipped_matinee_tracks.values().sum::<usize>(),
            self.deferred_physics.values().sum::<usize>(),
            self.deferred_actor_ticks.values().sum::<usize>(),
        );
        for (k, n) in &self.skipped_unreadable_vars {
            let _ = writeln!(out, "  skipped_unreadable_var x{n}: {k}");
        }
        for (k, n) in &self.unresolved_classes {
            let _ = writeln!(out, "  unresolved_class x{n}: {k}");
        }
        for (k, n) in &self.skipped_matinee_tracks {
            let _ = writeln!(out, "  skipped_matinee_track x{n}: {k}");
        }
        for (k, n) in &self.deferred_physics {
            let _ = writeln!(out, "  deferred_physics x{n}: {k}");
        }
        for (k, n) in &self.deferred_actor_ticks {
            let _ = writeln!(out, "  deferred_actor_tick x{n}: {k}");
        }
        out
    }
}

/// What a tick left: the world clock as the `WorldInfo` holds it, the pawns, the player metadata, and why the world
/// stopped if it did.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorldFrame {
    /// World ticks that ran to their end.
    pub ticks: u64,
    /// `WorldInfo.TimeSeconds` and `DeltaSeconds` after the last tick (`None` where the class declares none).
    pub time_seconds: Option<f32>,
    pub delta_seconds: Option<f32>,
    pub pawns: Vec<PawnActor>,
    /// Placed pawns left out because their transform cannot be read: path and reason.
    pub unplaced: Vec<String>,
    /// The local player's controller and possessed pawn, when spawned.
    pub player: Option<PlayerActor>,
    /// Structured live-play diagnostics snapshot (`ParityMode::Off` live play; empty in strict/Reference runs).
    pub diagnostics: WorldTickDiagnostics,
    pub halted: Option<Halt>,
}

/// Why the world stopped ticking (module notes).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Halt {
    /// The tick that failed, counting from 1.
    pub tick: u64,
    pub message: String,
    /// The failure is a `NotYet` (an unread rule or an absent layer), not a script or data error.
    pub not_yet: bool,
    /// The failed tick may have written part of its step before it stopped: the clock, the `WorldInfo` time fields
    /// and earlier actors' state. Set from the phase the tick reached (review r3 of #436): true once the world clock
    /// advanced, the tick's first write, and for a panic (its phase is not known); false for a tick refused before it
    /// (a bad delta, a refused time dilation, a bad tick group) and when the tick finished and reading the world back
    /// failed. Either way the halt is terminal (module notes).
    pub partial_writes: bool,
}

/// What loading the map (and, in Off, bringing it up and spawning the local player) did, as plain data.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LoadSummary {
    pub map: String,
    pub mode: Option<ParityMode>,
    /// The world's actor list after the load (the persistent `WorldInfo` first).
    pub actors: usize,
    /// Per level: name, listed entries, placed, refused.
    pub levels: Vec<(String, usize, usize, usize)>,
    /// Refused actors by class with the first reason, over all levels.
    pub refused: Vec<(String, usize, String)>,
    pub missing_levels: Vec<String>,
    /// The `NotYet`s the map load (or, after bring-up, the unmodeled bring-up subsystems) leave.
    pub pending: Vec<String>,
    /// The pawns as placed/spawned, before any tick.
    pub pawns: Vec<PawnActor>,
    /// Placed pawns left out because their transform cannot be read: path and reason.
    pub unplaced: Vec<String>,
    /// The local player's controller and possessed pawn after Off map bring-up and player spawn, when run.
    pub player: Option<PlayerActor>,
    /// Transparent harness input lines logged during map bring-up and player spawn.
    pub harness_notes: Vec<String>,
    /// Loaded level root `Engine.Sequence` (`PersistentLevel.GameSequences[]`) count.
    pub game_sequences: usize,
    /// Structured scan/bring-up diagnostics (`ParityMode::Off` live play).
    pub diagnostics: WorldTickDiagnostics,
    /// How long opening the store and loading the map took.
    pub load_time: Duration,
}

impl LoadSummary {
    /// The summary of `report` for a world whose actor list is `actors` long.
    pub fn from_report(map: &str, mode: ParityMode, report: &MapReport, actors: usize) -> LoadSummary {
        let mut refused = Vec::new();
        let mut levels = Vec::new();
        for level in &report.levels {
            let mut n = 0;
            for (class, r) in &level.refused {
                n += r.count;
                refused.push((class.clone(), r.count, r.first.clone()));
            }
            levels.push((level.name.clone(), level.listed, level.placed_total, n));
        }
        LoadSummary {
            map: map.to_string(),
            mode: Some(mode),
            actors,
            levels,
            refused,
            missing_levels: report.missing_levels.clone(),
            pending: report.pending.iter().map(ToString::to_string).collect(),
            ..LoadSummary::default()
        }
    }

    /// The report's lines: one for the load, one per level, one per refused class, pending step, harness note, player,
    /// and pawn.
    pub fn text(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let placed: usize = self.levels.iter().map(|l| l.2).sum();
        let refused: usize = self.levels.iter().map(|l| l.3).sum();
        let _ = writeln!(
            out,
            "world {} ({:?}): {} actors in the world, {placed} placed and {refused} refused over {} levels, {} pawns, \
             loaded in {} ms",
            self.map,
            self.mode.unwrap_or(ParityMode::Off),
            self.actors,
            self.levels.len(),
            self.pawns.len(),
            self.load_time.as_millis()
        );
        for (name, listed, placed, refused) in &self.levels {
            let _ = writeln!(out, "world level {name}: listed {listed}, placed {placed}, refused {refused}");
        }
        for (class, n, first) in &self.refused {
            let _ = writeln!(out, "world refused {class} x{n}: {first}");
        }
        for name in &self.missing_levels {
            let _ = writeln!(out, "world missing level {name}");
        }
        for p in &self.pending {
            let _ = writeln!(out, "world pending: {p}");
        }
        for h in &self.harness_notes {
            let _ = writeln!(out, "world {h}");
        }
        if let Some(player) = &self.player {
            let _ = writeln!(out, "world player {}", player_text(player));
        }
        for p in &self.pawns {
            let _ = writeln!(out, "world pawn {}", pawn_text(p));
        }
        for p in &self.unplaced {
            let _ = writeln!(out, "world pawn left out: {p}");
        }
        out
    }
}

/// One pawn's line: path, class, archetype, location and yaw.
pub fn pawn_text(p: &PawnActor) -> String {
    let f = |x: f32| ow_core::fmt::fmt_f(f64::from(x), 2);
    format!(
        "{} ({}, archetype {}) at {} {} {} yaw {}",
        p.path,
        p.class,
        p.archetype.as_deref().unwrap_or("none"),
        f(p.location[0]),
        f(p.location[1]),
        f(p.location[2]),
        p.rotation.yaw
    )
}

/// One local player's line: index, controller path/class, and possessed pawn when present.
pub fn player_text(p: &PlayerActor) -> String {
    match &p.pawn {
        Some(pawn) => format!("index {} controller {} ({}), pawn {}", p.index, p.controller_path, p.controller_class, pawn_text(pawn)),
        None => format!("index {} controller {} ({}), no pawn", p.index, p.controller_path, p.controller_class),
    }
}

/// The world as the play loop sees it: one tick per play step. [`WorldLink`] is the real one; tests give their own.
pub trait WorldTick {
    /// Ticks the world by `dt` seconds (once halted: does nothing) and returns what it left.
    fn tick(&mut self, dt: f32) -> WorldFrame;
}

/// What builds the world on its thread: the world with its map loaded, and the load's summary.
pub type Builder = Box<dyn FnOnce() -> Result<(World, LoadSummary), String> + Send>;

enum Request {
    Tick(f32),
}

/// The world on its own thread (module notes).
pub struct WorldLink {
    requests: Option<Sender<Request>>,
    replies: Receiver<WorldFrame>,
    thread: Option<JoinHandle<()>>,
    last: WorldFrame,
    loaded_packages: LoadedLevelPackages,
}

impl std::fmt::Debug for WorldLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldLink")
            .field("last", &self.last)
            .field("loaded_packages", &self.loaded_packages.len())
            .finish_non_exhaustive()
    }
}

impl WorldLink {
    /// Starts the world thread, builds the world on it with `build` and waits for the load. `Err` with the builder's
    /// error, or when the thread could not start or died.
    pub fn spawn(build: Builder) -> Result<(WorldLink, LoadSummary), String> {
        let (request_tx, request_rx) = mpsc::channel::<Request>();
        let (reply_tx, reply_rx) = mpsc::channel::<WorldFrame>();
        let (load_tx, load_rx) = mpsc::channel::<Result<(LoadSummary, LoadedLevelPackages), String>>();
        let thread = std::thread::Builder::new()
            .name("ow-world".into())
            .stack_size(ow_vm::interp::STACK_SIZE)
            .spawn(move || serve(build, &load_tx, &request_rx, &reply_tx))
            .map_err(|e| format!("cannot start the world thread: {e}"))?;
        let (summary, loaded_packages) = match load_rx.recv() {
            Ok(Ok(loaded)) => loaded,
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(e);
            }
            Err(_) => {
                return Err(match thread.join() {
                    Err(payload) => format!("the world thread panicked before loading the map: {}", panic_text(payload.as_ref())),
                    Ok(()) => "the world thread stopped before loading the map".into(),
                });
            }
        };
        let last = WorldFrame {
            pawns: summary.pawns.clone(),
            unplaced: summary.unplaced.clone(),
            player: summary.player.clone(),
            diagnostics: summary.diagnostics.clone(),
            ..WorldFrame::default()
        };
        Ok((
            WorldLink {
                requests: Some(request_tx),
                replies: reply_rx,
                thread: Some(thread),
                last,
                loaded_packages,
            },
            summary,
        ))
    }

    /// Most recent structured live-play tick/Matinee diagnostics snapshot.
    pub fn diagnostics(&self) -> &WorldTickDiagnostics {
        &self.last.diagnostics
    }

    /// All already-opened level and streaming sublevel packages shared with the world thread (zero file reopens).
    pub fn open_packages(&self) -> &ow_core::DetMap<String, Arc<Package>> {
        self.loaded_packages.open_packages()
    }

    /// Returns a shared `Arc<Package>` handle for sublevel `name` (ASCII case-insensitive), if loaded.
    pub fn sublevel_package(&self, name: &str) -> Option<Arc<Package>> {
        self.loaded_packages.sublevel_package(name)
    }

    /// The shareable [`LoadedLevelPackages`] snapshot captured during world startup.
    pub fn loaded_packages(&self) -> &LoadedLevelPackages {
        &self.loaded_packages
    }

    /// Stops the world thread cleanly and returns all shared level/sublevel `Arc<Package>` handles.
    pub fn into_loaded_packages(mut self) -> ow_core::DetMap<String, Arc<Package>> {
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        std::mem::take(&mut self.loaded_packages).into_loaded_packages()
    }
}

impl WorldTick for WorldLink {
    fn tick(&mut self, dt: f32) -> WorldFrame {
        if self.last.halted.is_some() {
            return self.last.clone();
        }
        let sent = self.requests.as_ref().is_some_and(|tx| tx.send(Request::Tick(dt)).is_ok());
        match sent.then(|| self.replies.recv().ok()).flatten() {
            Some(frame) => self.last = frame,
            None => {
                // The thread is gone: join it for its panic message, if it panicked.
                let why = match self.thread.take().map(JoinHandle::join) {
                    Some(Err(payload)) => format!("the world thread panicked: {}", panic_text(payload.as_ref())),
                    _ => "the world thread stopped".to_string(),
                };
                self.last.halted =
                    Some(Halt { tick: self.last.ticks + 1, message: why, not_yet: false, partial_writes: true });
            }
        }
        self.last.clone()
    }
}

/// The text of a panic payload (`&str` or `String`), else a placeholder.
fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a payload that is not text".to_string())
}

impl Drop for WorldLink {
    fn drop(&mut self) {
        // Closing the request channel ends the thread's loop; it drops the world on its own thread.
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The world thread: build, report the load, then one tick per request until the channel closes.
fn serve(
    build: Builder,
    load: &Sender<Result<(LoadSummary, LoadedLevelPackages), String>>,
    requests: &Receiver<Request>,
    replies: &Sender<WorldFrame>,
) {
    let (mut world, mut summary) = match build() {
        Ok(built) => built,
        Err(e) => {
            let _ = load.send(Err(e));
            return;
        }
    };
    let mut frame = WorldFrame::default();
    match pawns(&mut world.vm) {
        Ok((p, unplaced)) => {
            summary.pawns = p.clone();
            summary.unplaced = unplaced.clone();
            frame.pawns = p;
            frame.unplaced = unplaced;
        }
        Err(e) => {
            let _ = load.send(Err(format!("reading the placed pawns: {e}")));
            return;
        }
    }
    match read_player(&world.vm) {
        Ok(player) => {
            summary.player = player.clone();
            frame.player = player;
        }
        Err(e) => {
            let _ = load.send(Err(format!("reading the local player: {e}")));
            return;
        }
    }
    summary.game_sequences = world.game_sequences().len();
    let diag = read_world_diagnostics(&world.vm);
    summary.diagnostics = diag.clone();
    frame.diagnostics = diag;
    let loaded_packages = LoadedLevelPackages::from_world(&world, &summary);
    if load.send(Ok((summary, loaded_packages))).is_err() {
        return;
    }
    while let Ok(Request::Tick(dt)) = requests.recv() {
        step(&mut world, &mut frame, dt);
        if replies.send(frame.clone()).is_err() {
            return;
        }
    }
}

/// One tick and the read-back (module notes); on a halted frame, nothing: a halt is terminal. The read-back runs after
/// a failed tick too: the world advances its clock and writes the `WorldInfo` time fields before its actor pass, so
/// they show how far the failed tick got (its partial writes, kept as they are).
fn step(world: &mut World, frame: &mut WorldFrame, dt: f32) {
    if frame.halted.is_some() {
        return;
    }
    let tick = frame.ticks + 1;
    // The clock's advance is the tick's first write (`ow_world::World::tick`): what fails before it wrote nothing. The
    // time dilation it sets first is the WorldInfo's own value, not a world write.
    let clock_before = world.vm.clock.tick();
    match world.tick(dt) {
        Ok(_) => frame.ticks = tick,
        Err(e) => {
            let not_yet = matches!(e, WorldError::Vm(VmError::NotYet(_)));
            let partial_writes = world.vm.clock.tick() != clock_before;
            frame.halted = Some(Halt { tick, message: e.to_string(), not_yet, partial_writes });
        }
    }
    type ReadBack = (Option<f32>, Option<f32>, (Vec<PawnActor>, Vec<String>), Option<PlayerActor>);
    let mut read_back = || -> Result<ReadBack, VmError> {
        let wi = world.actors().try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info();
        let (t, d) = match wi {
            Some(wi) => (float(&world.vm.space, wi, "TimeSeconds"), float(&world.vm.space, wi, "DeltaSeconds")),
            None => (None, None),
        };
        let p = pawns(&mut world.vm)?;
        let player = read_player(&world.vm)?;
        Ok((t, d, p, player))
    };
    match read_back() {
        Ok((t, d, (p, unplaced), player)) => {
            frame.time_seconds = t;
            frame.delta_seconds = d;
            frame.pawns = p;
            frame.unplaced = unplaced;
            frame.player = player;
        }
        Err(e) if frame.halted.is_none() => {
            frame.halted = Some(Halt {
                tick,
                message: format!("reading the world back: {e}"),
                not_yet: false,
                partial_writes: false,
            });
        }
        Err(_) => {}
    }
    frame.diagnostics = read_world_diagnostics(&world.vm);
}

/// VM service handle storing shared [`WorldTickDiagnostics`] and an optional [`matinee::MatineeRuntime`] reference
/// so `step()` / `serve()` can read a consistent snapshot after every tick.
struct HostDiagnosticsService {
    diag: Rc<RefCell<WorldTickDiagnostics>>,
    matinee: Option<Rc<RefCell<matinee::MatineeRuntime>>>,
}

fn read_world_diagnostics(vm: &Vm) -> WorldTickDiagnostics {
    let mut snap = if let Some(svc) = vm.service::<HostDiagnosticsService>()
        && let Ok(guard) = svc.try_borrow()
    {
        let mut s = guard.diag.try_borrow().map(|d| d.clone()).unwrap_or_default();
        if let Some(rt_rc) = &guard.matinee
            && let Ok(rt) = rt_rc.try_borrow()
        {
            s.matinee_activations = rt.activations();
            for (k, &v) in rt.skipped_diagnostics() {
                insert_capped_diag(&mut s.skipped_matinee_tracks, k.clone(), v);
            }
        }
        s
    } else {
        WorldTickDiagnostics::default()
    };
    for (k, v) in ow_world::world::live_play_tick_diagnostics(vm) {
        insert_capped_diag(&mut snap.deferred_actor_ticks, k, v);
    }
    snap
}

fn record_deferred_physics(vm: &Vm, mode: &str, class: &str, reason: &str) {
    if let Some(svc) = vm.service::<HostDiagnosticsService>()
        && let Ok(guard) = svc.try_borrow()
        && let Ok(mut diag) = guard.diag.try_borrow_mut()
    {
        diag.record_deferred_physics(format!("{mode}:{class}:{reason}"));
    }
}

/// Compact diagnostic tag for a `NotYet` reason (first 80 chars, single-line) so `WorldTickDiagnostics` keys stay
/// readable and bounded.
fn compact_not_yet_tag(ny: &ow_core::NotYet) -> String {
    let raw = ny.what.split('\n').next().unwrap_or(&ny.what).trim();
    if raw.len() <= 80 {
        raw.to_string()
    } else {
        let mut end = 80;
        while !raw.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}...", &raw[..end])
    }
}

/// Property `name` of `o` when the class declares it as a scalar (`array_dim == 1`).
fn read(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<Value> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 {
        return None;
    }
    space.read(o, PropAddr::scalar(p)).ok().cloned()
}

fn float(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<f32> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
        return None;
    }
    match space.read(o, PropAddr::scalar(p)).ok()? {
        Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

fn field<'v>(space: &ObjectSpace, v: &'v Value, name: &str) -> Option<&'v Value> {
    let s = v.as_struct()?;
    let layout = space.classes.struct_layout(s.ty)?;
    let (entry, decl) = layout.field(space.names.find(name)?)?;
    if decl.array_dim != 1 {
        return None;
    }
    s.fields.get(usize::try_from(entry).ok()?)
}

fn field_with_decl<'v>(
    space: &'v ObjectSpace,
    v: &'v Value,
    name: &str,
) -> Option<(&'v Value, &'v ow_object::layout::PropertyDecl)> {
    let s = v.as_struct()?;
    let layout = space.classes.struct_layout(s.ty)?;
    let (entry, decl) = layout.field(space.names.find(name)?)?;
    if decl.array_dim != 1 {
        return None;
    }
    Some((s.fields.get(usize::try_from(entry).ok()?)?, decl))
}

/// `X`, `Y`, `Z` of a vector value: `None` unless all three are finite scalar floats.
fn vector_of(space: &ObjectSpace, v: &Value) -> Option<[f32; 3]> {
    let mut out = [0.0f32; 3];
    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
        match field_with_decl(space, v, axis) {
            Some((Value::Float(f), d)) if matches!(d.kind, PropKind::Float) && f.is_finite() => out[i] = *f,
            _ => return None,
        }
    }
    Some(out)
}

/// `Pitch`, `Yaw`, `Roll` of a rotator value: `None` unless all three are scalar ints.
fn rotator_of(space: &ObjectSpace, v: &Value) -> Option<Rotator> {
    let mut r = [0i32; 3];
    for (i, axis) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        match field_with_decl(space, v, axis) {
            Some((Value::Int(n), d)) if matches!(d.kind, PropKind::Int) => r[i] = *n,
            _ => return None,
        }
    }
    Some(Rotator::new(r[0], r[1], r[2]))
}

/// `Location` and `Rotation` of `o`, or why there is none: a pawn whose transform cannot be read is reported and left
/// out, never placed at a made-up origin (rule R3).
fn transform(space: &ObjectSpace, o: ObjRef) -> Result<([f32; 3], Rotator), &'static str> {
    let location = read(space, o, "Location").ok_or("no Location")?;
    let location = vector_of(space, &location).ok_or("its Location is not a vector")?;
    let rotation = read(space, o, "Rotation").ok_or("no Rotation")?;
    let rotation = rotator_of(space, &rotation).ok_or("its Rotation is not a rotator")?;
    Ok((location, rotation))
}

/// Full object path and optional archetype path of `o` (export path for map/resource objects; runtime name for spawned
/// objects).
fn object_path_and_archetype(vm: &Vm, o: ObjRef) -> Result<(String, Option<String>), VmError> {
    let object = vm.space.heap.get(o)?;
    Ok(match object.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } => {
            let pkg = vm.defs.packages().get(package);
            let path = format!("{}.{}", pkg.name, pkg.path_of(index).unwrap_or_default());
            let archetype = pkg
                .object(index)
                .ok()
                .map(|e| e.archetype)
                .filter(|&a| a != 0)
                .and_then(|a| pkg.path_of(a).ok());
            (path, archetype)
        }
        _ => (vm.space.names.text(object.name).into_owned(), None),
    })
}

/// Builds a [`PawnActor`] snapshot for live pawn `o`, or `Err(reason)` if its transform cannot be read.
fn pawn_actor_of(vm: &Vm, o: ObjRef) -> Result<Result<PawnActor, String>, VmError> {
    let (path, archetype) = object_path_and_archetype(vm, o)?;
    let (location, rotation) = match transform(&vm.space, o) {
        Ok(t) => t,
        Err(why) => return Ok(Err(format!("{path}: {why}"))),
    };
    Ok(Ok(PawnActor {
        path,
        class: ow_attr::eval::class_path(&vm.space, o),
        archetype,
        location,
        rotation,
    }))
}

/// The listed actors whose class derives from [`PAWN_CLASS`] and that are not destroyed, in list order; and, apart,
/// those whose transform cannot be read (path and reason), which are left out.
fn pawns(vm: &mut Vm) -> Result<(Vec<PawnActor>, Vec<String>), VmError> {
    let Ok(pawn_class) = vm.find_class(PAWN_CLASS) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let list = {
        let actors = ow_world::actors::actors_of(vm)?;
        let list = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.list().to_vec();
        list
    };
    let mut out = Vec::new();
    let mut unplaced = Vec::new();
    for o in list {
        let object = vm.space.heap.get(o)?;
        if object.destroyed || !vm.space.classes.is_child_of(object.class, pawn_class) {
            continue;
        }
        match pawn_actor_of(vm, o)? {
            Ok(p) => out.push(p),
            Err(why) => unplaced.push(why),
        }
    }
    Ok((out, unplaced))
}

/// Reads the first live local player controller and its possessed pawn (if any) from the world's `Actors` service.
pub fn read_player(vm: &Vm) -> Result<Option<PlayerActor>, VmError> {
    let Ok(actors) = ow_world::actors::actors_of(vm) else {
        return Ok(None);
    };
    let local = actors
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .local_players()
        .to_vec();
    for (pos, ctrl) in local.into_iter().enumerate() {
        let obj = vm.space.heap.get(ctrl)?;
        if obj.destroyed {
            continue;
        }
        let (controller_path, _) = object_path_and_archetype(vm, ctrl)?;
        let controller_class = ow_attr::eval::class_path(&vm.space, ctrl);
        let index = match read(&vm.space, ctrl, "NetPlayerIndex") {
            Some(Value::Byte(b)) => b,
            _ => u8::try_from(pos).unwrap_or(u8::MAX),
        };
        let pawn = match read_scalar_object(&vm.space, ctrl, "Pawn") {
            Some(p) if vm.space.heap.get(p).is_ok_and(|o| !o.destroyed) => match pawn_actor_of(vm, p)? {
                Ok(actor) => Some(actor),
                Err(_) => None,
            },
            _ => None,
        };
        return Ok(Some(PlayerActor { controller_class, controller_path, index, pawn }));
    }
    Ok(None)
}

fn read_scalar_object(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<ObjRef> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
        return None;
    }
    match space.read(o, PropAddr::scalar(p)).ok()? {
        Value::Object(opt) => *opt,
        _ => None,
    }
}

/// The Matinee op class (NATIVE_KISMET_MATINEE.md: the op binds its group actors through object-variable links).
pub const MATINEE_OP_CLASS: &str = "Engine.SeqAct_Interp";

/// Pure read-only export-class table built for one sublevel package without mutating `Vm`.
struct SublevelExportScan {
    /// Unique class path strings referenced by exports in this sublevel, in first-seen export order.
    classes: Vec<String>,
    /// Valid exports in exact export index order: `(1-based export index, index into `classes`)`.
    exports: Vec<(i32, usize)>,
    /// Unreadable class references: `format!("class reference {} ({e})", entry.class) -> count`.
    bad_class_refs: ow_core::DetMap<String, usize>,
}

/// Scans one sublevel package's export table read-only, caching `entry.class` path resolution once per distinct
/// class reference instead of once per export.
fn scan_sublevel_export_classes(pkg: &Package) -> Result<SublevelExportScan, String> {
    let mut classes: Vec<String> = Vec::new();
    let mut exports: Vec<(i32, usize)> = Vec::new();
    let mut bad_class_refs: ow_core::DetMap<String, usize> = ow_core::DetMap::new();
    let mut class_cache: ow_core::DetMap<i32, Result<usize, String>> = ow_core::DetMap::new();
    for (i, entry) in pkg.exports.iter().enumerate() {
        if entry.class == 0 {
            continue;
        }
        let index = i32::try_from(i + 1).map_err(|e| e.to_string())?;
        let resolved = class_cache.entry(entry.class).or_insert_with(|| match pkg.path_of(entry.class) {
            Ok(class) => {
                let id = classes.len();
                classes.push(class);
                Ok(id)
            }
            Err(e) => Err(format!("class reference {} ({e})", entry.class)),
        });
        match resolved {
            Ok(class_idx) => exports.push((index, *class_idx)),
            Err(msg) => *bad_class_refs.entry(msg.clone()).or_insert(0) += 1,
        }
    }
    Ok(SublevelExportScan {
        classes,
        exports,
        bad_class_refs,
    })
}

/// The actors a Matinee op in the placed actors' map files names through an object-variable link: every
/// `SeqAct_Interp` (or subclass) export of those files is loaded, and each linked variable is read
/// ([`read_op_variables`]). Any link counts, not only the one whose description is a group name, so the bound set errs
/// towards "may be driven". Whatever the scan cannot read is counted ([`MatineeBindings::complete`] is then false and
/// every interpolating actor is `Unknown`): an export whose class does not resolve or whose class reference cannot be
/// read (it might be a Matinee op), an op
/// whose `VariableLinks` is not an array of links, and a linked variable that may hold an actor the scan cannot see.
/// Loads the ops and their variables into the world's object space.
///
/// Sublevel export-class table extraction runs concurrently across independent sublevels via `std::thread::scope`
/// (gated by [`SUBLEVEL_PARALLEL_THRESHOLD`]) and folds into `vm` in exact sorted `PackageId` and export order.
pub fn matinee_bound(vm: &mut Vm, packages: &ow_core::DetSet<ow_package::PackageId>) -> Result<MatineeBindings, String> {
    matinee_bound_with_threshold(vm, packages, SUBLEVEL_PARALLEL_THRESHOLD)
}

pub(crate) fn matinee_bound_with_threshold(
    vm: &mut Vm,
    packages: &ow_core::DetSet<ow_package::PackageId>,
    threshold: usize,
) -> Result<MatineeBindings, String> {
    let mut out = MatineeBindings::default();
    let Ok(op_class) = vm.find_class(MATINEE_OP_CLASS) else {
        return Ok(out);
    };
    let sublevels: Vec<(PackageId, Arc<Package>)> = packages
        .iter()
        .map(|&package| (package, vm.defs.packages().shared(package)))
        .collect();
    let scans = parallel_map_sublevels(&sublevels, threshold, |(_, pkg)| scan_sublevel_export_classes(pkg));

    let mut is_op: ow_core::DetMap<String, Option<bool>> = ow_core::DetMap::new();
    for ((package, _), scan_result) in sublevels.into_iter().zip(scans) {
        let scan = scan_result?;
        for (reason, count) in scan.bad_class_refs {
            *out.unresolved_classes.entry(reason).or_insert(0) += count;
        }
        let mut local_is_op: Vec<Option<Option<bool>>> = vec![None; scan.classes.len()];
        for (index, class_idx) in scan.exports {
            let op = match local_is_op[class_idx] {
                Some(known) => known,
                None => {
                    let class = &scan.classes[class_idx];
                    let known = match is_op.get(class) {
                        Some(&known) => known,
                        None => {
                            let known = vm.find_class(class).ok().map(|c| vm.space.classes.is_child_of(c, op_class));
                            is_op.insert(class.clone(), known);
                            known
                        }
                    };
                    local_is_op[class_idx] = Some(known);
                    known
                }
            };
            match op {
                Some(true) => {}
                Some(false) => continue,
                None if NOT_OP_CLASSES.contains(&scan.classes[class_idx].as_str()) => continue,
                None => {
                    *out.unresolved_classes.entry(scan.classes[class_idx].clone()).or_insert(0) += 1;
                    continue;
                }
            }
            let Some(o) = vm.defs.resolve_ref(&mut vm.space, package, index).map_err(|e| e.to_string())? else {
                continue;
            };
            out.ops += 1;
            read_op_variables(vm, o, &mut out)?;
        }
    }
    Ok(out)
}

/// Export classes the VM's class table does not resolve that are known not to be Kismet ops: the package objects
/// (groups) of a map file, its BSP polygons, its baked shadow and light maps, and Gearbox's wiring mesh (seen in
/// Sanctuary's level files; each is engine data with no UnrealScript class, while every Kismet op derives from the
/// script class `Engine.SequenceOp`). Any other unresolved class makes the scan incomplete.
pub const NOT_OP_CLASSES: [&str; 5] = [
    "Core.Package",
    "Engine.Polys",
    "Engine.LightMapTexture2D",
    "Engine.ShadowMap1D",
    "GearboxFramework.WiringMesh",
];

/// The variable classes known to hold no actor: the Matinee data, the scalar variables, and BL2's two day/night
/// variables (seen linked to Sanctuary's ops; by name, they hold a rate and a time of day).
pub const NO_ACTOR_VARIABLES: [&str; 11] = [
    "Engine.InterpData",
    "Engine.SeqVar_Bool",
    "Engine.SeqVar_Float",
    "Engine.SeqVar_Int",
    "Engine.SeqVar_String",
    "Engine.SeqVar_Vector",
    "Engine.SeqVar_Name",
    "Engine.SeqVar_RandomFloat",
    "Engine.SeqVar_RandomInt",
    "WillowGame.WillowSeqVar_DayNightCycleRate",
    "WillowGame.WillowSeqVar_TimeOfDay",
];

/// Reads Matinee op `op`'s linked variables into `out` (module notes of [`matinee_bound`]):
/// - `Engine.SeqVar_Object`: its `ObjValue` is bound, or it counts as empty;
/// - `Engine.SeqVar_ObjectList` / `Engine.SeqVar_ObjectVolume` (when `ObjList` is declared): every actor in
///   `ObjList` (and `ObjValue`) is bound cleanly;
/// - `Engine.SeqVar_Named` (when `op` lives inside a `Sequence` or `FindVarName` is set): resolves matching
///   `VarName` variables along `op`'s owning `Sequence` chain (`matinee::resolve_named_variable_actors`);
/// - `Engine.SeqVar_Player`: binds `ObjValue` and live local player pawns/controllers;
/// - `Engine.SeqVar_External`: resolves linked variables from its outer `Sequence`'s matching `VariableLinks`;
/// - `NO_ACTOR_VARIABLES`: counted in `unresolved` only;
/// - any other unread variable class (or undeclared toy subclass): counted in `unreadable`, `unresolved`, and
///   `skipped_unreadable_vars`.
pub fn read_op_variables(vm: &mut Vm, op: ObjRef, out: &mut MatineeBindings) -> Result<(), String> {
    let Some(Value::Array(links)) = read(&vm.space, op, "VariableLinks") else {
        out.unreadable_ops += 1;
        return Ok(());
    };
    let mut variables = Vec::new();
    for link in links.iter() {
        match field(&vm.space, link, "LinkedVariables") {
            Some(Value::Array(vars)) => variables.extend(vars.iter().filter_map(|v| match v {
                Value::Object(Some(r)) => Some(*r),
                _ => None,
            })),
            _ => {
                out.unreadable_ops += 1;
                return Ok(());
            }
        }
    }
    let op_has_sequence_outer = vm.space.heap.get(op).ok().and_then(|o| o.outer).is_some();
    let decode_extended = vm.parity == ParityMode::Off;
    for var in variables {
        vm.defs.ensure_loaded(&mut vm.space, var).map_err(|e| e.to_string())?;
        let var_class_id = vm.space.heap.get(var).map_err(|e| e.to_string())?.class;
        let class = ow_attr::eval::class_path(&vm.space, var);
        let bind_actor = |actor: ObjRef, out: &mut MatineeBindings| {
            out.bound.insert(actor);
            out.by_actor.entry(actor).or_default().insert(op);
        };
        if class == OBJECT_VARIABLE_CLASS {
            match read(&vm.space, var, "ObjValue") {
                Some(Value::Object(Some(actor))) => bind_actor(actor, out),
                Some(Value::Object(None)) => out.empty += 1,
                _ => {
                    out.unreadable += 1;
                    *out.unresolved.entry(class.clone()).or_insert(0) += 1;
                    *out.skipped_unreadable_vars.entry(class).or_insert(0) += 1;
                }
            }
            continue;
        }
        // Extended SeqVar_* decoding is Off-only so ParityMode::Reference remains strictly conservative
        // (keeping MatineeBindings::complete() false on subclasses, SeqVar_Named, SeqVar_External, etc.).
        if decode_extended {
            if matinee::is_class_or_child(&vm.space, var_class_id, &class, matinee::OBJECT_LIST_VARIABLE_CLASS)
                || matinee::is_class_or_child(&vm.space, var_class_id, &class, matinee::OBJECT_VOLUME_VARIABLE_CLASS)
            {
                if let Some(Value::Array(items)) = read(&vm.space, var, "ObjList") {
                    let mut bound_any = false;
                    for item in items.iter() {
                        if let Value::Object(Some(actor)) = item {
                            bind_actor(*actor, out);
                            bound_any = true;
                        }
                    }
                    if let Some(Value::Object(Some(actor))) = read(&vm.space, var, "ObjValue") {
                        bind_actor(actor, out);
                        bound_any = true;
                    }
                    if !bound_any {
                        out.empty += 1;
                    }
                    continue;
                }
                // Subclass without a declared `ObjList` (e.g. minimal toy fixture): fall through to unreadable accounting.
            } else if matinee::is_class_or_child(&vm.space, var_class_id, &class, matinee::NAMED_VARIABLE_CLASS) {
                let find_name = match read(&vm.space, var, "FindVarName") {
                    Some(Value::Name(n)) => {
                        let s = vm.space.names.text(n);
                        (!s.is_empty() && s != "None").then(|| s.into_owned())
                    }
                    Some(Value::Str(s)) => (!s.is_empty() && s.as_ref() != "None").then(|| s.to_string()),
                    _ => None,
                };
                if op_has_sequence_outer || find_name.is_some() {
                    let mut bound_any = false;
                    if let Some(target_name) = find_name {
                        for actor in matinee::resolve_named_variable_actors(&vm.space, op, &target_name) {
                            bind_actor(actor, out);
                            bound_any = true;
                        }
                    }
                    if !bound_any {
                        out.empty += 1;
                    }
                    continue;
                }
                // Detached SeqVar_Named with neither owning Sequence nor FindVarName: fall through to unreadable.
            } else if matinee::is_class_or_child(&vm.space, var_class_id, &class, matinee::PLAYER_VARIABLE_CLASS) {
                let players = matinee::resolve_player_variable_actors(&vm.space, vm, var);
                if players.is_empty() {
                    out.empty += 1;
                } else {
                    for actor in players {
                        bind_actor(actor, out);
                    }
                }
                continue;
            } else if matinee::is_class_or_child(&vm.space, var_class_id, &class, matinee::EXTERNAL_VARIABLE_CLASS) {
                let mut visited = ow_core::DetSet::new();
                let resolved = matinee::resolve_external_variable_actors(vm, var, &mut visited);
                if resolved.is_empty() {
                    out.empty += 1;
                } else {
                    for actor in resolved {
                        bind_actor(actor, out);
                    }
                }
                continue;
            }
        }

        match read(&vm.space, var, "ObjValue") {
            Some(Value::Object(value)) => {
                if let Some(actor) = value {
                    bind_actor(actor, out);
                }
                out.unreadable += 1;
                *out.unresolved.entry(class.clone()).or_insert(0) += 1;
                *out.skipped_unreadable_vars.entry(class).or_insert(0) += 1;
            }
            _ => {
                if !NO_ACTOR_VARIABLES.contains(&class.as_str()) {
                    out.unreadable += 1;
                    *out.skipped_unreadable_vars.entry(class.clone()).or_insert(0) += 1;
                }
                *out.unresolved.entry(class).or_insert(0) += 1;
            }
        }
    }
    Ok(())
}

/// [`matinee_bound`], then each op's start from the Kismet graph ([`matinee::start_of`]; lane H-MATINEE), returning
/// both the bindings and the [`matinee::KismetGraph`].
pub fn scan_matinee_with_graph(
    vm: &mut Vm,
    packages: &ow_core::DetSet<ow_package::PackageId>,
) -> Result<(MatineeBindings, matinee::KismetGraph), String> {
    let mut bindings = matinee_bound(vm, packages).map_err(|e| format!("reading the Matinee bindings: {e}"))?;
    let graph = matinee::read_graph(vm, packages).map_err(|e| format!("reading the Kismet graph: {e}"))?;
    for &op in &graph.matinee {
        bindings.starts.insert(op, matinee::start_of(&graph, op));
    }
    Ok((bindings, graph))
}

/// [`matinee_bound`], then each op's start from the Kismet graph ([`matinee::start_of`]; lane H-MATINEE).
pub fn scan_matinee(vm: &mut Vm, packages: &ow_core::DetSet<ow_package::PackageId>) -> Result<MatineeBindings, String> {
    let (bindings, _) = scan_matinee_with_graph(vm, packages)?;
    Ok(bindings)
}

/// The packages of the levels the map load placed (review r1 of #436): the loader's own level list
/// (`MapReport::levels`, the summary's `levels`), so a streaming level with no placed actor is scanned too. Checks
/// already-loaded packages read-only first to avoid redundant loads, falling back to `load` only if absent.
pub fn level_packages(vm: &mut Vm, summary: &LoadSummary) -> Result<ow_core::DetSet<ow_package::PackageId>, String> {
    let mut out = ow_core::DetSet::new();
    let mut seen: ow_core::DetSet<String> = ow_core::DetSet::new();
    for (level, ..) in &summary.levels {
        let stem = canonical_package_stem(level);
        if !seen.insert(stem) {
            continue;
        }
        let name = PackageName::parse(level).map_err(|e| format!("{level}: {e}"))?;
        let id = match vm.defs.packages().loaded_named(&name).map_err(|e| format!("{level}: {e}"))? {
            Some(id) => id,
            None => vm.defs.code_mut().1.load(&name).map_err(|e| format!("{level}: {e}"))?,
        };
        out.insert(id);
    }
    Ok(out)
}

/// What [`matinee_bound`] found.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatineeBindings {
    /// Matinee ops read.
    pub ops: usize,
    /// The actors their variables hold.
    pub bound: ow_core::DetSet<ObjRef>,
    /// Plain object variables holding nothing.
    pub empty: usize,
    /// Linked variables that are not plain object variables, by class.
    pub unresolved: ow_core::DetMap<String, usize>,
    /// Linked variables that may hold an actor the scan cannot see: a subclass of the object variable, or a class with
    /// no `ObjValue` that is not in [`NO_ACTOR_VARIABLES`].
    pub unreadable: usize,
    /// Structured counts of unreadable variable classes skipped during the Matinee scan (`class -> count`).
    pub skipped_unreadable_vars: ow_core::DetMap<String, usize>,
    /// Ops whose `VariableLinks` (or a link's `LinkedVariables`) is not an array.
    pub unreadable_ops: usize,
    /// Export classes in the map files that do not resolve, so whether they are Matinee ops is not known.
    pub unresolved_classes: ow_core::DetMap<String, usize>,
    /// For each bound actor, the ops that hold it (lane H-MATINEE).
    pub by_actor: ow_core::DetMap<ObjRef, ow_core::DetSet<ObjRef>>,
    /// How each op can start ([`matinee::start_of`]); filled after the scan from the Kismet graph ([`scan_matinee`]).
    pub starts: ow_core::DetMap<ObjRef, matinee::Start>,
}

impl MatineeBindings {
    /// The scan read everything that could bind an actor: no unreadable variable or op, no unresolved export class.
    pub fn complete(&self) -> bool {
        self.unreadable == 0 && self.unreadable_ops == 0 && self.unresolved_classes.is_empty()
    }
}

/// The object variable class whose `ObjValue` the scan reads.
pub const OBJECT_VARIABLE_CLASS: &str = "Engine.SeqVar_Object";

/// The record the host's physics step names.
pub const PHYSICS_RECORD: &str = "NATIVE_PLAYER_MOVEMENT.md";

/// The name of `o`'s `Physics` value in the property's enum, else its number.
fn physics_name(space: &ObjectSpace, o: ObjRef) -> String {
    let class = match space.heap.get(o) {
        Ok(obj) => obj.class,
        Err(_) => return "no Physics".into(),
    };
    let Some(p) = space.prop(class, "Physics") else {
        return "no Physics".into();
    };
    let Some(decl) = space.classes.decl(p) else {
        return "no Physics".into();
    };
    if decl.array_dim != 1 {
        return "no Physics".into();
    }
    let value = match space.read(o, PropAddr::scalar(p)) {
        Ok(Value::Byte(b)) => *b,
        _ => return "no Physics".into(),
    };
    let name = match decl.kind {
        PropKind::Byte { enum_: Some(e) } => space
            .classes
            .enum_layout(e)
            .and_then(|layout| layout.values().get(usize::from(value)).map(|n| space.names.text(*n).into_owned())),
        _ => None,
    };
    name.unwrap_or_else(|| format!("Physics {value}"))
}

/// What the Matinee scan says about one interpolating actor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Driver {
    /// A loaded Matinee op names it, and how that op starts was not worked out.
    Bound,
    /// No loaded Matinee op names it, and the scan was complete ([`MatineeBindings::complete`]).
    Unbound,
    /// The scan was not complete, so whether an op names it is not known.
    Unknown,
    /// Ops name it, and through the graph only a touch, a console command or nothing reaches any of them
    /// ([`matinee::Start::StartupUnknown`]; lane H-MATINEE); `touch` when a touch reaches one. The startup paths
    /// outside the graph are not ruled out, so its start is not known and it answers `NotYet` ([`physics_rule`]).
    StartupUnknown { touch: bool },
    /// The Kismet graph is incomplete (its reasons), so how the ops that name it start is not known.
    Incomplete(String),
    /// An op that names it starts from these level-load events ([`matinee::Start::AtLoad`]).
    AtLoad(String),
    /// An op that names it starts from these events, fired from outside the graph ([`matinee::Start::Outside`]).
    Outside(String),
}

impl Driver {
    /// The driver of `actor` from the scan. Over the ops that name it: one that starts at load wins, then one started
    /// from outside the graph, then one whose start was not worked out, then ops whose start is unknown.
    pub fn of(bindings: &MatineeBindings, actor: ObjRef) -> Driver {
        if !bindings.complete() {
            return Driver::Unknown;
        }
        if !bindings.bound.contains(&actor) {
            return Driver::Unbound;
        }
        let Some(ops) = bindings.by_actor.get(&actor).filter(|ops| !ops.is_empty()) else {
            return Driver::Bound;
        };
        let (mut load, mut outside, mut unknown, mut touch) = (Vec::new(), Vec::new(), false, false);
        for op in ops {
            match bindings.starts.get(op) {
                Some(matinee::Start::Incomplete(why)) => return Driver::Incomplete(why.clone()),
                Some(matinee::Start::AtLoad(e)) => load.extend(e.iter().cloned()),
                Some(matinee::Start::Outside(e)) => outside.extend(e.iter().cloned()),
                Some(matinee::Start::StartupUnknown { touch: t }) => touch |= *t,
                None => unknown = true,
            }
        }
        let joined = |mut v: Vec<String>| {
            v.sort();
            v.dedup();
            v.join(", ")
        };
        if !load.is_empty() {
            Driver::AtLoad(joined(load))
        } else if !outside.is_empty() {
            Driver::Outside(joined(outside))
        } else if unknown {
            Driver::Bound
        } else {
            Driver::StartupUnknown { touch }
        }
    }
}

/// The record of the Matinee playback.
pub const KISMET_RECORD: &str = "NATIVE_KISMET_MATINEE.md";
/// The record of the actor tick and the modes it hands to physics.
pub const ENGINE_RECORD: &str = "NATIVE_ENGINE_CORE.md";

/// The host's standalone static physics rule for one placed actor of class `class` in physics mode `mode` (lane
/// H-PHYSICS-MODES, decision 2026-11-19-22). `Ok` is a step that moves nothing; every other answer is a `NotYet`
/// naming its question.
/// - `PHYS_None`: nothing (the world does not call physics for it; answered for completeness).
/// - `PHYS_Interpolating`: in `ParityMode::Off`, an actor no loaded Matinee op names moves nothing. In
///   `ParityMode::Reference` it answers `NotYet`: the C++ reference has no host physics to stand in (rule R3). An
///   actor a Matinee op names answers `NotYet` in every case here; when [`matinee::MatineeRuntime`] is installed via
///   [`install_physics_with_matinee`], managed ops are stepped by the runtime and inactive ops do not block physics.
/// - `PHYS_Walking` and `PHYS_Falling`: `NotYet` (walking step and non-player movement unread).
/// - `PHYS_NavMeshWalking` (Gearbox's), `PHYS_Rotating` (no own-words reading of rotating physics in
///   `NATIVE_ENGINE_CORE.md`), and every other mode: `NotYet` (not read).
pub fn physics_rule(mode: &str, class: &str, driver: &Driver, parity: ParityMode) -> Result<(), ow_core::NotYet> {
    use ow_core::NotYet;
    match mode {
        "PHYS_None" => Ok(()),
        "PHYS_Interpolating" => match driver {
            Driver::Unbound if parity == ParityMode::Off => Ok(()),
            Driver::Unbound => Err(NotYet::not_ported(
                format!("the host's interpolating physics for an unbound {class} in Reference (the C++ has no host)"),
                KISMET_RECORD,
            )),
            Driver::StartupUnknown { touch } => Err(NotYet::not_read(
                format!(
                    "the startup of the Matinee op binding an interpolating {class}, which the Kismet graph does not \
                     start at load: whether a startup path outside the graph starts it, a script calling its \
                     SetPosition{}",
                    if *touch { ", or a touch from an actor spawned overlapping its trigger" } else { "" }
                ),
                KISMET_RECORD,
            )),
            Driver::Incomplete(why) => Err(NotYet::not_read(
                format!("how the Matinee op binding an interpolating {class} starts: the Kismet graph is incomplete ({why})"),
                KISMET_RECORD,
            )),
            Driver::AtLoad(events) => Err(NotYet::layer_absent(
                format!(
                    "the level-load event ({events}) that starts a Matinee op binding an interpolating {class}, and that \
                     op's playback"
                ),
                "Kismet in the world (its level-load events and Matinee playback)",
                KISMET_RECORD,
            )),
            Driver::Outside(events) => Err(NotYet::not_read(
                format!(
                    "whether {events}, fired from outside the Kismet graph, fires while the map loads and starts a \
                     Matinee op binding an interpolating {class}"
                ),
                KISMET_RECORD,
            )),
            Driver::Bound => Err(NotYet::layer_absent(
                format!("the Matinee playback that moves a bound interpolating {class}"),
                "Kismet and Matinee playback in the world",
                KISMET_RECORD,
            )),
            Driver::Unknown => Err(NotYet::not_read(
                format!(
                    "whether a Matinee op names an interpolating {class} (an op links a variable the scan cannot read)"
                ),
                KISMET_RECORD,
            )),
        },
        "PHYS_Walking" | "PHYS_Falling" => Err(NotYet::not_read(
            format!(
                "the {mode} physics of a placed {class}: the walking and falling step of a pawn that is not the \
                 player's, its movement values and its controller's acceleration"
            ),
            PHYSICS_RECORD,
        )),
        "PHYS_NavMeshWalking" => Err(NotYet::not_read(
            format!("the nav-mesh walking physics (a Gearbox mode) of a placed {class}"),
            ENGINE_RECORD,
        )),
        "PHYS_Rotating" => Err(NotYet::not_read(
            format!(
                "the rotating physics of a placed {class}: how RotationRate x DeltaTime becomes rotator units, \
                 DesiredRotation, and a turn that collision blocks"
            ),
            ENGINE_RECORD,
        )),
        other => Err(NotYet::not_read(format!("the {other} physics of a placed {class}"), ENGINE_RECORD)),
    }
}

/// Evaluates the host's physics step for one actor with an installed [`matinee::MatineeRuntime`] (write-free).
/// - In `ParityMode::Reference`, delegates unchanged to [`physics_rule`] (rule R3).
/// - In `ParityMode::Off`, `PHYS_Interpolating` actors bound solely by ops managed in `runtime` do not block physics
///   while inactive and are updated by `MatineeRuntime::tick` when active; incomplete scans/graphs, unmanaged ops,
///   and every unread mode (`PHYS_Rotating`, `PHYS_Walking`, `PHYS_Falling`, `PHYS_NavMeshWalking`, ...) stay `NotYet`.
pub fn physics_step_with_matinee(
    vm: &Vm,
    actor: ObjRef,
    bindings: &MatineeBindings,
    runtime: &matinee::MatineeRuntime,
) -> Result<(), ow_core::NotYet> {
    let mode = physics_name(&vm.space, actor);
    let class = ow_attr::eval::class_path(&vm.space, actor);
    if vm.parity != ParityMode::Off || mode != "PHYS_Interpolating" {
        let driver = Driver::of(bindings, actor);
        return physics_rule(&mode, &class, &driver, vm.parity);
    }
    if !bindings.complete() && !runtime.is_live_play_diagnostics() {
        return physics_rule(&mode, &class, &Driver::Unknown, vm.parity);
    }
    if !bindings.bound.contains(&actor) {
        return Ok(());
    }
    let Some(ops) = bindings.by_actor.get(&actor).filter(|ops| !ops.is_empty()) else {
        if runtime.is_live_play_diagnostics() {
            return Ok(());
        }
        return physics_rule(&mode, &class, &Driver::Bound, vm.parity);
    };
    let _any_active = runtime.check_actor_ops(vm, &class, ops)?;
    Ok(())
}

/// Installs the host's physics step on `world` (`World::set_physics_step`): [`physics_rule`] for each actor, with
/// `bindings` from [`matinee_bound`] over the loaded map, in the world VM's parity mode. While the scan is not
/// complete ([`MatineeBindings::complete`]), every interpolating actor is [`Driver::Unknown`].
pub fn install_physics(world: &mut World, bindings: MatineeBindings) -> Result<(), String> {
    let bindings = Rc::new(bindings);
    world
        .set_physics_step(Rc::new(move |vm: &mut Vm, actor: ObjRef, _dt: f32| {
            let mode = physics_name(&vm.space, actor);
            let driver = Driver::of(&bindings, actor);
            let class = ow_attr::eval::class_path(&vm.space, actor);
            physics_rule(&mode, &class, &driver, vm.parity).map_err(VmError::NotYet)
        }))
        .map_err(|e| e.to_string())
}

/// Executes the host's physics step for one actor with an installed [`matinee::MatineeRuntime`] (lane H-WORLD-TICK2):
/// - In `ParityMode::Reference`, delegates write-free and load-free to [`physics_rule`] (rule R3).
/// - In `ParityMode::Off`:
///   - `PHYS_None`: no-op.
///   - `PHYS_Interpolating`: delegates to [`physics_step_with_matinee`].
///   - `PHYS_Rotating`: runs `ow_world::world::physics::perform_physics_rotating` (§2, UNVERIFIED in game).
///   - `PHYS_Walking`: runs `ow_world::world::physics::perform_physics_walking` (§4, UNVERIFIED in game; skips the
///     host-`Mover`-driven local player pawn when `NoLevelBaseSearch` is active and `Base` is `None`).
///   - `PHYS_Falling`: when a `WorldCollisionProvider` is installed, runs
///     `ow_world::world::physics::perform_physics_falling` (skipping the host-`Mover`-driven local player pawn);
///     otherwise stays strictly `NotYet` via [`physics_rule`] (UNVERIFIED in game).
///   - `PHYS_NavMeshWalking`: runs `ow_world::world::physics::perform_physics_nav_mesh_walking` (§4, UNVERIFIED in game).
///   - Every other mode (`PHYS_Projectile`, ...) stays strictly `NotYet` via [`physics_rule`].
pub fn run_physics_step_with_matinee(
    vm: &mut Vm,
    actor: ObjRef,
    dt: f32,
    bindings: &MatineeBindings,
    runtime: &matinee::MatineeRuntime,
) -> Result<(), VmError> {
    let mode = physics_name(&vm.space, actor);
    if vm.parity != ParityMode::Off {
        let driver = Driver::of(bindings, actor);
        let class = ow_attr::eval::class_path(&vm.space, actor);
        return physics_rule(&mode, &class, &driver, vm.parity).map_err(VmError::NotYet);
    }
    let live_off = runtime.is_live_play_diagnostics();
    let res = match mode.as_str() {
        "PHYS_None" => Ok(()),
        "PHYS_Interpolating" => physics_step_with_matinee(vm, actor, bindings, runtime).map_err(VmError::NotYet),
        "PHYS_Rotating" => ow_world::world::physics::perform_physics_rotating(vm, actor, dt),
        "PHYS_Walking" => {
            if is_host_mover_driven_player_pawn(vm, actor) {
                Ok(())
            } else {
                ow_world::world::physics::perform_physics_walking(vm, actor, dt)
            }
        }
        "PHYS_Falling" if ow_world::world::physics::world_collision_provider(vm).is_some() => {
            if is_host_mover_driven_player_pawn(vm, actor) {
                Ok(())
            } else {
                ow_world::world::physics::perform_physics_falling(vm, actor, dt)
            }
        }
        "PHYS_NavMeshWalking" => ow_world::world::physics::perform_physics_nav_mesh_walking(vm, actor, dt),
        _ => {
            let driver = Driver::of(bindings, actor);
            let class = ow_attr::eval::class_path(&vm.space, actor);
            physics_rule(&mode, &class, &driver, vm.parity).map_err(VmError::NotYet)
        }
    };
    match res {
        Ok(()) => Ok(()),
        Err(VmError::NotYet(ny)) if live_off => {
            let class = ow_attr::eval::class_path(&vm.space, actor);
            record_deferred_physics(vm, &mode, &class, &compact_not_yet_tag(&ny));
            Ok(())
        }
        Err(other) => Err(other),
    }
}

/// Whether `actor` is a live local player's possessed pawn whose 3D walking/floor physics is owned by `ow-host`'s H4
/// `Mover` (no VM floor `Base`, `NoLevelBaseSearch` active, `ParityMode::Off` only; UNVERIFIED).
fn is_host_mover_driven_player_pawn(vm: &Vm, actor: ObjRef) -> bool {
    if vm.parity != ParityMode::Off
        || vm.service::<ow_world::world::set_physics::NoLevelBaseSearch>().is_none()
        || read_scalar_object(&vm.space, actor, "Base").is_some()
    {
        return false;
    }
    let Ok(actors) = ow_world::actors::actors_of(vm) else {
        return false;
    };
    let Ok(guard) = actors.try_borrow() else {
        return false;
    };
    guard.local_players().iter().any(|&ctrl| {
        vm.space.heap.get(ctrl).is_ok_and(|o| !o.destroyed)
            && read_scalar_object(&vm.space, ctrl, "Pawn") == Some(actor)
    })
}

/// Installs the host's physics step together with [`matinee::MatineeRuntime`] (lanes H-WORLD-TICK1 & H-WORLD-TICK2):
/// - Sets `World::set_physics_step` using [`run_physics_step_with_matinee`].
/// - Registers an Off-only per-tick hook ([`MATINEE_TICK_HOOK_KEY`]) via `ow_world::world::add_tick_hook` so active
///   and level-load `SeqAct_Interp` ops advance once per `World::tick(dt)`. No-op for the hook in `Reference`.
pub fn install_physics_with_matinee(
    world: &mut World,
    bindings: MatineeBindings,
    runtime: Rc<RefCell<matinee::MatineeRuntime>>,
) -> Result<(), String> {
    let bindings = Rc::new(bindings);
    let phys_rt = Rc::clone(&runtime);
    world
        .set_physics_step(Rc::new(move |vm: &mut Vm, actor: ObjRef, dt: f32| {
            let rt = phys_rt.try_borrow().map_err(|_| VmError::ServiceBorrowed("MatineeRuntime"))?;
            run_physics_step_with_matinee(vm, actor, dt, &bindings, &rt)
        }))
        .map_err(|e| e.to_string())?;
    let tick_rt = runtime;
    ow_world::world::add_tick_hook(
        &mut world.vm,
        MATINEE_TICK_HOOK_KEY,
        Rc::new(move |vm: &mut Vm, dt: f32| {
            let mut rt = tick_rt.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("MatineeRuntime"))?;
            rt.tick(vm, dt)
        }),
    )
    .map_err(|e| e.to_string())
}

/// The balance inputs of the play world: a host choice (normal playthrough, one player, level 1, no overpower), as
/// `ow-cli`'s combat run uses. The game reads them from the save; the play mode has no save yet.
pub fn play_balance() -> Result<BalanceState, String> {
    let snapshot = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .map_err(|e| e.to_string())?;
    Ok(BalanceState::new(snapshot))
}

/// Host-level Off-only `SpawnCollision` stand-in (UNVERIFIED): reports no BSP blocking (the host's H4
/// `CollisionWorld` owns physical scene collision) and maps each placed map actor's primitive components to the
/// owning actor's world pivot bounds (`actor_bounds`) so distant unloaded map primitives (`StaticMeshComponent`, etc.)
/// are culled cleanly before their unloaded flags are read (`ow_world::placement::actor_walk`).
#[derive(Default)]
struct HostSpawnCollision {
    component_bounds: RefCell<ow_core::DetMap<ObjRef, ow_world::placement::Bounds>>,
}

impl HostSpawnCollision {
    fn index_world_actors(&self, vm: &Vm) {
        let Some(actors) = vm.service::<ow_world::actors::Actors>() else {
            return;
        };
        let Ok(actors) = actors.try_borrow() else {
            return;
        };
        let Ok(mut map) = self.component_bounds.try_borrow_mut() else {
            return;
        };
        let space = &vm.space;
        for &actor in actors.list() {
            let Ok((loc, _)) = transform(space, actor) else {
                continue;
            };
            let b = ow_world::placement::Bounds { min: loc, max: loc };
            if !b.is_sound() {
                continue;
            }
            let Ok(obj) = space.heap.get(actor) else {
                continue;
            };
            let cls = obj.class;
            if let Some(p) = space.prop(cls, "CollisionComponent")
                && let Ok(Value::Object(Some(comp))) = space.read(actor, PropAddr::scalar(p))
            {
                map.insert(*comp, b);
            }
            if let Some(p) = space.prop(cls, "Components")
                && let Ok(val) = space.read(actor, PropAddr::scalar(p))
            {
                for elem in val.elements().unwrap_or(&[]) {
                    if let Value::Object(Some(comp)) = elem {
                        map.insert(*comp, b);
                    }
                }
            }
        }
    }
}

impl ow_world::placement::SpawnCollision for HostSpawnCollision {
    fn box_test(
        &self,
        _extent: [f32; 3],
        _at: [f32; 3],
        _mode: ow_world::placement::Mode,
    ) -> Result<ow_world::placement::Test, VmError> {
        Ok(ow_world::placement::Test::Clear)
    }

    fn box_sweep(
        &self,
        _extent: [f32; 3],
        _start: [f32; 3],
        _end: [f32; 3],
    ) -> Result<ow_world::placement::Sweep, VmError> {
        Ok(ow_world::placement::Sweep::Clear)
    }

    fn point_sweep(&self, _start: [f32; 3], _end: [f32; 3]) -> Result<ow_world::placement::Sweep, VmError> {
        Ok(ow_world::placement::Sweep::Clear)
    }

    fn actor_bounds(
        &self,
        space: &ObjectSpace,
        primitive: ObjRef,
    ) -> Result<Option<ow_world::placement::Bounds>, VmError> {
        if let Ok(map) = self.component_bounds.try_borrow()
            && let Some(b) = map.get(&primitive).copied()
        {
            return Ok(Some(b));
        }
        let Some(owner) = space.heap.get(primitive).ok().and_then(|o| o.outer) else {
            return Ok(None);
        };
        let Ok((loc, _)) = transform(space, owner) else {
            return Ok(None);
        };
        let b = ow_world::placement::Bounds { min: loc, max: loc };
        Ok(b.is_sound().then_some(b))
    }

    fn holds_no_geometry(&self) -> bool {
        true
    }
}

/// Off-only default `MissionConditionAnswers` for standalone `ow-host` worlds without an active save/mission bridge
/// (all missions are `NotStarted` and not complete; UNVERIFIED).
struct HostEmptyMissionConditions;

impl ow_vm::mission_conditions::MissionConditionAnswers for HostEmptyMissionConditions {
    fn verdict(&self, vm: &Vm, condition: ObjRef) -> Result<bool, VmError> {
        let cls = vm.space.heap.get(condition)?.class;
        if let Some(p) = vm.space.prop(cls, "MissionStatesToLinkTo")
            && let Ok(Value::Struct(s)) = vm.space.read(condition, PropAddr::scalar(p))
            && let Some(layout) = vm.space.classes.struct_layout(s.ty)
            && let Some(id) = vm.space.names.find("bNotStarted")
            && let Some((idx, _)) = layout.field(id)
            && let Some(Value::Bool(b)) = s.fields.get(idx as usize)
        {
            return Ok(*b);
        }
        Ok(false)
    }

    fn mission_complete(&self, _vm: &Vm, _mission: ObjRef) -> Result<bool, VmError> {
        Ok(false)
    }
}

/// Registers the Off-mode native packs and engine services required for map bring-up and local-player spawn,
/// matching `ow-cli`'s `combat::world` and `combat::map_route::build`. No-op in `ParityMode::Reference`.
pub fn register_host_off_packs(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    ow_world::world::online::register_offline_engine(vm)?;
    ow_world::world::physx_level::set_physx_level(vm, ow_world::world::physx_level::HARNESS_PHYSX_LEVEL)?;
    ow_inventory::equip::material_instances::register(vm)?;
    ow_inventory::attach_mesh::bind_engine_attach(vm)?;
    ow_inventory::manager::register_iterators(vm)?;
    ow_inventory::pickup::register_get_inventory_pawn(vm)?;
    ow_inventory::link6::register_play_ak_event(vm)?;
    ow_inventory::equip::natives::register_remove_modifier(vm)?;
    ow_behavior::kernel::register_get_behavior_context(vm)?;
    ow_combat::starting_values::preload_kinds(vm)?;
    ow_combat::links5_13_14::install_queries(vm)?;
    ow_combat::links5_13_14::bind_resolve_context(vm)?;
    ow_combat::protection_timer::bind_add_modifier(vm)?;
    ow_skills::action_skill::special_move::register(vm)?;
    ow_skills::action_skill::register_get_sm_component(vm)?;
    ow_ai::awareness::vm::Pack.register(vm)?;
    ow_inventory::globals::register(vm)?;
    ow_behavior::kernel::natives::register_kernel_getter(vm)?;
    // Standalone map login / player-spawn natives (Off only, keep-existing — registered AFTER combat/skills/inventory
    // packs so verified crate bindings like Pawn.SetAnchor and Controller.IsUsingVehicleEx are never shadowed; UNVERIFIED).
    ow_world::world::player_login::register(vm)?;
    // Host-level spawn placement collision stand-in and opt-in headless harness services matching `ow-cli`'s
    // `slice_gate` (Off only; UNVERIFIED).
    let host_col = Rc::new(HostSpawnCollision::default());
    vm.add_service(Rc::clone(&host_col))?;
    ow_world::placement::install_collision(vm, host_col)?;
    ow_world::world::set_physics::enable_no_level_base_search(vm)?;
    ow_world::world::set_base::enable_coincident_turned_hard_attach(vm)?;
    ow_world::world::proxy_natives::enable_nothing_touched(vm)?;
    ow_world::world::actor_trace::enable_no_level_world_geometry_trace_miss(vm)?;
    ow_combat::bcyl_tail::enable_trace_component_miss(vm)?;
    ow_combat::combat_music::enable_threat_model_no_op(vm)?;
    ow_combat::bleed_natives::enable_headless_presentation(vm)?;
    ow_combat::bleed_natives::enable_headless_no_geometry_teleport(vm)?;
    ow_combat::xp::enable_headless_xp_presentation_no_op(vm)?;
    ow_combat::links5_13_14::enable_down_telemetry_no_op(vm)?;
    ow_inventory::link6::enable_audio_stand_in(vm)?;
    ow_inventory::pickup_targeting::enable_no_level_line_check(vm)?;
    if vm.service::<ow_vm::mission_conditions::MissionConditions>().is_none() {
        ow_vm::mission_conditions::install(vm, Rc::new(HostEmptyMissionConditions))?;
    }
    // Presentation-only UI movie queries/spawns (host Off only, keep-existing so `ow-mission`'s screen binding is never
    // shadowed; UNVERIFIED).
    if !vm.is_bound_in("WillowGame", "WillowGFxUIManager.GetPlayingMovie()") {
        vm.register_native_in(
            "WillowGame",
            "WillowGFxUIManager.GetPlayingMovie()",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "WillowGFxUIManager.GetPlayingMovie under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| VmError::Script {
                    function: "WillowGFxUIManager.GetPlayingMovie".into(),
                    message: "called without a WillowGFxUIManager receiver".into(),
                })?;
                if c.vm.space.heap.get(me)?.destroyed {
                    return Err(VmError::Script {
                        function: "WillowGFxUIManager.GetPlayingMovie".into(),
                        message: "receiver WillowGFxUIManager is destroyed".into(),
                    });
                }
                Ok(Value::Object(None))
            }),
        )?;
    }
    if !vm.is_bound_in("GearboxFramework", "GFxMovieDefinition.SpawnPlayerMovie(object,interface,object)") {
        vm.register_native_in(
            "GearboxFramework",
            "GFxMovieDefinition.SpawnPlayerMovie(object,interface,object)",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "GFxMovieDefinition.SpawnPlayerMovie under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| VmError::Script {
                    function: "GFxMovieDefinition.SpawnPlayerMovie".into(),
                    message: "called without a GFxMovieDefinition receiver".into(),
                })?;
                if c.vm.space.heap.get(me)?.destroyed {
                    return Err(VmError::Script {
                        function: "GFxMovieDefinition.SpawnPlayerMovie".into(),
                        message: "receiver GFxMovieDefinition is destroyed".into(),
                    });
                }
                Ok(Value::Object(None))
            }),
        )?;
    }
    // Editor sprite detach on Trigger spawn/init (presentation-only no-op in host Off; UNVERIFIED).
    if !vm.is_bound_in("Engine", "Trigger.TriggerDetachSprites()") {
        vm.register_native_in(
            "Engine",
            "Trigger.TriggerDetachSprites()",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "Trigger.TriggerDetachSprites under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| VmError::Script {
                    function: "Trigger.TriggerDetachSprites".into(),
                    message: "called without a Trigger receiver".into(),
                })?;
                if c.vm.space.heap.get(me)?.destroyed {
                    return Err(VmError::Script {
                        function: "Trigger.TriggerDetachSprites".into(),
                        message: "receiver Trigger is destroyed".into(),
                    });
                }
                Ok(Value::None)
            }),
        )?;
    }
    // `WillowPlayerPawn.GetAwesomeLevel()` / `WillowPawn.GetAwesomeLevel()` (host Off only, keep-existing; UNVERIFIED).
    for key in ["WillowPlayerPawn.GetAwesomeLevel()", "WillowPawn.GetAwesomeLevel()"] {
        if !vm.is_bound_in("WillowGame", key) {
            vm.register_native_in(
                "WillowGame",
                key,
                Rc::new(|c| {
                    if c.vm.parity != ParityMode::Off {
                        return Err(ow_core::NotYet::not_ported(
                            "WillowPlayerPawn.GetAwesomeLevel under ParityMode::Reference",
                            ow_world::world::player_login::RECORD,
                        )
                        .into());
                    }
                    let me = c.this.ok_or_else(|| VmError::Script {
                        function: "WillowPlayerPawn.GetAwesomeLevel".into(),
                        message: "called without a WillowPawn receiver".into(),
                    })?;
                    if c.vm.space.heap.get(me)?.destroyed {
                        return Err(VmError::Script {
                            function: "WillowPlayerPawn.GetAwesomeLevel".into(),
                            message: "receiver WillowPawn is destroyed".into(),
                        });
                    }
                    let cls = c.vm.space.heap.get(me)?.class;
                    let level = c
                        .vm
                        .space
                        .prop(cls, "AwesomeLevel")
                        .and_then(|p| c.vm.space.read(me, PropAddr::scalar(p)).ok())
                        .and_then(|v| match v {
                            Value::Int(n) => Some(*n),
                            Value::Float(f) => Some(*f as i32),
                            _ => None,
                        })
                        .unwrap_or(0);
                    Ok(Value::Int(level))
                }),
            )?;
        }
    }
    // `WillowPlayerController.ReloadDefaultSaveGame()` (host Off only, keep-existing; no save file loaded during
    // standalone map bring-up; UNVERIFIED).
    if !vm.is_bound_in("WillowGame", "WillowPlayerController.ReloadDefaultSaveGame()") {
        vm.register_native_in(
            "WillowGame",
            "WillowPlayerController.ReloadDefaultSaveGame()",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "WillowPlayerController.ReloadDefaultSaveGame under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| VmError::Script {
                    function: "WillowPlayerController.ReloadDefaultSaveGame".into(),
                    message: "called without a WillowPlayerController receiver".into(),
                })?;
                if c.vm.space.heap.get(me)?.destroyed {
                    return Err(VmError::Script {
                        function: "WillowPlayerController.ReloadDefaultSaveGame".into(),
                        message: "receiver WillowPlayerController is destroyed".into(),
                    });
                }
                Ok(Value::None)
            }),
        )?;
    }
    // `GearboxPlayerController.GenerateNewSessionGuid()` (host Off only, keep-existing; offline telemetry session GUID
    // no-op; UNVERIFIED).
    if !vm.is_bound_in("GearboxFramework", "GearboxPlayerController.GenerateNewSessionGuid()") {
        vm.register_native_in(
            "GearboxFramework",
            "GearboxPlayerController.GenerateNewSessionGuid()",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "GearboxPlayerController.GenerateNewSessionGuid under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| VmError::Script {
                    function: "GearboxPlayerController.GenerateNewSessionGuid".into(),
                    message: "called without a GearboxPlayerController receiver".into(),
                })?;
                if c.vm.space.heap.get(me)?.destroyed {
                    return Err(VmError::Script {
                        function: "GearboxPlayerController.GenerateNewSessionGuid".into(),
                        message: "receiver GearboxPlayerController is destroyed".into(),
                    });
                }
                Ok(Value::None)
            }),
        )?;
    }
    // `WillowLeviathanService.NewPlaySession(object)` and `IsLeviathanEnabled()` (host Off only, keep-existing;
    // offline telemetry no-op; UNVERIFIED).
    if !vm.is_bound_in("WillowGame", "WillowLeviathanService.NewPlaySession(object)") {
        vm.register_native_in(
            "WillowGame",
            "WillowLeviathanService.NewPlaySession(object)",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "WillowLeviathanService.NewPlaySession under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                Ok(Value::None)
            }),
        )?;
    }
    if !vm.is_bound_in("WillowGame", "WillowLeviathanService.IsLeviathanEnabled()") {
        vm.register_native_in(
            "WillowGame",
            "WillowLeviathanService.IsLeviathanEnabled()",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "WillowLeviathanService.IsLeviathanEnabled under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                Ok(Value::Bool(false))
            }),
        )?;
    }
    // `Engine.SkeletalMeshComponent.Blink(float,float)`: eyelid blink presentation animation triggered by
    // `WillowPawn.TryBlink` timer (~1.4s after spawn; host Off only, keep-existing; UNVERIFIED).
    if !vm.is_bound_in("Engine", "SkeletalMeshComponent.Blink(float,float)") {
        vm.register_native_in(
            "Engine",
            "SkeletalMeshComponent.Blink(float,float)",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "SkeletalMeshComponent.Blink under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| VmError::Script {
                    function: "SkeletalMeshComponent.Blink".into(),
                    message: "called without a SkeletalMeshComponent receiver".into(),
                })?;
                if c.vm.space.heap.get(me)?.destroyed {
                    return Err(VmError::Script {
                        function: "SkeletalMeshComponent.Blink".into(),
                        message: "receiver SkeletalMeshComponent is destroyed".into(),
                    });
                }
                Ok(Value::None)
            }),
        )?;
    }
    // `MissionTracker.IsDataValid()` / `ValidateData()` (host Off only, keep-existing so `ow-mission`'s bridge
    // bindings are never shadowed; reads/writes `bDataValidated`; UNVERIFIED).
    if !vm.is_bound_in("WillowGame", "MissionTracker.IsDataValid()") {
        vm.register_native_in(
            "WillowGame",
            "MissionTracker.IsDataValid()",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "MissionTracker.IsDataValid under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| VmError::Script {
                    function: "MissionTracker.IsDataValid".into(),
                    message: "called without a MissionTracker receiver".into(),
                })?;
                if c.vm.space.heap.get(me)?.destroyed {
                    return Err(VmError::Script {
                        function: "MissionTracker.IsDataValid".into(),
                        message: "receiver MissionTracker is destroyed".into(),
                    });
                }
                let cls = c.vm.space.heap.get(me)?.class;
                let valid = c
                    .vm
                    .space
                    .prop(cls, "bDataValidated")
                    .and_then(|p| c.vm.space.read(me, PropAddr::scalar(p)).ok())
                    .and_then(|v| match v {
                        Value::Bool(b) => Some(*b),
                        _ => None,
                    })
                    .unwrap_or(false);
                Ok(Value::Bool(valid))
            }),
        )?;
    }
    if !vm.is_bound_in("WillowGame", "MissionTracker.ValidateData()") {
        vm.register_native_in(
            "WillowGame",
            "MissionTracker.ValidateData()",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(ow_core::NotYet::not_ported(
                        "MissionTracker.ValidateData under ParityMode::Reference",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| VmError::Script {
                    function: "MissionTracker.ValidateData".into(),
                    message: "called without a MissionTracker receiver".into(),
                })?;
                let obj = c.vm.space.heap.get(me)?;
                if obj.destroyed {
                    return Err(VmError::Script {
                        function: "MissionTracker.ValidateData".into(),
                        message: "receiver MissionTracker is destroyed".into(),
                    });
                }
                let cls = obj.class;
                let undefined = c.vm.space.classes.get_layout(cls).is_none_or(|l| !l.is_defined());
                let short = c.vm.space.classes.get_layout(cls).is_some_and(|l| obj.slots.len() < l.slot_count() as usize);
                if undefined
                    || c.vm.defs.is_unloaded(&c.vm.space, me)
                    || c.vm.defs.is_failed(&c.vm.space, me)
                    || short
                {
                    return Err(ow_core::NotYet::not_ported(
                        "MissionTracker.ValidateData: receiver is not resident (a load is a write)",
                        ow_world::world::player_login::RECORD,
                    )
                    .into());
                }
                if let Some(p) = c.vm.space.prop(cls, "bDataValidated")
                    && !c.vm.defs.is_skipped_or_inherited(&c.vm.space, me, p)
                    && c.vm
                        .space
                        .classes
                        .decl(p)
                        .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Bool))
                {
                    c.vm.space.write(me, PropAddr::scalar(p), Value::Bool(true))?;
                }
                Ok(Value::None)
            }),
        )?;
    }
    Ok(())
}

fn host_script_err(message: String) -> VmError {
    VmError::Script { function: "ow-host map bring-up".into(), message }
}

fn record_harness_note(world: &mut World, notes: &mut Vec<String>, line: String) {
    notes.push(line.clone());
    world.vm.log.push(line);
}

/// Sets up the world's `WillowGlobals` object and pawn data manager in `ParityMode::Off`, matching
/// `combat::map_route::set_up_globals` (transparently logged as an UNVERIFIED harness input).
fn set_up_globals(world: &mut World, notes: &mut Vec<String>) -> Result<(), VmError> {
    record_harness_note(
        world,
        notes,
        format!(
            "harness input: the world's WillowGlobals from class defaults, TheGlobalsDefinition {GLOBALS_DEFINITION} \
             (host map bring-up, SLICE_MAPLOAD.md section 3 step 2; UNVERIFIED)"
        ),
    );
    let vm = &mut world.vm;
    let class = vm.find_class("WillowGame.WillowGlobals")?;
    let globals = ow_vm::interp::instantiate_from_defaults(vm, class)?;
    let path = ObjectPath::parse(GLOBALS_DEFINITION).map_err(|e| host_script_err(format!("{GLOBALS_DEFINITION}: {e}")))?;
    let found = vm.defs.find(&mut vm.space, &path);
    vm.log.extend(vm.defs.take_log());
    let definition = found?.ok_or_else(|| host_script_err(format!("{GLOBALS_DEFINITION}: no package holds it")))?;
    let loaded = vm.defs.ensure_loaded(&mut vm.space, definition);
    vm.log.extend(vm.defs.take_log());
    loaded?;
    ow_inventory::globals::globals_schemas(vm, globals, "the host world's globals set-up")?;
    let p = vm
        .space
        .prop(class, "TheGlobalsDefinition")
        .ok_or_else(|| host_script_err("WillowGlobals declares no TheGlobalsDefinition".into()))?;
    vm.space.write(globals, PropAddr::scalar(p), Value::Object(Some(definition)))?;
    world.query().try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.set_globals(globals);
    ow_world::world::pawn_data::set_up(&mut world.vm, globals)?;
    Ok(())
}

/// Classes constructed via UnrealScript `new` during `WillowCoopGameInfo` / `WillowPlayerController` / `WillowHUD`
/// bring-up whose CDOs must be resident before `spawn_play_actor` (`NATIVE_VM_INTERP_EVAL_GAPS.md`, UNVERIFIED).
const BRINGUP_NEW_CDOS: [&str; 4] = [
    "WillowGame.WillowPauseTicker",
    "Engine.MaterialInstanceConstant",
    "WillowGame.WillowGFxUIManager",
    "WillowGame.InstancedDesignerAttribute",
];

fn preload_bringup_cdos(world: &mut World, notes: &mut Vec<String>) -> Result<(), VmError> {
    record_harness_note(
        world,
        notes,
        format!(
            "harness input: preload CDOs for UnrealScript `new` during login bring-up ({}; UNVERIFIED)",
            BRINGUP_NEW_CDOS.join(", ")
        ),
    );
    for path in BRINGUP_NEW_CDOS {
        world.vm.defs.class_default(&mut world.vm.space, path)?;
        world.vm.log.extend(world.vm.defs.take_log());
    }
    Ok(())
}

/// Runs Off-mode `bring_up_map_for_play` (`RouteMode::EveryActor`, `reset_time: true`) and `spawn_play_actor`
/// (`NetIdAnswer::Empty`, `ROLE_SIMULATED_PROXY`) on a world whose map is already loaded, matching
/// `combat::map_route::build`. Logs every harness input transparently to `world.vm.log` and `notes`.
pub fn bring_up_play_world(
    world: &mut World,
    map: &str,
    default_game: Option<&str>,
    player: ObjRef,
    notes: &mut Vec<String>,
) -> Result<PlayBringUp, VmError> {
    bring_up_play_world_with(world, map, default_game, default_game, player, notes)
}

/// Runs Off-mode `bring_up_map_for_play_with` (passing both `default_game` and `default_server_game`) and
/// `spawn_play_actor` on a world whose map is already loaded.
pub fn bring_up_play_world_with(
    world: &mut World,
    map: &str,
    default_game: Option<&str>,
    default_server_game: Option<&str>,
    player: ObjRef,
    notes: &mut Vec<String>,
) -> Result<PlayBringUp, VmError> {
    let input = GameInfoOptions {
        map_name: map,
        options: "",
        portal: "",
        default_game,
        default_server_game,
    };
    let map_bring_up =
        bring_up_map_for_play_with(world, &input, BringUpOptions { reset_time: true, mode: RouteMode::EveryActor })?;
    let game = map_bring_up.game_info.game;
    let on_game: Vec<String> = map_bring_up
        .bring_up
        .failures
        .iter()
        .filter(|f| Some(f.actor) == game)
        .map(|f| format!("{}: {}", f.step, f.text.chars().take(160).collect::<String>()))
        .collect();
    record_harness_note(
        world,
        notes,
        format!(
            "harness input: host map bring-up {map}: game info {}, bring-up failures {} (counted and gone past, \
             SLICE_MAPLOAD.md Q4); on the game info: {}",
            map_bring_up.game_info.class,
            map_bring_up.bring_up.failures.len(),
            if on_game.is_empty() { "none".to_string() } else { on_game.join(" | ") }
        ),
    );
    record_harness_note(
        world,
        notes,
        format!(
            "harness input: the local-player spawn with URL text {map:?}, the empty net id and remote role \
             ROLE_SimulatedProxy (port answers, UNVERIFIED)"
        ),
    );
    let players = [player];
    let given = PlayActorInput {
        url: map,
        game_players: &players,
        net_id: NetIdAnswer::Empty,
        remote_role: Some(ROLE_SIMULATED_PROXY),
    };
    let play_actor = match spawn_play_actor(world, player, &given)? {
        PlayActorOutcome::Spawned(pa) => pa,
        PlayActorOutcome::LoginFailed { error } => return Err(host_script_err(format!("Login failed: {error}"))),
        other => return Err(host_script_err(format!("the local-player spawn answered {other:?}"))),
    };
    Ok(PlayBringUp { map_bring_up, play_actor })
}

/// A world over the store at `cooked` in `mode` with `map` loaded.
/// - In `ParityMode::Off`: registers the Core natives, behavior handlers, INT localization roots, and Off native
///   packs matching `combat::map_route::build`, wires `ow_vm::states::process_state`, sets up `WillowGlobals` and
///   `Engine.LocalPlayer`, runs `load_map`, `bring_up_map_for_play`, and `spawn_play_actor`, scans Matinee, and
///   installs [`install_physics_with_matinee`].
/// - In `ParityMode::Reference`: keeps the pre-existing `load_map`-only path with no Off packs, no bring-up, and
///   [`install_physics`] (rule R3).
/// Runs on the world thread.
pub fn build_installed(cooked: PathBuf, map: String, mode: ParityMode) -> Result<(World, LoadSummary), String> {
    let packages = PackageStore::open(cooked.clone()).map_err(|e| e.to_string())?;
    build_installed_with_packages(cooked, packages, map, mode)
}

/// [`build_installed`] reusing an already-opened [`PackageStore`] (for example from `defs.packages().preview_clone()`),
/// sharing already-loaded `Arc<Package>` handles, scanned package paths, and global-fallback caches with zero
/// redundant disk scans or `.upk` reloads, and prewarming any unloaded streaming sublevels concurrently before
/// `load_map`.
pub fn build_installed_with_packages(
    cooked: PathBuf,
    packages: PackageStore,
    map: String,
    mode: ParityMode,
) -> Result<(World, LoadSummary), String> {
    let started = Instant::now();
    let defs = DefStore::new(packages, IdentityPolicy::FirstInScanOrder, mode);
    let attrs = AttributeSystem::standard().map_err(|e| e.to_string())?;
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), mode);
    ow_vm::natives_core::register(&mut vm).map_err(|e| e.to_string())?;
    ow_behavior::handlers::Pack.register(&mut vm).map_err(|e| e.to_string())?;
    if mode != ParityMode::Reference {
        // Each root in its own case and install layout (`ow_core::install`, review r1 of #675).
        let roots = ow_core::install::localization_roots(&cooked).map_err(|e| format!("localization: {e}"))?;
        let backend = ow_world::world::localize::Localization::ready(roots, "INT", false).map_err(|e| e.to_string())?;
        vm.add_service(backend).map_err(|e| e.to_string())?;
    }
    let mut world = if mode == ParityMode::Off {
        let live_set_rot = HostLiveSetRotationPack;
        let hit = ow_combat::hit::Pack;
        let manager = ow_skills::action_skill::manager::Pack;
        let pawn_data = ow_world::world::pawn_data::Pack;
        let skill_tree = ow_skills::tree::init::Pack;
        let packs: [&dyn NativePack; 5] = [&live_set_rot, &hit, &manager, &pawn_data, &skill_tree];
        World::new(vm, play_balance()?, &packs).map_err(|e| e.to_string())?
    } else {
        World::new(vm, play_balance()?, &[]).map_err(|e| e.to_string())?
    };

    let name = PackageName::parse(&map).map_err(|e| format!("{map}: {e}"))?;
    if mode == ParityMode::Off {
        register_host_off_packs(&mut world.vm).map_err(|e| e.to_string())?;
        world
            .set_state_step(Rc::new(ow_vm::states::process_state))
            .map_err(|e| e.to_string())?;
        let mut harness_notes = Vec::new();
        set_up_globals(&mut world, &mut harness_notes).map_err(|e| e.to_string())?;
        record_harness_note(
            &mut world,
            &mut harness_notes,
            format!(
                "harness input: one {LOCAL_PLAYER_CLASS} from class defaults in GamePlayers, no actor (engine \
                 start-up's local player, NATIVE_MAP_LOAD.md section 6.1; UNVERIFIED)"
            ),
        );
        let player = make_local_player(&mut world, LOCAL_PLAYER_CLASS).map_err(|e| e.to_string())?;
        let _pinned_sublevels = prewarm_streaming_sublevels(world.vm.defs.packages(), &name);
        let report = load_map(&mut world, &name).map_err(|e| format!("loading {map} into the world: {e}"))?;
        drop(_pinned_sublevels);
        if let Some(col_svc) = world.vm.service::<Rc<HostSpawnCollision>>()
            && let Ok(col) = col_svc.try_borrow()
        {
            col.index_world_actors(&world.vm);
        }
        // Install KismetRuntime + LevelSequenceBringup BEFORE bring_up_play_world_with so BeginPlay and
        // NotifyMatchStarted are captured directly on the live Off path (Phase 2B; UNVERIFIED).
        let matinee_rt = Rc::new(RefCell::new(
            matinee::MatineeRuntime::default()
                .with_live_play_diagnostics(true)
                .with_kismet_driven(true),
        ));
        let dialog_pkg = PackageName::parse("Startup")
            .ok()
            .and_then(|p| world.vm.defs.packages().loaded_named(&p).ok().flatten());
        let kismet_rt = Rc::new(RefCell::new(kismet_runtime::KismetRuntime::new(
            Rc::clone(&matinee_rt),
            dialog_pkg,
        )));
        kismet_runtime::install_kismet_runtime(&mut world, Rc::clone(&kismet_rt))
            .map_err(|e| format!("installing KismetRuntime for {map}: {e}"))?;

        let root = cooked
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| format!("{} is not <install>/WillowGame/CookedPCConsole", cooked.display()))?;
        let default_game = installed_default_game(root).map_err(|e| e.to_string())?;
        let default_server_game = installed_default_server_game(root).map_err(|e| e.to_string())?;
        preload_bringup_cdos(&mut world, &mut harness_notes).map_err(|e| e.to_string())?;
        let brought = bring_up_play_world_with(
            &mut world,
            &map,
            default_game.as_deref(),
            default_server_game.as_deref().or(default_game.as_deref()),
            player,
            &mut harness_notes,
        )
        .map_err(|e| format!("bringing up {map} for play: {e}"))?;
        maya_preload::select_maya_for_play(&mut world.vm, brought.play_actor.controller, &mut harness_notes)
            .map_err(|e| format!("selecting Maya for {map}: {e}"))?;
        let actors = world.actors().borrow().list().len();
        let mut summary = LoadSummary::from_report(&map, mode, &report, actors);
        summary.pending = brought
            .map_bring_up
            .bring_up
            .pending
            .iter()
            .chain(&brought.map_bring_up.pending)
            .map(ToString::to_string)
            .collect();
        summary.harness_notes = harness_notes;
        summary.player = read_player(&world.vm).map_err(|e| format!("reading the local player: {e}"))?;
        let packages = level_packages(&mut world.vm, &summary)?;
        let (bindings, graph) = scan_matinee_with_graph(&mut world.vm, &packages).map_err(|e| format!("{map}: {e}"))?;
        let mut diag = WorldTickDiagnostics {
            matinee_ops_scanned: bindings.ops,
            matinee_actors_bound: bindings.bound.len(),
            ..WorldTickDiagnostics::default()
        };
        for (k, &v) in &bindings.skipped_unreadable_vars {
            insert_capped_diag(&mut diag.skipped_unreadable_vars, k.clone(), v);
        }
        for (k, &v) in &bindings.unresolved_classes {
            insert_capped_diag(&mut diag.unresolved_classes, k.clone(), v);
        }
        *matinee_rt
            .try_borrow_mut()
            .map_err(|_| "MatineeRuntime already borrowed during map load".to_string())? =
            matinee::MatineeRuntime::from_graph(&graph)
                .with_live_play_diagnostics(true)
                .with_kismet_driven(true);
        let root_seqs = world.game_sequences().to_vec();
        kismet_rt
            .try_borrow_mut()
            .map_err(|_| "KismetRuntime already borrowed during map load".to_string())?
            .index_world_sequences(&mut world.vm, &root_seqs);
        let diag_rc = Rc::new(RefCell::new(diag));
        ow_world::world::enable_live_play_tick_policy(&mut world.vm).map_err(|e| e.to_string())?;
        world
            .vm
            .add_service(HostDiagnosticsService {
                diag: Rc::clone(&diag_rc),
                matinee: Some(Rc::clone(&matinee_rt)),
            })
            .map_err(|e| e.to_string())?;
        summary.game_sequences = world.game_sequences().len();
        summary.diagnostics = read_world_diagnostics(&world.vm);
        // Install physics step backed by `matinee_rt`; `KISMET_TICK_HOOK_KEY` owns ticking `MatineeRuntime` so
        // Matinee never double-ticks and every `fired_outputs` event routes straight back into Kismet.
        let bindings = Rc::new(bindings);
        let phys_rt = Rc::clone(&matinee_rt);
        world
            .set_physics_step(Rc::new(move |vm: &mut Vm, actor: ObjRef, dt: f32| {
                let rt = phys_rt
                    .try_borrow()
                    .map_err(|_| VmError::ServiceBorrowed("MatineeRuntime"))?;
                run_physics_step_with_matinee(vm, actor, dt, &bindings, &rt)
            }))
            .map_err(|e| e.to_string())?;
        summary.load_time = started.elapsed();
        Ok((world, summary))
    } else {
        let _pinned_sublevels = prewarm_streaming_sublevels(world.vm.defs.packages(), &name);
        let report = load_map(&mut world, &name).map_err(|e| format!("loading {map} into the world: {e}"))?;
        drop(_pinned_sublevels);
        let actors = world.actors().borrow().list().len();
        let mut summary = LoadSummary::from_report(&map, mode, &report, actors);
        let packages = level_packages(&mut world.vm, &summary)?;
        let bindings = scan_matinee(&mut world.vm, &packages).map_err(|e| format!("{map}: {e}"))?;
        install_physics(&mut world, bindings)?;
        summary.load_time = started.elapsed();
        Ok((world, summary))
    }
}

/// Live-play `ParityMode::Off` `Engine.Actor.SetRotation(rotator)` pack registered ahead of `ow_combat::hit::Pack`
/// (which is keep-existing) inside [`build_installed_with_packages`] so actors with `Attached` children (e.g. a
/// spawned Vault Hunter pawn rotated to match a rotated `PlayerStart` on `SouthernShelf_P`) rotate cleanly and
/// propagate rigid transforms (location + rotation, honoring `bIgnoreBaseRotation`) across multi-depth, cycle-safe
/// resident non-skeletal attached hierarchies (UNVERIFIED in game).
pub struct HostLiveSetRotationPack;

impl NativePack for HostLiveSetRotationPack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        if vm.parity != ParityMode::Off {
            return Ok(());
        }
        let Ok(func_id) = vm.find_function("Engine.Actor.SetRotation") else {
            return Ok(());
        };
        if vm.function(func_id).is_some_and(|d| d.is_native()) && !vm.is_bound_unaudited(func_id) {
            vm.register_native_for(func_id, Rc::new(host_live_set_rotation))?;
        }
        Ok(())
    }
}

fn is_resident_actor(vm: &Vm, o: ObjRef) -> bool {
    let Ok(obj) = vm.space.heap.get(o) else {
        return false;
    };
    if obj.destroyed {
        return false;
    }
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return false;
    }
    !matches!(obj.origin, Origin::Export { .. } | Origin::Resource { .. })
        || vm
            .space
            .classes
            .get_layout(obj.class)
            .is_some_and(|l| l.is_defined() && obj.slots.len() >= l.slot_count() as usize)
}

fn checked_opt_bool(vm: &Vm, o: ObjRef, name: &str, default: bool, what: &str) -> Result<bool, VmError> {
    let cls = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(cls, name) else {
        return Ok(default);
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(ow_core::NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", ow_attr::eval::class_path(&vm.space, o)),
            ENGINE_RECORD,
        )
        .into());
    }
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(VmError::Script {
            function: what.into(),
            message: format!("{name} has no declaration"),
        });
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return Err(VmError::Script {
            function: what.into(),
            message: format!("{name} is not a scalar bool"),
        });
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Bool(b) => Ok(*b),
        other => Err(VmError::Script {
            function: what.into(),
            message: format!("{name} holds {}, expected bool", other.kind_name()),
        }),
    }
}

fn checked_vec3_prop(vm: &Vm, o: ObjRef, name: &str) -> Option<(ow_object::ids::PropId, [f32; 3])> {
    let cls = vm.space.heap.get(o).ok()?.class;
    let prop = vm.space.prop(cls, name)?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return None;
    }
    let decl = vm.space.classes.decl(prop)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Struct(_)) {
        return None;
    }
    let val = vm.space.read(o, PropAddr::scalar(prop)).ok()?;
    let xyz = vector_of(&vm.space, val)?;
    Some((prop, xyz))
}

fn checked_rot_prop(vm: &Vm, o: ObjRef, name: &str) -> Option<(ow_object::ids::PropId, Rotator)> {
    let cls = vm.space.heap.get(o).ok()?.class;
    let prop = vm.space.prop(cls, name)?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return None;
    }
    let decl = vm.space.classes.decl(prop)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Struct(_)) {
        return None;
    }
    let val = vm.space.read(o, PropAddr::scalar(prop)).ok()?;
    let rot = rotator_of(&vm.space, val)?;
    Some((prop, rot))
}

fn write_checked_vec3(
    space: &mut ObjectSpace,
    actor: ObjRef,
    prop: ow_object::ids::PropId,
    next: [f32; 3],
) -> Result<(), VmError> {
    if !next.iter().all(|v| v.is_finite()) {
        return Err(VmError::Script {
            function: "Actor.SetRotation".into(),
            message: "attached child location became non-finite".into(),
        });
    }
    let old = space.read(actor, PropAddr::scalar(prop))?.clone();
    let Some(s) = old.as_struct() else {
        return Err(VmError::Script {
            function: "Actor.SetRotation".into(),
            message: "Location is not a struct".into(),
        });
    };
    let Some(layout) = space.classes.struct_layout(s.ty) else {
        return Err(VmError::Script {
            function: "Actor.SetRotation".into(),
            message: "Location has no struct layout".into(),
        });
    };
    let mut fields = s.fields.clone();
    for (axis, val) in ["X", "Y", "Z"].iter().zip(next) {
        let Some(id) = space.names.find(axis) else {
            return Err(VmError::Script {
                function: "Actor.SetRotation".into(),
                message: format!("Location struct missing {axis}"),
            });
        };
        let Some((entry, decl)) = layout.field(id) else {
            return Err(VmError::Script {
                function: "Actor.SetRotation".into(),
                message: format!("Location layout missing {axis}"),
            });
        };
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
            return Err(VmError::Script {
                function: "Actor.SetRotation".into(),
                message: format!("Location.{axis} is not a scalar float"),
            });
        }
        let idx = usize::try_from(entry).map_err(|_| VmError::Script {
            function: "Actor.SetRotation".into(),
            message: format!("Location.{axis} field index out of range"),
        })?;
        let slot = fields.get_mut(idx).ok_or_else(|| VmError::Script {
            function: "Actor.SetRotation".into(),
            message: format!("Location slot {idx} missing"),
        })?;
        *slot = Value::Float(val);
    }
    let ty = s.ty;
    space.write(
        actor,
        PropAddr::scalar(prop),
        Value::Struct(Rc::new(ow_object::value::StructValue { ty, fields })),
    )?;
    Ok(())
}

fn write_checked_rotator(
    space: &mut ObjectSpace,
    actor: ObjRef,
    prop: ow_object::ids::PropId,
    rot: Rotator,
) -> Result<(), VmError> {
    let old = space.read(actor, PropAddr::scalar(prop))?.clone();
    let Some(s) = old.as_struct() else {
        return Err(VmError::Script {
            function: "Actor.SetRotation".into(),
            message: "Rotation is not a struct".into(),
        });
    };
    let Some(layout) = space.classes.struct_layout(s.ty) else {
        return Err(VmError::Script {
            function: "Actor.SetRotation".into(),
            message: "Rotation has no struct layout".into(),
        });
    };
    let mut fields = s.fields.clone();
    for (axis, val) in ["Pitch", "Yaw", "Roll"].iter().zip([rot.pitch, rot.yaw, rot.roll]) {
        let Some(id) = space.names.find(axis) else {
            return Err(VmError::Script {
                function: "Actor.SetRotation".into(),
                message: format!("Rotation struct missing {axis}"),
            });
        };
        let Some((entry, decl)) = layout.field(id) else {
            return Err(VmError::Script {
                function: "Actor.SetRotation".into(),
                message: format!("Rotation layout missing {axis}"),
            });
        };
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Int) {
            return Err(VmError::Script {
                function: "Actor.SetRotation".into(),
                message: format!("Rotation.{axis} is not a scalar int"),
            });
        }
        let idx = usize::try_from(entry).map_err(|_| VmError::Script {
            function: "Actor.SetRotation".into(),
            message: format!("Rotation.{axis} field index out of range"),
        })?;
        let slot = fields.get_mut(idx).ok_or_else(|| VmError::Script {
            function: "Actor.SetRotation".into(),
            message: format!("Rotation slot {idx} missing"),
        })?;
        *slot = Value::Int(val);
    }
    let ty = s.ty;
    space.write(
        actor,
        PropAddr::scalar(prop),
        Value::Struct(Rc::new(ow_object::value::StructValue { ty, fields })),
    )?;
    Ok(())
}

fn mul_mat3_f64(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn host_live_set_rotation(c: &mut ow_vm::api::NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetRotation";
    if c.vm.parity != ParityMode::Off {
        return Err(ow_core::NotYet::not_ported(
            "HostLiveSetRotationPack under ParityMode::Reference",
            ENGINE_RECORD,
        )
        .into());
    }
    let actor = c.this.ok_or_else(|| VmError::Script {
        function: WHAT.into(),
        message: "called without an Actor receiver".into(),
    })?;
    let obj = c.vm.space.heap.get(actor)?;
    if obj.destroyed {
        return Ok(Value::Bool(false));
    }
    if !is_resident_actor(c.vm, actor) {
        return Err(ow_core::NotYet::not_read(
            format!("{WHAT}: receiver {} is not resident (a load is a write)", ow_attr::eval::class_path(&c.vm.space, actor)),
            ENGINE_RECORD,
        )
        .into());
    }
    let cls = obj.class;
    let b_delete_me = checked_opt_bool(c.vm, actor, "bDeleteMe", false, WHAT)?;
    let b_static = checked_opt_bool(c.vm, actor, "bStatic", false, WHAT)?;
    let b_movable = checked_opt_bool(c.vm, actor, "bMovable", true, WHAT)?;
    let begun = c
        .vm
        .service::<ow_world::actors::Actors>()
        .and_then(|a| a.try_borrow().ok().map(|g| g.begun_play()))
        .unwrap_or(false);
    if b_delete_me || ((b_static || !b_movable) && begun) {
        return Ok(Value::Bool(false));
    }
    if !c.has(0) {
        return Err(VmError::Script {
            function: WHAT.into(),
            message: "missing NewRotation argument".into(),
        });
    }
    let new_rot_val = c.arg(0)?.clone();
    let Some(new_rot) = rotator_of(&c.vm.space, &new_rot_val) else {
        return Err(VmError::Script {
            function: WHAT.into(),
            message: "NewRotation is not a Rotator struct".into(),
        });
    };
    let Some(rot_prop) = c.vm.space.prop(cls, "Rotation") else {
        return Ok(Value::Bool(false));
    };
    if c.vm.defs.is_skipped_or_inherited(&c.vm.space, actor, rot_prop) {
        return Err(ow_core::NotYet::not_read(
            format!("{WHAT}: {}.Rotation was skipped on decode (tainted default)", ow_attr::eval::class_path(&c.vm.space, actor)),
            ENGINE_RECORD,
        )
        .into());
    }
    let Some(rot_decl) = c.vm.space.classes.decl(rot_prop) else {
        return Ok(Value::Bool(false));
    };
    if rot_decl.array_dim != 1 || !matches!(rot_decl.kind, PropKind::Struct(_)) {
        return Err(VmError::Script {
            function: WHAT.into(),
            message: "Actor.Rotation is not a scalar struct".into(),
        });
    }
    let cur_rot = c
        .vm
        .space
        .read(actor, PropAddr::scalar(rot_prop))
        .ok()
        .and_then(|v| rotator_of(&c.vm.space, v));
    if cur_rot == Some(new_rot) {
        return Ok(Value::Bool(true));
    }
    c.vm.space.write(actor, PropAddr::scalar(rot_prop), new_rot_val)?;

    // Multi-depth, cycle-safe rigid propagation to resident non-skeletal attached children (UNVERIFIED in game).
    if let Some((_, root_loc)) = checked_vec3_prop(c.vm, actor, "Location") {
        let mut visited: ow_core::DetSet<ObjRef> = ow_core::DetSet::new();
        visited.insert(actor);
        let mut queue: std::collections::VecDeque<(ObjRef, [f32; 3], [[f64; 3]; 3])> =
            std::collections::VecDeque::new();
        queue.push_back((actor, root_loc, ow_world::world::physics::rotator_axes(new_rot)));

        while let Some((parent, parent_loc, parent_axes)) = queue.pop_front() {
            let parent_cls = match c.vm.space.heap.get(parent) {
                Ok(o) => o.class,
                Err(_) => continue,
            };
            let Some(att_prop) = c.vm.space.prop(parent_cls, "Attached") else {
                continue;
            };
            if c.vm.defs.is_skipped_or_inherited(&c.vm.space, parent, att_prop) {
                continue;
            }
            let attached: Vec<ObjRef> = match c.vm.space.read(parent, PropAddr::scalar(att_prop)) {
                Ok(Value::Array(items)) => items
                    .iter()
                    .filter_map(|v| match v {
                        Value::Object(Some(r)) => Some(*r),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for child in attached {
                if !visited.insert(child) {
                    continue;
                }
                if !is_resident_actor(c.vm, child) {
                    continue;
                }
                if checked_opt_bool(c.vm, child, "bDeleteMe", false, WHAT).unwrap_or(true) {
                    continue;
                }
                if read_scalar_object(&c.vm.space, child, "BaseSkelComponent").is_some() {
                    continue;
                }
                let Some((_, rel_loc)) = checked_vec3_prop(c.vm, child, "RelativeLocation") else {
                    continue;
                };
                let Some((c_loc_prop, _)) = checked_vec3_prop(c.vm, child, "Location") else {
                    continue;
                };
                let rl = [f64::from(rel_loc[0]), f64::from(rel_loc[1]), f64::from(rel_loc[2])];
                let off = [
                    rl[0] * parent_axes[0][0] + rl[1] * parent_axes[1][0] + rl[2] * parent_axes[2][0],
                    rl[0] * parent_axes[0][1] + rl[1] * parent_axes[1][1] + rl[2] * parent_axes[2][1],
                    rl[0] * parent_axes[0][2] + rl[1] * parent_axes[1][2] + rl[2] * parent_axes[2][2],
                ];
                let next_loc = [
                    (f64::from(parent_loc[0]) + off[0]) as f32,
                    (f64::from(parent_loc[1]) + off[1]) as f32,
                    (f64::from(parent_loc[2]) + off[2]) as f32,
                ];
                if !next_loc.iter().all(|v| v.is_finite()) {
                    continue;
                }
                write_checked_vec3(&mut c.vm.space, child, c_loc_prop, next_loc)?;

                let ignore_base_rot =
                    checked_opt_bool(c.vm, child, "bIgnoreBaseRotation", false, WHAT).unwrap_or(false);
                let child_axes = if !ignore_base_rot
                    && let Some((_, rel_rot)) = checked_rot_prop(c.vm, child, "RelativeRotation")
                    && let Some((c_rot_prop, _)) = checked_rot_prop(c.vm, child, "Rotation")
                {
                    let composed = mul_mat3_f64(&ow_world::world::physics::rotator_axes(rel_rot), &parent_axes);
                    let affine = crate::frame::Affine { rows: composed, translation: [0.0; 3] };
                    if let Some(next_rot) = crate::frame::rotator_from_engine(&crate::frame::ToEngine::to_engine(&affine)) {
                        write_checked_rotator(&mut c.vm.space, child, c_rot_prop, next_rot)?;
                        ow_world::world::physics::rotator_axes(next_rot)
                    } else {
                        composed
                    }
                } else if let Some((_, cur_child_rot)) = checked_rot_prop(c.vm, child, "Rotation") {
                    ow_world::world::physics::rotator_axes(cur_child_rot)
                } else {
                    parent_axes
                };
                queue.push_back((child, next_loc, child_axes));
            }
        }
    }
    Ok(Value::Bool(true))
}

/// Fires `Engine.SeqEvent_Touch` (`"Touched"` output) on the VM's installed [`kismet_runtime::KismetRuntime`]
/// for all touch events whose `Originator` is `actor`. Returns how many events were entered (`0` when no
/// `KismetRuntime` is installed or when in `ParityMode::Reference`).
pub fn fire_touch_event(vm: &mut Vm, actor: ObjRef, instigator: Option<ObjRef>) -> usize {
    let Some(rt) = kismet_runtime::kismet_runtime_of(vm) else {
        return 0;
    };
    let Ok(mut guard) = rt.try_borrow_mut() else {
        return 0;
    };
    guard.fire_touch_event(vm, actor, instigator)
}

/// Fires `Engine.SeqEvent_Touch` (`"UnTouched"` output) and `Engine.SeqEvent_UnTouch` on the VM's installed
/// [`kismet_runtime::KismetRuntime`] for all touch events whose `Originator` is `actor`.
pub fn fire_untouch_event(vm: &mut Vm, actor: ObjRef, instigator: Option<ObjRef>) -> usize {
    let Some(rt) = kismet_runtime::kismet_runtime_of(vm) else {
        return 0;
    };
    let Ok(mut guard) = rt.try_borrow_mut() else {
        return 0;
    };
    guard.fire_untouch_event(vm, actor, instigator)
}

/// Fires `Engine.SeqEvent_Used` on the VM's installed [`kismet_runtime::KismetRuntime`] for all use events whose
/// `Originator` is `actor`. Returns how many events were entered (`0` when absent).
pub fn fire_used_event(vm: &mut Vm, actor: ObjRef, instigator: Option<ObjRef>) -> usize {
    let Some(rt) = kismet_runtime::kismet_runtime_of(vm) else {
        return 0;
    };
    let Ok(mut guard) = rt.try_borrow_mut() else {
        return 0;
    };
    guard.fire_used_event(vm, actor, instigator)
}

/// Toggles collision on a `DynamicBlockingVolume` registered in `collision` by actor path or leaf name.
/// Returns `true` when a matching `DynamicBlockingVolume` source was found and updated.
pub fn toggle_dynamic_blocking_volume(
    collision: &mut ow_assets::movement::level::LevelCollision,
    actor_path: &str,
    enabled: bool,
) -> bool {
    collision.set_dynamic_blocking_volume_enabled(actor_path, enabled)
}

/// Applies all [`kismet_runtime::KismetCollisionToggleCommand`]s drained from a Kismet frame to `collision`,
/// returning how many `DynamicBlockingVolume` sources were updated.
pub fn apply_kismet_collision_toggles(
    collision: &mut ow_assets::movement::level::LevelCollision,
    toggles: &[kismet_runtime::KismetCollisionToggleCommand],
) -> usize {
    let mut applied = 0usize;
    for toggle in toggles {
        if collision.set_dynamic_blocking_volume_enabled(&toggle.actor_path, toggle.enabled) {
            applied += 1;
        }
    }
    applied
}

/// Drains this frame's [`kismet_runtime::KismetFrameOutputs`] (including `visibility_overrides`,
/// `attachment_cmds`, `switch_cmds`, `cinematic_mode`, and `input_locked`) from `vm`.
pub fn take_kismet_frame_outputs(vm: &Vm) -> kismet_runtime::KismetFrameOutputs {
    kismet_runtime::take_frame_outputs(vm)
}

/// Resolves Kismet/Matinee `(actor_path, visible)` overrides onto concrete [`ow_assets::scene::ExportKey`]
/// placements in `scene` (including initially-hidden `Engine.InterpActor` placements such as
/// `Glacial_P`'s `InterpActor_30` planted shovel), preserving the latest visibility per key in
/// deterministic order (**UNVERIFIED**).
pub fn resolve_visibility_overrides_to_scene_keys(
    scene: &ow_assets::scene::Scene,
    overrides: &[(String, bool)],
) -> Vec<(ow_assets::scene::ExportKey, bool)> {
    let mut latest: ow_core::DetMap<ow_assets::scene::ExportKey, bool> = ow_core::DetMap::new();
    for (actor_path, visible) in overrides {
        for (key, _) in scene.find_placements_for_actor(actor_path) {
            latest.insert(key, *visible);
        }
    }
    latest.into_iter().collect()
}

pub mod kismet_runtime;
pub mod matinee;
pub mod maya_preload;
pub mod mission_bridge;
pub mod physics_collision;

pub use mission_bridge::{
    ActiveMissionSnapshot, BehaviorDispatchEffect, DiscoveredMissionAsset, MissionBridgeEvent,
    MissionBridgeQueueStats, MissionDiscoveryReport, ObjectiveProgressSnapshot, WorldMissionBridge,
    install_world_mission_bridge, world_mission_bridge,
};
pub use physics_collision::{
    LevelCollisionProvider, StepUpSweepResult, install_level_collision_provider, sanitize_surface_normal,
};

#[cfg(test)]
mod tests;
