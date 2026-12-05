# Native rules for remaining `ow-inventory` pickup, targeting, and cost gaps (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane `ANALYST-INVENTORY-PICKUP-GAPS` (decision `2026-12-05-24`).
Supplies clean-room behavioural contracts for a follow-up implementation lane to close every remaining unread native
gap (`NotRead`) in `crates/ow-inventory/src/pickup.rs`, `crates/ow-inventory/src/pickup_targeting.rs`, and
`crates/ow-inventory/src/pickup_cost.rs` for Phase 4 loot pickup, HUD pickup targeting, currency/golden-key
affordability, and vehicle/pawn inventory resolution (runtime refusals remain on `main` until implemented).

**How it was read.** No `bl-sdk` session was granted and no live evidence was recorded for this pass. Native behaviour
was read from the installed `Borderlands2.exe` with Ghidra 12.1.4 in read-only mode under the machine run lock
(`tools/ghidra/run.ps1 -ReadOnly`, `tools/ue_lock.ps1`), supplemented by a full class, interface, enum, and script
census across all nine cooked code packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`,
`GFxUI.upk`, `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `WillowGame.upk`, `AkAudio.upk`) via
`research/script_disasm.py` and `tools/ghidra/class_layout.py`. Checked against
`origin/docs/native-inventory-equip-and-anim-tree` (PR `#864`): zero overlap with that branch. Written in our own words
as observable behaviour only: no decompiler listings, executable addresses, struct byte offsets, storage widths, vtable
indices, or call skeletons are reproduced here. **Every rule here is UNVERIFIED in the running game** until the live
checks in section 5 confirm it.

**Clean room.** This lane writes documentation only and touches no runtime code. A fresh implementation lane implements
from this note alone.

## Scope summary

| Area | Natives / checks covered | `NotRead` gaps closed | Confidence | Status |
|---|---|---|---|---|
| 1 (`pickup.rs`) | `WillowPlayerController.GetInventoryPawn`, `WillowPlayerController.GetPawnInventoryManager`, `DroppedPickup.TouchPickupTrace`, `DroppedPickup`/`WillowPickup.Pickupable_IsEnabled`, `DroppedPickup.GetPickupableInventoryDefinition`, `Weapon.GetInventoryDefinition` | Vehicle/driver resolution across all 21 `Pawn` subclasses; `INVENTORY_MANAGER_OTHER`; `TOUCH_TRACE_OF`; `PICKUPABLE_OTHER` (all `IPickupable` classes); `NO_INVENTORY` and C++ virtual dispatch on `GetPickupableInventoryDefinition`; 15/15 `WillowInventory` subclass coverage | high | UNVERIFIED |
| 2 (`pickup_targeting.rs`) | `WillowGlobals.GetGlobalsDefinition` (first-load + challenge numbering); HUD pickup-targeting suspend query (`Controller.IsUsingVehicle`) and post-score `WillowPlayerPawn` cast; `shrink_step` split-screen check (`PlayerController.IsSplitscreenPlayer`); `WPlayerOwner == None` unguarded dispatch | `WorldGlobals::prepare` first-load rule; open question 1 (`suspended` for all 21 `Pawn` classes and `DrivenVehicle`); `SPLIT_SCREEN` when `Player != None`; `WPlayerOwner == None` confirmation; `Engine.Weapon` in `inventory_definition_of` | high | UNVERIFIED |
| 3 (`pickup_cost.rs`) | `IPickupable` cost query on `DroppedPickup` and `WillowPickup`; `WillowPlayerController.CanAffordToPickUpPickupable` and `PayForPickupable` golden-key path (`GetNumGoldenKeysAvailable`, `GetAllAcquiredGoldenKeyData`, `SpendGoldenKey`, `WriteGoldenKeyListToProfile`) | `COST_QUERY` (direct confirmation of `WillowPickup` fields and `DroppedPickup` no-cost); `GOLDEN_KEY_COUNT` (local `CachedProfileSettings` + remote `RemoteNumGoldenKeysAvailable` rules) | high | UNVERIFIED |
| Hub rulings required | None — all headless edge cases resolve cleanly from native behaviour alone | — | — | — |

---

## 1. Area 1: `crates/ow-inventory/src/pickup.rs`

### 1.1 `WillowPlayerController.GetInventoryPawn()` and `GetPawnInventoryManager()`

Both natives share the same vehicle-driver resolution across all 21 `Engine.Pawn` subclasses present in the nine cooked
code packages:

- **Vehicle test (`Pawn` virtual `GetAVehicle`).** Across all 21 `Engine.Pawn` subclasses in the nine cooked code
  packages:
  - **`Engine.Vehicle` and all nine of its subclasses** (`Engine.SVehicle`, `WillowGame.WillowVehicleBase`,
    `WillowGame.WillowVehicle`, `WillowGame.WillowWeaponPawn`, `WillowGame.WillowVehicle_ChopperVehicle`,
    `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_Turret`,
    `WillowGame.WillowVehicle_WheeledVehicle`) answer as a vehicle, returning the pawn itself. (`WillowVehicle_Turret`
    is script-only and inherits `WillowVehicle`'s native implementation.)
  - **`Engine.Pawn` and all ten of its non-`Vehicle` subclasses** (`Engine.MatineePawn`, `Engine.Scout`,
    `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`, `WillowGame.WillowPawn`, `WillowGame.WillowPlayerPawn`,
    `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, `WillowGame.DeployableTurretActor`,
    `WillowGame.WillowScout`) answer as not a vehicle, returning `None`.
- **`WillowPlayerController.GetInventoryPawn()`** (resolves open question 4 of `NATIVE_PICKUP.md`):
  1. Reads `Controller.Pawn`. If `None`, returns `None`.
  2. If `Pawn` is an `Engine.Vehicle` (or any subclass of `Engine.Vehicle`), returns `Vehicle.Driver` (which may itself
     be `None` or a `Pawn`).
  3. Otherwise returns `Controller.Pawn` unchanged.
  4. Writes and loads nothing.
- **`WillowPlayerController.GetPawnInventoryManager()`** (resolves `INVENTORY_MANAGER_OTHER`):
  1. Resolves the inventory pawn using the exact same `Controller.Pawn` -> `Vehicle.Driver` step above.
  2. If the resolved pawn is `None`, returns `None`.
  3. Reads `Pawn.InvManager` on the resolved pawn and dynamically checks whether it is a
     `WillowGame.WillowInventoryManager` (or a subclass). Returns it if so, otherwise `None`.
  4. Writes and loads nothing.

### 1.2 `DroppedPickup.TouchPickupTrace(StartLoc, EndLoc)`

- **9-UPK class census:** across all nine cooked code packages, `Engine.DroppedPickup` has exactly **one** subclass:
  `WillowGame.WillowPickup`.
- Both `Engine.DroppedPickup` and `WillowGame.WillowPickup` bind the exact same native virtual body for
  `TouchPickupTrace`. No other native subclass exists in the cooked packages; any synthetic subclass that does not
  override `TouchPickupTrace` in script inherits `DroppedPickup`'s virtual unchanged.

### 1.3 `IPickupable` class census and `Pickupable_IsEnabled()`

- **9-UPK interface census:** scanning every `UClass` export across all nine cooked code packages confirms that
  `Engine.DroppedPickup` (and its sole subclass `WillowGame.WillowPickup`) are the **only two classes implementing
  `Engine.IPickupable`**. No script-only implementers exist.
- **`Engine.DroppedPickup.Pickupable_IsEnabled()`:** returns **`true` unconditionally**.
- **`WillowGame.WillowPickup.Pickupable_IsEnabled()`:** overrides the `IPickupable` virtual to return
  **`WillowPickup.bPickupable`** (confirming the existing `pickup.rs` rule directly from the interface vtable).
- Writes and loads nothing.

### 1.4 `DroppedPickup.GetPickupableInventoryDefinition()` and `Engine.Weapon.GetInventoryDefinition()`

- **Shared `IPickupable` body:** both `Engine.DroppedPickup` and `WillowGame.WillowPickup` share the exact same
  `IPickupable` virtual implementation for `GetPickupableInventoryDefinition()`:
  1. Reads `DroppedPickup.Inventory` (declared as `Engine.WillowInventory`).
  2. If `Inventory == None`, returns **`None` cleanly** (resolves `NO_INVENTORY`).
  3. If `Inventory != None`, calls `WillowInventory`'s C++ virtual `GetInventoryDefinition()` directly (not
     `ProcessEvent`; script overrides of `GetInventoryDefinition` are not consulted by this native, and the 9-UPK census
     confirms zero script overrides of `GetInventoryDefinition` exist across all nine code packages anyway).
  4. Writes and loads nothing.
- **Complete 15/15 `Engine.WillowInventory` subclass coverage:** across all nine cooked code packages,
  `Engine.WillowInventory` has 15 classes total:
  - 4 weapon classes (`WillowGame.WillowWeapon`, `WillowGame.WillowBuzzaxeWeapon`, `WillowGame.WillowTurretWeapon`,
    `WillowGame.WillowVehicleWeapon`) -> `DefinitionData.WeaponTypeDefinition` (already in
    `NATIVE_INVENTORY_DEFINITION.md`).
  - 9 item classes (`WillowGame.WillowItem`, `WillowGame.WillowEquipAbleItem`, `WillowGame.WillowArtifact`,
    `WillowGame.WillowClassMod`, `WillowGame.WillowGrenadeMod`, `WillowGame.WillowShield`,
    `WillowGame.WillowUsableItem`, `WillowGame.WillowMissionItem`, `WillowGame.WillowUsableCustomizationItem`) ->
    `DefinitionData.ItemDefinition` (already in `NATIVE_INVENTORY_DEFINITION.md`).
  - **2 base classes (`Engine.WillowInventory` and `Engine.Weapon`)** share the exact same pure-virtual base stub: log
    an engine warning and return **`None`**. (`Engine.Weapon` was the sole remaining class outside the 14-class list in
    `NATIVE_INVENTORY_DEFINITION.md` and `pickup_targeting.rs`.)

### 1.5 `ParityMode::Off` contract for Area 1

- All reads in `pickup.rs` stay strictly load-free and write-free; keep existing residency (`NotRead`) guards for
  unloaded objects/classes and malformed-data `VmError::Script` checks.
- **`GetInventoryPawn` / `GetPawnInventoryManager`:** replace the `WillowPlayerPawn`-only / `ON_FOOT_PAWNS` allowlists
  with a resident class-chain test against `Engine.Vehicle`:
  - If `Controller.Pawn` is resident and its class chain reaches `Engine.Vehicle`, follow `Vehicle.Driver` (returning
    that handle directly in `GetInventoryPawn` without requiring `Driver` residency; refusing with `NotRead` if
    `Driver` is non-`None` and unloaded in `GetPawnInventoryManager`, which reads `Driver.InvManager`).
  - If its class chain reaches `Engine.Pawn` without reaching `Engine.Vehicle`, use `Controller.Pawn` directly.
  - In `GetPawnInventoryManager`, read `Pawn.InvManager` and check whether a non-`None` handle's class chain reaches
    `WillowGame.WillowInventoryManager` (returning `None` if it does not; because no fields of `InvManager` are read,
    residency on `InvManager` is not required).
- **`TouchPickupTrace`:** accept any class whose resident class chain reaches `Engine.DroppedPickup` (and whose
  `TouchPickupTrace` method resolves to the native declaration).
- **`Pickupable_IsEnabled`:** for exact class `Engine.DroppedPickup`, return `true`; for `WillowGame.WillowPickup` and
  its subclasses, return `bPickupable` as today; for any hypothetical synthetic class outside `Engine.DroppedPickup`,
  retain `PICKUPABLE_OTHER` (`NotRead`).
- **`GetPickupableInventoryDefinition`:** return `None` when `Inventory == None`; when `Inventory != None`, require
  residency and dispatch through `GetInventoryDefinition` (adding `Engine.Weapon` to the `None`-returning base set
  alongside `Engine.WillowInventory`, and retaining the native-method guard against synthetic script overrides).
- **`ParityMode::Reference`:** unchanged.

---

## 2. Area 2: `crates/ow-inventory/src/pickup_targeting.rs`

### 2.1 `WillowGlobals.GetGlobalsDefinition()` first-load and challenge numbering

- **Cached fast path:** reads `GearboxGlobals.TheGlobalsDefinition` and dynamically checks whether it is a
  `WillowGame.GlobalsDefinition` (or subclass). If so, returns it immediately with no loads and no writes.
- **First-load path** (when `TheGlobalsDefinition` is `None` or not a `GlobalsDefinition`):
  1. Loads the `WillowGame.GlobalsDefinition` object named by `WillowGlobals.DefaultGlobalsDefinitionName` (in order:
     in-memory find, object load, and if needed package load followed by object load; an empty name yields `None`).
  2. Dynamically casts the result to `WillowGame.GlobalsDefinition` and stores it into
     `GearboxGlobals.TheGlobalsDefinition`.
  3. **Unguarded null dereference on load failure:** immediately reads `GlobalsDefinition.ChallengeList`
     (`PlayerChallengeListDefinition`) on the stored pointer without checking for `None`.
  4. **Challenge numbering pass** on `GlobalsDefinition.ChallengeList`:
     - If `ChallengeList == None`, returns the `GlobalsDefinition` without further writes.
     - Otherwise iterates `PlayerChallengeListDefinition.PlayerChallenges` (`ChallengeDefinition` array) in index order,
       skipping `None` entries, with two zero-initialized counters — a level-object group counter and a
       designer-triggered one-off counter:
       - If `ChallengeDefinition.ChallengeType == ECT_LevelObject (1)`:
         - Whenever the level-object group counter reaches `20`, advances it to `21` (skipping index `20`).
         - If `ChallengeDefinition.DlcExpansion == None` and the challenge's own object name matches
           `"Fyrestone_FindChest"` (case-insensitive), skips numbering this entry (does not write or increment).
         - Otherwise writes the low byte of the level-object group counter to
           `ChallengeDefinition.LevelChallengeObjectGroupIdx` and increments the counter by `1`. If the incremented
           counter exceeds `127`, stops the entire numbering pass immediately and returns. (A companion limit helper
           returning `2047` is invoked when the counter does not exceed `127`, with its return value discarded.)
       - If `ChallengeDefinition.ChallengeType == ECT_DesignerTriggered (2)`:
         - Writes the current designer-triggered one-off counter (`i32`) to
           `ChallengeDefinition.LevelChallengeOneOffIdx` and increments it by `1`.
       - Any other `ChallengeType` value (such as `ECT_Stat (0)`) is ignored.
  5. Returns the stored `GlobalsDefinition`.

### 2.2 Pickup-targeting suspend query and post-score pawn check (open question 1 of `NATIVE_PICKUP_TARGETING.md`)

- **Suspend query** (evaluated at the start of the HUD pickup-targeting pass when `PlayerOwner.Pawn != None`):
  1. Checks `PlayerOwner`'s `IsDead` virtual: walks the controller's active state chain checking whether any state is
     named `Dead` (case-insensitive). If so, scoring is **suspended** (`true`).
  2. Otherwise calls `Controller.IsUsingVehicle(true)` (with the driven-vehicle check enabled):
     - Calls `GetAVehicle()` on `PlayerOwner.Pawn`. If non-`None` (`Engine.Vehicle` or any of its nine subclasses —
       section 1.1), scoring is **suspended** (`true`).
     - Otherwise reads `Pawn.DrivenVehicle`. If non-`None` and `GetAVehicle()` on `DrivenVehicle` is non-`None` (true
       for `Engine.Vehicle` and all its subclasses), scoring is **suspended** (`true`).
     - Otherwise scoring is **not suspended** (`false`).
  3. Notice that every non-`Vehicle` `Pawn` subclass (all 11 classes from section 1.1, including `WillowPawn`,
     `WillowPlayerPawn`, `WillowAIPawn`, etc.) with `DrivenVehicle == None` is **not suspended** (unless the controller
     is in state `Dead`).
- **Post-score pawn validity check (`checked_winner`):**
  - After scoring picks a candidate winner, the HUD dynamically casts `PlayerOwner.Pawn` to
    `WillowGame.WillowPlayerPawn`.
  - If the pawn IS a `WillowPlayerPawn` (or subclass), the HUD rejects the winner whenever `bDeleteMe`, `bIsInjured`, or
    `bIsDead` is set.
  - If the pawn is NOT a `WillowPlayerPawn` (for example, a plain `WillowPawn` or `WillowAIPawn`), the cast returns
    `None`, so this pawn check is **skipped** and execution proceeds directly to the line check.

### 2.3 Shrink-step split-screen test (`PlayerController.IsSplitscreenPlayer`)

- In the HUD pickup-targeting pass, pickup shrinking is **disabled** if any of the following holds:
  1. `HUD.WorldInfo == None`, or
  2. `WorldInfo.NetMode == NM_Client (3)`, or
  3. `PlayerOwner.IsSplitscreenPlayer(out SplitscreenPlayerIndex)` returns `true` **and** `SplitscreenPlayerIndex != 0`.
  (Equivalently: shrinking runs on the standalone/host world for single-player AND for split-screen player `0`, and is
  suppressed on clients and for secondary split-screen players whose split-screen index is nonzero.)
- **Exact behaviour of `PlayerController.IsSplitscreenPlayer(out SplitscreenPlayerIndex)`:**
  1. Initializes `SplitscreenPlayerIndex` to `PlayerController.NetPlayerIndex` (unsigned byte widened to `i32`).
  2. Reads `PlayerController.Player`. If `None`, returns `false`.
  3. If `Player` is an `Engine.LocalPlayer` (or subclass):
     - Reads the count of `Engine.GamePlayers` on the active engine instance.
     - If `GamePlayers.Length > 1`: sets `SplitscreenPlayerIndex` to the 0-based index of `Player` within
       `Engine.GamePlayers` (or `-1` if `Player` is not in the array) and returns `true`.
     - Otherwise (`GamePlayers.Length <= 1`, single local player): returns `false`.
  4. Otherwise, if `Player` is an `Engine.NetConnection` (or subclass):
     - If the connection's native child-connections list is non-empty, returns `true` (keeping `SplitscreenPlayerIndex`
       as `NetPlayerIndex`).
     - Otherwise, if `Player` is an `Engine.ChildConnection` (or subclass): if its native parent connection is
       non-`None`, sets `SplitscreenPlayerIndex` to `(0-based index in parent's Children list) + 1`; returns `true`.
     - Otherwise returns `false`.
  5. For any other `Engine.Player` subclass, returns `false`.

### 2.4 `WillowHUD.WPlayerOwner == None` when raising events

- Confirmed directly from the executable: when the HUD pass raises `SawPickupable` or `ClearSeenPickupable`, it
  dispatches `ProcessEvent` on `WillowHUD.WPlayerOwner` **without checking whether `WPlayerOwner` is `None`** (an
  unguarded null dereference in native). When neither event is raised on a tick, `WPlayerOwner == None` is harmless.

### 2.5 `ParityMode::Off` contract for Area 2

- **`WorldGlobals::prepare` (`GetGlobalsDefinition`):**
  - Inside `pickup_targeting`'s read-only planning phase, if `TheGlobalsDefinition` already holds a resident
    `WillowGame.GlobalsDefinition`, read it directly without loading or writing. Because the native first-load path
    loads packages/objects and mutates both `TheGlobalsDefinition` and `ChallengeDefinition` fields, a `None`
    `TheGlobalsDefinition` during `pickup_targeting`'s read-only pass remains a named `NotYet` (load/write required)
    unless a host pre-populates `TheGlobalsDefinition` via a `WillowGlobals.GetGlobalsDefinition()` native call first.
  - A standalone `WillowGlobals.GetGlobalsDefinition()` VM native (outside the read-only HUD plan) may implement the
    full section 2.1 first-load and challenge-numbering rule, returning `VmError::Script` if
    `DefaultGlobalsDefinitionName` fails to resolve to a `GlobalsDefinition` (matching native's unguarded null
    dereference) and marking any error raised after writing `TheGlobalsDefinition` `after_partial_writes`.
- **`suspended(owner, pawn)`:**
  - If `owner` is in state `Dead`, return `true`.
  - Otherwise, if `pawn`'s class chain reaches `Engine.Vehicle`, return `true`.
  - Otherwise, require `pawn` resident and read `Pawn.DrivenVehicle`: if non-`None` and its handle's class chain
    reaches `Engine.Vehicle` (no fields on `DrivenVehicle` are read, so residency on `DrivenVehicle` is not required),
    return `true`.
  - Otherwise, if `pawn`'s class chain reaches `Engine.Pawn`, return `false`. (Keep `NotRead` only if `pawn` is
    unloaded or does not reach `Engine.Pawn`.)
- **`checked_winner(hud, pawn, ...)`:**
  - Gate the `bDeleteMe` / `bIsInjured` / `bIsDead` check on `pawn`'s class chain reaching
    `WillowGame.WillowPlayerPawn`; for any other non-vehicle `Pawn` class, skip that check and proceed directly to the
    line check.
- **`shrink_step` (`SPLIT_SCREEN`):**
  - If `owner.Player == None`: shrinking enabled (`IsSplitscreenPlayer == false`), unchanged.
  - If `owner.Player` has a class chain reaching `Engine.LocalPlayer`: read the local-player list if the host/VM
    exposes `Engine.GamePlayers` (read-only): `GamePlayers.Length <= 1` or `owner.Player` at index `0` -> shrinking
    enabled; `GamePlayers.Length > 1` and `owner.Player` not at index `0` -> shrinking disabled. If no `GamePlayers`
    list is exposed by the host, retain `SPLIT_SCREEN` (`NotRead`) rather than guessing.
  - If `owner.Player` reaches `Engine.NetConnection` or `Engine.ChildConnection` (whose native `Children` / `Parent`
    pointers are not reflected UnrealScript properties), retain `NotRead` until a network layer exposes them.
  - For any other `Engine.Player` subclass (not `LocalPlayer` and not `NetConnection`), `IsSplitscreenPlayer` is
    `false` -> shrinking enabled.
- **`WPlayerOwner == None`:** keep the existing plan-time refusal when the tick would raise `SawPickupable` or
  `ClearSeenPickupable`, and allow `WPlayerOwner == None` when neither event fires.
- **`inventory_definition_of`:** add `Engine.Weapon` alongside `Engine.WillowInventory` returning `None`, completing
  all 15 `WillowInventory` classes.
- **`ParityMode::Reference`:** unchanged.

---

## 3. Area 3: `crates/ow-inventory/src/pickup_cost.rs`

### 3.1 `IPickupable` cost query (`CanAffordToPickUpPickupable` and `PayForPickupable`)

Both `WillowPlayerController.CanAffordToPickUpPickupable(Pickupable)` and
`WillowPlayerController.PayForPickupable(Pickupable)` first validate that the `IPickupable` interface argument has both
a non-`None` object and interface pointer, then call the `IPickupable` virtual cost query passing `(Controller.Pawn,
out CurrencyType, out CostAmount)`:

- **`Engine.DroppedPickup`:** returns **`false` unconditionally** (no cost; out parameters untouched).
- **`WillowGame.WillowPickup`:** checks `WillowPickup.bCostsToPickUp`:
  - If `true`: writes `CurrencyType = WillowPickup.CostsToPickUpType` (`WillowInventoryDefinition.ECurrencyType`) and
    `CostAmount = WillowPickup.CostsToPickUpAmount` (`i32`), and returns **`true`**.
  - If `false`: returns **`false`**.
- **9-UPK coverage:** because `Engine.DroppedPickup` and `WillowGame.WillowPickup` are the only two `IPickupable`
  implementers in the nine cooked code packages (section 1.3), this covers 100% of game pickupables.
- **No-cost / null outcomes:** if `Pickupable` is `None` or the cost query returns `false`,
  `CanAffordToPickUpPickupable` returns **`true`** and `PayForPickupable` does nothing.
- **Non-golden-key currencies (`CurrencyType != 3`):** both natives cast `Controller.PlayerReplicationInfo` to
  `WillowGame.WillowPlayerReplicationInfo`:
  - If `None` or not a `WillowPlayerReplicationInfo`: `CanAffordToPickUpPickupable` returns **`true`** and
    `PayForPickupable` does nothing.
  - Otherwise `CanAffordToPickUpPickupable` returns `CostAmount <= PRI.GetCurrencyOnHand(CurrencyType)`, and
    `PayForPickupable` calls `PRI.GetCurrencyOnHand(CurrencyType)` (discarding the result) followed by
    `PRI.AddCurrencyOnHand(CurrencyType, -CostAmount)`.

### 3.2 Golden-key currency (`CURRENCY_Reserved_A = 3`) in `CanAffordToPickUpPickupable` and `PayForPickupable`

- **Affordability (`CanAffordToPickUpPickupable`, `CurrencyType == 3`):** calls
  `WillowPlayerController.GetNumGoldenKeysAvailable()` and returns **`CostAmount <= available`**.
- **Exact behaviour of `WillowPlayerController.GetNumGoldenKeysAvailable()`:**
  1. Evaluates `Controller.IsLocalController()`:
     - If `WorldInfo.NetMode == NM_Standalone (0)`, returns **`true`** unconditionally (even if `Player == None`).
     - Otherwise (`WorldInfo.NetMode != 0`), delegates to `IsLocalPlayerController()`, which returns `true` iff
       `PlayerController.Player != None` and `Player` is an `Engine.LocalPlayer` (or subclass).
  2. **Non-local controller (`IsLocalController() == false`):** returns
     **`WillowPlayerController.RemoteNumGoldenKeysAvailable`** (`i32`, directly from the controller; no profile read).
  3. **Local controller (`IsLocalController() == true`):** calls `WillowPlayerController.GetAllAcquiredGoldenKeyData()`,
     then sums `NumKeys - NumKeysSpent` (each byte widened to unsigned 32-bit, accumulated as signed 32-bit) over every
     returned `WillowDownloadableContentManager.GoldenKeySource` entry (`0` when the list is empty).
- **Exact behaviour of `WillowPlayerController.GetAllAcquiredGoldenKeyData()`:**
  1. Dispatches `GetProfileSettings()` on the controller via `ProcessEvent`. In the cooked script,
     `GearboxPlayerController.GetProfileSettings()` returns `GearboxPlayerController.CachedProfileSettings`
     (`OnlineProfileSettings` / `WillowProfileSettings`).
  2. If `GetProfileSettings()` returns **`None`**, returns an **empty array** (so `GetNumGoldenKeysAvailable()` returns
     **`0`** with no error and no writes).
  3. If non-`None`, calls `OnlinePlayerStorage.GetProfileSettingValueBinary(WPS_GoldenKeysEarned, out Bytes)` with
     profile setting ID **`162`** (`WillowProfileSettings.WPS_GoldenKeysEarned`).
  4. If that call succeeds and `Bytes.Length > 0` and `Bytes.Length % 3 == 0`, unpacks each consecutive 3-byte triple as
     `(SourceId, NumKeys, NumKeysSpent)` into `GoldenKeySource` entries; otherwise returns an empty array.
- **Payment (`PayForPickupable`, `CurrencyType == 3`):**
  - If `CostAmount <= 0`: does nothing.
  - If `CostAmount > 0`: invokes `SpendGoldenKey()` on the controller via `ProcessEvent` exactly `CostAmount` times.
- **Summary of `WillowPlayerController.SpendGoldenKey()` and `WriteGoldenKeyListToProfile()`:**
  - `SpendGoldenKey()` calls `GetAllAcquiredGoldenKeyData()`, locates the first entry where `NumKeysSpent < NumKeys`,
    increments `NumKeysSpent` by `1`, calls `WriteGoldenKeyListToProfile(list)`, and when `GetNeedsProfileWrite()`
    returns `true` and `WorldInfo.IsMenuLevel()` is `false`, calls `SaveGame("")`. If no entry has `NumKeysSpent <
    NumKeys` (including an empty list when `CachedProfileSettings == None`), `SpendGoldenKey()` is an exact no-op.
  - `WriteGoldenKeyListToProfile(list)` repacks each entry into 3 bytes (collapsing `SourceId == 0` entries to
    `(0, NumKeys - NumKeysSpent, 0)`), writes setting `162` (`WPS_GoldenKeysEarned`) via
    `OnlinePlayerStorage.SetProfileSettingValueBinary` on `GetProfileSettings()`, and if that succeeds: calls
    `SetNeedsProfileWrite(true)`, calls `ServerSetRemoteGoldenKeyData(earned, available)` when `Role < ROLE_Authority
    (3)`, and updates the HUD's currency display for currency `3` if `IsLocalPlayerController()`.

### 3.3 `ParityMode::Off` contract for Area 3

- **Load-free / write-free `CanAffordToPickUpPickupable`:**
  - **`cost_of`:** for exact class `Engine.DroppedPickup`, return no cost (`None`); for `WillowGame.WillowPickup` and
    its subclasses, read `bCostsToPickUp`, `CostsToPickUpType`, `CostsToPickUpAmount` as today (confirming the formerly
    "by fit" rule); for any hypothetical synthetic `IPickupable` outside `Engine.DroppedPickup`, retain `COST_QUERY`
    (`NotRead`).
  - **Golden-key branch (`CurrencyType == 3`):**
    - Determine whether the controller is local: read `WorldInfo` (refuse write-free with `NotRead` if unloaded; if
      `None`, return `VmError::Script` because native dereferences `WorldInfo` in `IsLocalController`). When
      `WorldInfo.NetMode == 0` (`NM_Standalone`), the controller is local; otherwise it is local iff
      `PlayerController.Player` is non-`None` and its handle's class chain reaches `Engine.LocalPlayer` (no fields on
      `Player` are read, so residency on `Player` is not required).
    - When non-local: read `WillowPlayerController.RemoteNumGoldenKeysAvailable` (`i32`) and return
      `cost_amount <= available`.
    - When local: resolve `GetProfileSettings` on the controller (read-only when it resolves to
      `GearboxPlayerController.GetProfileSettings`, reading `GearboxPlayerController.CachedProfileSettings`; refuse
      write-free with `NotRead` on a script override).
      - When `CachedProfileSettings == None`: available keys is `0`, returning `cost_amount <= 0` (clean native answer
        with zero Hub rulings needed).
      - When `CachedProfileSettings != None`: retain `GOLDEN_KEY_COUNT` (`NotRead`) until `OnlinePlayerStorage` binary
        profile setting `162` (`WPS_GoldenKeysEarned`) is ported.
- **`PayForPickupable`:**
  - Uses the same `cost_of` rule (`Engine.DroppedPickup` -> no-op; `WillowPickup` -> read cost fields).
  - For `CurrencyType == 3`: when `CostAmount <= 0`, exact no-op; when `CostAmount > 0`, preflight `SpendGoldenKey`
    method lookup before invoking it `CostAmount` times, marking any error or refusal raised after a prior iteration
    mutated state `after_partial_writes` (note: `SpendGoldenKey` itself is a no-op when `CachedProfileSettings == None`
    and can be bound separately using section 3.2).
- **`ParityMode::Reference`:** unchanged.

---

## 4. Synthetic test oracle checklist (for implementers)

Use synthetic fixtures only (`AGENTS.md` rule 9):

1. **`GetInventoryPawn` and `GetPawnInventoryManager`:**
   - On-foot pawns (`WillowPlayerPawn`, `WillowPawn`, `WillowAIPawn`, `Engine.Pawn`) return `Pawn` /
     `Cast<WillowInventoryManager>(Pawn.InvManager)` (returning `None` when `InvManager` is a base `InventoryManager`
     not deriving from `WillowInventoryManager`).
   - Vehicle pawns (`Engine.Vehicle`, `WillowVehicle`, `WillowWeaponPawn`, `WillowVehicle_WheeledVehicle`) return
     `Vehicle.Driver` / `Cast<WillowInventoryManager>(Vehicle.Driver.InvManager)`, and `None` when `Driver == None`.
2. **`DroppedPickup` vs `WillowPickup`:**
   - `DroppedPickup.Pickupable_IsEnabled()` returns `true` unconditionally; `WillowPickup.Pickupable_IsEnabled()`
     returns `bPickupable`.
   - `DroppedPickup.GetPickupableInventoryDefinition()` with `Inventory == None` returns `None`; with
     `Inventory = Engine.Weapon` or `Engine.WillowInventory` returns `None`; with `WillowWeapon` / `WillowItem` returns
     the definition.
   - `TouchPickupTrace` accepts a synthetic `WillowPickup` subclass whose method resolves to the native declaration.
3. **HUD pickup targeting (`pickup_targeting.rs`):**
   - `suspended()` returns `true` when `Controller.Pawn` is a `Vehicle` subclass (`WillowVehicle`, `WillowWeaponPawn`)
     or when a non-vehicle pawn has a `Vehicle` in `DrivenVehicle`, and returns `false` for non-vehicle `Pawn`
     subclasses (`WillowPawn`, `WillowAIPawn`, `WillowPlayerPawn`) with `DrivenVehicle == None` and state not `Dead`.
   - `checked_winner()` rejects an injured/dead `WillowPlayerPawn` but does NOT reject a non-`WillowPlayerPawn`
     (such as `WillowPawn` or `WillowAIPawn`).
   - `shrink_step` with `LocalPlayer` and `GamePlayers.Length == 1` (or `GamePlayers.Length == 2` at index `0`) keeps
     shrinking enabled; at index `1` disables shrinking; with a non-`LocalPlayer`, non-`NetConnection` `Engine.Player`
     keeps shrinking enabled.
   - `WillowGlobals.GetGlobalsDefinition()` first-load challenge numbering skips index `20` (-> `21`), skips
     `"Fyrestone_FindChest"` when `DlcExpansion == None` (but numbers it when `DlcExpansion != None`), stops once the
     level-object counter exceeds `127`, and independently numbers `ECT_DesignerTriggered` entries from `0`.
4. **Pickup cost & golden keys (`pickup_cost.rs`):**
   - Plain `Engine.DroppedPickup`: `CanAffordToPickUpPickupable` returns `true` and `PayForPickupable` is a no-op.
   - `WillowPickup` with `bCostsToPickUp = true`, `CostsToPickUpType = 3`, `CostsToPickUpAmount = 1`:
     - Local standalone controller (`NetMode == 0`) with `CachedProfileSettings == None`: `CanAfford` returns `false`
       for amount `1` and `true` for amount `0`.
     - Non-local controller (`NetMode != 0`, `Player == None`) with `RemoteNumGoldenKeysAvailable = 2`: `CanAfford`
       returns `true` for amount `2` and `false` for amount `3`.
     - `PayForPickupable` with `CostsToPickUpAmount <= 0` is a no-op without calling `SpendGoldenKey`.

---

## 5. Live `bl-sdk` confirmation checklist (RTSE way)

No live session was run for this note. To promote these rules from `UNVERIFIED` to verified in a future `bl-sdk` session:

1. **Vehicles:** board a Catch-a-Ride vehicle (`WillowVehicle_WheeledVehicle` driver seat and `WillowWeaponPawn` gunner
   seat) and read `GetInventoryPawn()`, `GetPawnInventoryManager()`, and `IsUsingVehicle(true)` from the player
   controller, confirming both return the driver pawn / its `WillowInventoryManager` and suspend HUD pickup targeting.
2. **Pickupable base vs `WillowPickup`:** spawn or inspect a `WillowPickup` with `Inventory == None` and call
   `GetPickupableInventoryDefinition()`, confirming it returns `None`; test `bCostsToPickUp = true` with
   `CostsToPickUpType = 3` and `CostsToPickUpAmount = 1` via `CanAffordToPickUpPickupable()`, confirming it compares
   against `GetNumGoldenKeysAvailable()`.
3. **Challenge numbering:** inspect `GlobalsDefinition.ChallengeList.PlayerChallenges` in a live session to confirm
   `LevelChallengeObjectGroupIdx` skips `20`, skips base-game `Fyrestone_FindChest`, and numbers `ECT_DesignerTriggered`
   entries sequentially in `LevelChallengeOneOffIdx`.
4. **Split-screen shrinking:** verify `IsSplitscreenPlayer` returns `false` in single-player standalone play even with a
   non-`None` `LocalPlayer` in `PlayerController.Player`.
