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
`research/script_disasm.py` and `tools/ghidra/class_layout.py`. Written in our own words
as observable behaviour only: no decompiler listings, executable addresses, struct byte offsets, storage widths, vtable
indices, or call skeletons are reproduced here. **Every rule here is UNVERIFIED in the running game** until the live
checks in section 5 confirm it.

**Clean room.** This lane writes documentation only and touches no runtime code. A fresh implementation lane implements
from this note alone.

## Scope summary

| Area | Natives / checks covered | `NotRead` gaps closed | Confidence | Status |
|---|---|---|---|---|
| 1 (`pickup.rs`) | `WillowPlayerController.GetInventoryPawn`, `WillowPlayerController.GetPawnInventoryManager`, `DroppedPickup.TouchPickupTrace`, `DroppedPickup`/`WillowPickup.Pickupable_IsEnabled`, `DroppedPickup.GetPickupableInventoryDefinition`, `Weapon.GetInventoryDefinition` | Vehicle/driver resolution across all 21 `Pawn` subclasses; `INVENTORY_MANAGER_OTHER`; `TOUCH_TRACE_OF`; `PICKUPABLE_OTHER` (all `IPickupable` classes); `NO_INVENTORY` and native `GetInventoryDefinition` dispatch on `GetPickupableInventoryDefinition`; 15/15 `WillowInventory` subclass coverage | high | UNVERIFIED |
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
  - **Inputs:** receiver controller (`Controller.Pawn`, and `Vehicle.Driver` when `Controller.Pawn` derives from
    `Engine.Vehicle`).
  - **Observable results:** returns `None` when `Controller.Pawn == None`; returns `Vehicle.Driver` (which may be
    `None`) when `Controller.Pawn` is an `Engine.Vehicle` subclass; otherwise returns `Controller.Pawn` unchanged.
  - **Side effects:** none (strictly read-only and load-free).
- **`WillowPlayerController.GetPawnInventoryManager()`** (resolves `INVENTORY_MANAGER_OTHER`):
  - **Inputs:** receiver controller (`Controller.Pawn`, `Vehicle.Driver` if vehicle, and the resolved pawn's
    `InvManager`).
  - **Observable results:** resolves the inventory pawn via the same `Controller.Pawn` / `Vehicle.Driver` rule; returns
    `None` if the resolved pawn is `None` or its `InvManager` does not derive from
    `WillowGame.WillowInventoryManager`; otherwise returns `InvManager`.
  - **Side effects:** none (strictly read-only and load-free).

### 1.2 `DroppedPickup.TouchPickupTrace(StartLoc, EndLoc)`

- **9-UPK class census:** across all nine cooked code packages, `Engine.DroppedPickup` has exactly **one** subclass:
  `WillowGame.WillowPickup`.
- Both `Engine.DroppedPickup` and `WillowGame.WillowPickup` bind the exact same native virtual body for
  `TouchPickupTrace`. No other native subclass exists in the cooked packages; any synthetic subclass that does not
  override `TouchPickupTrace` in script inherits `DroppedPickup`'s virtual unchanged.

### 1.3 `IPickupable` class census and `Pickupable_IsEnabled()`

- **9-UPK interface census:** scanning every class export across all nine cooked code packages confirms that
  `Engine.DroppedPickup` (and its sole subclass `WillowGame.WillowPickup`) are the **only two classes implementing
  `Engine.IPickupable`**. No script-only implementers exist.
- **`Engine.DroppedPickup.Pickupable_IsEnabled()`:** returns **`true` unconditionally**.
- **`WillowGame.WillowPickup.Pickupable_IsEnabled()`:** returns **`WillowPickup.bPickupable`** (confirming the
  existing `pickup.rs` rule directly).
- Writes and loads nothing.

### 1.4 `DroppedPickup.GetPickupableInventoryDefinition()` and `Engine.Weapon.GetInventoryDefinition()`

- **Shared `IPickupable` behavioral contract (`Engine.DroppedPickup` and `WillowGame.WillowPickup`):**
  - **Inputs:** receiver pickup (`DroppedPickup.Inventory`, declared as `Engine.WillowInventory`).
  - **Observable results:** returns **`None` cleanly** when `Inventory == None` (resolves `NO_INVENTORY`); when
    `Inventory != None`, invokes `WillowInventory`'s native `GetInventoryDefinition()` implementation directly (script
    overrides are not consulted, and the 9-UPK census confirms zero script overrides of `GetInventoryDefinition` exist
    across all nine code packages anyway).
  - **Side effects:** none (strictly read-only and load-free).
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

- **Inputs:** `GearboxGlobals.TheGlobalsDefinition`, `WillowGlobals.DefaultGlobalsDefinitionName`, and the resolved
  `GlobalsDefinition.ChallengeList.PlayerChallenges` array (`ChallengeType`, `DlcExpansion`, object name).
- **Observable results:**
  - **Cached fast path:** when `GearboxGlobals.TheGlobalsDefinition` already holds a `WillowGame.GlobalsDefinition` (or
    subclass), returns it immediately with zero loads and zero writes.
  - **First-load path** (when `TheGlobalsDefinition` is `None` or not a `GlobalsDefinition`): resolves and loads the
    `WillowGame.GlobalsDefinition` named by `DefaultGlobalsDefinitionName` (in-memory lookup, object load, package load
    + retry; empty name yields `None`), stores the dynamic cast into `GearboxGlobals.TheGlobalsDefinition`, and returns
    it. If resolution yields `None`, the subsequent `ChallengeList` read is an unguarded null dereference natively.
- **Side effects and observable ordering constraints (challenge numbering on first load):**
  - When `GlobalsDefinition.ChallengeList` is non-`None`, iterates `PlayerChallenges` in index order (skipping `None`
    entries) with two zero-initialized counters:
    - For `ChallengeType == ECT_LevelObject (1)`: advances the counter from `20` to `21` (skipping index `20`); skips
      numbering without writing or incrementing when `DlcExpansion == None` and the challenge's object name matches
      `"Fyrestone_FindChest"` (case-insensitive); otherwise writes the low byte of the counter to
      `LevelChallengeObjectGroupIdx` and increments by `1`, halting the entire numbering pass immediately once the
      incremented counter exceeds `127`.
    - For `ChallengeType == ECT_DesignerTriggered (2)`: writes the one-off counter (`i32`) to
      `LevelChallengeOneOffIdx` and increments by `1`.
    - All other `ChallengeType` values (such as `ECT_Stat (0)`) are ignored.

### 2.2 Pickup-targeting suspend query and post-score pawn check (open question 1 of `NATIVE_PICKUP_TARGETING.md`)

- **Suspend query** (evaluated at the start of the HUD pickup-targeting pass when `PlayerOwner.Pawn != None`):
  - **Inputs:** `PlayerOwner` active state chain, `PlayerOwner.Pawn`, and `Pawn.DrivenVehicle`.
  - **Observable results:** scoring is **suspended (`true`)** if and only if:
    - `PlayerOwner`'s active state chain contains a state named `Dead` (case-insensitive); OR
    - `PlayerOwner.Pawn` derives from `Engine.Vehicle` (`GetAVehicle()` non-`None`); OR
    - `Pawn.DrivenVehicle` is non-`None` and derives from `Engine.Vehicle`.
    Every non-`Vehicle` `Pawn` subclass (all 11 classes from section 1.1) with `DrivenVehicle == None` and controller
    not in state `Dead` is **not suspended (`false`)**.
  - **Side effects:** read-only.
- **Post-score pawn validity check (`checked_winner`):**
  - After scoring picks a candidate winner, dynamically casts `PlayerOwner.Pawn` to `WillowGame.WillowPlayerPawn`.
  - If the pawn IS a `WillowPlayerPawn` (or subclass), rejects the winner whenever `bDeleteMe`, `bIsInjured`, or
    `bIsDead` is set.
  - If the pawn is NOT a `WillowPlayerPawn` (for example, a plain `WillowPawn` or `WillowAIPawn`), skips this check and
    proceeds directly to the line check.

### 2.3 Shrink-step split-screen test (`PlayerController.IsSplitscreenPlayer`)

- **Shrink-step gate:** in the HUD pickup-targeting pass, pickup shrinking is **disabled** if and only if
  `HUD.WorldInfo == None`, `WorldInfo.NetMode == NM_Client (3)`, or
  `PlayerOwner.IsSplitscreenPlayer(out SplitscreenPlayerIndex)` returns `true` with `SplitscreenPlayerIndex != 0`
  (equivalently: shrinking runs on standalone/host worlds for single-player AND split-screen player `0`, and is
  suppressed on clients and secondary split-screen players).
- **`PlayerController.IsSplitscreenPlayer(out SplitscreenPlayerIndex)` behavioral contract:**
  - **Inputs:** receiver `PlayerController` (`NetPlayerIndex`, `Player`), `Engine.GamePlayers`, and connection
    parent/child links.
  - **Observable results:** initializes `SplitscreenPlayerIndex` to `NetPlayerIndex` (unsigned byte widened to `i32`).
    - When `Player == None`: returns `false`.
    - When `Player` derives from `Engine.LocalPlayer`: returns `true` iff `Engine.GamePlayers.Length > 1` (setting
      `SplitscreenPlayerIndex` to the 0-based index of `Player` in `GamePlayers`, or `-1` if absent); otherwise returns
      `false`.
    - When `Player` derives from `Engine.NetConnection`: returns `true` (keeping `NetPlayerIndex`) if its child
      connections list is non-empty; else if `Player` derives from `Engine.ChildConnection`, returns `true` (setting
      `SplitscreenPlayerIndex` to `(0-based index in parent's Children list) + 1` when its parent connection is
      non-`None`); otherwise returns `false`.
    - For any other `Engine.Player` subclass: returns `false`.
  - **Side effects:** writes only the `out SplitscreenPlayerIndex` parameter.

### 2.4 `WillowHUD.WPlayerOwner == None` when raising events

- Confirmed directly from the executable: when the HUD pass raises `SawPickupable` or `ClearSeenPickupable`, it
  dispatches the event on `WillowHUD.WPlayerOwner` **without checking whether `WPlayerOwner` is `None`** (an
  unguarded null dereference natively). When neither event is raised on a tick, `WPlayerOwner == None` is harmless.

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

- **Affordability (`CanAffordToPickUpPickupable`, `CurrencyType == 3`):**
  - **Inputs:** receiver `WillowPlayerController` (`WorldInfo.NetMode`, `Player`, `RemoteNumGoldenKeysAvailable`,
    `GetProfileSettings()` -> `CachedProfileSettings`, profile binary setting `162`
    `WillowProfileSettings.WPS_GoldenKeysEarned`), `CostAmount`.
  - **Observable results:** returns `CostAmount <= GetNumGoldenKeysAvailable()`.
    - Locality (`Controller.IsLocalController()`): `true` unconditionally when `WorldInfo.NetMode == NM_Standalone (0)`
      (even when `Player == None`); otherwise `true` iff `Player != None` and `Player` derives from `Engine.LocalPlayer`.
    - **Non-local controller:** `GetNumGoldenKeysAvailable()` returns
      **`WillowPlayerController.RemoteNumGoldenKeysAvailable`** (`i32`) without reading profile settings.
    - **Local controller:** `GetNumGoldenKeysAvailable()` calls `GetAllAcquiredGoldenKeyData()` and sums
      `NumKeys - NumKeysSpent` (each byte widened to unsigned 32-bit, accumulated as signed 32-bit; `0` when empty).
      `GetAllAcquiredGoldenKeyData()` dispatches `GetProfileSettings()` (which in cooked script returns
      `GearboxPlayerController.CachedProfileSettings`): if `None`, returns an empty list (`0` keys, no error, no writes);
      if non-`None`, reads binary profile setting **`162`** (`WPS_GoldenKeysEarned`) and unpacks consecutive 3-byte
      triples `(SourceId, NumKeys, NumKeysSpent)` when `Bytes.Length > 0` and `Bytes.Length % 3 == 0` (else empty).
  - **Side effects:** read-only (unless a script override of `GetProfileSettings()` mutates state).
- **Payment (`PayForPickupable`, `CurrencyType == 3`):**
  - **Observable results & side effects:** no-op when `CostAmount <= 0`; when `CostAmount > 0`, dispatches
    `SpendGoldenKey()` on the controller exactly `CostAmount` times.
  - **`SpendGoldenKey()` / `WriteGoldenKeyListToProfile()` contract:** `SpendGoldenKey()` reads
    `GetAllAcquiredGoldenKeyData()`, increments `NumKeysSpent` on the first entry with `NumKeysSpent < NumKeys` (exact
    no-op when none exists, including when `CachedProfileSettings == None`), writes the repacked 3-byte triples
    (collapsing `SourceId == 0` entries to `(0, NumKeys - NumKeysSpent, 0)`) to setting `162` on
    `GetProfileSettings()`, and on write success marks `SetNeedsProfileWrite(true)`, calls
    `ServerSetRemoteGoldenKeyData(earned, available)` when `Role < ROLE_Authority (3)`, updates the HUD currency `3`
    display if `IsLocalPlayerController()`, and calls `SaveGame("")` when `GetNeedsProfileWrite()` is `true` and
    `WorldInfo.IsMenuLevel()` is `false`.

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
     `Pawn.InvManager` dynamically cast to `WillowInventoryManager` (returning `None` when `InvManager` is a base
     `InventoryManager` not deriving from `WillowInventoryManager`).
   - Vehicle pawns (`Engine.Vehicle`, `WillowVehicle`, `WillowWeaponPawn`, `WillowVehicle_WheeledVehicle`) return
     `Vehicle.Driver` / `Vehicle.Driver.InvManager` dynamically cast to `WillowInventoryManager`, and `None` when
     `Driver == None`.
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
