## 2026-12-05: Mission interactive, vendors, attribute resolvers, and AI target iterator gaps analysis

AI-assisted (Antigravity). Docs-only clean-room analysis (`ANALYST-MISSION-VENDORS-AND-ATTR-RESOLVER-GAPS`) closing all
13 remaining literal `NotRead` stops across `crates/ow-mission/src/interactive.rs` (4), `crates/ow-mission/src/vendors.rs`
(3), `crates/ow-attr/src/value_resolvers/currency.rs` (2), `crates/ow-attr/src/value_resolvers/random.rs` (2), and
`crates/ow-ai/src/awareness/iterators.rs` (2) on `origin/main` (`67c36a1af`). No production Rust code, C++ code, or
measured baseline numbers changed.

### Evidence

- Read-only headless Ghidra 12.1.4 inspection of `Borderlands2.exe` (under `tools/ue_lock.ps1`; raw notes kept under
  ignored `local/analysis/mission_vendors_attr_resolvers/`), combined with cooked-package class censuses and
  UnrealScript disassembly (`research/script_disasm.py`) over all six core packages.
- Full clean-room specification recorded in
  [NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md](../../verification/NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md),
  indexed in [NATIVE_INDEX.md](../../verification/NATIVE_INDEX.md), with cross-links added to
  [NATIVE_CONTROLLER_HELPERS.md](../../verification/NATIVE_CONTROLLER_HELPERS.md),
  [NATIVE_USE_INTERACTION.md](../../verification/NATIVE_USE_INTERACTION.md),
  [VENDORS.md](../../verification/VENDORS.md),
  [NATIVE_ATTR_RESOLVERS.md](../../verification/NATIVE_ATTR_RESOLVERS.md), and
  [NATIVE_AI_MELEE.md](../../verification/NATIVE_AI_MELEE.md).

### Key findings (all binary-derived rules stay `UNVERIFIED` in the running game)

1. **`interactive.rs` (4 sites):**
   - `CanAffordToUseUsableObject` currency 3 reads `WillowPlayerController.GetNumGoldenKeysAvailable()`, which sums
     `acquired - spent` over 3-byte profile records locally and returns `RemoteNumGoldenKeysAvailable` remotely.
   - Exhaustive 28-class `IUsable` census across all 6 core packages settles all 5 distinct cost-query implementations
     (`WillowInteractiveObject`, `WillowAIPawn`, `WillowPawn`, `InteractionProxy`, `WillowTrigger`, `WillowVehicle`).
   - `PayForUsedObject` silently no-ops when `PlayerReplicationInfo` is absent or not a `WillowPlayerReplicationInfo`.
   - `WillowInteractiveObject.IsComponentUsable` is shared across all 13 interactive-object classes and matches
     `WillowAIPawn.IsComponentUsable` (`InstanceState` scan for `bIsUsable` / `bIsSecondaryUsable`).
2. **`vendors.rs` (3 sites):**
   - `WillowVendingMachine.GenerateInventory` runs a two-phase attachment roll (`InventoryConfigurationName` up to 30
     slots, then `FeaturedItemConfigurationName` with temporary truncated `FeaturedItemGameStage` and
     `FeaturedItemAwesomeLevel`), with no deduplication, an already-complete `MissionItemDefinition` filter, and
     overflow destruction.
   - Selling to a vending machine pays exact `WillowInventory.GetMonetaryValue() * Quantity` (`MonetaryValue` field;
     buy-back charges the same); `GetSellingPriceForInventory` is always the shop's buy price.
   - Authority `WillowGameInfo` tick subtracts `ShopTimerRate * DeltaSeconds`, resends truncated seconds to
     `WillowGameReplicationInfo` every 10 scaled seconds, defers reset at `<= 0` while any `WillowPlayerController` has
     `bIsShopping == true`, and otherwise notifies controllers, calls `IShop.ResetInventory()` on active shops, and
     reloads `MinutesBetweenShopResets * 60.0`.
3. **`currency.rs` (2 sites) and `random.rs` (2 sites):**
   - `currency.rs:43` (`refused`) is Reference-only C++ stand-in validation (never reached in Off); binary confirms the
     native cast target is `WillowPlayerReplicationInfo` at high confidence.
   - **Corrects `NATIVE_ATTR_RESOLVERS.md`:** `CurrencyAttributeValueResolver` overrides `AddAttributeModifier` and
     `SetAttributeBaseValue` to mutate `WillowPlayerReplicationInfo.SetCurrencyOnHand` immediately (`RemoveAttributeModifier`
     is a false no-op).
   - `RandomAttributeValueResolver` integer draw computes `((r as f32) * (1.0f32 / 32768.0f32)) * (span as f32)` in
     single-precision `f32` before truncating to `i32` (closing `span > 512`); all three write operations on
     `RandomAttributeValueResolver`, `AmmoDropWeightAttributeValueResolver`, and `ConstraintAttributeValueResolver` are
     constant-false no-ops.
4. **`iterators.rs` (2 sites):**
   - Neither `TargetIteratorPrioritizeNearbyTarget` (`MaxDistance`) nor `WillowTI_PrioritizeIdle`
     (`MaxAICurrentlyTargeting`, native `i32` defaulting to 0) guards against non-positive divisors; both use single-precision
     division followed by ordered IEEE-754 comparison clamping (`if 0.0 > v { 0.0 } else if 1.0 > v { v } else { 1.0 }`, mapping
     `0/0` `NaN` to `1.0`). Non-`WillowPawn` / non-`WillowInteractiveObject` targets in `WillowTI_PrioritizeIdle` write
     `OnePriority = 1.0` directly without dividing.

### Verification status

- **Verified (package/script structure):** class hierarchies, property types, and UnrealScript sell/buy-back/reset chains
  from installed cooked packages.
- **`UNVERIFIED` in the running game:** all binary-derived native rules; bl-sdk confirmation steps are listed in
  [NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md](../../verification/NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md)
  section 7.
