## 2026-12-05: Native rules for remaining ow-inventory pickup, targeting, and cost gaps

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-INVENTORY-PICKUP-GAPS` (docs only, clean room,
supplying behavioural contracts for a follow-up implementation lane to close the remaining `NotRead` stops across
`crates/ow-inventory/src/pickup.rs`, `pickup_targeting.rs`, and `pickup_cost.rs`; runtime refusals remain on `main`
until implemented).

## Context

Three `ow-inventory` modules still carry `NotRead` stops for Phase 4 loot pickup, HUD targeting, and currency/golden-key
checks:
- `pickup.rs`: vehicle/subclass handling in `GetInventoryPawn` and `GetPawnInventoryManager` (open question 4 of
  `NATIVE_PICKUP.md`), `TouchPickupTrace` subclasses, `DroppedPickup.Pickupable_IsEnabled`, and
  `DroppedPickup.GetPickupableInventoryDefinition` (`Inventory == None` and dispatch).
- `pickup_targeting.rs`: `WillowGlobals.GetGlobalsDefinition` first-load/challenge numbering, open question 1 of
  `NATIVE_PICKUP_TARGETING.md` (`suspended` on non-`WillowPlayerPawn` pawns and driven vehicles), `shrink_step`'s
  `SPLIT_SCREEN` check when `Player != None`, `WPlayerOwner == None`, and `Engine.Weapon` in `inventory_definition_of`.
- `pickup_cost.rs`: `IPickupable` cost query across all implementers and golden-key affordability/payment
  (`CURRENCY_Reserved_A = 3`).

## Decision

Record the own-words native behaviour and `ParityMode::Off` implementation contracts in
[NATIVE_INVENTORY_PICKUP_GAPS.md](../../verification/NATIVE_INVENTORY_PICKUP_GAPS.md):

1. **`pickup.rs`:** `GetInventoryPawn` and `GetPawnInventoryManager` both resolve `Controller.Pawn` through `Pawn`'s
   `GetAVehicle` virtual (returning `Vehicle.Driver` for `Engine.Vehicle` and all nine subclasses, or `Pawn` for all 11
   non-`Vehicle` `Pawn` classes), with `GetPawnInventoryManager` casting `InvManager` to `WillowInventoryManager`.
   Across all nine cooked code packages, `Engine.DroppedPickup` and `WillowGame.WillowPickup` are the only `IPickupable`
   implementers and the only `DroppedPickup` classes: both share `TouchPickupTrace` and
   `GetPickupableInventoryDefinition` (which returns `None` when `Inventory == None` and otherwise calls
   `WillowInventory`'s C++ virtual `GetInventoryDefinition`, with `Engine.Weapon` sharing `Engine.WillowInventory`'s
   `None`-returning base stub across all 15 `WillowInventory` classes). `DroppedPickup.Pickupable_IsEnabled` returns
   `true` unconditionally; `WillowPickup` returns `bPickupable`.
2. **`pickup_targeting.rs`:** `WillowGlobals.GetGlobalsDefinition` loads `DefaultGlobalsDefinitionName`, caches it in
   `TheGlobalsDefinition`, and numbers `ChallengeList.PlayerChallenges` (`ECT_LevelObject` skipping `20` and base-game
   `"Fyrestone_FindChest"`, capped at `127`; `ECT_DesignerTriggered` numbered from `0`). The HUD suspend query runs
   `IsDead` then `Controller.IsUsingVehicle(true)` (checking `GetAVehicle` on `Pawn` and `Pawn.DrivenVehicle`); the
   post-score `bDeleteMe`/`bIsInjured`/`bIsDead` check applies only when `Pawn` casts to `WillowPlayerPawn`.
   `shrink_step` disables shrinking only when `IsSplitscreenPlayer(out idx)` is `true` and `idx != 0` (single
   `LocalPlayer` or index `0` keeps shrinking enabled). `WPlayerOwner == None` on event dispatch is confirmed unguarded.
3. **`pickup_cost.rs`:** `DroppedPickup`'s `IPickupable` cost virtual returns `false`; `WillowPickup`'s returns
   `bCostsToPickUp` with `CostsToPickUpType` and `CostsToPickUpAmount`. For golden keys (`CurrencyType == 3`),
   `CanAffordToPickUpPickupable` calls `GetNumGoldenKeysAvailable` (reading `RemoteNumGoldenKeysAvailable` when
   non-local, or summing `NumKeys - NumKeysSpent` from `WPS_GoldenKeysEarned` (`162`) on `CachedProfileSettings` when
   local, returning `0` cleanly when `CachedProfileSettings == None`). `PayForPickupable` calls `SpendGoldenKey`
   `CostAmount` times when `CostAmount > 0`.
4. **No Hub rulings are needed** and `ParityMode::Reference` is unchanged.

## Verification status

- **UNVERIFIED in the running game:** all rules come from read-only Ghidra analysis of `Borderlands2.exe` under
  `tools/ue_lock.ps1` plus full class/interface/enum/script inspection across all nine cooked code packages.
- Checked against `origin/docs/native-inventory-equip-and-anim-tree` (PR `#864`): zero overlap.
- Docs-only lane: no runtime code edited and no Rust or C++ test suites run; verified with
  `python tools/decisions_index.py --check`, `python -I -S tools/leak_gate.py`, and `git diff --check`.
