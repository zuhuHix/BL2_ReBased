## 2026-12-05: Close inventory pickup, pickup-targeting, and pickup-cost native gaps in ParityMode::Off

AI-assisted (Antigravity).

**Merge dependency:** depends on docs PR `#897` (`docs/decisions/2026-12/2026-12-05-24-native-inventory-pickup-gaps.md` and `docs/verification/NATIVE_INVENTORY_PICKUP_GAPS.md`).

### Decision

Implement the remaining unread native gaps across `crates/ow-inventory/src/pickup.rs`, `crates/ow-inventory/src/definition.rs`, `crates/ow-inventory/src/pickup_targeting.rs`, and `crates/ow-inventory/src/pickup_cost.rs` in `ParityMode::Off` only, coded clean-room from `NATIVE_INVENTORY_PICKUP_GAPS.md` (`2026-12-05-24`). `ParityMode::Reference` is unchanged. Every rule remains **UNVERIFIED** in the running game until confirmed via a live `bl-sdk` session.

### Summary of changes

- **`pickup.rs` and `definition.rs`:**
  - `WillowPlayerController.GetInventoryPawn()` and `GetPawnInventoryManager()` resolve via resident class-chain inheritance against `Engine.Vehicle` (returning `Vehicle.Driver` / `Cast<WillowInventoryManager>(Driver.InvManager)`) and `Engine.Pawn` (returning `Pawn` / `Cast<WillowInventoryManager>(Pawn.InvManager)`), preserving load-free residency checks and returning `None` when `Pawn`, `Driver`, or `InvManager` is `None` or not a `WillowInventoryManager`.
  - `DroppedPickup.Pickupable_IsEnabled()` returns `true` unconditionally for exact `Engine.DroppedPickup` while keeping `bPickupable` for `WillowGame.WillowPickup` and subclasses.
  - `DroppedPickup.TouchPickupTrace` accepts any resident `Engine.DroppedPickup` subclass whose loaded `TouchPickupTrace` method resolves to `Engine.DroppedPickup.TouchPickupTrace`.
  - `DroppedPickup.GetPickupableInventoryDefinition()` returns `None` when `Inventory == None` (retiring `NO_INVENTORY`), requires residency on `Inventory`, and dispatches native `Engine.WillowInventory.GetInventoryDefinition`; `definition::inventory_definition_of` adds `Engine.Weapon` alongside `Engine.WillowInventory` returning `Ok(None)`, completing all 15 `WillowInventory` classes in the cooked code packages.
- **`pickup_targeting.rs`:**
  - `suspended()` returns `true` for controller state `Dead`, `Engine.Vehicle` (and subclasses), or a non-vehicle pawn whose `DrivenVehicle` handle's class chain reaches `Engine.Vehicle` (no fields on `DrivenVehicle` are read), and `false` for non-vehicle `Engine.Pawn` subclasses.
  - `checked_winner()` gates the `bDeleteMe` / `bIsInjured` / `bIsDead` check on `WillowGame.WillowPlayerPawn` (and subclasses); other non-vehicle pawns proceed directly to the line check.
  - `shrink_step()` reads an optional read-only `GamePlayers` VM service for `Engine.LocalPlayer` (`GamePlayers.len() <= 1` or index `0` keeps shrinking enabled; index `!= 0` disables shrinking; absent `GamePlayers` or `NetConnection`/`ChildConnection` retains `SPLIT_SCREEN` `NotRead`; other `Engine.Player` subclasses keep shrinking enabled; no fields on `Player` are read).
  - `inventory_definition_of` adds `Engine.Weapon` returning `Ok(None)`.
  - Added `load_globals_definition` and `number_globals_challenges` (`ParityMode::Off` only) implementing `WillowGlobals.GetGlobalsDefinition()` cached fast-path + first-load via `DefaultGlobalsDefinitionName` and challenge numbering (`ECT_LevelObject` skipping `20` and base-game `Fyrestone_FindChest`, stopping when the counter exceeds `127`; `ECT_DesignerTriggered` sequentially from `0`), while keeping `WorldGlobals::prepare` strictly read-only.
- **`pickup_cost.rs`:**
  - `cost_of()` returns `Ok(None)` for exact `Engine.DroppedPickup`, reads `bCostsToPickUp` / `CostsToPickUpType` / `CostsToPickUpAmount` on `WillowGame.WillowPickup` (and subclasses), and retains `COST_QUERY` (`NotRead`) for unknown pickupables.
  - `CanAffordToPickUpPickupable()` handles golden keys (`CurrencyType == 3`): non-local controllers compare `amount <= RemoteNumGoldenKeysAvailable`; local controllers (`WorldInfo.NetMode == 0` or `Player` is `Engine.LocalPlayer`) resolve `GearboxFramework.GearboxPlayerController.GetProfileSettings` read-only (refusing unaudited native bindings) and answer `amount <= 0` when `CachedProfileSettings == None`, retaining `GOLDEN_KEY_COUNT` (`NotRead`) when `CachedProfileSettings != None` until binary profile setting `162` (`WPS_GoldenKeysEarned`) is ported.
- **Decode-skip, ancestry, and partial-write hardening:**
  - Wired `DefStore::is_skipped_or_inherited` (walking runtime `archetype` hops) on branch-driving/semantic property reads across `pickup.rs`, `definition.rs`, `pickup_cost.rs`, and `pickup_targeting.rs` so decode skips refuse write-free with typed `NotRead`; checked class ancestry before residency in `resolve_inventory_pawn`, `is_bound_unaudited` on method preflights, and `WriteCounters` across `load_globals_definition`.

### Verification status

- **Cooked UPK cross-check:** all added/touched Unreal class, property, function, and enum names verified via `ow-package --exports` and `--names` against `Engine.upk`, `GearboxFramework.upk`, and `WillowGame.upk`.
- **Automated tests:** synthetic unit tests added across `pickup_tests.rs`, `pickup_touch_tests.rs`, `pickup_targeting_tests.rs`, `pickup_cost_tests.rs`, `get_definition_tests.rs`, and `space_requirement_tests.rs`; `cargo build --workspace`, `cargo test --workspace`, `tests/crate_edges_test.py`, and `tools/leak_gate.py` run cleanly.
- **Runtime / real-game parity:** **UNVERIFIED** (no live `bl-sdk` session run for this branch).
