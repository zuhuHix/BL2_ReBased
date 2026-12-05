# Native mission interactive, vendor, attribute-resolver, and AI target-iterator gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-MISSION-VENDORS-AND-ATTR-RESOLVER-GAPS` (decision `2026-12-05-113`).
Written in our own words from read-only headless inspection of `Borderlands2.exe` with Ghidra 12.1.4 (raw outputs kept
outside the repository under ignored `local/analysis/`) combined with cooked-package class censuses and UnrealScript
disassembly (`research/script_disasm.py`) against the installed base packages. No decompiler output, disassembly
listing, memory address, byte offset, or game-derived payload is reproduced here.

**Every binary-derived rule in this record is `UNVERIFIED` in the running game** unless a line cites a live capture.
This record is the clean-room hand-off for a follow-up Off implementer lane to close all 13 remaining literal
`NotRead` stops across five files on `origin/main` (`67c36a1af`). No production Rust code changed in this lane.

## 1. Complete 13-site gap matrix (`origin/main` `67c36a1af`)

| File and line | Current stop on `67c36a1af` | Native / script finding | Recommended Off replacement | Confidence | Status |
|---|---|---|---|---|---|
| `crates/ow-mission/src/interactive.rs:256` | `golden_key_count` in `CanAffordToUseUsableObject` | Calls `WillowPlayerController.GetNumGoldenKeysAvailable`: locally sums `acquired - spent` across 3-byte profile records from `GetAllAcquiredGoldenKeyData`; remotely returns `RemoteNumGoldenKeysAvailable` (section 2.1) | Query controller's `GetNumGoldenKeysAvailable` (0 when no profile records exist) and test `cost.amount <= available` | high | UNVERIFIED |
| `crates/ow-mission/src/interactive.rs:329` | `query_cost` for `IUsable` classes outside `WillowInteractiveObject`, `WillowAIPawn`, `WillowPawn` | Exhaustive 28-class census across all 6 core packages finds exactly 5 `IUsable` class trees (`WillowPawn`, `WillowInteractiveObject`, `InteractionProxy`, `WillowTrigger`, `WillowVehicle`) and 5 distinct cost-query implementations (section 2.2) | Add branches for `InteractionProxy` (primary + secondary fields), `WillowTrigger` (primary only), and `WillowVehicle` (primary only); return no-cost for other classes | high | UNVERIFIED |
| `crates/ow-mission/src/interactive.rs:395` | `PayForUsedObject` when controller has no `WillowPlayerReplicationInfo` | Casts `PlayerReplicationInfo` to `WillowPlayerReplicationInfo`; when null or wrong class, silently returns without side effects (section 2.3) | Return `Ok(Value::None)` (silent no-op) when `replication_info` is `None` | high | UNVERIFIED |
| `crates/ow-mission/src/interactive.rs:415` | `WillowInteractiveObject.IsComponentUsable` | Single native implementation shared by `WillowInteractiveObject` and all 12 subclasses; linearly scans the object's `InstanceState` component list by component identity and returns `bIsUsable` (primary) or `bIsSecondaryUsable` (secondary), else `false` (section 2.4) | Implement identical component-table scan shared with `WillowAIPawn.IsComponentUsable` | high | UNVERIFIED |
| `crates/ow-mission/src/vendors.rs:457` | `WillowVendingMachine.GenerateInventory` | Two-phase attachment roll (`InventoryConfigurationName` into up to 30 slots, then `FeaturedItemConfigurationName` with temporary truncated `FeaturedItemGameStage` and `FeaturedItemAwesomeLevel`), no deduplication, completed-`MissionItemDefinition` filter, overflow destroyed (section 3.1) | Implement the exact two-phase attachment roll with 30-slot cap, featured-stage override, mission-item filter, and overflow discard | high | UNVERIFIED |
| `crates/ow-mission/src/vendors.rs:537` | `sell_price` (what a shop pays when the player sells) | Full script + native chain (`PlayerSellItem` -> `PlayerSoldItem` -> `AddCurrencyOnHand`) pays exact `Inv.GetMonetaryValue() * Quantity` (`WillowInventory.MonetaryValue` field) with zero markup, level factor, or vendor discount; buy-back also uses raw `MonetaryValue` (section 3.2) | Return `Ok(monetary_value)` (times quantity for stacked sales) with no level multiplier | high | UNVERIFIED |
| `crates/ow-mission/src/vendors.rs:553` | `reset_countdown` (shop timer tick and machine reset) | Authority `WillowGameInfo` tick subtracts `ShopTimerRate * DeltaSeconds`, resends truncated seconds to `WillowGameReplicationInfo` every 10 scaled seconds, defers reset at `<= 0` while any `WillowPlayerController.bIsShopping` is true, else notifies controllers, calls `IShop.ResetInventory()` on active shops, and reloads `MinutesBetweenShopResets * 60` (section 3.3) | Decrement by `shop_timer_rate * dt`, clamp to `0.0` while shopping, reload `minutes * 60.0` when reset fires | high | UNVERIFIED |
| `crates/ow-attr/src/value_resolvers/currency.rs:43` | `refused(...)` helper in `CurrencyAttributeValueResolver` | Only reachable in `ParityMode::Reference` (C++ stand-in validation error); `ParityMode::Off` never calls it and binary confirms the native cast target is `WillowPlayerReplicationInfo` (section 4.1) | Reclassify Reference-only `refused` from `NotRead` to `AttrError::BadData` or `NotPorted`; keep Off `GetValue` unchanged (now high confidence) | high | UNVERIFIED |
| `crates/ow-attr/src/value_resolvers/currency.rs:146` | `CurrencyAttributeValueResolver` add, remove, and set-base | **Corrects `NATIVE_ATTR_RESOLVERS.md`:** `AddAttributeModifier` and `SetAttributeBaseValue` are **not** no-ops; both cast context to `WillowPlayerReplicationInfo` and call `SetCurrencyOnHand` (scale/add truncating to `i32` for add; truncating `value` for set-base); only `RemoveAttributeModifier` is a constant-false no-op (section 4.2) | Replace `NotRead` with direct `SetCurrencyOnHand` mutation for add and set-base and `false` no-op for remove | high | UNVERIFIED |
| `crates/ow-attr/src/value_resolvers/random.rs:99` | `RandomAttributeValueResolver` integer `span > 512` precision | Raw x86 SSE instructions prove the integer draw evaluates `((r as f32) * (1.0f32 / 32768.0f32)) * (span as f32)` in **single-precision `f32`** before truncating toward zero to `i32`, adding `first`, and converting to `f32` (section 5.1) | Remove the `span > 512` stop and evaluate the integer pick in single-precision `f32` for all positive spans | high | UNVERIFIED |
| `crates/ow-attr/src/value_resolvers/random.rs:217` | `RandomAttributeValueResolver` add, remove, and set-base | All three write operations point to the shared constant-false no-op stub (confirmed identically on `AmmoDropWeightAttributeValueResolver` and `ConstraintAttributeValueResolver`) (section 5.2) | Return read-only / unsupported (`Ok(None)`) in Off mode, answering `false` with no state mutation | high | UNVERIFIED |
| `crates/ow-ai/src/awareness/iterators.rs:173` | `TargetIteratorPrioritizeNearbyTarget` when `MaxDistance <= 0.0` | No guard for `MaxDistance <= 0.0`; evaluates `v = 1.0 - Distance / MaxDistance` in `f32` and clamps via ordered SSE branches (`if 0.0 > v { 0.0 } else if 1.0 > v { v } else { 1.0 }`), which maps `0.0 / 0.0` (`NaN`) to `1.0`, positive/`0.0` (`-inf`) to `0.0`, and negative `MaxDistance` (non-negative `Distance`) to `1.0` (section 6.1) | Remove the `<= 0.0` stop and apply the exact ordered-branch `f32` clamp (do not use `f32::clamp`, which preserves `NaN`) | high | UNVERIFIED |
| `crates/ow-ai/src/awareness/iterators.rs:191` | `WillowTI_PrioritizeIdle` when `MaxAICurrentlyTargeting` is absent or `<= 0` | `MaxAICurrentlyTargeting` is a native `i32` (default 0) with no `<= 0` guard; targets that are neither `WillowPawn` nor `WillowInteractiveObject` immediately set `OnePriority = 1.0`; otherwise signed `count - 1` (if current target) feeds the exact same ordered-branch `f32` clamp of `1.0 - (count as f32) / (max as f32)` (section 6.2) | Remove the stop, default absent max to `0`, return `1.0` for non-pawn/non-interactive targets, subtract 1 signed for current target, and apply the ordered-branch `f32` clamp | high | UNVERIFIED |

---

## 2. Interactive use costs, golden keys, and `IsComponentUsable` (`crates/ow-mission/src/interactive.rs`)

### 2.1 Golden-key count in `CanAffordToUseUsableObject` (`interactive.rs:256`)

When `WillowPlayerController.CanAffordToUseUsableObject(UsedObject, UsabilityType)` receives a non-free cost whose
currency type is `3` (golden keys), it invokes the controller's `GetNumGoldenKeysAvailable()` native virtual and returns
`cost_amount <= available`.

- **Local vs. remote branch (`GetNumGoldenKeysAvailable`):**
  - First checks whether the controller is treated as local: in standalone net mode (`NM_Standalone`, byte 0) this check
    always answers true; in networked modes it delegates to the controller's local-player check.
  - When **not local** (a remote client represented on the server), returns the controller's integer field
    `RemoteNumGoldenKeysAvailable`.
  - When **local**, calls `GetAllAcquiredGoldenKeyData` to decode the player profile's golden-key binary setting (profile
    setting ID 162). Each record in that binary payload is 3 bytes in order: `(source_id, num_acquired, num_spent)` as
    unsigned bytes. If no profile is available, the setting read fails, or the byte length is not a positive multiple of
    3, the record list is empty and the sum is `0`.
  - Sums `((record.num_acquired as i32) - (record.num_spent as i32))` across all records in order and returns the integer
    sum (no per-record clamp to zero and no total clamp).
- **Related golden-key natives on `WillowPlayerController` (confirmed in the same inspection):**
  - `GetNumGoldenKeysAcquired`: returns `RemoteNumGoldenKeysEarned` when non-local; locally sums `record.num_acquired`
    across `GetAllAcquiredGoldenKeyData`.
  - `GetNextUnspentGoldenKey`: returns the first record from `GetAllAcquiredGoldenKeyData` where
    `record.num_spent < record.num_acquired`, or a zeroed record if none exists.
  - `SpendGoldenKey`: scans `GetAllAcquiredGoldenKeyData` in order, increments `record.num_spent` by 1 on the first
    record with `record.num_spent < record.num_acquired`, writes the updated list back via `WriteGoldenKeyListToProfile`
    (re-packing 3 bytes per record), and triggers profile persistence notification. Does nothing if no unspent key
    exists.
  - `AddGoldenKeysFromSource(source, count)`: returns false immediately if the controller's profile check refuses;
    otherwise clamps `count` to `0..=255`. When `source == 0` (repeatable/SHiFT source), refuses (returns false) if
    `GetNumGoldenKeysAvailable() + count > 255`, then adds `count` to the existing source-0 record's `num_acquired`. For
    non-zero sources, updates an existing record's `num_acquired` to `count` only if `count > record.num_acquired`
    (otherwise leaves the profile unchanged and still returns true). If no record exists for `source`, appends a new
    record `(source, count, 0)` and writes the profile.

### 2.2 Exhaustive `IUsable` cost-query census (`interactive.rs:329`)

Across all six installed core packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`,
`IpDrv.upk`, `WillowGame.upk`), exactly **five** root classes declare the `IUsable` interface,
spanning **28** classes in total. Inspecting the `IUsable` cost-query native virtual across all 28 classes yields
exactly **five** distinct implementations (with `WillowVehicle_Turret` verified as a pure script subclass of
`WillowVehicle` with no native overrides):

| Root class and subclasses (28 total) | Primary (`UT_Primary`, 0) cost rule | Secondary (`UT_Secondary`, 1) cost rule | Other `EUsabilityType` values |
|---|---|---|---|
| `WillowInteractiveObject` and all 12 subclasses (`WillowVendingMachineBase`, `WillowVendingMachine`, `WillowVendingMachineBlackMarket`, `TravelStation`, `FastTravelStation`, `LevelTravelStation`, `ResurrectTravelStation`, `VehicleSpawnStationPlatform`, `VehicleSpawnStationTerminal`, `WillowElevatorButton`, `WillowInteractiveSwitch`, `WillowPropObject`) | Costs when `bCostsToUse[0] != 0`, reporting `CostsToUseType[0]` and `CostsToUseAmount[0]` | Costs when `bCostsToUse[1] != 0`, reporting `CostsToUseType[1]` and `CostsToUseAmount[1]` | Indexes arrays directly by byte (callers only pass 0 or 1) |
| `WillowAIPawn` and its 2 subclasses (`WillowAICranePawn`, `DeployableTurretActor`) | Costs when `bCostsToUse[0] != 0`, reporting `CostsToUseType[0]` and `CostsToUseAmount[0]` | Costs when `bCostsToUse[1] != 0`, reporting `CostsToUseType[1]` and `CostsToUseAmount[1]` | Indexes arrays directly by byte (callers only pass 0 or 1) |
| `WillowPawn` and `WillowPlayerPawn` | Always false (no cost) | Always false (no cost) | Always false |
| `InteractionProxy` and `PawnInteractionProxy` | Costs when `bCostsToUse` is true, reporting `CostsToUseType` and `CostsToUseAmount` | Costs when `bCostsToSecondaryUse` is true, reporting `CostsToSecondaryUseType` and `CostsToSecondaryUseAmount` | Always false |
| `WillowTrigger` and `WillowWaypoint` | Costs when `bCostsToUse` is true, reporting `CostsToUseType` and `CostsToUseAmount` | Always false (no secondary cost) | Always false |
| `WillowVehicle` and all 5 subclasses (`WillowVehicle_ChopperVehicle`, `WillowVehicle_FlyingVehicle`, `WillowVehicle_Tank`, `WillowVehicle_WheeledVehicle`, `WillowVehicle_Turret`) | Costs when `bCostsToUse` is true, reporting `CostsToUseType` and `CostsToUseAmount` | Always false (no secondary cost) | Always false |

None of the 28 classes consults the `User` pawn argument inside the cost-query method. This closes the open item in
`NATIVE_CONTROLLER_HELPERS.md` ("the IUsable method for implementers other than the two classes above").

### 2.3 `PayForUsedObject` without `WillowPlayerReplicationInfo` (`interactive.rs:395`)

In `WillowPlayerController.PayForUsedObject(UsedObject, UsabilityType)`:

- If `UsedObject` is null (either the object or interface half) or the cost query returns false, returns immediately.
- If the reported currency type is `3` (golden keys), and `cost_amount > 0`, fires script event `SpendGoldenKey()` on
  the controller `cost_amount` times (and does nothing when `cost_amount <= 0`).
- For every other currency type, casts `Controller.PlayerReplicationInfo` to `WillowPlayerReplicationInfo`.
  - When that cast yields **null** (no replication info, or not a `WillowPlayerReplicationInfo`), **`PayForUsedObject`
    silently returns without error or side effects (no-op)**.
  - When non-null, calls `GetCurrencyOnHand(currency_type)` (discarding the return value) and then calls
    `AddCurrencyOnHand(currency_type, -cost_amount)`.

### 2.4 `WillowInteractiveObject.IsComponentUsable` (`interactive.rs:415`)

`WillowInteractiveObject.IsComponentUsable(ActorComponent UsableComponent, EUsabilityType UsedType)` is a single native
virtual shared identically across `WillowInteractiveObject` and all 12 of its subclasses listed in section 2.2 (zero
subclass overrides). Its behavior is identical to `WillowAIPawn.IsComponentUsable`:

1. If `UsableComponent` is `None`, return `false`.
2. Linearly scan the object's `InstanceState` component-data array from index 0 for the first entry whose `Component`
   equals `UsableComponent` by object identity. If no entry matches, return `false`.
3. For `UsedType == UT_Primary` (0), return the matched entry's `bIsUsable` bit.
4. For `UsedType == UT_Secondary` (1), return the matched entry's `bIsSecondaryUsable` bit.
5. For any other `UsedType` byte, return `false`.

---

## 3. Vending machine stock generation, player sell price, and shop reset countdown (`crates/ow-mission/src/vendors.rs`)

### 3.1 `WillowVendingMachine.GenerateInventory` (`vendors.rs:457`)

`WillowVendingMachine.ResetInventory` (UnrealScript) runs `ClearInventory()`, calls the native
`GenerateInventory()`, and records `LastInventoryResetTime = WorldInfo.TimeSeconds`.

Native `WillowVendingMachine.GenerateInventory()` runs in two sequential phases:

1. **Stock configuration lookup:** searches the machine's `Loot` array (`LootConfigurationData` entries) in order for
   the first entry whose `ConfigurationName` equals `InventoryConfigurationName`. If no configuration matches,
   `GenerateInventory` **returns immediately** (neither shelf stock nor the featured item is generated).
2. **Attachment roll helper (shared by both phases):**
   - Determines the fallback `ItemPoolList` from the machine's interactive object definition (if present).
   - Iterates the configuration's `ItemAttachments` in array order. For each attachment:
     - Draws one C runtime `rand()` value and converts it in single precision to
       `roll = (rand() as f32) * (1.0f32 / 32767.0f32)` (the stored `f32` reciprocal constant `3.051850945e-5`).
     - Evaluates `prob = EvaluateInitializationData(attachment.Probability, machine, None)`.
     - Fires the attachment only when `prob > 0.0` **and** `roll <= prob`.
     - When it fires, invokes the engine item-pool spawner using `attachment.ItemPool`, the machine's current
       `GameStage` and `AwesomeLevel`, `machine` as context, the configuration's `ItemPoolList` (or the definition's
       fallback list when absent), scale `1.0`, and quantity/drop flag `1`.
     - Appends every spawned `(Inventory, attachment.AttachmentPointName)` pair in pool-output order to a temporary
       list. If a spawned item is a `WillowMissionItem`, copies the machine's mission-balance reference onto it.
3. **Filling the 30-slot shelf (`ShopInventory`):**
   - Walks the temporary list in order with **no deduplication** and a counter `slot = 0`.
   - While `slot < 30` (`MaxItemsInShop`):
     - Reads the item's inventory definition and checks whether it is a `MissionItemDefinition` carrying a non-null
       linked mission objective. If the world's `WillowGameReplicationInfo.MissionTracker` reports that objective as
       already complete (mission status 1..=4 and progress equal to `ObjectiveCount`, using popcount when
       `bRememberItemsWithinObjective` is set), destroys the spawned item actor and skips it **without** advancing
       `slot`.
     - Otherwise sets `item.SetOwner(machine)`, stores `ShopInventory[slot] = item`, advances `slot += 1`, records
       generation telemetry, and sets `item.ItemLocation = 1` (shop).
   - Once `slot == 30`, destroys every remaining spawned item actor and logs a wasteful-configuration diagnostic.
4. **Featured item (Item of the Day):**
   - Searches `Loot` in order for the first entry matching `FeaturedItemConfigurationName`. If absent, finishes
     without touching `FeaturedItem`.
   - Saves the machine's current `GameStage` and `AwesomeLevel` via `IBalancedActor`.
   - Evaluates `FeaturedItemGameStage` and `FeaturedItemAwesomeLevel` via `EvaluateInitializationData(..., machine, None)`,
     truncates each toward zero to `i32`, and temporarily writes them onto the machine via `IBalancedActor`.
   - Clears the temporary list, runs the exact same attachment roll helper on the featured configuration, and
     immediately restores the saved `GameStage` and `AwesomeLevel`.
   - If 0 items spawned: logs a missing-featured-item warning and leaves `FeaturedItem` unset.
   - If 1 or more items spawned:
     - Runs the same completed-`MissionItemDefinition` filter on entry `0`, destroying it and clearing entry `0` if
       already complete.
     - If entry `0` survives: calls `item.SetOwner(machine)`, invokes script event
       `SetFeaturedItem(item, attachment_point)` (which sets `FeaturedItem`, attaches `FeaturedItemPickup` to
       `FeaturedItemPickupAttachmentPoint` when non-None, and fires `WillowVendingMachineDefinition.OnFeaturedItemSet`),
       records telemetry, and sets `item.ItemLocation = 1`.
     - If more than 1 item spawned, logs a wasteful-featured-item warning and destroys every extra spawned item
       (`entries[1..]`).

This settles the open stock-roll question in `VENDORS.md` sections 2 and 5: shelf counts come directly from how many
`ItemAttachments` fire in `Inventory`, filled sequentially with no deduplication and capped at 30.

### 3.2 Player sell price and buy-back price (`vendors.rs:537`)

Reading both the UnrealScript transaction/UI chain and the underlying natives resolves the `VENDORS.md` section 3
mystery (why calling `GetSellingPriceForInventory` live on a backpack item returned the shop's buy price):

- **`GetSellingPriceForInventory` is always the shop's selling (player-buy) price, never the player's sale payout:**
  - `WillowVendingMachineBase.GetSellingPriceForInventory` is a pure virtual on `IShop` (returns `0` and logs a pure
    virtual error if invoked on the base class).
  - `WillowVendingMachine.GetSellingPriceForInventory(Item, WPC, Quantity=1)`:
    - Returns `0` if `Item` is `None`.
    - If `Item == FeaturedItem` and `FixedFeaturedItemCost >= 0`, returns `FixedFeaturedItemCost`.
    - If `Item != FeaturedItem` and `FixedItemCost >= 0`, returns `FixedItemCost`.
    - Otherwise evaluates `markup = EvaluateInitializationData(FeaturedItemCommerceMarkup or CommerceMarkup, Item, None)`,
      multiplies in floating point by `Item.MonetaryValue * Quantity`, truncates toward zero to `i32`, and caps via
      `GetCappedCurrencyAmount(currency, price)` (returns `0` for currency > 12; otherwise `min(price, cap)` using the
      currency cap table: Credits 99,999,999, Eridium 500, types 2..=12 each 999).
  - `WillowVendingMachineBlackMarket.GetSellingPriceForInventory` delegates to
    `StaticGetSellingPriceForBlackMarketInventory`, which computes upgrade tier cost from the black-market upgrade
    manager (not `MonetaryValue`).
- **What the UI displays (`VendingMachineExGFxMovie.GetOverridePriceForInventory`):**
  - If `Item.Owner == VM`, returns `VM.GetSellingPriceForInventory(Item, WPCOwner)` (marked-up shop price).
  - If `Item.Owner == OwnerInventoryPawn` or `Item.Owner == OwnerInventoryPawn.InvManager` (any item the player owns),
    returns **`-1`** (no price override — the UI shows the item card's own `MonetaryValue`).
- **What selling actually pays the player (script + native):**
  - `WillowVendingMachineBase.PlayerSellItem(Item, WPC, Quantity=1)` (inherited unchanged by `WillowVendingMachine` and
    `WillowVendingMachineBlackMarket`) forwards to `WillowInventoryManager.PlayerSoldItem(Item, Quantity)`:
    - **Backpack item:** computes `Inv.GetMonetaryValue() * Quantity` in `Inv.GetCurrencyTypeInventoryIsValuedIn()` and
      calls `ServerPlayerSoldBackpackItem` -> `WillowPlayerController.PlayerSoldItem(currency, price)`.
    - **Equipped item:** calls `ServerPlayerSoldItem(Inv, Quantity)`, which computes the exact same
      `Inv.GetMonetaryValue() * Quantity` and calls `WillowPlayerController.PlayerSoldItem(currency, price)`.
    - Both paths move (or clone for partial stacks) the sold item into `WillowInventoryManager.BuybackInventory` (FIFO
      ring capped at 20 entries; when length exceeds 20, index 0 is destroyed and removed).
  - `WillowPlayerController.PlayerSoldItem(currency, price)` increments `STAT_PLAYER_INVENTORY_SOLD` by 1, increments
    `STAT_PLAYER_DOLLARS_EARNED_FROM_SELLING_ITEMS` by `price` when `currency == Credits` (0), and calls
    `WillowPlayerReplicationInfo.AddCurrencyOnHand(currency, price)`.
  - Native `WillowInventory.GetMonetaryValue()` simply returns the item's stored `MonetaryValue` integer field (`i32`)
    with no calculation, no item-level multiplier, no discount, and no vendor hook.
- **Buy-back price (`WillowVendingMachineBase.GetBuyBackList` and `WillowInventoryManager.PlayerBuyBackItem`):**
  - `GetBuyBackList` quotes `Item.GetMonetaryValue()` (no markup).
  - `PlayerBuyBackItem` charges `Inv.GetMonetaryValue() * Inv.Quantity` (requiring `GetCurrencyOnHand(currency) >= price`)
    and deducts `-price` via `AddCurrencyOnHand`.
- **Conclusion for `vendors::sell_price`:** a shop pays exactly `monetary_value` per unit (`monetary_value * quantity`
  for stacked sales), independent of `item_level` and machine markup.

### 3.3 Shop reset countdown and `ResetInventory` dispatch (`vendors.rs:553`)

`WillowGameInfo.PostBeginPlay` (script) initializes `SecondsUntilShopsReset = MyGlobals.MinutesBetweenShopResets * 60.0`
and `SecondsUntilShopTimerResend = 10.0`, and copies `SecondsUntilShopsReset` and `ShopTimerRate` to
`WillowGameReplicationInfo`. Four native routines then drive the countdown and reset:

1. **Authority per-frame countdown (`WillowGameInfo` native tick helper):**
   - Computes `scaled_dt = ShopTimerRate * DeltaSeconds` (single precision) and decrements
     `SecondsUntilShopsReset -= scaled_dt`.
   - **While `SecondsUntilShopsReset > 0.0`:**
     - Decrements `SecondsUntilShopTimerResend -= scaled_dt`.
     - If `SecondsUntilShopTimerResend <= 0.0`, resets `SecondsUntilShopTimerResend = 10.0`, and if
       `GameReplicationInfo` is a `WillowGameReplicationInfo`, marks it net-dirty and writes
       `(SecondsUntilShopsReset as i32) as f32` (truncated whole seconds) into
       `WillowGameReplicationInfo.SecondsUntilShopsReset`.
     - Returns without resetting shops.
   - **When `SecondsUntilShopsReset <= 0.0`:**
     - Walks every controller in `WorldInfo.ControllerList`. For each `PlayerController` that is a
       `WillowPlayerController`:
       - If its `bIsShopping` flag is set (**any player currently has a vending machine open**), the reset is
         **deferred**: sets `WillowGameInfo.SecondsUntilShopsReset = 0.0`, sets
         `WillowGameReplicationInfo.SecondsUntilShopsReset = 0.0` (net-dirty) if it was non-zero, and returns
         immediately without resetting any shop. On subsequent ticks `0.0 - scaled_dt <= 0.0` re-enters this check until
         no player is shopping.
       - Otherwise collects the `WillowPlayerController` into a temporary list.
     - Once all controllers are checked and none is shopping:
       - Fires `ReceiveLocalizedInventoryRefreshMessage()` on each collected `WillowPlayerController`.
       - Walks active world level actor arrays, skips null or pending-destroy actors, queries `IShop` on each actor, and
         calls `IShop.ResetInventory()` on every actor implementing `IShop` (on `WillowVendingMachine`, that runs script
         `ResetInventory` -> `ClearInventory`, `GenerateInventory`, `LastInventoryResetTime = TimeSeconds`).
       - Stores `WillowGameInfo.LastShopResetTime = WorldInfo.TimeSeconds`.
       - If `MyGlobals` is non-null: reloads `SecondsUntilShopsReset = MyGlobals.MinutesBetweenShopResets * 60.0`,
         resets `SecondsUntilShopTimerResend = 10.0`, and writes `(SecondsUntilShopsReset as i32) as f32` into
         `WillowGameReplicationInfo.SecondsUntilShopsReset` (marking net-dirty).
2. **`ShopTimerRate` attribute-change hook (on `WillowGameInfo`):**
   - When the `ShopTimerRate` attribute changes on `WillowGameInfo`, immediately copies `ShopTimerRate` and
     `SecondsUntilShopsReset` (untruncated) to `WillowGameReplicationInfo` and resets `SecondsUntilShopTimerResend = 10.0`.
3. **Non-authority client countdown (`WillowGameReplicationInfo` native tick):**
   - Runs only when `Role != ROLE_Authority` (3): updates
     `SecondsUntilShopsReset = max(SecondsUntilShopsReset - ShopTimerRate * DeltaSeconds, 0.0)` locally in single
     precision between server 10-second replication updates.
4. **Manual reset (`WillowGameInfo.PlayerResetShop(WPC, Shop)`):**
   - Returns `false` if `Shop` is null, or if any `WillowPlayerController` in `ControllerList` other than `WPC` has
     `bIsShopping == true`.
   - Otherwise calls `Shop.ResetInventory()`, reloads `SecondsUntilShopsReset = MyGlobals.MinutesBetweenShopResets * 60.0`
     (when `MyGlobals` is non-null), resets `SecondsUntilShopTimerResend = 10.0`, replicates truncated seconds to
     `WillowGameReplicationInfo`, and returns `true`.

---

## 4. `CurrencyAttributeValueResolver` (`crates/ow-attr/src/value_resolvers/currency.rs`)

### 4.1 `GetValue` cast confirmation and Reference-only `refused` (`currency.rs:43`)

- The native `GetValue` casts its `ContextObject` through the `WillowPlayerReplicationInfo` class check (confirmed
  directly against the `WillowPlayerReplicationInfo` class registration, raising `NATIVE_ATTR_RESOLVERS.md` section 2
  from medium to **high confidence**). When the context is null or any other class (including `WillowPlayerController`),
  `GetValue` returns `0.0`. Otherwise it calls `GetCurrencyOnHand(FormOfCurrency)` and converts the `i32` to `f32`.
- `GetBaseValue` delegates directly to `GetValue`.
- In Rust, `currency.rs:43` (`fn refused`) is invoked **only** by `fn reference` (`ParityMode::Reference`, mirroring the
  C++ stand-in's refusal of malformed or non-currency fixtures in `src/progression.cpp`). `ParityMode::Off` never calls
  `refused`. Reclassifying `refused` from `NotYet::not_read` to `AttrError::BadData` (or `NotYet::not_ported` for the
  Reference-only stand-in) removes the stale `NotRead` stop without changing Off behavior.

### 4.2 Native write operations: `AddAttributeModifier`, `RemoveAttributeModifier`, `SetAttributeBaseValue` (`currency.rs:146`)

**Correction to `NATIVE_ATTR_RESOLVERS.md` section 1:** `CurrencyAttributeValueResolver` does **not** inherit the
constant-false no-op write stubs for add and set-base. Its native write operations are:

- **`AddAttributeModifier(ContextObject, Modifier)`:**
  1. Casts `ContextObject` to `WillowPlayerReplicationInfo`. If null, returns `false` (no state change).
  2. Reads `amount = info.GetCurrencyOnHand(FormOfCurrency)`.
  3. If `Modifier` is non-null:
     - When `Modifier.Type == 0` (`MT_Scale`): `amount = trunc_i32((amount as f32) * Modifier.Value)`.
     - When `Modifier.Type == 1` (`MT_PreAdd`) or `2` (`MT_PostAdd`):
       `amount = trunc_i32((amount as f32) + Modifier.Value)`.
     - Any other `Modifier.Type` byte leaves `amount` unchanged.
  4. Calls `info.SetCurrencyOnHand(FormOfCurrency, amount)` and returns `true`.
  5. Note: mutations are applied **immediately** into currency on hand; no modifier stack entry is retained.
- **`RemoveAttributeModifier`:** points to the shared constant-false stub — returns `false` and changes nothing.
- **`SetAttributeBaseValue(ContextObject, NewValue)`:**
  1. Casts `ContextObject` to `WillowPlayerReplicationInfo`. If null, returns `false`.
  2. Calls `info.SetCurrencyOnHand(FormOfCurrency, trunc_i32(NewValue))` and returns `true`.
- **`WillowPlayerReplicationInfo.SetCurrencyOnHand(FormOfCurrency, NewAmount)` (verified in the same inspection):**
  - If `FormOfCurrency > 12` or `FormOfCurrency == 3` (golden keys), does nothing.
  - Otherwise writes `Currency[FormOfCurrency].CurrentAmount = GetCappedCurrencyAmount(FormOfCurrency, NewAmount)`
    (capped above by Credits 99,999,999, Eridium 500, types 2..=12 each 999; unlike `AddCurrencyOnHand`,
    `SetCurrencyOnHand` does **not** clamp negative inputs up to 0), marks the replication info net-dirty, and fires
    script event `NotifyCurrencyDelegates()`.

---

## 5. `RandomAttributeValueResolver` (`crates/ow-attr/src/value_resolvers/random.rs`)

### 5.1 Integer `span > 512` arithmetic precision (`random.rs:99`)

Inspection of the raw x86 SSE instructions of the random-draw helper called by `RandomAttributeValueResolver.GetValue`
settles the exact precision of every operation:

1. Evaluates `LowerBound` (`low: f32`), then `UpperBound` (`high: f32`), via `EvaluateInitializationData`.
2. **Real draw (`bUseIntegerRandomization == false`):**
   - Calls C runtime `rand()` (`0..=32767`).
   - Computes in single-precision SSE (`f32`):
     `((r as f32) * RECIP_32767) * (high - low) + low`,
     where `RECIP_32767` is the stored single-precision constant `1.0f32 / 32767.0f32` (`3.051850945e-5`).
3. **Integer draw (`bUseIntegerRandomization == true`):**
   - Truncates both bounds toward zero to 32-bit signed integers: `first = trunc_i32(low)`, `last = trunc_i32(high)`.
   - Computes `span = last + (1 - first)` in 32-bit signed integer arithmetic.
   - When `span <= 0`: does **not** call `rand()` and returns `first as f32`.
   - When `span > 0`: calls `r = rand()` and computes in **single-precision SSE (`f32`)**:
     - `frac = (r as f32) * (1.0f32 / 32768.0f32)` (exact power-of-two scale, `3.0517578125e-5`),
     - `scaled = frac * (span as f32)` (**single-precision `f32` multiply**, rounding to nearest-even in `f32` when
       `span > 512` causes `r * span > 2^24`),
     - `pick = trunc_i32(scaled)`,
     - returns `(first + pick) as f32`.
4. **Lifetime check (`ValueLifetime`):** compares `ValueLifetime` (promoted from `f32`) against double-precision
   `0.0001` (`<= 0.0001` skips `SavedRandomValues`).

This directly closes `random.rs:99`: the `span > 512` stop is unnecessary because the native uses pure `f32`
multiplication (`((r as f32) * (1.0f32 / 32768.0f32)) * (span as f32)`), not `f64`.

### 5.2 Native write operations (`random.rs:217`)

All three write operations (`AddAttributeModifier`, `RemoveAttributeModifier`, `SetAttributeBaseValue`) on
`RandomAttributeValueResolver` point to the shared constant-false stub: each returns `false` and changes nothing.
(The same constant-false stub is verified on all three write operations of `AmmoDropWeightAttributeValueResolver` and
`ConstraintAttributeValueResolver` as well, closing the remaining open write question in `NATIVE_ATTR_RESOLVERS.md`
section 6.)

---

## 6. AI prioritization iterators (`crates/ow-ai/src/awareness/iterators.rs`)

Both `TargetIteratorPrioritizeNearbyTarget` and `WillowTI_PrioritizeIdle` leave their interface-based prioritize virtual
as an empty no-op and perform all scoring in their mind-based prioritize virtual. Neither checks for a non-positive
divisor.

### 6.1 `TargetIteratorPrioritizeNearbyTarget` when `MaxDistance <= 0.0` (`iterators.rs:173`)

1. If the mind's cached awareness-zone record for the target is null, queries the mind's awareness-zone lookup with
   `(record.Target, record.Distance, 0)` and caches the result.
2. If an awareness-zone record is present, reads the zone record's priority `f32` and clamps it to `0.0..=1.0` with the
   ordered SSE clamp below.
3. If no awareness-zone record is present:
   - Computes `v = 1.0f32 - record.Distance / MaxDistance` in single-precision SSE (`f32`) with **no guard** for
     `MaxDistance <= 0.0`.
   - Applies ordered-comparison clamping:
     `OnePriority = if 0.0f32 > v { 0.0 } else if 1.0f32 > v { v } else { 1.0 }`.
   - Resulting behavior when `MaxDistance <= 0.0`:
     - `MaxDistance == 0.0`, `Distance > 0.0`: `v = -inf` -> `0.0 > -inf` is true -> **`0.0`**.
     - `MaxDistance == 0.0`, `Distance == 0.0`: `0.0 / 0.0 = NaN`, `v = NaN` -> both `0.0 > NaN` and `1.0 > NaN` are
       false -> falls into the `else` arm -> **`1.0`**.
     - `MaxDistance == 0.0`, `Distance < 0.0`: `v = +inf` -> **`1.0`**.
     - `MaxDistance < 0.0`, `Distance >= 0.0`: `Distance / MaxDistance <= 0.0`, `v >= 1.0` -> **`1.0`**.
     - `MaxDistance < 0.0`, `Distance < 0.0`: normal clamp of `1.0 - Distance / MaxDistance` to `0.0..=1.0`.
4. **Implementer caution:** Rust's `f32::clamp(0.0, 1.0)` returns `NaN` on `NaN`, whereas the native ordered branch
   returns `1.0`. Use explicit `if v < 0.0 { 0.0 } else if v < 1.0 { v } else { 1.0 }` to match the binary on every
   IEEE-754 input including `0.0 / 0.0`.

### 6.2 `WillowTI_PrioritizeIdle` when `MaxAICurrentlyTargeting` is absent or `<= 0` (`iterators.rs:191`)

1. Returns immediately (leaving `OnePriority = 0.0`) if the mind, target record, mind's pawn, or mind's `AIComponent` is
   null.
2. Casts `record.Target` to `WillowPawn` and to `WillowInteractiveObject`:
   - If `WillowPawn` succeeds: `count = pawn.NumAICurrentlyTargeting` (`i32`).
   - Else if `WillowInteractiveObject` succeeds: `count = obj.NumAICurrentlyTargeting` (`i32`).
   - Else (**neither class**): writes **`OnePriority = 1.0` immediately and returns** without dividing by
     `MaxAICurrentlyTargeting`. (This clarifies `NATIVE_AI_MELEE.md`'s summary wording: `1.0` is written directly to
     `OnePriority`, not substituted for `count`.)
3. Asks `AIComponent` for its `CurrentTarget`; if it equals `record.Target` by identity, decrements `count -= 1`
   (**signed** `i32` subtraction, not saturating at 0).
4. Reads `MaxAICurrentlyTargeting` (native `IntProperty`, so an unset value in data defaults to `0`; never `None` in
   native code) with **no guard** for `<= 0`.
5. Converts both `i32`s to `f32`, computes `v = 1.0f32 - (count as f32) / (MaxAICurrentlyTargeting as f32)` in single
   precision, and applies the **exact same ordered SSE clamp** as section 6.1:
   `OnePriority = if 0.0f32 > v { 0.0 } else if 1.0f32 > v { v } else { 1.0 }`.
   - Resulting behavior when `MaxAICurrentlyTargeting <= 0`:
     - `MaxAICurrentlyTargeting == 0`, `count > 0`: `v = -inf` -> **`0.0`**.
     - `MaxAICurrentlyTargeting == 0`, `count == 0`: `v = NaN` -> ordered comparisons fall to `else` -> **`1.0`**.
     - `MaxAICurrentlyTargeting == 0`, `count < 0`: `v = +inf` -> **`1.0`**.
     - `MaxAICurrentlyTargeting < 0`, `count >= 0`: `v >= 1.0` -> **`1.0`**.
     - `MaxAICurrentlyTargeting < 0`, `count < 0`: normal ordered clamp of `1.0 - (count as f32) / (max as f32)`.

---

## 7. Live bl-sdk confirmation plan (not run; all rules stay `UNVERIFIED`)

A future maintainer-authorized live bl-sdk session can confirm each binary-derived rule directly in the running game:

1. **Golden keys & interactive costs:** read `WillowPlayerController.GetNumGoldenKeysAvailable()`,
   `GetAllAcquiredGoldenKeyData()`, and `CanAffordToUseUsableObject` on Sanctuary's Golden Chest (`currency = 3`,
   `amount = 1`), on a `WillowVehicle`, and on a `PawnInteractionProxy`; verify `WillowInteractiveObject.IsComponentUsable`
   on a placed interactive object component.
2. **Vendors (`GenerateInventory`, sell price, shop reset):** inspect `ShopInventory` and `FeaturedItem` across two
   consecutive `ResetInventory()` calls on Marcus's machine; sell one backpack item and one equipped item and verify the
   currency delta equals `MonetaryValue` (and buy-back charges `MonetaryValue`); observe
   `WillowGameInfo.SecondsUntilShopsReset` hitting `0.0` while a player has a shop open (`bIsShopping == true`) vs. after
   closing it (`bIsShopping == false`).
3. **Attribute resolvers:** apply a scale and add modifier plus `SetAttributeBaseValue` through a
   `CurrencyAttributeValueResolver` targeting `WillowPlayerReplicationInfo` and confirm `CurrentAmount` updates
   immediately while `RemoveAttributeModifier` returns `false`; evaluate `RandomAttributeValueResolver` with
   `bUseIntegerRandomization = true` and a span above 512 (e.g., `0..=100000`) across repeated draws to verify range and
   no error; confirm add/remove/set-base return `false` on `RandomAttributeValueResolver`.
4. **AI target iterators:** temporarily set `MaxDistance = 0.0` and `-100.0` on a `TargetIteratorPrioritizeNearbyTarget`
   and `MaxAICurrentlyTargeting = 0` and `-1` on a `WillowTI_PrioritizeIdle`, run `PrioritizeTarget`, and compare
   resulting `Priority` against the ordered-clamp formulas above.
