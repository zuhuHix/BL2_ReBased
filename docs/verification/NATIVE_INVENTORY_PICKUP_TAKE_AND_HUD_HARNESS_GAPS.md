# Native notes: inventory pickup take (`pickup_take.rs`) and HUD harness (`hud_harness.rs`) gaps

AI-assisted (Antigravity). Lane `ANALYST-INVENTORY-PICKUP-TAKE-AND-HUD-HARNESS-GAPS` (decision `2026-12-05-99`), the
analyst half of the clean room: **another lane implements this note.** Raw analysis output stays under ignored
`local/analysis/pickup_hud_gaps/`. Written in our own words as behaviour only: no decompiler or disassembler output,
pseudo-code, addresses, byte offsets, table indices, or listing structure.

**Verification status:** **every binary-derived rule in this document is `UNVERIFIED` in the running game** until
confirmed with a live `bl-sdk` session (section 5).

## 0. Complete disposition map of every `NotRead` stop

This note audits and closes **all 18 literal `NotRead` stops** across `crates/ow-inventory/src/pickup_take.rs` (4
sites, plus the delegated `VEHICLE_POOL` check) and `crates/ow-inventory/src/hud_harness.rs` (14 sites across HUD
harness setup and the pickup-targeting line walk), leaving **zero** remaining `NotRead` stops in either file.

### 0.1 `crates/ow-inventory/src/pickup_take.rs` (4 literal sites + delegated `VEHICLE_POOL`)

| Line | Constant / site | Current `NotRead` | New disposition | Section / replacement rule |
|---:|---|---|---|---|
| 174 | `AMMO_NOT_LOADED` (`ammo_plan` for `UpdateAmmoCounts`) | Ammo definition handle on `GlobalsDefinition` not resident or failed | **CLOSED -> `NotPorted` (host residency)** | Section 1.1: `WillowPlayerController.UpdateAmmoCounts` passes each non-None ammo definition directly into the pool lookup with zero lazy package loads; pre-write refusal is a host residency boundary, not unread native behaviour. *(Note: `VEHICLE_POOL` at lines 77 and 181 delegates to `controller_pool_preflight`, already closed in `NATIVE_RESOURCE_POOL_GAPS.md` decision `2026-12-05-44`.)* |
| 283 | `OTHER_INVENTORY` (`is_dlc_requirement_met`) | Receiver's first native class is not `WillowGame.WillowWeapon` | **CLOSED (exact 15-class rule)** | Section 1.2: Complete 15-class `Engine.WillowInventory` census across all 9 script packages and executable class tables. Only three native implementations exist: `Engine.WillowInventory` / `Engine.Weapon` unconditionally return true; the 4-class `WillowWeapon` family and 9-class `WillowItem` family share the same `DefinitionData.BalanceDefinition.DlcItemSet` rule. |
| 298 | `BALANCE_NOT_LOADED` (`is_dlc_requirement_met`) | `BalanceDefinition` handle not resident or failed | **CLOSED -> `NotPorted` (host residency)** | Section 1.2: Neither `WillowWeapon` nor `WillowItem` performs lazy loading on `BalanceDefinition` (or `DlcItemSet`); pre-write refusal is a host residency boundary. |
| 301 | `DLC_ITEM_SET` (`is_dlc_requirement_met`) | `BalanceDefinition.DlcItemSet` is non-None | **CLOSED -> exact rule + `LayerAbsent` (DLC entitlement manager)** | Section 1.3: Invokes `DownloadableItemSetDefinition.CanUse(Other)` -> `DownloadableContentDefinition.CanConsume(Other)` -> `IsInstalled() && IsLicensed(Other)` through `WillowDownloadableContentManager`. Missing `PackageDef` or zero `LicenseMask` returns false purely from definition data; otherwise maps to a typed `LayerAbsent` boundary for the downloadable content entitlement manager. |

### 0.2 `crates/ow-inventory/src/hud_harness.rs` (14 literal sites)

#### A. Headless HUD harness setup (`hud_plan` and `harness_hud`, 7 sites across 5 constants)

| Line | Constant / site | Current `NotRead` | New disposition | Section / replacement rule |
|---:|---|---|---|---|
| 156 | `SECOND_SET_UP` (`hud_plan`) | Controller already has `myHUD` set | **CLOSED (script destroy rule / harness contract)** | Section 2.1: `PlayerController.ClientSetHUD` destroys the old `myHUD` before spawning the replacement; `Engine.HUD` adds no destroy override, and `WillowHUD.Destroyed` clears three timers (`PlayStatusMovie`, `_OpenHUDMovie`, `CreateWeaponScopeMovie`), closes/clears its three movie references when set (all None headlessly), and calls `Actor.Destroyed`. Either run the clean destroy-and-replace sequence or classify single-shot harness setup as a registration/harness contract (`NotPorted`), not `NotRead`. |
| 159 | `NO_GAME` (`hud_plan`) | `WorldInfo.Game` is None | **CLOSED (script rule -> `LayerAbsent` / `NotPorted`)** | Section 2.2: `SwitchPlayerClass` passes `WorldInfo.Game.HUDType` (evaluating to None when `Game` is None) into `ClientSetHUD(None)`, which destroys any old HUD and spawns nothing (`myHUD` stays None, leaving targeting at the no-HUD `LayerAbsent`). Reclassify inside `harness_hud` as a HUD-harness layer/precondition boundary, not `NotRead`. |
| 162 | `HUD_CLASS` (`hud_plan`) | `Game.HUDType` is None | **CLOSED (script rule -> `LayerAbsent` / `NotPorted`)** | Section 2.2: `ClientSetHUD(None)` spawns no HUD (`myHUD` stays None). Reclassify as a HUD-harness layer/precondition boundary, not `NotRead`. |
| 170 | `HUD_CLASS` (`hud_plan`) | `HUDType` undefined in class table or not a `WillowHUD` subclass | **CLOSED (`NotPorted` / `LayerAbsent`)** | Section 2.2: Undefined class in the class table is a host class-table/residency boundary (`NotPorted`); a defined non-`WillowHUD` class (`Engine.HUD`, `Engine.DebugCameraHUD`, `GearboxFramework.GearboxHUD`) spawns that class with `PlayerOwner` only and never runs `WillowHUD` pickup targeting -> HUD-harness `LayerAbsent` / `NotPorted`. |
| 177 | `HUD_DEFINITION` (`hud_plan`) | `GlobalsDefinition.HUDDefinition` is None | **CLOSED (script rule)** | Section 2.3: `WillowHUD.CreateHUDMovie` assigns `HUDDef` from `GlobalsDefinition.HUDDefinition` even when None (skipping movie creation), and `WillowHUD`'s targeting pass returns idle with no events when `HUDDef` is None. Either allow None `HUDDef` directly or treat as a harness precondition (`NotPorted`), not `NotRead`. |
| 179 | `HUD_DEFINITION` (`hud_plan`) | `GlobalsDefinition.HUDDefinition` not resident | **CLOSED -> `NotPorted` (host residency)** | Section 2.3: Neither `CreateHUDMovie` nor targeting lazy-loads `HUDDefinition`; pure host residency boundary (`NotPorted`). |
| 201 | `BEGUN_PLAY` (`harness_hud`) | World actors have already begun play | **CLOSED -> `LayerAbsent` / `NotPorted` (presentation layer)** | Section 2.4: In the running game `ClientSetHUD` can run after play begins, triggering `WillowHUD.PostBeginPlay` (`InitHud`, `IsBinkMoviePlaying`, `LoadBuildInfo`, `OpenHUDMovie` timer, Flash movie). The headless harness avoids post-begin-play spawn solely to skip the presentation/movie layer -> `LayerAbsent` / `NotPorted`. |

#### B. Pickup-targeting line check (`line_blocker_for` and `line_walk`, 7 sites across 4 groups)

| Line | Constant / site | Current `NotRead` | New disposition | Section / replacement rule |
|---:|---|---|---|---|
| 326 | `LINE_GEOMETRY` (`line_blocker_for`) | Collision service holds level geometry | **CLOSED -> `LayerAbsent` (level BSP collision)** | Section 3.1: With bit 4 (level BSP) set in the pickup line check flags (134357638), the world multi-line routine tests every loaded level's BSP model (zero lazy loads) and clamps actor-hash distance to hit distance plus 5 units. Pure level-BSP collision-geometry layer (`LayerAbsent`), not `NotRead`. |
| 340 | `LINE_MALFORMED` (`line_walk`) | Non-finite `from` or `to` endpoint | **CLOSED (exact IEEE rule / data error)** | Section 3.2: The native zero-extent octree line check computes segment direction and reciprocal direction in single-precision IEEE 754 floating point; NaN endpoints cause the ordered root-octree slab test (`tEnter < tExit`) to fail, skipping actor traversal (no hit), while finite/infinite values follow normal IEEE slab arithmetic. Implement exact IEEE handling or reject malformed synthetic inputs as a script data error — zero `NotRead`. |
| 343 (used at 346, 361, 409, 429) | `LINE_UNLOADED` (`line_walk`) | Non-resident `target`, live `walked` actor, `part` component, or `owner` | **CLOSED -> `NotPorted` (host residency)** | Section 3.3: The world line check and collision-octree walker perform zero lazy package loads; pure host residency boundary (`NotPorted`). |
| 401 | Uncertain stand-in component class (`line_walk`) | Stand-in component class not loaded in class table | **CLOSED -> `NotPorted` (host class table)** | Section 3.3: Pure host class-table/residency boundary (`NotPorted`), not unread native behaviour. |
| 433 (used at 439, 458) | `LINE_ACTOR` (`line_walk`) | Candidate not rejected by `trace_filter` and bounds overlap or bounds unavailable | **CLOSED (exact native rules + `LayerAbsent`)** | Section 3.4: Closes every sub-rule: (1) all 5 `WillowPawn` subclasses (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`, `WillowPlayerPawn`) reject under flags 134357638; (2) zero subclasses of `WillowPickup` exist across all 9 script packages; (3) `Volume` with `bPawnsOnly` calls `SourceActor`'s pawn-cast virtual, which returns None for `WillowHUD`, so every `bPawnsOnly` volume is rejected (`NotTested`); (4) `Terrain` trace filter returns `(TraceFlags & 8192) != 0` on the resolved primitive `Owner` only (never the walked actor when `Owner` differs), reaching terrain heightfield collision (`LayerAbsent`); (5) `Owner` chain walk performs zero lazy loads (`NotPorted`); (6) surviving blockers (world geometry, movers, terrain, or unknown primitive bounds) reach collision-octree admission and per-primitive line tests -> typed `LayerAbsent` ("collision octree and primitive line test"). |
| 443 | `LINE_MALFORMED` (`line_walk`) | Non-finite `centre`/`extent` or negative `extent` | **CLOSED (exact IEEE SIMD slab rule)** | Section 3.2: Per-primitive SIMD slab test computes both `centre - extent` and `centre + extent` slabs and immediately takes elementwise min and max, so negative extents behave identically to `abs(extent)`; NaN centre or extent makes the SIMD `<` cull check evaluate false, so it never culls the primitive (flows conservatively into the collision layer `LayerAbsent`). |
| 449 | `LINE_MALFORMED` (`line_walk`) | Overflowing `centre[i] +/- extent[i]` (non-finite or unordered limits) | **CLOSED (exact IEEE SIMD slab rule)** | Section 3.2: Overflow produces positive/negative infinity on that axis without erroring; finite axes can still cull the primitive cleanly, while an infinite slab on one axis simply fails to cull on that axis (passing conservatively into the collision layer `LayerAbsent` if no other axis culls it). |

---

## 1. `crates/ow-inventory/src/pickup_take.rs`

### 1.1 `WillowPlayerController.UpdateAmmoCounts`: zero lazy loads (`AMMO_NOT_LOADED`, line 174)

Static inspection of `WillowPlayerController.UpdateAmmoCounts` in `Borderlands2.exe` confirms (`UNVERIFIED` in game):

- The routine obtains `WillowGlobals` and its `GlobalsDefinition` (returning immediately if either is absent), then
  walks the eight ammo-definition object references on `GlobalsDefinition` in the order already documented in
  `NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md` section 3.1.
- For each non-None ammo definition, it passes the raw in-memory object pointer directly to the controller's resource
  pool lookup (`GetResourcePoolForResourceDefinition(def, true)`). **No lazy package load occurs anywhere in
  `UpdateAmmoCounts` or its ammo-definition reads.**
- Consequently, `AMMO_NOT_LOADED` at line 174 is a pure **host residency boundary** (the Rust host cannot dereference a
  deferred/failed handle without loading, and loading is a write), not unread native behaviour. Reclassify it from
  `NotRead` to `NotPorted`.
- The adjacent `VEHICLE_POOL` check at lines 77 and 181 delegates to `controller_pool_preflight` in `ow-world`,
  whose native driven-vehicle pool lookup rule is already closed in `NATIVE_RESOURCE_POOL_GAPS.md` section 3 (decision
  `2026-12-05-44`).

### 1.2 `WillowInventory.IsDLCRequirementMet(Other)`: complete 15-class census (`OTHER_INVENTORY`, line 283; `BALANCE_NOT_LOADED`, line 298)

A complete hierarchy census across all 9 installed script packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`,
`GFxUI.upk`, `AkAudio.upk`, `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `GearboxFramework.upk`, `WillowGame.upk`)
finds **15 classes** in the `Engine.WillowInventory` tree (note that the base class lives in `Engine.upk` as
`Engine.WillowInventory`, not `WillowGame.WillowInventory`).

Checking the `IsDLCRequirementMet` virtual slot across every primary class table of all 15 classes in `Borderlands2.exe`
reveals **only three distinct native implementations** (`UNVERIFIED` in game):

| Native implementation group | Exact classes in installed packages (15 total) | Native behaviour (`UNVERIFIED` in game) |
|---|---|---|
| Base (`Engine.WillowInventory`) | `Engine.WillowInventory`, `Engine.Weapon` | Unconditionally returns **true**. Reads no properties and does not inspect `Other`. |
| `WillowWeapon` family | `WillowGame.WillowWeapon`, `WillowGame.WillowBuzzaxeWeapon`, `WillowGame.WillowTurretWeapon`, `WillowGame.WillowVehicleWeapon` | Reads `DefinitionData.BalanceDefinition` (from `WeaponDefinitionData`). If `BalanceDefinition` is None, or `BalanceDefinition.DlcItemSet` is None, returns **true**. Otherwise calls `DlcItemSet.CanUse(Other)`. |
| `WillowItem` family | `WillowGame.WillowItem`, `WillowGame.WillowEquipAbleItem`, `WillowGame.WillowArtifact`, `WillowGame.WillowClassMod`, `WillowGame.WillowGrenadeMod`, `WillowGame.WillowShield`, `WillowGame.WillowUsableItem`, `WillowGame.WillowMissionItem`, `WillowGame.WillowUsableCustomizationItem` | **Identical rule to `WillowWeapon`:** reads `DefinitionData.BalanceDefinition` (from `ItemDefinitionData`). If `BalanceDefinition` is None, or `BalanceDefinition.DlcItemSet` is None, returns **true**. Otherwise calls `DlcItemSet.CanUse(Other)`. |

**Key consequences for the Off implementation:**

1. **Both `WillowWeapon` and `WillowItem` subtrees are now fully specified.** Every class whose first native class is in
   the `WillowWeapon` family (4 classes) or `WillowItem` family (9 classes) checks `DefinitionData.BalanceDefinition` and
   `BalanceDefinition.DlcItemSet` by the exact same rule. Note that both `WeaponDefinitionData` and `ItemDefinitionData`
   declare `BalanceDefinition` as an object property.
2. **Base classes return true immediately.** Any receiver whose first native class is `Engine.WillowInventory` or
   `Engine.Weapon` (and any synthetic test class rooted directly at `WillowGame.WillowInventory` if tests keep that
   synthetic path) returns **true** without requiring `DefinitionData`.
3. **Zero lazy loads (`BALANCE_NOT_LOADED`, line 298).** Neither the `WillowWeapon` body nor the `WillowItem` body
   triggers a package load when reading `BalanceDefinition` or `DlcItemSet`. Reclassify `BALANCE_NOT_LOADED` from
   `NotRead` to `NotPorted` (host residency boundary), and apply the same host residency boundary if `DlcItemSet` itself
   is an unloaded handle.
4. **No remaining `OTHER_INVENTORY` `NotRead` stop.** All 15 installed `WillowInventory` classes are covered; an
   unexpected synthetic native class outside the 15-class census is an unsupported schema/class-table case (`NotPorted`
   or script data error), not `NotRead`.

### 1.3 `DownloadableItemSetDefinition.CanUse(Other)`: full DLC entitlement chain (`DLC_ITEM_SET`, line 301)

Decompilation of the complete call chain in `Borderlands2.exe` settles what happens whenever
`BalanceDefinition.DlcItemSet` is non-None (`UNVERIFIED` in game):

1. **`DownloadableItemSetDefinition.CanUse(Other)`** tail-calls **`DownloadableContentDefinition.CanConsume(Other)`**
   (inherited on `DownloadableItemSetDefinition`).
2. **`DownloadableContentDefinition.CanConsume(Other)`** evaluates:
   - first checks `this.IsInstalled()`,
   - if true, checks `this.IsLicensed(Other)`,
   - returns **true** if and only if both return true, otherwise **false**.
   *(Before returning, it also runs debug-string formatting calls that check `IsLicensed(None)` and `IsInstalled()` for
   diagnostic logging with no gameplay state side effects.)*
3. **Engine DLC manager lookup (`IsInstalled` and `IsLicensed`):**
   - Both methods fetch the engine singleton, cast it to `GameEngine`, read its `DownloadableContentManager`, and cast
     that to `WillowDownloadableContentManager`.
   - **If no `WillowDownloadableContentManager` exists**, both `IsInstalled()` and `IsLicensed(Other)` immediately return
     **false**.
4. **`WillowDownloadableContentManager.IsContentInstalled(ContentDef)`:**
   - If `ContentDef` is None or `ContentDef.PackageDef` is None: returns **false**.
   - Looks up `ContentDef.PackageDef` in the manager's `PackageDefToContentState` map (inserting a zero-initialized
     entry `{licensedMask = 0, installedMask = 0}` if absent).
   - Computes the bitwise AND of the entry's installed mask and `ContentDef.LicenseMask`, interpreted as a signed 32-bit
     integer, and returns **true** iff that signed result is strictly greater than 0.
   - **Pure-data short-circuit:** whenever `ContentDef.PackageDef` is None OR `ContentDef.LicenseMask` is 0,
     `IsContentInstalled` is guaranteed to return **false** regardless of platform entitlements!
5. **`WillowDownloadableContentManager.IsContentLicensed(ContentDef, PlayerController)`:**
   - If `ContentDef` is None: returns **false**.
   - **Local branch (`PlayerController` is None, or `PlayerController.IsLocalPlayerController()` returns true):**
     - Looks up `ContentDef.PackageDef` in `PackageDefToContentState` (returning **false** if `PackageDef` is None).
     - Returns **true** iff `ContentDef.LicenseMask == 0` OR the signed 32-bit bitwise AND of the entry's licensed mask
       and `ContentDef.LicenseMask` is strictly greater than 0.
   - **Remote branch (`PlayerController` is non-None and not a local player controller):**
     - Casts `PlayerController.Player` to `NetConnection`; if it is a child connection, resolves its parent connection.
     - If `ContentDef.PackageDef` is non-None, first tests `PackageDef.PackageId` (1-based bit index in a 128-bit
       bitmask) against the connection's replicated simple package license cache. If that returns false and
       `PackageDef.bUsesExtendedLicensing` is nonzero, looks up `ContentDef`'s full content ID in the extended license
       table and tests that bit against the connection's replicated extended license cache.

**Proposed Off answer (zero `NotRead`):**

- If `DlcItemSet` is non-None:
  - If `DlcItemSet` is not resident: host residency boundary (`NotPorted`).
  - Declare-check `PackageDef` (object) and `LicenseMask` (int) on `DlcItemSet` (script data error if mistyped).
  - If `PackageDef` is None or `LicenseMask` is 0: return **false** immediately (guaranteed by `IsContentInstalled`, no
    DLC manager needed).
  - Otherwise: if no downloadable-content entitlement service is registered on the host, return a typed
    **`LayerAbsent`** ("downloadable content entitlement manager") rather than `NotRead`. Once a host DLC-entitlement
    service is installed, evaluate `IsInstalled() && IsLicensed(Other)` by the exact rule above.

---

## 2. `crates/ow-inventory/src/hud_harness.rs`: headless HUD harness setup (`hud_plan` / `harness_hud`)

The headless HUD harness in `hud_harness.rs` is a Rust host test-harness helper (not a game native) created under Hub
rulings 1–3 on `#806`. Disassembling the relevant `Engine.upk` and `WillowGame.upk` UnrealScript functions closes every
remaining `NotRead` stop in `hud_plan` and `harness_hud`.

### 2.1 Second set-up when `myHUD` is already set (`SECOND_SET_UP`, line 156)

`NATIVE_LINK7_HUD_TARGETING.md` section 3 left `SECOND_SET_UP` as `NotRead` solely because the old HUD's destroy events
had not been read. Disassembly of `Engine.upk` and `WillowGame.upk` now settles them completely (`UNVERIFIED` in game):

- **`PlayerController.ClientSetHUD(class newHUDType, optional bool bShowLobby)`:**
  1. If `myHUD` is non-None, calls `myHUD.Destroy()`.
  2. Sets `myHUD` to `Spawn(newHUDType, Self)` when `newHUDType` is non-None, else None.
- **`WillowPlayerController.ClientSetHUD(class newHUDType, optional bool bShowLobby)`:**
  1. Captures `bShowHUD` from the existing `myHUD` (or from `newHUDType.default.bShowHUD` when `myHUD` is None, or true
     when `newHUDType` is None).
  2. Calls `PlayerController.ClientSetHUD(newHUDType, bShowLobby)`.
  3. On a local player controller, subscribes to `GFxMovieManager`, initializes `GFxUIManager`, and handles lobby UI
     (presentation/Scaleform layer), then restores `bShowHUD`.
- **`Engine.HUD.Destroyed`:** does **not** override `Actor.Destroyed`.
- **`WillowHUD.Destroyed`:**
  1. Clears three timers on `Self`: `PlayStatusMovie`, `_OpenHUDMovie`, and `CreateWeaponScopeMovie`.
  2. If `HUDMovie` is non-None: calls `HUDMovie.Close()`, then sets `HUDMovie` to None.
  3. If `WeaponScopeMovie` is non-None: calls `WeaponScopeMovie.Close()`, then sets `WeaponScopeMovie` to None.
  4. If `PickupItemCard` is non-None: calls `PickupItemCard.Show(false)` and `PickupItemCard.Close()`, then sets
     `PickupItemCard` to None.
  5. Calls `Actor.Destroyed()`.

Because the headless harness HUD never creates `HUDMovie`, `WeaponScopeMovie`, or `PickupItemCard` (all three stay
None) and never starts those timers, tearing down an existing harness HUD has **no unread destroy behaviour**. The
implementer may either (a) mirror `ClientSetHUD` by destroying the existing headless HUD when its three movie references
are None (returning a presentation `LayerAbsent` only if a movie reference is non-None) and spawning the replacement, or
(b) keep `harness_hud` explicitly single-shot as a harness registration/precondition refusal (`NotPorted` / registration
error) rather than `NotRead`.

### 2.2 Missing `Game`, missing `HUDType`, or non-`WillowHUD` `HUDType` (`NO_GAME`, line 159; `HUD_CLASS`, lines 162 and 170)

Script disassembly of `GameInfo.GenericPlayerInitialization`, `WillowPlayerController.SwitchPlayerClass`, and
`PlayerController.ClientSetHUD` settles every branch (`UNVERIFIED` in game):

- **`WorldInfo.Game` is None (`NO_GAME`, line 159):** `GenericPlayerInitialization` is a method on `GameInfo` (only
  called when a `GameInfo` exists). `WillowPlayerController.SwitchPlayerClass` evaluates `WorldInfo.Game.HUDType` (which
  evaluates to None in UnrealScript when `Game` is None) and calls `ClientSetHUD(None)`, destroying any old `myHUD` and
  leaving `myHUD` as None.
- **`Game.HUDType` is None (`HUD_CLASS`, line 162):** `ClientSetHUD(None)` destroys any old `myHUD` and spawns nothing,
  leaving `myHUD` as None (so pickup targeting stops at the no-HUD `LayerAbsent`).
- **Non-`WillowHUD` `HUDType` (`HUD_CLASS`, line 170):** Across all 9 script packages, the `Engine.HUD` hierarchy has 4
  classes: `Engine.HUD`, `Engine.DebugCameraHUD`, `GearboxFramework.GearboxHUD`, and `WillowGame.WillowHUD`. When
  `HUDType` is a non-`WillowHUD` class, `ClientSetHUD` spawns that class and `HUD.PostBeginPlay` sets `PlayerOwner`
  only; `WPlayerOwner`, `HUDDef`, and `WillowHUD`'s native pickup-targeting pass do not exist on it.
- **Undefined `HUDType` in the class table (`HUD_CLASS`, line 170):** Pure host class-table/residency boundary
  (`NotPorted`).

**Proposed Off answer (zero `NotRead`):**

- Undefined `HUDType` class in the class table -> host residency/class-table boundary (`NotPorted`).
- `WorldInfo.Game == None`, `Game.HUDType == None`, or a defined `HUDType` that does not derive from `WillowHUD` ->
  headless HUD-harness `LayerAbsent` (no `WillowHUD` available for targeting) or `NotPorted` harness precondition —
  never `NotRead`.

### 2.3 Missing or non-resident `GlobalsDefinition.HUDDefinition` (`HUD_DEFINITION`, lines 177 and 179)

Script disassembly of `WillowHUD.CreateHUDMovie` and `NATIVE_PICKUP_TARGETING.md` section 1 confirm (`UNVERIFIED` in
game):

- `WillowHUD.CreateHUDMovie` fetches `GlobalsDefinition` via `WillowGlobals.GetGlobalsDefinition()`. When
  `GlobalsDefinition` is non-None, it sets `HUDDef = GlobalsDefinition.HUDDefinition` **even if `HUDDefinition` is
  None** (without error or refusal). It then checks `HUDDef != None && HUDDef.HUDMovieDefinition != None && ...` before
  spawning `HUDMovie`, so a None `HUDDefinition` simply leaves `HUDDef = None` and skips movie creation.
- In `WillowHUD`'s native pickup-targeting pass (`NATIVE_PICKUP_TARGETING.md` section 1, step 2), a None `HUDDef`
  causes the pass to return idle immediately with no events and no state changes.
- Neither `CreateHUDMovie` nor the targeting pass performs any lazy package load on `HUDDefinition`.

**Proposed Off answer (zero `NotRead`):**

- `GlobalsDefinition.HUDDefinition` is None (line 177): either allow setting `HUDDef = None` directly (matching the real
  game, so targeting returns idle naturally) or classify as a harness precondition (`NotPorted`), not `NotRead`.
- `GlobalsDefinition.HUDDefinition` is an unloaded/failed handle (line 179): reclassify as a pure **host residency
  boundary (`NotPorted`)**.

### 2.4 World has already begun play (`BEGUN_PLAY`, line 201)

In the real game, `ClientSetHUD` can run both before and after `bBegunPlay` (for example during `SwitchPlayerClass`).
When spawned after play has begun, `Actor.Spawn` invokes `PreBeginPlay` and `PostBeginPlay`, which on `WillowHUD` runs
`InitHud` (calling `WillowPlayerController.IsBinkMoviePlaying`), `LoadBuildInfo`, `SetTimer` for `OpenHUDMovie`
(Scaleform Flash movie creation), and material-instance setup (`ConnectionMatInst`).

`harness_hud` refuses after `begun_play` solely because the headless harness intentionally omits the Bink/Scaleform
presentation layer (Hub ruling 1 on `#806`). Reclassify `BEGUN_PLAY` from `NotRead` to a typed **presentation
`LayerAbsent`** (or `NotPorted` harness precondition) — zero unread native behaviour remains.

---

## 3. `crates/ow-inventory/src/hud_harness.rs`: pickup-targeting line check (`line_blocker_for` / `line_walk`)

Static inspection of the world single-line and multi-line checks, the level-BSP line check, the collision-octree
zero-extent line walker, and per-class trace-filter overrides in `Borderlands2.exe` settles all 7 `NotRead` sites in
`line_blocker_for` and `line_walk` (`UNVERIFIED` in game).

### 3.1 Level geometry collision service (`LINE_GEOMETRY`, line 326)

In the world multi-line check:

- Because `WillowHUD`'s pickup-targeting line check passes flags 134357638 (which includes bit 4, level BSP, and bit
  512, stop at first hit), the routine first iterates all loaded entries of the world's `Levels` array and calls each
  level's BSP model line check, keeping the closest hit fraction (`< 1.0`). Zero lazy loads occur.
- If a level BSP hit occurs and bit 512 (stop at first hit) is clear, the actor-hash query's end point is shortened to
  `(hitDist + 5.0) * hitFraction / (hitDist + 0.0001)` clamped at `1.0`; with bit 512 set (as in `WillowHUD`'s check),
  a BSP hit immediately skips the actor collision hash altogether!
- Therefore, when the Rust collision service holds level geometry (`!holds_no_geometry()`), the missing capability is
  the **level-BSP collision-geometry layer**, not an unread native rule. Reclassify `LINE_GEOMETRY` at line 326 from
  `NotRead` to a typed **`LayerAbsent`** ("level BSP line check").

### 3.2 Non-finite endpoints, negative extents, and overflowing bounds (`LINE_MALFORMED`, lines 340, 443, and 449)

Reading the exact zero-extent line-check implementation in `Borderlands2.exe` (the collision-octree actor line check and
its recursive octree node walker) settles all three `LINE_MALFORMED` stops (`UNVERIFIED` in game):

1. **Endpoints `from` and `to` (line 340):**
   - The native computes `dir = to - from` and `invDir = 1.0 / dir` in IEEE 754 single precision, flips negative
     direction axes into a positive-ray octant frame, computes root-octree entry/exit times (`tEnter`, `tExit`), and
     enters octree recursion only when `tEnter < tExit` (an ordered single-precision comparison).
   - When an endpoint component is NaN and propagates into `tEnter` or `tExit`, the ordered comparison `tEnter < tExit`
     evaluates **false**, so the octree is never entered and the actor line check reports **no hit**.
   - Infinite endpoint components proceed through normal IEEE 754 slab arithmetic without throwing or refusing.
   - **Proposed Off answer:** either follow the exact IEEE 754 slab behaviour (returning no hit on NaN endpoints) or
     treat non-finite synthetic endpoints as a **script data error** — never `NotRead`.
2. **Candidate bounds `centre` and `extent` (line 443):**
   - For every candidate primitive in an octree node, the native runs a 4-lane SIMD slab test computing:
     - `slabA = (centre - extent - lineExtent - start) * invDir`,
     - `slabB = (centre + extent + lineExtent - start) * invDir`,
     - elementwise `tMaxVec = max(slabA, slabB)` (clamped against the current best hit fraction `1.0`),
     - elementwise `tMinVec = min(slabA, slabB)` (clamped against `0.0`),
     - horizontal `tExit = min(tMaxVec)` and `tEnter = max(tMinVec)`,
     - and enters the owner-chain / `ShouldTrace` / `LineCheck` path when the SIMD comparison `(tExit < tEnter)` yields
       an all-zero mask (i.e., **not** strictly `tExit < tEnter`).
   - **Negative `extent`:** because the native immediately takes elementwise `min(slabA, slabB)` and `max(slabA, slabB)`
     on `centre - extent` and `centre + extent`, swapping `extent` to `-extent` merely swaps `slabA` and `slabB` and
     produces the **exact same slab** as `abs(extent)`! Negative extents are therefore handled identically to the
     absolute extent.
   - **NaN `centre` or `extent`:** because SIMD `<` (`tExit < tEnter`) returns false (mask bit 0) whenever either side
     is NaN, a NaN slab **never culls the primitive**; the candidate falls through conservatively to `ShouldTrace` and
     `LineCheck` (which maps to the collision-octree / primitive-line-test `LayerAbsent` in section 3.4, not `NotRead`).
3. **Overflowing box limits `centre[i] +/- extent[i]` (line 449):**
   - In IEEE 754 single precision, overflow produces `+Inf` or `-Inf` on that axis with no error.
   - Finite axes can still cull the primitive cleanly (for instance, a primitive with overflowing X bounds that is far
     away on finite Z still produces `tExit_Z < tEnter_Z` or `tExit_Z < 0` or `tEnter_Z > 1` and is culled!).
   - An axis whose slab spans `[-Inf, +Inf]` simply fails to cull on that axis; if no other axis culls it, the candidate
     falls through conservatively to `ShouldTrace` and `LineCheck` (`LayerAbsent`), not `NotRead`.

### 3.3 Unloaded objects and uncertain stand-in component classes (`LINE_UNLOADED`, line 343; uncertain stand-in part, line 401)

- Static inspection of the world single-line and multi-line checks, the actor line check, and the octree node walker
  confirms **zero lazy package loads** anywhere on the trace path (`UNVERIFIED` in game). Every pointer (primitive,
  primitive `Owner`, source `Owner` chain, actor) is read directly from resident memory.
- Therefore, all four `LINE_UNLOADED` call sites (`target` at line 346, live `walked` actor at line 361, `part` at line
  409, and `owner` at line 429) and the uncertain stand-in component class stop at line 401 are pure **host residency /
  class-table boundaries (`NotPorted`)**, not unread native behaviour (`NotRead`).

### 3.4 Surviving candidates and every `trace_filter` sub-rule (`LINE_ACTOR`, lines 433, 439, and 458)

Every unread sub-rule that `line_walk` previously wrapped in `LINE_ACTOR` (`NotRead`) is now completely settled by
static analysis of `Borderlands2.exe` and the 9 installed script packages (`UNVERIFIED` in game):

1. **Complete 5-class `WillowPawn` trace-filter census (`WILLOW_PAWN_ROWS`, lines 72 and 420):**
   - Across all 9 script packages, `WillowPawn` has exactly 5 classes: `WillowGame.WillowPawn`,
     `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, `WillowGame.DeployableTurretActor`, and
     `WillowGame.WillowPlayerPawn`.
   - Checking the `ShouldTrace` virtual slot on all 5 primary class tables:
     - `WillowPawn`, `WillowAIPawn`, **`DeployableTurretActor`**, and `WillowPlayerPawn` share the exact same
       `WillowPawn` body (which can only reject specific components and then tail-calls `Pawn.ShouldTrace`).
     - **`WillowAICranePawn`** overrides `ShouldTrace` only to reject traces whose `SourceActor` is itself a
       `WillowAICranePawn`, and then tail-calls `WillowPawn.ShouldTrace` (which tail-calls `Pawn.ShouldTrace`).
   - Because `Pawn.ShouldTrace` requires bit 1 (pawns) or bit 16 (other actors, with `bStationary`) and `WillowHUD`'s
     flags (134357638) clear both bits, **all 5 `WillowPawn` subclasses in the installed game are unconditionally
     `NotTested` by `WillowHUD`'s pickup-targeting line check.** Expand `WILLOW_PAWN_ROWS` from 3 classes to all 5
     (adding `WillowGame.WillowAICranePawn` and `WillowGame.DeployableTurretActor`).
2. **Complete `DroppedPickup` / `WillowPickup` census:**
   - Across all 9 script packages, **zero subclasses of `WillowPickup` exist**; the entire subtree is solely
     `Engine.DroppedPickup` and `WillowGame.WillowPickup`, both inheriting `Actor.ShouldTrace`.
3. **`Volume` with `bPawnsOnly` (`SOURCE_VOLUME_TEST`):**
   - Decompilation of `Volume.ShouldTrace` settles the source-actor volume test completely: when `Volume.bPawnsOnly` is
     set, it returns false if `SourceActor` is None, and otherwise calls `SourceActor`'s pawn-cast virtual (`GetAPawn`),
     returning false if that returns None.
   - Checking that virtual slot across `Actor`, `Pawn`, `WillowPawn` (all 5 subclasses), `DroppedPickup`,
     `WillowPickup`, `HUD`, and **`WillowHUD`**: `Actor`, `HUD`, and `WillowHUD` all unconditionally return **None**;
     `Pawn` and all `WillowPawn` subclasses return `this` (non-None).
   - **Result:** for `WillowHUD`'s pickup-targeting line check (whose `SourceActor` is the `WillowHUD`, not a `Pawn`),
     **every `bPawnsOnly` volume is unconditionally `NotTested`**! This closes `SOURCE_VOLUME_TEST` completely.
4. **`Terrain` trace filter (`TERRAIN_HANDLING`):**
   - Decompilation of `Terrain.ShouldTrace` shows a single test: it returns **`(TraceFlags & 8192) != 0`** (bit 8192 =
     terrain flag), reading no other actor or component flags.
   - Furthermore, the octree walker resolves `owner = primitive.Owner` and calls `ShouldTrace` **exclusively on
     `owner`** (never on the walked actor when `primitive.Owner` points to a different actor). Thus the conservative
     `#818` guard that refused when a `Terrain` listed a component owned by a `WillowPickup` does not match the engine:
     in the game, `WillowPickup`'s filter runs instead and rejects it (unless `bWorldGeometry` is set).
   - Under `WillowHUD`'s flags (134357638, bit 8192 set), a `Terrain`-owned primitive that survives the walker's standard
     flags and bounds check is tested by `TerrainComponent.LineCheck` -> typed **`LayerAbsent`** ("terrain heightfield
     collision"), not `NotRead`.
5. **Unloaded `Owner` chain link (`OWNER_CHAIN_LINK`):**
   - Confirmed zero lazy loads in the octree walker's bidirectional `Owner` chain loops -> pure **host residency boundary
     (`NotPorted`)**, not `NotRead`.
6. **Surviving blocking candidates (`HASH_ADMISSION`, `PRIMITIVE_LINE_TEST`, and line 439 unavailable bounds):**
   - Any remaining candidate that passes every filter above (a `bWorldGeometry` actor or non-`bPawnsOnly` volume, an
     `InterpActor` / `KActor` mover, or a `Terrain`) and whose bounds are not proven disjoint (including primitives whose
     component bounds are not computed headlessly, such as `StaticMeshComponent` at line 439) depends on two runtime
     collision layers: (a) whether the primitive was admitted to the world's collision octree via component attachment
     and (b) the primitive's own line-check geometry test (cylinder, static mesh, skeletal mesh, brush, or terrain
     heightfield).
   - Both are **collision-geometry layer boundaries (`LayerAbsent`)**, not unread native rules. Reclassify `LINE_ACTOR`
     at lines 433, 439, and 458 from `NotRead` to typed **`LayerAbsent`** ("collision octree and primitive line test", or
     "terrain heightfield collision" for `Terrain`, and `NotPorted` for an unloaded `Owner` chain link or an unmapped
     synthetic actor class).

---

## 4. Synthetic test impact (for the implementer lane)

The existing synthetic test suites (`crates/ow-inventory/src/pickup_take_tests.rs` and
`crates/ow-inventory/src/hud_harness_tests.rs`) explicitly assert `NotRead` on several of the closed stops and should be
updated alongside the implementation:

1. **`pickup_take_tests.rs`:**
   - `the_preflight_refuses_before_any_write` and `the_native_reads_the_world_s_globals`: `AMMO_NOT_LOADED` changes from
     `NotRead` to `NotPorted` (host residency), still before any write, load, or name intern.
   - `is_dlc_requirement_met_s_cases`:
     - `WillowGame.WillowItem` (and any of the 9 `WillowItem` family classes with `DefinitionData.BalanceDefinition`) now
       follows the same rule as `WillowWeapon` (returns true when `BalanceDefinition` or `DlcItemSet` is None) instead
       of `OTHER_INVENTORY` `NotRead`.
     - `Engine.WillowInventory` and `Engine.Weapon` return true unconditionally without reading `DefinitionData`.
     - `BALANCE_NOT_LOADED` changes from `NotRead` to `NotPorted` (host residency).
     - `DLC_ITEM_SET`: add synthetic tests for `PackageDef == None` -> false, `LicenseMask == 0` -> false, and non-None
       `PackageDef` with nonzero `LicenseMask` -> typed `LayerAbsent` (DLC entitlement manager) when no DLC manager
       service is installed.
2. **`hud_harness_tests.rs`:**
   - `the_harness_hud_has_its_data_steps_only`, `the_harness_hud_refuses_before_any_write`, and
     `the_harness_hud_checks_the_setting_and_begun_play_itself`: update assertions for `SECOND_SET_UP`, `NO_GAME`,
     `HUD_CLASS`, `HUD_DEFINITION`, and `BEGUN_PLAY` from `NotRead` to the reclassified outcomes (`NotPorted` /
     `LayerAbsent` / game-matching None `HUDDef` or clean HUD destroy-and-replace).
   - `the_line_check_s_settings_and_services`: `LINE_GEOMETRY` changes from `NotRead` to typed `LayerAbsent`.
   - `pickups_and_pawns_never_block_the_line`: add `WillowGame.WillowAICranePawn` and `WillowGame.DeployableTurretActor`
     to verify all 5 `WillowPawn` subclasses pass over cleanly.
   - `world_geometry_and_movers_are_tested`:
     - A `bPawnsOnly` `Volume` with `WillowHUD` as source now passes over (**no hit**) instead of refusing on
       `SOURCE_VOLUME_TEST`.
     - Surviving world-geometry actors, movers, and `StaticMeshComponent` candidates map to typed `LayerAbsent` instead
       of `NotRead`.
   - `the_fixed_note_s_section_6_4a_cases`, `the_review_of_818_cases`, and `components_malformed_values_and_unloaded_parts`:
     - Update `TERRAIN_HANDLING` (a `Terrain` listing a `WillowPickup`-owned cylinder passes over via the resolved owner
       `WillowPickup`, while a `Terrain`-owned primitive maps to terrain `LayerAbsent`), `OWNER_CHAIN_LINK` /
       `LINE_UNLOADED` / uncertain stand-in component class (`NotPorted`), negative radius (treated as `abs(radius)`,
       clearing when disjoint!), overflowing X with disjoint finite Z (clears!), and NaN bounds/endpoints (per section
       3.2).

---

## 5. Live checks that would confirm the rules (`bl-sdk`, the RTSE way; none run, no session granted)

1. **`IsDLCRequirementMet` across inventory classes:** in a live session with DLC items (`WillowShield`,
   `WillowClassMod`, `WillowGrenadeMod`, `WillowArtifact`, `WillowUsableItem`) and weapons (`WillowWeapon`), call
   `IsDLCRequirementMet(PC)` on items with `DlcItemSet == None` (expect true), items from an owned/installed DLC (expect
   true), and items from an uninstalled/unlicensed DLC or with `LicenseMask == 0` (expect false).
2. **`ClientSetHUD` / `WillowHUD.Destroyed`:** call `PC.ClientSetHUD(class'WillowHUD')` while a HUD already exists and
   confirm the prior `WillowHUD` is destroyed cleanly and replaced, and call `ClientSetHUD(None)` to confirm `myHUD`
   becomes None without error.
3. **`bPawnsOnly` volume and `WillowAICranePawn` / `DeployableTurretActor` on pickup sightline:** place a
   `bPawnsOnly` blocking volume and a turret (`DeployableTurretActor`) between the player's eye and a dropped weapon
   beyond a quarter of `PickupRange`, and confirm `WillowHUD` still reports the aimed pickup.
4. **Terrain between eye and pickup:** drop a weapon behind a terrain ridge beyond a quarter of `PickupRange` and
   confirm `WillowHUD` does not report it as seen.
