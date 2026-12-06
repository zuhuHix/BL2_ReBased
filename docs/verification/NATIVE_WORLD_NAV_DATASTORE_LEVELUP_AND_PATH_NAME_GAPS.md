# Native rules closing all remaining NotRead stops in nav_join, datastore, levelup, and path_name (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-WORLD-NAV-DATASTORE-LEVELUP-AND-PATH-NAME-GAPS` (clean room, `docs/LANE_BRIEF.md`, decision `2026-12-05-103`). This record closes every remaining `NotRead` stop across four files on `origin/main` (`67c36a1af`):

- `crates/ow-world/src/world/nav_join.rs` (helper `refuse` at line 175, invoked at 11 call sites: lines 206, 242, 265, 267, 270, 278, 292, 295, 300, 304, 313)
- `crates/ow-world/src/world/datastore.rs` (4 literal `NotRead` calls at lines 161, 191, 194, 202)
- `crates/ow-world/src/levelup.rs` (5 literal `NotRead` calls at lines 84, 183, 243, 409, 438)
- `crates/ow-vm/src/path_name.rs` (3 literal `NotRead` calls at lines 117, 136, 176)

All binary rules were read locally from `Borderlands2.exe` with Ghidra 12.1.4 (headless, read-only, under `tools/ue_lock.ps1`), class and struct property layouts with `tools/ghidra/class_layout.py`, UnrealScript bodies with `research/script_disasm.py`, and level-tail structural oracles against cooked packages under `CookedPCConsole`. Raw tool outputs stay under ignored `local/analysis/`. Written in our own words as behaviour only: no decompiler or disassembler listings, addresses, offsets, vtable indices, or game-derived payloads are reproduced here. **Every binary-derived rule in this record is UNVERIFIED in the running game** until confirmed by live bl-sdk observations (section 6).

**Clean room.** This analyst lane edits documentation only and writes no production Rust code. A fresh implementer lane works from this record alone.

---

## Summary matrix of every NotRead site (`67c36a1af`)

| File and site (`67c36a1af`) | Current refusal | Native / host finding | Recommended Off replacement | Confidence | Status |
|---|---|---|---|---|---|
| `crates/ow-world/src/world/nav_join.rs:206` (`PAIRS`) | `NotRead` (level tail pairs) | Complete `Engine.Level` untagged tail layout decoded from binary and verified on 18/18 Sanctuary level files and 37/37 base-game persistent maps (`*_P.upk`) | Implement structural level-tail decoder for the six list references (section 1.1) | high | UNVERIFIED |
| `crates/ow-world/src/world/nav_join.rs:48` (per-point call note) | documented unread per-point call | `NavigationPoint` / `CoverLink` / `Pylon` `AddToNavigationOctree`: pure native octree and navmesh spatial registration; zero UnrealScript-visible property mutations | No script-visible side effect; omit in headless list join (or mark spatial octree as `LayerAbsent` if ever queried) (section 1.2) | high | UNVERIFIED |
| `crates/ow-world/src/world/nav_join.rs:265` (`HALF`) | `NotRead` | Native `AddLevelNavList` gates the entire join on both `NavListStart` and `NavListEnd` non-null (skipping cover and pylon too if nav is empty or half-null), and skips cover or pylon independently when either of its ends is null | Either match native no-op gating (section 1.3) or keep preflight rejection as `VmError.Script` data error (not `NotRead`) | high | UNVERIFIED |
| `crates/ow-world/src/world/nav_join.rs:242, 278, 292, 295, 300, 304` (`PARTLY_JOINED`, `WORLD_LOOP`, `LOOP`, `SHARED`, `PAST_END`, `MISSES_END`) | `NotRead` | Native `AddLevelNavList` performs unchecked pointer splices and an unbounded `nextNavigationPoint` walk (cycles infinite-loop; corrupted chains corrupt world lists) | Reclassify malformed chain / graph rejections as `VmError.Script` data-validation errors (not `NotRead`) (section 1.3) | high | UNVERIFIED |
| `crates/ow-world/src/world/nav_join.rs:267, 270, 313` (`KIND_CLASS`, `NOT_OF_KIND`, `DECLARED`) | `NotRead` | Native fields are statically typed (`NavigationPoint`, `CoverLink`, `Pylon`); missing class definitions or type mismatches cannot occur in cooked native runtime | Reclassify `KIND_CLASS` as `NotPorted` (missing class schema) or `VmError.Script`, and `NOT_OF_KIND` / `DECLARED` as `VmError.Script` (not `NotRead`) (section 1.3) | high | UNVERIFIED |
| `crates/ow-world/src/world/datastore.rs:161` (`UNREAD` 1/2: `WillowDownloadableContentManager.HasCompatibilityData`) | `NotRead` | Copies 16-byte `CachedCompatibilityInfo` (`DlcCompatibilityData`: ints `A`, `B`, `C`, `D`) and returns `true` iff any of the four ints is non-zero | Implement exact read on `CachedCompatibilityInfo` (still unreachable when `GetDLCManager` returns `None`) (section 2.1) | high | UNVERIFIED |
| `crates/ow-world/src/world/datastore.rs:161` (`UNREAD` 2/2: `WillowDownloadableContentManager.StaticGetDlcContentIdForCurrentMap`) | `NotRead` | Reads `WorldInfo` outermost package name (with optional `FakeEntry` first-entry substitution), searches `GameEngine.DLCManager.Expansions[*].LevelDependencyList.LevelList[*].PersistentMap`, returns `DlcContentId { PackageId, ContentId }` or `{ 0, 0 }` | Implement exact lookup (or return `{ 0, 0 }` when world or `DLCManager` is absent) (section 2.2) | high | UNVERIFIED |
| `crates/ow-world/src/world/datastore.rs:191, 202` (`PROVIDER_NOT_YET` on `UIDataProvider_Settings`) | `NotRead` (`SettingsArrayProviders` not built) | Native `UIDataProvider_Settings` bind builds `SettingsArrayProviders` in two passes: every `LocalizedSettingsMappings` entry (1 entry on `WillowOnlineGameSettings`), then every `PropertyMappings` entry with `MappingType == PVMT_IdMapped` (0 entries on `WillowOnlineGameSettings`), plus sets `DataSource` via `BindProviderInstance` | Populate `SettingsArrayProviders` and `DataSource` during store fill, remove `L202` script-wrapper refusal so all 20 script functions run normally, and bind the 4 native provider functions (section 2.3) | high | UNVERIFIED |
| `crates/ow-world/src/world/datastore.rs:194` (`PROVIDER_FUNCTIONS` native on non-settings provider) | `NotRead` | Only 4 of 24 `PROVIDER_FUNCTIONS` are native (`ParseArrayDelimiter`, `GetProviderFieldType`, `BindProviderInstance`, `UnbindProviderInstance`); all 4 decoded in full | Implement `ParseArrayDelimiter`, `BindProviderInstance`, `UnbindProviderInstance` directly; implement `GetProviderFieldType` (or classify UI data-binding reflection as `LayerAbsent` / `NotPorted`, not `NotRead`) (section 2.4) | high | UNVERIFIED |
| `crates/ow-world/src/levelup.rs:84` (`WillowMind` in `ParityMode.Reference`) | `NotRead` | `WillowMind.RecalculateAttributeInitializedState` is fully read; `ParityMode.Reference` simply has no Reference stand-in | Reclassify as `NotPorted` (Reference parity stand-in absent, not `NotRead`) (section 3.1) | high | UNVERIFIED |
| `crates/ow-world/src/levelup.rs:183, 243` (`MIND_NOT_LOADED`, `CLASS_NOT_LOADED`) | `NotRead` | Verified zero lazy package loads in `Controller`, `WillowPlayerController`, and `WillowMind` `RecalculateAttributeInitializedState` | Reclassify as `NotPorted` (host preload / residency boundary, not `NotRead`) (section 3.2) | high | UNVERIFIED |
| `crates/ow-world/src/levelup.rs:409` (`skill_refresh` in `WillowMind.RecalculateAttributeInitializedState`) | `NotRead` | For each `SkillManager.ActiveSkills` entry with `SkillInstigator == mind`, sets `bForceRefreshModifiersNextTick = true` and calls direct non-virtual `Skill` update (constraint check, timed expiry / action-skill teardown, state transition, stack-modifier remove, target re-resolution, grade formula recompute, stack-modifier re-apply, clear flag, update `NextContextUpdateTime`) | Implement exact `Skill` update pass (section 3.3) | high | UNVERIFIED |
| `crates/ow-world/src/levelup.rs:438` (`refuse_class_parts` step 3: 10 status-effect resistances) | `NotRead` (component properties unnamed) | Exact 10 `StatusEffectsComponent` stack attributes named and byte-verified in order (`Ignite`, `Shock`, `Corrosive`, `Slow`, `Amp` `ChanceResistanceModifier`, then same five `DurationResistanceModifier`) from `WillowCharacterClassDefinition.Base*` | Implement all 10 base-set + stack-recompute writes on `StatusEffectComp` with no change notification (section 3.4) | high | UNVERIFIED |
| `crates/ow-vm/src/path_name.rs:176` (`Object.PathName(None)`) | `NotRead` | Native `Object.PathName` returns the literal string `"None"` when given a null object reference | Return `"None"` directly (section 4.1) | high | UNVERIFIED |
| `crates/ow-vm/src/path_name.rs:117` (`Origin.Default` without package) | `NotRead` | Every real class object (`Core.Class`) has a `Core.Package` outer (`Default__<Class>` has outer = that package); `GetPathName` on an outerless object emits only its own name | Reclassify as `NotPorted` or `VmError.Script` for synthetic unpackaged classes (or emit `Default__<Class>` per `GetPathName`), not `NotRead` (section 4.2) | high | UNVERIFIED |
| `crates/ow-vm/src/path_name.rs:136` (`Origin.Runtime` with `outer == None`, non-package) | `NotRead` | The engine's object allocator rejects a null outer for every class except `Core.Package` (logging `"NotPackaged"` and returning null); runtime objects always receive an outer (`Transient` package or level); `GetPathName` itself emits just `Name` when `Outer == None` | Reclassify missing `Transient` outer on runtime allocations as `NotPorted` (host transient-package boundary) until runtime outer assignment is ported, not `NotRead` (section 4.2) | high | UNVERIFIED |

---

## 1. Level navigation, cover, and pylon join (`crates/ow-world/src/world/nav_join.rs`)

### 1.1 Structural decoder for the level tail (`nav_join.rs:206`, `PAIRS`) — UNVERIFIED

This closes `NATIVE_MAP_LOAD.md` section 5.1 ("Where the pairs sit in the tail: not established") and section 6.4 open item 4.

In `Borderlands2.exe`, `Engine.Level` serializes its untagged tail immediately after its tagged property block (which follows the 4-byte network index and ends with the `None` terminator). For BL2 cooked packages (package version 832, licensee version 46, non-transacting archive), the exact sequence of fields from the end of the tagged properties to the six list references is:

1. **Level base actor list** (already decoded by `ow-world` map load):
   - `Actors` owner reference: 4-byte signed object reference (equals the `PersistentLevel` export index).
   - `Actors` array: 4-byte signed count followed by that many 4-byte signed object references.
2. **Level URL**:
   - Four length-prefixed serialized strings in order: `Protocol` (`"unreal"`), `Host`, `Map`, `Portal`.
   - `Options`: 4-byte signed count followed by that many length-prefixed serialized strings.
   - `Port`: 4-byte signed integer.
   - `Valid`: 4-byte signed integer.
3. **BSP model and sequences**:
   - `Model`: 4-byte signed object reference.
   - `ModelComponents`: 4-byte signed count followed by that many 4-byte signed object references.
   - `GameSequences`: 4-byte signed count followed by that many 4-byte signed object references.
4. **Texture streaming instance maps**:
   - `TextureToInstancesMap`: 4-byte signed map entry count. Each entry holds:
     - 4-byte signed object reference (texture key);
     - 4-byte signed inner array count;
     - that many 20-byte streamable-instance records (five 32-bit floats: sphere center X, Y, Z, sphere radius, texel factor).
   - `DynamicTextureInstances` (serialized when package version is strictly greater than 796; always present in version 832): 4-byte signed map entry count. Each entry holds:
     - 4-byte signed object reference (texture key);
     - 4-byte signed inner array count;
     - that many 32-byte dynamic-instance records (five 32-bit floats, one 4-byte signed primitive-component object reference, one 4-byte boolean integer, one 32-bit float original radius).
5. **Byte-skipped block** (serialized when package version is strictly greater than 680; always present in version 832):
   - 4-byte signed byte count `skip_bytes` (must be non-negative and within the export buffer), followed by `skip_bytes` raw bytes to advance past.
6. **Cached physics data**:
   - `CachedPhysBSPData`: one bulk byte array — 4-byte signed element size (1), 4-byte signed element count `n`, followed by `element_size * n` raw bytes.
   - `CachedPhysSMDataMap`: 4-byte signed map entry count. Each entry is 20 bytes (4-byte signed static-mesh object reference, three 32-bit floats for draw scale, and one 4-byte signed store index).
   - `CachedPhysSMDataStore`: 4-byte signed outer count. Each outer entry is a nested array of bulk byte arrays: 4-byte signed inner count followed by that many bulk byte arrays `(element_size, n, element_size * n raw bytes)`.
   - `CachedPhysPerTriSMDataMap`: identical layout to `CachedPhysSMDataMap` (4-byte signed entry count followed by `count * 20` bytes).
   - `CachedPhysPerTriSMDataStore`: one array of bulk byte arrays (4-byte signed count followed by that many bulk byte arrays).
   - `CachedPhysBSPDataVersion`: 4-byte signed integer.
   - `CachedPhysSMDataVersion`: 4-byte signed integer.
7. **Force-stream textures**:
   - `ForceStreamTextures`: 4-byte signed map entry count. Each entry is 8 bytes (4-byte signed texture object reference followed by 4-byte boolean integer).
8. **Cached convex BSP data** (serialized when package version is strictly greater than 689; always present in version 832):
   - `CachedConvexBSPData`: one array of bulk byte arrays (4-byte signed count followed by that many bulk byte arrays).
   - `CachedConvexBSPDataVersion`: 4-byte signed integer.
9. **The six navigation, cover, and pylon list references (24 bytes total)**:
   - `NavListStart` (4-byte signed object reference)
   - `NavListEnd` (4-byte signed object reference)
   - `CoverListStart` (4-byte signed object reference)
   - `CoverListEnd` (4-byte signed object reference)
   - `PylonListStart` (4-byte signed object reference; serialized when package version is strictly greater than 584, always present in version 832)
   - `PylonListEnd` (4-byte signed object reference; serialized when package version is strictly greater than 584, always present in version 832)

All counts, element sizes, and skip lengths must be checked against the remaining export slice before advancing (no loosened bounds checks, AGENTS.md rule 5). A truncated buffer or negative count is a package/data error, not `NotRead`.

**Structural oracle verification (local cooked packages, read-only):**
- **18/18 Sanctuary level files (`Sanctuary_*.upk`)** parsed with 0 errors:
  - `Sanctuary_P.upk`: nav `(WillowCoopPlayerStart_0, WillowCoopPlayerStart_0)`, cover `(None, None)`, pylon `(None, None)` — exact agreement with `NATIVE_MAP_LOAD.md` section 5.1.
  - `Sanctuary_Dynamic.upk`: nav `(Pylon_2, Pylon_1)`, cover `(None, None)`, pylon `(Pylon_2, Pylon_1)` — exact agreement with `NATIVE_MAP_LOAD.md` section 5.1.
  - `Sanctuary_Hole_Combat.upk`: nav `(PhysicsJumpNode_1, CoverLink_4)`, cover `(CoverLink_7, CoverLink_4)`, pylon `(None, None)` — non-empty cover pair verified.
  - `Sanctuary_Hole_P.upk`: nav `(Pylon_9, DynamicPylon_0)`, cover `(CoverLink_2, CoverLink_26)`, pylon `(Pylon_9, DynamicPylon_0)` — all three pairs non-empty and verified.
  - All remaining 14 Sanctuary sublevels (Audio, Combat, FX, Land, Light, Outer, Px, Side, and Hole sublevels): all six references are `None`, with consistent physics version words (`CachedPhysSMDataVersion = 34079889`) immediately before `ForceStreamTextures`.
- **37/37 base-game persistent maps (`*_P.upk`)** parsed with 0 errors and every decoded list reference was either `0` (`None`) or a valid in-range export index of that map.

### 1.2 Per-point engine call during the join (`nav_join.rs:48`, `NATIVE_MAP_LOAD.md` 5.2 & 6.4 item 3) — UNVERIFIED

Before splicing a level's navigation list onto `WorldInfo.NavigationPointList`, native `AddLevelNavList` walks from `NavListStart` along `nextNavigationPoint` until null and invokes one virtual method on each point: **`AddToNavigationOctree`**.

- **`NavigationPoint` and `CoverLink`** share one implementation:
  - When the point has a `CylinderComponent` and is not already registered in the navigation octree, builds an axis-aligned bounding box from the actor's `Location` and cylinder radius/half-height, checks that the bounds lie within the world cube `[-262144.0, +262144.0]` on every axis, and inserts the point into the native navigation octree (marking its native octree-element flags).
  - Iterates every non-null entry of the point's `PathList` array and registers each reach spec with the native pathfinding octree.
  - **Modifies zero UnrealScript-visible properties on any actor or on `WorldInfo`.**
- **`Pylon`** overrides `AddToNavigationOctree`:
  - Calls the base `NavigationPoint` implementation above.
  - Lazily allocates the global navmesh octree when absent, removes any stale registration for the pylon, and inserts the pylon into the navmesh octree.
  - At runtime (outside editor/commandlet mode) for static pylons, queries overlapping dynamic navmesh obstacles and refreshes their bounding-box cuts against the pylon's navmesh.
  - **Modifies zero UnrealScript-visible properties on any actor or on `WorldInfo`.**

**Implication for Off:** The per-point call is pure native spatial-index registration (navigation octree and navmesh octree). For the script-visible navigation, cover, and pylon linked lists, it has no observable side effect and does not require a `NotRead` refusal. (If a later native pathfinding or octree-query call is reached, that subsystem is `LayerAbsent` / `NotPorted`.)

### 1.3 Native gating and reclassification of the 10 validation refusals (`nav_join.rs:242..313`) — UNVERIFIED

Native `AddLevelNavList` has two important properties:

1. **Nested gating on the navigation pair (`nav_join.rs:265`, `HALF`):** Native `AddLevelNavList` checks `Level != None && NavListStart != None && NavListEnd != None` at entry. If **either** `NavListStart` or `NavListEnd` is null, the function returns immediately and **skips the cover and pylon splices as well**. Only when both `NavListStart` and `NavListEnd` are non-null does it splice navigation, then conditionally splice cover (iff both `CoverListStart` and `CoverListEnd` are non-null), and then conditionally splice pylon (iff both `PylonListStart` and `PylonListEnd` are non-null).
   - Note that `NATIVE_MAP_LOAD.md` section 5.3 treated the three pairs as independent; in the executable, cover and pylon are nested under a valid navigation pair (which agrees with every cooked map where every cover link and pylon is itself a `NavigationPoint`).
   - Because native treats any half-null pair as a skipped splice (no-op), rejecting a half-null pair in the Rust host's preflight is a **host data-integrity choice** (`VmError.Script`), not an unread native rule (`NotRead`). (Alternatively, matching native no-op gating requires no refusal at all.)
2. **Unchecked pointer splices for the remaining 9 validation refusals:**
   - Native `AddLevelNavList` performs **no** cycle detection, **no** already-joined check, **no** walk-to-end check, and **no** runtime class-hierarchy validation: it walks `nextNavigationPoint` until null for octree registration and then splices list links directly (`end.link = world_head; world_head = start`). On a cycle it would infinite-loop; on a duplicate join or shared node it would corrupt the linked list; on non-matching classes its native fields are statically typed (`NavigationPoint`, `CoverLink`, `Pylon`).
   - Therefore:
     - `PARTLY_JOINED` (`L242`), `WORLD_LOOP` (`L278`), `LOOP` (`L292`), `SHARED` (`L295`), `PAST_END` (`L300`), `MISSES_END` (`L304`), `NOT_OF_KIND` (`L270`), and `DECLARED` (`L313`) are **host data-validation errors (`VmError.Script`)**, NOT `NotRead`.
     - `KIND_CLASS` (`L267`, `Engine.NavigationPoint`, `CoverLink`, or `Pylon` absent from the loaded class table) is a **host schema / missing-class error (`NotPorted` or `VmError.Script`)**, NOT `NotRead`.
   - Also note `RemoveLevelNavList` (read alongside `AddLevelNavList`): it uses the same outer `NavListStart != None && NavListEnd != None` gate, unlinks the level's chain from `WorldInfo`'s head or from whichever other loaded level's `End.link` points to this level's `Start`, and clears `End.link = None`, repeating for cover and pylon when both ends are set.

---

## 2. Online game settings, DLC queries, and UI data providers (`crates/ow-world/src/world/datastore.rs`)

### 2.1 `WillowDownloadableContentManager.HasCompatibilityData()` (`datastore.rs:161`) — UNVERIFIED

This closes `NATIVE_SETTINGS_FILL.md` section 3 ("not read") for `HasCompatibilityData`.

- **Signature:** `native function bool HasCompatibilityData()` (no arguments, returns `bool`).
- **Rule:** Reads the manager's 16-byte struct property `CachedCompatibilityInfo` (type `Engine.DownloadableContentManager.DlcCompatibilityData`, four 32-bit integers `A`, `B`, `C`, `D`) through the manager's virtual compatibility-info getter, and compares it against the all-zero struct `(0, 0, 0, 0)`. Returns **`true`** if any of `A`, `B`, `C`, or `D` is non-zero; returns **`false`** if all four are zero.
- **Side effects:** None.
- **Off host note:** Under the existing hub ruling (`NATIVE_SETTINGS_FILL.md` section 4 step 9), `GameEngine.GetDLCManager` returns `None` in Off, so the mission-accept refresh skips this call. When called directly or on a synthetic/future `WillowDownloadableContentManager`, read `CachedCompatibilityInfo.{A, B, C, D}` and return `A != 0 || B != 0 || C != 0 || D != 0` instead of `NotRead`.

### 2.2 `WillowDownloadableContentManager.StaticGetDlcContentIdForCurrentMap(optional bool bUseFirstEntryIfFakeEntry)` (`datastore.rs:161`) — UNVERIFIED

This closes `NATIVE_SETTINGS_FILL.md` section 3 ("the table and the lookup were not read") for `StaticGetDlcContentIdForCurrentMap`.

- **Inputs:** Optional boolean `bUseFirstEntryIfFakeEntry`, the active world's `WorldInfo`, the engine's global loaded/override map-name list (when applicable), and `GameEngine.DLCManager` (as `WillowDownloadableContentManager`).
- **Observable results:** Returns `Engine.DownloadableContentManager.DlcContentId` (`{ PackageId, ContentId }`, two 32-bit integers):
  - Returns `{ PackageId: 0, ContentId: 0 }` whenever there is no active world or `WorldInfo`, whenever `GameEngine` or `DLCManager` is absent (or not a `WillowDownloadableContentManager`), whenever no expansion matches the resolved map name, or whenever the matching expansion's `PackageDef` (`DownloadablePackageDefinition`) is `None`.
  - Otherwise resolves the current persistent map name as the `Name` of `WorldInfo`'s outermost `Package` object (for example, `Sanctuary_P`), substituting element 0 of the engine's global loaded/override map-name list when `bUseFirstEntryIfFakeEntry` is `true`, the map name equals `FakeEntry`, and that list is non-empty.
  - Scans `DLCManager.Expansions` (`Array` of `DownloadableExpansionDefinition`) in ascending index order (skipping null entries or entries with `LevelDependencyList == None`), scanning each `LevelDependencyList.LevelList` (`Array` of `LevelDependencyList.PersistentMapDependencies`) in ascending index order for a `PersistentMap` matching the resolved map name, and returns `{ PackageId: PackageDef.PackageId, ContentId: Expansion.ContentId }` for the **first** matching expansion.
- **Side effects and observable ordering constraints:** Read-only query with zero state mutations; first matching expansion in `Expansions` index order wins.
- **Off host note:** With `GameEngine.GetDLCManager` returning `None` (no DLC manager in Off), the query returns `{ PackageId: 0, ContentId: 0 }` cleanly. On a world with a modelled `WillowDownloadableContentManager`, evaluate the lookup contract directly instead of `NotRead`. (If `bUseFirstEntryIfFakeEntry` is `true` on map name `FakeEntry` before the engine's override map-name list is modelled, classify that specific sub-branch as `NotPorted`, not `NotRead`.)

### 2.3 `UIDataProvider_Settings` binding and `SettingsArrayProviders` construction (`datastore.rs:191, 202`) — UNVERIFIED

This closes `NATIVE_SETTINGS_FILL.md` section 1 step 3 and section 4 (`PROVIDER_NOT_YET`: "the settings provider's list providers are not built").

When `UIDataStore_OnlineGameSettings` initialises each entry of `GameSettingsCfgList` (after constructing `GameSettings` and `Provider`), it invokes `UIDataProvider_Settings`' native settings-binding routine:

- **Inputs:** Receiver `Provider` (`UIDataProvider_Settings`), `GameSettings` object, and `bIsAListRow` (`false` during store initialisation).
- **Observable results:** Returns `false` if `UIDynamicDataProvider.BindProviderInstance(GameSettings)` returns `false`; otherwise returns `true`.
- **Side effects and observable ordering constraints:**
  - First assigns `Provider.bIsAListRow = bIsAListRow`, `Provider.Settings = GameSettings`, and `Provider.DataClass = GameSettings.Class`, then calls `UIDynamicDataProvider.BindProviderInstance(GameSettings)` (section 2.4, which validates `GameSettings != None` and `GameSettings.IsA(DataClass)`, writes `Provider.DataSource = GameSettings`, and raises `ProviderInstanceBound(GameSettings)`). If binding returns `false`, construction stops without populating `SettingsArrayProviders`.
  - When binding succeeds and `bIsAListRow` is `false`, appends to `Provider.SettingsArrayProviders` in two deterministic passes:
    - **Pass 1 (`Settings.LocalizedSettingsMappings`, in index order):** For each `LocalizedStringSettingMetaData` entry, allocates a new `Engine.UIDataProvider_SettingsArray` (outer = transient package) with `Settings = GameSettings`, `SettingsId = entry.Id`, `SettingsName = Settings.GetStringSettingName(entry.Id)`, `ColumnHeaderText = Settings.GetStringSettingColumnHeader(entry.Id)`, and `Values` (`Array` of `Settings.IdToStringMapping`) copied from `ValueMappings`. Whenever `SettingsName != None`, appends `SettingsArrayProvider { SettingsId: entry.Id, SettingsName, Provider: array_provider }` to `Provider.SettingsArrayProviders`.
    - **Pass 2 (`Settings.PropertyMappings`, in index order):** Processes only entries with `MappingType == PVMT_IdMapped` (enum value `1`), skipping `PVMT_RawValue` (`0`) and other mapping types. For each such entry, allocates a `UIDataProvider_SettingsArray` (outer = transient package) with `Settings = GameSettings`, `SettingsId = entry.Id`, `SettingsName = entry.Name`, `ColumnHeaderText = entry.ColumnHeaderText`, and `Values` sized to `entry.PredefinedValues.len` where `Values[i] = { Id: i, Name: ToString(entry.PredefinedValues[i]) }`. Whenever `entry.Name != None`, appends `SettingsArrayProvider { SettingsId: entry.Id, SettingsName: entry.Name, Provider: array_provider }` to `Provider.SettingsArrayProviders`.

**Cooked `Default__WillowOnlineGameSettings` census (local `WillowGame.upk`):**
- `LocalizedSettingsMappings` has **1** entry (and `LocalizedSettings` has 1 entry), so Pass 1 creates **1** `UIDataProvider_SettingsArray` entry in `SettingsArrayProviders`.
- `PropertyMappings` has **8** entries, and all 8 have `MappingType == PVMT_RawValue`, so Pass 2 creates **0** entries for `WillowOnlineGameSettings`.

**Effect on `datastore.rs:202` (all 20 UnrealScript functions in `PROVIDER_FUNCTIONS`):**
Once store initialisation populates `DataSource` and `SettingsArrayProviders` per the contract above (and note that `UIDataProvider_Settings.OnSettingValueUpdated` walks `SettingsArrayProviders` directly), **none of the 20 UnrealScript functions in `PROVIDER_FUNCTIONS` needs the `L202` refusal wrapper** — every one of them can run directly as UnrealScript. (Those 20 script functions, verified in `Engine.upk` via `research/script_disasm.py`, are: `OnDataProviderPropertyChange`, `GetSupportedScriptFields`, `AllowPublishingToField`, `GetFieldValue`, `SetFieldValue`, `GenerateScriptMarkupString`, `GenerateFillerData`, `IsProviderDisabled`, `IsCollectionDataType`, `NotifyPropertyChanged`, `AddPropertyNotificationChangeRequest`, `RemovePropertyNotificationChangeRequest`, `ParseTagArrayDelimiter`, `ProviderInstanceBound`, `ProviderInstanceUnbound`, `IsValidDataSourceClass`, `GetDataSource`, `CleanupDataProvider`, `ArrayProviderPropertyChanged`, and `OnSettingValueUpdated`.)

### 2.4 Complete rules for all 4 native functions in `PROVIDER_FUNCTIONS` (`datastore.rs:191, 194`) — UNVERIFIED

Only **4** of the 24 entries in `PROVIDER_FUNCTIONS` are native in `Engine.upk`:

#### `Engine.UIDataProvider.ParseArrayDelimiter(out string FieldName) -> int`

*(Shared native implementation across `UIDataProvider`, `UIDynamicDataProvider`, `UIDataProvider_Settings`, `UIDataProvider_SettingsArray`, and `UIDataStore` subclasses.)*

- **Inputs:** Mutable string parameter `FieldName`.
- **Observable results:** Returns `-1` when `FieldName` contains no semicolon `";"`. Otherwise parses the substring after the first `";"` as a signed base-10 integer (skipping leading whitespace, accepting optional `+`/`-`, reading decimal digits until the first non-digit, returning `0` if no digits) and returns that integer.
- **Side effects and observable ordering constraints:** Leaves `FieldName` unchanged when no `";"` is present; when `";"` is present at index `idx`, truncates `FieldName` in place to `FieldName[0..idx]`.

#### `Engine.UIDynamicDataProvider.BindProviderInstance(Object DataSourceInstance) -> bool`

- **Inputs:** Receiver provider (`this`) and `DataSourceInstance`.
- **Observable results:** Returns `false` if `DataSourceInstance == None`, or if `this.DataClass != None` and `DataSourceInstance` is not an instance of `this.DataClass` (or a subclass); otherwise returns `true`.
- **Side effects and observable ordering constraints:** On rejection, writes nothing and raises no events. On success, assigns `this.DataSource = DataSourceInstance` strictly **before** raising script event `ProviderInstanceBound(DataSourceInstance)` on `this`.

#### `Engine.UIDynamicDataProvider.UnbindProviderInstance() -> bool`

- **Inputs:** Receiver provider (`this`).
- **Observable results:** Always returns `true`.
- **Side effects and observable ordering constraints:** When `this.DataSource` is non-null (`prev`), clears `this.DataSource = None` strictly **before** raising script event `ProviderInstanceUnbound(prev)` on `this`; when `this.DataSource` is already `None`, performs no writes and raises no events.

#### `Engine.UIDataProvider.GetProviderFieldType(string FieldName, out EUIProviderFieldType out_FieldType) -> bool`

- **Inputs:** Receiver provider (`this`), `FieldName`, and output enum `out_FieldType`.
- **Observable results:** Strips any trailing `";index"` suffix from a copy of `FieldName` via `ParseArrayDelimiter`, searches the provider's supported data-field descriptors (`GetSupportedDataFields`) in order with case-insensitive name matching, and falls back to `IUIListElementCellProvider` cell-field lookup if `this` implements that interface. Returns `true` on the first match, otherwise `false`.
- **Side effects and observable ordering constraints:** Writes the matched field type to `out_FieldType` on success; leaves `out_FieldType` unchanged on `false`. Supported-descriptor lookup precedes the `IUIListElementCellProvider` fallback.
- **Host boundary note:** `GetProviderFieldType` is UE3 UIScene data-binding presentation infrastructure (`GetSupportedDataFields` and `IUIListElementCellProvider` reflect native UI widget field schemas). For providers whose UI data-binding schema is not ported in Off, returning `NotYet` of kind `LayerAbsent` (UE3 UI data-binding layer) or `NotPorted` is honest and replaces `NotRead`.

---

## 3. Level-up and class attribute recalculation (`crates/ow-world/src/levelup.rs`)

### 3.1 `ParityMode.Reference` boundary for `WillowMind` (`levelup.rs:84`) — UNVERIFIED

`WillowMind.RecalculateAttributeInitializedState` is fully read (see `NATIVE_MIND_ROUTE.md` section 3 and sections 3.3–3.4 below). The stop at `levelup.rs:84` fires only because `ParityMode.Reference` has no Reference stand-in for `WillowMind` (`levelup.rs:82–87`). That is a **parity-mode stand-in boundary (`NotPorted`)**, not unread native behaviour (`NotRead`).

### 3.2 Residency boundaries (`levelup.rs:183` `MIND_NOT_LOADED`, `levelup.rs:243` `CLASS_NOT_LOADED`) — UNVERIFIED

All three native overrides of `RecalculateAttributeInitializedState` (`Controller`, `WillowPlayerController`, and `WillowMind`) were audited end to end in `Borderlands2.exe`. **None of them triggers any package load or lazy asset load:** every `CharacterClassDefinition`, `WillowCharacterClassDefinition`, `AIClassDefinition`, `AttributeInitializationData` definition, resolver chain, `StatusEffectsComponent`, and `Skill` object is already resident in memory when the routine runs.

Therefore, `MIND_NOT_LOADED` (`levelup.rs:183`) and `CLASS_NOT_LOADED` (`levelup.rs:243`) are pure **host residency / preload boundaries (`NotPorted`)**, NOT unread native behaviour (`NotRead`).

### 3.3 `WillowMind.RecalculateAttributeInitializedState` skill refresh (`levelup.rs:409`) — UNVERIFIED

This closes `NATIVE_MIND_ROUTE.md` section 3 step 1 ("one call on the skill (not read further)") and `levelup.rs:409`.

In `Borderlands2.exe`, `WillowMind.RecalculateAttributeInitializedState` step 1 fetches `WillowGameInfo`'s `SkillManager` (lazily created on authority via `GetSkillManager`) and invokes the skill manager's instigator-refresh routine on `this` (`WillowMind`):

- **Inputs:** Receiver `SkillManager`, target instigator `mind` (`WillowMind`), `SkillManager.ActiveSkills`, `SkillManager.bUpdatingSkills`, and current `WorldInfo.TimeSeconds`.
- **Observable results:** No return value. If `SkillManager.bUpdatingSkills` is already `true`, the call is an immediate no-op (re-entrancy guard).
- **Side effects and observable ordering constraints:**
  - Sets `SkillManager.bUpdatingSkills = true` for the duration of the scan and clears it to `false` on exit.
  - Iterates `SkillManager.ActiveSkills` in ascending index order; for each entry `skill` with `skill.SkillInstigator == mind`, sets `skill.bForceRefreshModifiersNextTick = true` and runs the direct (non-virtual, shared across all `Skill` subclasses) native `Skill` update pass:
    - **Inactive / missing-definition early exit:** Does nothing when `skill.SkillState == SKILL_STATE_Inactive` (`0`) or `skill.Definition == None`.
    - **Constraint evaluation (`Definition.SkillConstraints`, in index order):** Starts from `desired_state = SKILL_STATE_Active` (`1`). Each constraint applies when (`bApplyConstraintWhileActive` and `skill.SkillState == Active`) or (`bApplyConstraintWhilePaused` and `skill.SkillState == Paused`) (activation-only constraints do not apply on update). Evaluates `constraint.Evaluator` (when non-null) and each non-null entry of `constraint.EvaluatorDefinitions` (`Expression`) against `skill.SkillInstigator`, short-circuiting on the first false result; a failed constraint sets `desired_state = constraint.OnFailure`, and setting `desired_state == SKILL_STATE_Inactive` (`0`) stops scanning further constraints.
    - **Timed duration expiry (when `Definition.DurationType != 0`):** If `TimeSeconds < skill.StartTime` and `Definition.bDoNotShiftPastCurrentTime` is set, clamps `skill.StartTime = TimeSeconds`. With `effective_duration = max(skill.Duration, 0.0)`, when `skill.StartTime + effective_duration <= TimeSeconds`:
      - If `Definition.ActionSkillArchetype == None`, sets `desired_state = SKILL_STATE_Inactive` (`0`).
      - If `Definition.ActionSkillArchetype != None`, caches the instigator controller's `WillowPawn`'s active `ActionSkill` in `skill.CachedActionSkill` when null; if non-null, notifies the action skill to stop and sets `skill.bWantsToDeactivate = true` (when not yet set), keeping `desired_state` unchanged while the action skill is still active/deactivating, and clearing `skill.CachedActionSkill = None` with `desired_state = SKILL_STATE_Inactive` (`0`) once finished.
    - **State transition (strictly before modifier refresh):** Whenever `desired_state != skill.SkillState`, transitions to `Inactive` (`0`: removes modifiers, runs deactivation actions, updates state, fires delegate), `Active` (`1`: applies modifiers, updates state, fires delegate), or `Paused` (`2`: removes modifiers, updates state, fires delegate).
    - **Modifier refresh (when `skill.SkillState != Inactive` and either `skill.bForceRefreshModifiersNextTick` is set or `Definition.bAutoUpdateContexts && skill.NextContextUpdateTime <= TimeSeconds`):**
      - When `skill.SkillState == Active`, first detaches every stack-modifier `skill.SkillEffects` entry (`EffectData.AttributeToModify` non-null and not a base-value-direct / one-shot attribute) from every non-null target in `entry.Contexts` with change notifications **suppressed**.
      - Resolves the skill context: `skill.SkillInstigator` when `Definition.EffectSourceInstanceDataName == None`, else the named instance-data object on `skill.SkillInstigator` (unwrapping `Pawn.Controller` if it resolves to a `Pawn`).
      - For each `skill.SkillEffects` entry in index order: rebuilds `entry.Contexts` from `EffectData.AttributeToModify` (against `skill` when the first resolver targets `Skill`, otherwise against the skill context, its `WillowPawn`, and `WorldInfo`), stamps `skill.NextContextUpdateTime = TimeSeconds + Definition.SkillEffectUpdateIterval`, and recomputes `entry.Modifier.Value`: `0.0` when `skill.Grade < EffectData.GradeToStartApplyingEffect`, else `base + per_grade * steps + bonus` where `base = eval(EffectData.BaseModifierValue, context)`, `interval = max(EffectData.PerGradeUpgradeInterval, 1)`, `steps = (skill.Grade - EffectData.GradeToStartApplyingEffect) / interval` (signed integer division), `per_grade = eval(EffectData.PerGradeUpgrade, context)`, and `bonus` is `0.0` or the `BonusUpgradeList` entry with the smallest non-negative `skill.Grade - entry.Grade` (largest threshold `<= skill.Grade`, searched with initial best difference `9999`).
      - When `skill.SkillState == Active`, re-adds every non-base-value-direct `skill.SkillEffects` entry's `entry.Modifier` to every non-null target in `entry.Contexts` with change notifications **enabled**.
      - Clears `skill.bForceRefreshModifiersNextTick = false` and stamps `skill.NextContextUpdateTime = TimeSeconds + Definition.SkillEffectUpdateIterval`.

**Host boundary note for Off:** When an active skill of the mind has non-empty `SkillConstraints` or `ActionSkillArchetype` teardown whose evaluator or action-skill layer is not yet ported, classify those specific sub-features as `NotPorted` / `LayerAbsent`, not `NotRead`. For passive/timed skills without constraints (the AI passive-skill case on `WillowMind.ApplyCharacterClassDefaults`), the modifier-refresh contract above runs directly using existing `ow-attr` evaluation and stack-modifier machinery.

### 3.4 Status-effect resistance properties on `StatusEffectsComponent` (`levelup.rs:438`) — UNVERIFIED

This closes `NATIVE_LEVEL_UP_ATTRIBUTES.md` section 1 step 3 and `levelup.rs:438` ("the component properties they land in are not named").

Both `WillowPlayerController.RecalculateAttributeInitializedState` (when `MyWillowPawn != None`, `MyWillowPawn.StatusEffectComp != None`, and `CharacterClass` is a `WillowCharacterClassDefinition`) and `WillowMind.RecalculateAttributeInitializedState` (when `MyWillowPawn != None`, `AIClass != None`, and `MyWillowPawn.StatusEffectComp != None`, right after writing `MyWillowPawn.CommerceMarkup` from `AIClass.BaseCommerceMarkup`) re-initialise the exact same **10 `FloatAttributeProperty` stack attributes** on `WillowGame.StatusEffectsComponent`.

Every source field is an `AttributeInitializationData` struct on `WillowGame.WillowCharacterClassDefinition` (inherited by `PlayerClassDefinition` and `AIClassDefinition`), evaluated with **the controller (or mind) as context source and no override source**. For each of the 10 entries, in exact write order:
1. Store the evaluated float into `<Dest>BaseValue`.
2. Recompute `<Dest>` from `<Dest>BaseValue` and `<Dest>ModifierStack` using the standard attribute-stack formula (`NATIVE_WEAPON_RULES.md` section 1), with **no** attribute-changed notification.

| Write order | Source field on `WillowCharacterClassDefinition` | Destination value property on `StatusEffectsComponent` | Base companion property | Modifier stack property |
|---|---|---|---|---|
| 1 | `BaseIgniteChanceResistanceModifier` | `IgniteChanceResistanceModifier` | `IgniteChanceResistanceModifierBaseValue` | `IgniteChanceResistanceModifierModifierStack` |
| 2 | `BaseShockChanceResistanceModifier` | `ShockChanceResistanceModifier` | `ShockChanceResistanceModifierBaseValue` | `ShockChanceResistanceModifierModifierStack` |
| 3 | `BaseCorrosiveChanceResistanceModifier` | `CorrosiveChanceResistanceModifier` | `CorrosiveChanceResistanceModifierBaseValue` | `CorrosiveChanceResistanceModifierModifierStack` |
| 4 | `BaseSlowChanceResistanceModifier` | `SlowChanceResistanceModifier` | `SlowChanceResistanceModifierBaseValue` | `SlowChanceResistanceModifierModifierStack` |
| 5 | `BaseAmpChanceResistanceModifier` | `AmpChanceResistanceModifier` | `AmpChanceResistanceModifierBaseValue` | `AmpChanceResistanceModifierModifierStack` |
| 6 | `BaseIgniteDurationResistanceModifier` | `IgniteDurationResistanceModifier` | `IgniteDurationResistanceModifierBaseValue` | `IgniteDurationResistanceModifierModifierStack` |
| 7 | `BaseShockDurationResistanceModifier` | `ShockDurationResistanceModifier` | `ShockDurationResistanceModifierBaseValue` | `ShockDurationResistanceModifierModifierStack` |
| 8 | `BaseCorrosiveDurationResistanceModifier` | `CorrosiveDurationResistanceModifier` | `CorrosiveDurationResistanceModifierBaseValue` | `CorrosiveDurationResistanceModifierModifierStack` |
| 9 | `BaseSlowDurationResistanceModifier` | `SlowDurationResistanceModifier` | `SlowDurationResistanceModifierBaseValue` | `SlowDurationResistanceModifierModifierStack` |
| 10 | `BaseAmpDurationResistanceModifier` | `AmpDurationResistanceModifier` | `AmpDurationResistanceModifierBaseValue` | `AmpDurationResistanceModifierModifierStack` |

Every source and destination field was verified byte-for-byte against `tools/ghidra/class_layout.py --cooked` on `WillowCharacterClassDefinition` and `StatusEffectsComponent` and against both `WillowPlayerController` and `WillowMind` native overrides.

---

## 4. `Object.PathName` and outerless objects (`crates/ow-vm/src/path_name.rs`)

### 4.1 `Object.PathName(None)` (`path_name.rs:176`) — UNVERIFIED

- **Signature:** `native static final function string PathName(Object CheckObject)`.
- **Rule:** When `CheckObject` is `None` (null), returns the literal string **`"None"`**. No error is raised and nothing is written.
- **When non-null:** Delegates to native `GetPathName(StopOuter = None)` (section 4.2).

### 4.2 `GetPathName`, `Origin.Default` without package (`path_name.rs:117`), and outerless runtime objects (`path_name.rs:136`) — UNVERIFIED

**Behavioral contract of `GetPathName(StopOuter = None)` (from binary inspection; UNVERIFIED in game):**

- **Inputs:** Object `this` (may be `None`) and optional stop ancestor `StopOuter` (`None` for `Object.PathName`).
- **Observable results:**
  - Returns `"None"` when `this == None` or `this == StopOuter`.
  - Otherwise formats `this`'s `Outer` chain recursively up to (excluding) `StopOuter` or `None`, joining each child onto its outer with `":"` when `Outer.Class != Core.Package` and `Outer.Outer.Class == Core.Package` (subobject delimiter), and `"."` in all other cases; appends `"<uninitialized>"` if `this`'s internal object index is `-1`, otherwise `this.Name`.
  - When `this.Outer == None`, no outer prefix or separator is emitted (`GetPathName` yields only `this.Name`).
- **Side effects and observable ordering constraints:** Pure read-only string formatting.

**Object-allocation outer invariant (from binary inspection; UNVERIFIED in game):**

- When an object is allocated with a null outer (`InOuter == None`):
  - For any class other than `Core.Package`, allocation is **rejected** (logs `"NotPackaged"` and returns null). **No non-package `Core.Object` can exist with `Outer == None` in `Borderlands2.exe`.**
  - For `Core.Package` with `InName == None`, allocation is **rejected** (logs `"PackageNamedNone"` and returns null).
- Consequently, every live runtime object in the real game has a non-null `Outer`:
  - `new` objects created without an explicit outer receive the engine's `Transient` package (`Core.Package` named `Transient`), producing `"Transient.<Name>"`.
  - Actors spawned into a level receive that level (`PersistentLevel`, whose outer is `TheWorld` inside `<MapPackage>`), producing `"<MapPackage>.TheWorld:PersistentLevel.<ActorName>"`.
  - Class default objects (`Default__<ClassName>`) are constructed with `InOuter = Class.Outer` (always a `Core.Package` for every real `Core.Class`), producing `"<Package>.Default__<ClassName>"`.

**Clean Off replacements for `path_name.rs`:**
- **`path_name.rs:176` (`Object.PathName(None)`):** Return `Value.Str("None")` directly.
- **`path_name.rs:117` (`Origin.Default { class }` with no package in path):** Synthetic-fixture schema boundary — every real `Core.Class` belongs to a `Core.Package`. Either return `NotPorted` / `VmError.Script` for an unpackaged class, or emit `Default__<ClassName>` (matching `GetPathName` when `Outer == None`); in either case, not `NotRead`.
- **`path_name.rs:136` (`Origin.Runtime` with `outer == None` and not `Core.Package`):** Pure **host transient-package / runtime-outer boundary (`NotPorted`)**, not `NotRead`. Until the VM assigns a `Transient` package (or level) outer to runtime allocations matching the engine's outer invariant, refusing an outerless non-package runtime object is `NotPorted` ("the VM does not model the Transient package outer for runtime objects"), not `NotRead`.

---

## 5. Synthetic test impact (for implementer lanes)

Implementer lanes closing these `NotRead` stops should expect to update synthetic unit tests that currently assert `Missing.NotRead` at these sites:

1. **`crates/ow-world/src/world/nav_join.rs` tests:** tests asserting `NotRead` on `level_list_pairs` (replace with structural-tail fixture tests covering empty and non-empty nav/cover/pylon pairs, plus truncated/invalid-count error tests) and tests asserting `NotRead` on `PARTLY_JOINED`, `HALF`, `KIND_CLASS`, `NOT_OF_KIND`, `WORLD_LOOP`, `LOOP`, `SHARED`, `PAST_END`, `MISSES_END`, `DECLARED` (update expected error kind to `VmError.Script` / `NotPorted` or native no-op gating for `HALF`).
2. **`crates/ow-world/src/world/datastore_tests.rs`:** tests asserting `NotRead` on `HasCompatibilityData`, `StaticGetDlcContentIdForCurrentMap`, and `PROVIDER_FUNCTIONS` (replace with tests for `CachedCompatibilityInfo` zero/non-zero, `Expansions.LevelDependencyList` map match/miss, `SettingsArrayProviders` population from `LocalizedSettingsMappings` + `PVMT_IdMapped` `PropertyMappings`, `ParseArrayDelimiter`, `BindProviderInstance`/`UnbindProviderInstance`, and script execution of `OnSettingValueUpdated` / `AddPropertyNotificationChangeRequest`).
3. **`crates/ow-world/src/levelup_tests.rs`:** tests asserting `NotRead` on `WillowMind` in `ParityMode.Reference` (update to `NotPorted`), `MIND_NOT_LOADED` / `CLASS_NOT_LOADED` (update to `NotPorted`), `skill_refresh` on a matching active skill (replace with modifier-refresh + grade-formula tests), and step 3 `StatusEffectComp` resistances (replace with tests asserting all 10 `StatusEffectsComponent` base + stack recomputes in exact order).
4. **`crates/ow-vm/src/path_name.rs` tests:** tests asserting `NotRead` on `Object.PathName(None)` (update to assert `"None"`), and tests asserting `NotRead` on unpackaged `Origin.Default` / outerless non-package `Origin.Runtime` (update to `NotPorted` / `VmError.Script`).

---

## 6. Live checks that would confirm these rules (bl-sdk, the RTSE way)

No real-game session was run for this record; every rule above stays **UNVERIFIED** until confirmed in the running game:

1. **Level tail and navigation join (`nav_join.rs`):**
   - Load Sanctuary and walk `WorldInfo.NavigationPointList`, `WorldInfo.CoverList`, and `WorldInfo.PylonList`; confirm `Sanctuary_P`'s `WillowCoopPlayerStart_0` and `Sanctuary_Dynamic`'s `Pylon_2..Pylon_1` match the structurally decoded tail pairs.
   - Verify whether any `NavigationPoint` script-visible property changes during `AddLevelNavList` other than `nextNavigationPoint` / `NextCoverLink` / `NextPylon`.
2. **DLC queries and `UIDataProvider_Settings` (`datastore.rs`):**
   - In single player on Sanctuary, read `GameEngine.DLCManager.CachedCompatibilityInfo` (`A, B, C, D`) and compare `HasCompatibilityData()` against `A != 0 || B != 0 || C != 0 || D != 0`.
   - Call `WillowDownloadableContentManager.StaticGetDlcContentIdForCurrentMap(false)` on a base-game map (`Sanctuary_P` -> `{ 0, 0 }`) and on an expansion map (`{ PackageId, ContentId }`).
   - Inspect `WillowOnlineGameSettings_DataStore.GameSettingsCfgList[0].Provider`: confirm `DataSource == Settings`, `SettingsArrayProviders.Length == 1` (from `LocalizedSettingsMappings`), and call `ParseArrayDelimiter("Foo;12")` -> returns `12` with `FieldName == "Foo"`, and `ParseArrayDelimiter("Bar")` -> returns `-1` with `FieldName == "Bar"`.
3. **Level-up resistances and `WillowMind` skill refresh (`levelup.rs`):**
   - On Maya and on a spawned Bullymong, modify a status-effect resistance modifier stack on `MyWillowPawn.StatusEffectComp`, call `RecalculateAttributeInitializedState()`, and confirm all 10 `<Kind>ChanceResistanceModifier` and `<Kind>DurationResistanceModifier` base and effective values recompute in place without firing attribute-change notifications.
   - On a `WillowMind` with an active passive skill in `SkillManager.ActiveSkills`, change a context/grade input, call `RecalculateAttributeInitializedState()`, and confirm `bForceRefreshModifiersNextTick` is cleared and the skill's applied `AttributeModifier.Value` reflects the recomputed grade formula.
4. **`Object.PathName` (`path_name.rs`):**
   - Call `PathName(None)` from bl-sdk / console -> expect `"None"`.
   - Call `PathName(new class'Object')` and `PathName(class'WillowPlayerController'.default)` -> expect `"Transient.Object_..."` and `"WillowGame.Default__WillowPlayerController"`.
