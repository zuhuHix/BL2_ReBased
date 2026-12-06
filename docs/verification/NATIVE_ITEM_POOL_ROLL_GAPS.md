# Item pool roll gaps: keyed pools, class mod pool fill, balance modifiers, readied rolls, interval miss, and untagged defaults (2026-12-04)

AI-assisted (Antigravity), analyst lane `ANALYST-ITEM-POOL-ROLL-GAPS`, decision
`docs/decisions/2026-12/2026-12-04-49-record-item-pool-roll-gaps.md`. Read from the game executable with Ghidra
(`tools/ghidra/run.ps1 -ReadOnly` under the machine lock), from UnrealScript bytecode with `research/script_disasm.py`,
and from cooked packages (`WillowGame.upk`, `Engine.upk`, `Startup.upk`, and installed DLC packages) with `ow-package`
and `tools/ghidra/class_layout.py`. Written in our own words: no listings, pseudo-code, addresses, or listing
structure is reproduced here, and raw output stays under ignored `local/analysis/itempools/`. **Every rule is UNVERIFIED
in the running game.** Section 11 gives the bl-sdk checks that would confirm them.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules from this note
alone.

## 1. Summary

This note supplies clean-room contracts for all seven remaining `NotRead` loot-pool roll gaps in the standalone
`ow-items` roller (`crates/ow-items/src/pools.rs`, against `origin/main` `7292d79c`; runtime refusals remain on `main`
until implemented) and records how they relate to the VM loot natives (`crates/ow-combat/src/loot.rs` and
`crates/ow-inventory/src/spawn.rs`), extending [NATIVE_LOOT.md](NATIVE_LOOT.md) and
[NATIVE_ITEM_RULES.md](NATIVE_ITEM_RULES.md):

| Gap | `pools.rs` site | Rule summary | Confidence | Status |
|---|---|---|---|---|
| 1 | Keyed pools (`pools.rs:1479`) | `KeyedItemPoolDefinition` has no roll-time special case; it rolls strictly over `BalancedItems`. During `WillowGlobals` initialization (`bClassDropsInitialized`), a build pass indexes loaded keyed pools by `Key` and appends matching entries from `PlayerClassIdentifiers[*].CharacterCustomizations` and `LegacyPlayerClassIdentifiers[*].CharacterCustomizations` weighted by each class's `ClassDropInitializationDefinition`. Unmatched keys leave `BalancedItems` empty (pool gate fails, zero candidate-selection draws, zero share when nested). | high | UNVERIFIED |
| 2 | Class mod pool runtime fill (`pools.rs:1495`, dec `2026-11-13-04`) | `WillowGlobals` populates `PlayerClassIdentifiers`, `PlayerNameIdentifiers`, and `LegacyPlayerClassIdentifiers` by scanning all loaded instances in memory (all loaded installed classes, not only active players: 4 in `Startup.upk`, plus Mechromancer and Psycho in `Tulip_Startup_SF.upk` / `Lilac_Startup_SF.upk` / `Anemone_Startup_SF.upk`). Triggered during `WillowGlobals` initialization (guarded by `bClassDropsInitialized`), undone by `WillowGlobals` teardown (clears guard so it can re-run on the next initialization cycle). DLC mount/unmount refreshes the identifier arrays and clears cached balance modifiers. | high | UNVERIFIED |
| 3 | Uncommon chest multiplier (`pools.rs:1598`) | `BalanceModifierDefinition.GetUncommonChestItemPoolWeightMultiplier(GameStage)`: reads local player 0's 0-based playthrough index (`0` if no active world/player). For `playthrough >= 2`, scans `PlayThroughBasedBalanceModifiers[playthrough].BalanceModifiers` backwards for the first entry with `MinEffectiveLevel <= GameStage` and evaluates `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier` with no context (`0.18` at 50, `0.075` at 61, `0.0375` at 73 in `BalanceMod_PT3`). For `playthrough == 0` or `1`, evaluates `ChestItemPool_Weight_2_Uncommon_PT1_Multiplier` (`1.0`) or `_PT2_Multiplier` (`0.45`) from index `2` (`BalanceMod_PT3`). Missing object, unmatched stage (`< 50` in PT3), negative or out-of-range playthrough, or `abs(result) < 1e-8` yields `1.0`. | high | UNVERIFIED |
| 4 | Per-player ammo multiplier (`pools.rs:1801`) | `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier(Context, GameStage)`: returns `1.0` when no active world/player or `playthrough < 2` (including negative). For `playthrough >= 2`, looks up `PlayThroughBasedBalanceModifiers[playthrough]` directly (no clamping or wrapping; out-of-range `>= 4` returns `1.0`, and slot `3` is unpopulated on stock data so it also returns `1.0`), scans `BalanceModifiers` backwards for `MinEffectiveLevel <= GameStage`, and evaluates `AmmoDropsPerPlayerMultiplier` with `Context` (`3.0` for levels 50, 61, 73 in `BalanceMod_PT3`; no `1e-8` clamp; unmatched stage `< 50` returns `1.0`). | high | UNVERIFIED |
| 5 | `bAutoReadyItems` readied roll (`pools.rs:1830`) | Script `WillowPawn.AddPoolItems(ItemsToAdd, bReadiedItems)` DOES test `PoolProbability`: for each entry whose `ItemPool.bAutoReadyItems == bReadiedItems`, draws `r = FRand()` first, evaluates `chance = EvaluateInitializationData(PoolProbability, Controller)` (no `AmmoDrops_PerPlayer` multiplier), fires iff `chance > 0.0` and `r <= chance`, calls `SpawnBalancedInventoryFromPool`, and calls `GiveTo(Self, pool.bAutoReadyItems)`. Both `AddPoolItems` and `DropLootOnDeath` draw `FRand()` before testing `chance > 0.0`. | high (script bytecode) | UNVERIFIED |
| 6 | Single-precision draw past every interval (`pools.rs:1885,1895`) | Both `SpawnBalancedInventoryFromPool` and `SpawnBalancedInventoryFromInventoryBalanceDefinition` use the same single-precision weighted-pick helper (`r = total * (float(rand) * (1.0 / 32767.0))`, reciprocal constant `3.0518509e-05`). If no candidate matches (empty candidate list or `r` strictly past every accumulated closed interval), the draw returns `false` (neither selecting the last entry nor retrying): that `Quantity` iteration spawns nothing, sets the overall boolean return value to `false`, and continues remaining iterations. | high | UNVERIFIED |
| 7 | Untagged class & struct defaults (`pools.rs:364,373,391,1346`) | Exact cooked defaults from `WillowGame.upk` and `Engine.upk`: `AttributeInitializationData` = `(0.0, None, None, 1.0)`; `ItemPoolInfo.PoolProbability` = `(0.0, None, None, 1.0)`; `BalancedInventoryData.Probability` = `(1.0, None, None, 1.0)` and `bDropOnDeath = true`; `Default__ItemPoolDefinition.Quantity` = `(1.0, None, None, 1.0)`, `bAutoReadyItems = true`, `bSupportsGameStageVariance = true`; `KeyedItemPoolDefinition` and `CrossDLCItemPoolDefinition` inherit `Default__ItemPoolDefinition` with no overrides. No class or struct named `ItemPoolPartDefinition` exists in cooked packages. | high (cooked data) | UNVERIFIED |

## 2. Keyed item pools (`KeyedItemPoolDefinition`, `pools.rs:1479`)

### 2.1 Roll-time behavior

`KeyedItemPoolDefinition` subclasses `ItemPoolDefinition` and adds a single integer property, `Key` (class default `0`).
In `ItemPool.SpawnBalancedInventoryFromPool`, there is **no roll-time lookup or special branch for
`KeyedItemPoolDefinition`**. A keyed pool is rolled identically to an ordinary `ItemPoolDefinition` over its
`BalancedItems` array.

### 2.2 Runtime population and teardown

All `KeyedItemPoolDefinition` instances in the cooked packages (83 in `Startup.upk` under
`GD_CustomItemPools_MainGame.Rewards.*`, plus DLC head/skin reward pools in DLC packages) ship with an empty
`BalancedItems` array and tag only `Key` and `bAutoReadyItems = false`.

During `WillowGlobals`'s guarded class-drop build (section 3.2), immediately after each loaded player class receives
its runtime `ClassDropInitializationDefinition` and immediately before the global class mod pools are populated, a
dedicated keyed-pool build pass runs:

- **Inputs:** All resident `KeyedItemPoolDefinition` objects (indexed by `Key`), `WillowGlobals.PlayerClassIdentifiers`
  (each with `CharacterCustomizations` and `ClassDropInitializationDefinition`), and
  `WillowGlobals.LegacyPlayerClassIdentifiers` (each with `AssociatedPlayerClassIdentifierPath`,
  `CharacterCustomizations`, `AsterClassMods`, and `LobeliaClassMods`).
- **Observable results:** Populates `BalancedItems` on every matched `KeyedItemPoolDefinition` and attaches legacy
  `AsterClassMods` / `LobeliaClassMods` onto each resolved base `PlayerClassIdentifierDefinition`.
- **Side effects and observable ordering constraints:**
  - **Base pass (`WillowGlobals.PlayerClassIdentifiers`):** Runs first over every non-None `PlayerClassIdentifierDefinition`.
    For each `CustomizationItemData` entry in `CharacterCustomizations` whose `CustomizationItemPool` is non-None, holds
    exactly one `BalancedItems` entry, and carries an `ItemPoolKey` matching a resident `KeyedItemPoolDefinition`, the
    pass updates that single nested entry's `Probability` to base constant `1.0` and scale constant `1.0`, and appends a
    new `BalancedInventoryData` entry to the matched keyed pool's `BalancedItems`. That appended entry points
    `ItmPoolDefinition` to the customization pool, leaves `InvBalanceDefinition` unset (`None`), sets `bDropOnDeath` to
    `true`, and configures `Probability` with base constant `1.0`, no base attribute (`None`), scale constant `1.0`, and
    `InitializationDefinition` set to that player class's runtime `ClassDropInitializationDefinition`.
  - **Legacy DLC pass (`WillowGlobals.LegacyPlayerClassIdentifiers`):** Runs strictly after the base pass over every
    non-None `DLCLegacyPlayerClassIdentifierDefinition` whose `AssociatedPlayerClassIdentifierPath` resolves to a
    resident `PlayerClassIdentifierDefinition`. It applies the same single-entry `BalancedItems` check, nested
    probability update, and keyed-pool append using the resolved player class's `ClassDropInitializationDefinition`.
    Afterwards, it copies any non-None `AsterClassMods` and `LobeliaClassMods` references from the legacy identifier onto
    the resolved player class identifier's corresponding `AsterClassMods` and `LobeliaClassMods` fields (supplying the
    per-class `LobeliaClassMods` references left open in `NATIVE_ITEM_RULES.md` section 3).

**Fallback when `Key` is missing (or before build / after teardown):** no entries are appended to `BalancedItems`, so
the keyed pool stays empty. At roll time, an empty `KeyedItemPoolDefinition` fails the pool gate (no reachable entry),
returns `false`, spawns nothing, and performs zero candidate-selection draws (note that `Quantity` is evaluated before
the gate per `NATIVE_LOOT.md` step 1, so a random `Quantity` can still consume a draw before the gate closes). When
referenced as a nested pool inside an outer pool, its empty `BalancedItems` causes the outer pool to treat it as absent
and give it zero share (matching `NATIVE_LOOT.md`).

**Teardown:** during `WillowGlobals`'s class-drop teardown (section 3.2), the matching cleanup clears
`InitializationDefinition` on single-entry `CharacterCustomizations` pools, clears `AsterClassMods` and
`LobeliaClassMods` on every `PlayerClassIdentifierDefinition`, and empties `BalancedItems` on every currently loaded
`KeyedItemPoolDefinition`.

### 2.3 Companion note: `CrossDLCItemPoolDefinition`

Cooked DLC startup packages also contain `CrossDLCItemPoolDefinition` instances (`Gladiolus_Startup_SF.upk`: 7;
`Lobelia_Startup_SF.upk`: 2), which subclass `ItemPoolDefinition` and add `BalancedItemsMirror` (array of
`BalancedInventoryDataMirror`: `bIsItemPool`, `ObjectName`, `ObjectPath`). A separate DLC fixup pass resolves each
mirror entry by `ObjectPath` and `ObjectName` into `BalancedItems[i].ItmPoolDefinition` (when `bIsItemPool` is true) or
`BalancedItems[i].InvBalanceDefinition` (when false) whenever `BalancedItems.Length == BalancedItemsMirror.Length`.
`SpawnBalancedInventoryFromPool` has no special branch for `CrossDLCItemPoolDefinition` and rolls its `BalancedItems`
ordinarily.

## 3. Runtime fill of class mod pools (`pools.rs:1495`, decision `2026-11-13-04`)

This section closes the open questions left in [NATIVE_ITEM_RULES.md](NATIVE_ITEM_RULES.md) section 3 (what populates
`PlayerClassIdentifiers`, what triggers the build, and whether it can run more than once).

### 3.1 Which class identifier list feeds the build

A dedicated refresh routine on `WillowGlobals` clears and repopulates three arrays by scanning every currently loaded
object of each class in memory:

1. `WillowGlobals.PlayerClassIdentifiers`: every loaded `PlayerClassIdentifierDefinition`.
2. `WillowGlobals.PlayerNameIdentifiers`: every loaded `PlayerNameIdentifierDefinition`.
3. `WillowGlobals.LegacyPlayerClassIdentifiers`: every loaded `DLCLegacyPlayerClassIdentifierDefinition`.

Therefore, `PlayerClassIdentifiers` holds **all loaded installed Vault Hunter classes**, not only active players in the
current party:

- Base `Startup.upk` holds the 4 base classes (`GD_PlayerClassId.Assassin`, `GD_PlayerClassId.Mercenary`,
  `GD_PlayerClassId.Siren`, `GD_PlayerClassId.Soldier`).
- DLC startup packages add the 2 DLC classes when loaded: `GD_TulipPackageDef.PlayerClassId.Mechromancer`
  (`DLC/Tulip/Compat/Content/Tulip_Startup_SF.upk`, also present in `Anemone_Startup_SF.upk`) and
  `GD_LilacPackageDef.PlayerClassId.Psycho` (`DLC/Lilac/Compat/Content/Lilac_Startup_SF.upk`,
  `GD_Lilac_Psycho_Streaming_SF.upk`, and `Anemone_Startup_SF.upk`). *(Updates `NATIVE_ITEM_RULES.md` section 3, whose
  DLC scan missed these `*_SF.upk` packages.)*
- DLC compatibility startup packages also supply `DLCLegacyPlayerClassIdentifierDefinition` objects (e.g. under
  `GD_AsterPackageDef.LegacyPlayerClassIDs.*`, `GD_LobeliaPackageDef.LegacyPlayerClassIDs.*`,
  `GD_OrchidPackageDef.LegacyPlayerClassIDs.*`, etc.).

### 3.2 Lifecycle triggers and re-entrancy

#### `WillowGlobals` initialization (overrides `GearboxGlobals` initialization)

- **Inputs:** Resident `WillowGlobals` (`bClassDropsInitialized`, `GlobalsDefinition`), all resident class/name/legacy
  identifier definitions, and resident global class-mod and keyed pools.
- **Observable results:** Populates the identifier arrays and, when `bClassDropsInitialized` was `false`, builds all
  class-drop weights, keyed customization pools, and global class mod pools and sets `bClassDropsInitialized = true`.
- **Side effects and observable ordering constraints:**
  - Outside editor-only mode, first refreshes `PlayerClassIdentifiers`, `PlayerNameIdentifiers`, and
    `LegacyPlayerClassIdentifiers` from all resident packages (section 3.1) and ensures `GlobalsDefinition` is loaded.
  - When `WillowGlobals.bClassDropsInitialized` is `false`, executes three build stages in order before setting
    `WillowGlobals.bClassDropsInitialized = true`:
    - Allocates each `PlayerClassIdentifiers[i].ClassDropInitializationDefinition` (`A * B`, where `A` uses
      `PlayerControllerAttributeContextResolver` + `PlayerClassAttributeValueResolver` and `B` uses
      `ClassDropWeightValueResolver`, as recorded in `NATIVE_ITEM_RULES.md` section 3).
    - Runs the keyed customization pool build and legacy `AsterClassMods`/`LobeliaClassMods` attachment (section 2.2).
    - Empties and repopulates the six global class mod pools referenced on `GlobalsDefinition` (`CommonClassMods`
      through `SlayerOfTerramorphousClassMods`), plus `GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_00_Aster` (first
      associating the 6 per-class Aster pools onto each class's `AsterClassMods` via each pool's single class mod
      balance) and `GD_Lobelia_Itempools.ClassModPools.Pool_ClassMod_Lobelia_All` when loaded. Each appended entry points
      `ItmPoolDefinition` to that player class's matching per-class pool, leaves `InvBalanceDefinition` unset (`None`),
      sets `bDropOnDeath` to `true`, and configures `Probability` with base constant `0.0`, no base attribute (`None`),
      scale constant `1.0`, and `InitializationDefinition` set to that player class's runtime
      `ClassDropInitializationDefinition`. (Only classes with all six base per-class pools non-None are added to the six
      base pools; Aster and Lobelia entries require the corresponding per-class pool to be non-None.)

#### `WillowGlobals` cleanup / teardown (overrides `GearboxGlobals` cleanup)

- **Inputs:** Resident `WillowGlobals` (`bClassDropsInitialized`, `PlayThroughBasedBalanceModifiers`).
- **Observable results:** Clears cached playthrough balance modifiers and, when `bClassDropsInitialized` is `true`,
  reverses the class-drop build and resets `bClassDropsInitialized = false`.
- **Side effects and observable ordering constraints:** When `bClassDropsInitialized` is `true`, clears
  `ClassDropInitializationDefinition`, empties the 6 global class mod pools plus Aster/Lobelia pools, empties all
  resident `KeyedItemPoolDefinition` pools, and sets `bClassDropsInitialized = false`; also clears
  `WillowGlobals.PlayThroughBasedBalanceModifiers`. Because teardown clears `bClassDropsInitialized`, the build **can
  run again** on a subsequent initialization cycle and cannot double-populate within one cycle.

#### DLC mount / unmount refresh callback

- **Inputs:** DLC manager mount/refresh event.
- **Observable results:** Re-runs the identifier-array refresh (`PlayerClassIdentifiers`, `PlayerNameIdentifiers`,
  `LegacyPlayerClassIdentifiers`) and clears `PlayThroughBasedBalanceModifiers` so playthrough balance modifiers are
  lazily re-indexed on next query. Does **not** re-run the guarded `bClassDropsInitialized` pool fill.

## 4. Shared playthrough balance-modifier lookup (`BalanceModifierDefinition`)

Both `GetUncommonChestItemPoolWeightMultiplier` (section 5) and `GetAmmoDropsPerPlayerMultiplier` (section 6) share two
internal helpers:

### 4.1 `WillowGlobals` playthrough modifier table (`PlayThroughBasedBalanceModifiers`)

Given a 0-based `playthrough_index`, the lookup returns `None` when no active world or no `WillowGlobals` exists. When
`WillowGlobals.PlayThroughBasedBalanceModifiers` is empty, it lazily allocates four `None` slots (indices `0..=3`,
matching `GlobalsDefinition.MaxAllowedPlayThroughs = 4`): normal game runs walk active DLC
`DownloadableBalanceModifierDefinition` entries and place each non-None `BalanceModifier` at index
`BalanceModifier.PlaythroughToBalance - 1` when that index falls in `0..=3`, while editor builds scan all loaded
`BalanceModifierDefinition` objects and place each at `PlaythroughToBalance - 1` when in `0..=3`. Finally, the helper
returns `PlayThroughBasedBalanceModifiers[playthrough_index]` when `0 <= playthrough_index <
PlayThroughBasedBalanceModifiers.Length`, and `None` otherwise — **with no clamping and no wrapping**.

### 4.2 `BalanceModification` stage lookup

Given `(playthrough_index, game_stage)`, the lookup retrieves `mod_def =
GetBalanceModifierForPlaythrough(playthrough_index)` and returns `None` if `mod_def` is `None` or
`mod_def.BalanceModifiers` is empty. Otherwise it scans `mod_def.BalanceModifiers` **backwards** from the last entry
(`len - 1` down to `0`) and returns the first entry with `MinEffectiveLevel <= game_stage`, or `None` if no entry
matches (for example `game_stage < 50` against stock `BalanceMod_PT3`).

### 4.3 Stock cooked data (`GD_Playthrough3Tuning.Balance.BalanceMod_PT3`)

On a full install with UVHM Pack 1 (`Gladiolus`), `DLC/Gladiolus/Compat/Content/Gladiolus_Startup_SF.upk` exports
`GD_GladiolusPackageDef.DownloadBalanceModDef_Gladiolus`, whose `BalanceModifier` points to
`GD_Playthrough3Tuning.Balance.BalanceMod_PT3` (`PlaythroughToBalance = 3`, landing at 0-based index `2`). No other
package in `Startup.upk` or any installed DLC exports a `BalanceModifierDefinition` (indices `0`, `1`, and `3` remain
`None`; `Lobelia` and `Anemone` export `DownloadableBalanceModifierDefinition` objects with only level-cap increases
and no `BalanceModifier`).

The cooked values of `GD_Playthrough3Tuning.Balance.BalanceMod_PT3` (all plain constants with `BaseValueAttribute =
None`, `InitializationDefinition = None`, `BaseValueScaleConstant = 1.0`):

| Field / Entry | Cooked value | Notes |
|---|---|---|
| `PlaythroughToBalance` | `3` | Maps to 0-based playthrough index `2` (UVHM / PT3) |
| `ChestItemPool_Weight_2_Uncommon_PT1_Multiplier` | `1.0` (untagged -> `Default__BalanceModifierDefinition`) | Used when `playthrough == 0` |
| `ChestItemPool_Weight_2_Uncommon_PT2_Multiplier` | `0.45` (`0.449999988` f32) | Used when `playthrough == 1` |
| `BalanceModifiers[0]` (`MinEffectiveLevel = 50`) | `AmmoDropsPerPlayerMultiplier = 3.0`, `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier = 0.18` (`0.180000007` f32) | Applies in PT3 for `50 <= GameStage <= 60` |
| `BalanceModifiers[1]` (`MinEffectiveLevel = 61`) | `AmmoDropsPerPlayerMultiplier = 3.0`, `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier = 0.075` (`0.075000003` f32) | Applies in PT3 for `61 <= GameStage <= 72` |
| `BalanceModifiers[2]` (`MinEffectiveLevel = 73`) | `AmmoDropsPerPlayerMultiplier = 3.0`, `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier = 0.0375` (`0.0375000015` f32) | Applies in PT3 for `GameStage >= 73` |

## 5. Uncommon chest multiplier (`GetUncommonChestItemPoolWeightMultiplier`, `pools.rs:1598`)

`BalanceModifierDefinition.GetUncommonChestItemPoolWeightMultiplier(int GameStage)` determines the 0-based playthrough
index from local player 0's `WillowPlayerController.GetCurrentPlaythrough()`, falling back to `0` if there is no active
world, no local player 0, or a non-`WillowPlayerController` actor, with a default multiplier of `1.0`.

- **When `playthrough >= 2`:** looks up the `BalanceModification` entry via section 4.2 for `(playthrough, GameStage)`
  and, when found, evaluates `entry.ChestItemPool_Weight_2_Uncommon_PT3_Multiplier` with **no context** (`None`); when
  no entry matches, keeps `1.0`.
- **When `playthrough < 2`:** looks up `mod_def = GetBalanceModifierForPlaythrough(2)` (hardcoded index `2`, i.e.,
  PT3's `BalanceModifierDefinition`). When `mod_def` is non-`None`, evaluates
  `mod_def.ChestItemPool_Weight_2_Uncommon_PT1_Multiplier` (for `playthrough == 0`) or
  `mod_def.ChestItemPool_Weight_2_Uncommon_PT2_Multiplier` (for `playthrough == 1`) with no context; negative
  playthrough values or an absent `mod_def` keep `1.0`.
- **Near-zero guard:** before returning, if `abs(result) < 1e-8`, replaces `result` with `1.0`.

**Player count:** player count is not directly read by this native (it would matter only if an
`AttributeInitializationData` referenced a player-count attribute, which stock `BalanceMod_PT3` does not).

**Call site in `SpawnBalancedInventoryFromPool`:** consulted only on nested-pool entries when the outer pool's
`bEligibleForUncommonWeightMultiplier` is `true` and the entry's `Probability.InitializationDefinition` is non-None
with object name `Weight_2_Uncommon`; multiplies the evaluated entry weight in single precision. Census across
`Startup.upk` (826 pools), `Gladiolus_Startup_SF.upk` (39 pools), and `Lobelia_Startup_SF.upk` (36 pools) found **0**
pools setting `bEligibleForUncommonWeightMultiplier = true`.

## 6. Per-player ammo multiplier (`GetAmmoDropsPerPlayerMultiplier`, `pools.rs:1801`)

`BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier(Object Context, int GameStage)` checks the active world,
local player 0, and cast to `WillowPlayerController` to read `playthrough = controller.GetCurrentPlaythrough()`,
returning `1.0` if any check fails or if `playthrough < 2` (covering negative values, `0`, and `1`). For
`playthrough >= 2`, it looks up the `BalanceModification` entry via section 4.2 for `(playthrough, GameStage)`:
because section 4.1 indexes `PlayThroughBasedBalanceModifiers[playthrough]` directly without clamping or wrapping, any
unpopulated slot (`playthrough == 3` on stock data), out-of-range index (`playthrough >= 4`), or unmatched stage
(`GameStage < 50` on stock `BalanceMod_PT3`) yields `None` and returns `1.0`. When an entry matches, it evaluates
`entry.AmmoDropsPerPlayerMultiplier` with the caller's `Context` and returns the result directly (**with no
`abs(result) < 1e-8` guard**, unlike `GetUncommonChestItemPoolWeightMultiplier`).

**Call-site detail (`WillowPawn.DropLootOnDeath`, script):** `DropLootOnDeath` checks `PoolProbability`'s
`InitializationDefinition.Name == 'AmmoDrops_PerPlayer'`, caches `GetAmmoDropsPerPlayerMultiplier(Controller,
GetGameStage())` on the first such pool per death (note: passes `GetGameStage()`, not `GetGameStageForSpawnedInventory()`),
and multiplies the evaluated `PoolProbability` by that cached float.

## 7. `bAutoReadyItems` readied roll (`WillowPawn.AddPoolItems`, `pools.rs:1830`)

Inspecting `WillowPawn.AddDefaultInventory` and `WillowPawn.AddPoolItems(out array<ItemPoolInfo> ItemsToAdd, bool
bReadiedItems)` from `WillowGame.upk` settles the readied roll completely:

- **`WillowPawn.AddDefaultInventory`** invokes `AddPoolItems(ItemPoolList, true)`, then calls `AddDefaultWeapon()` when
  `Weapon` is still `None`, and finishes with `RefreshPawnGearLikenessComponents()`.
- **`WillowPawn.AddPoolItems(ItemsToAdd, bReadiedItems)`** captures `game_stage = GetGameStageForSpawnedInventory()`
  and `awesome = GetAwesomeLevel()`, then iterates `ItemsToAdd` in index order. For each entry, it checks
  `pool.bAutoReadyItems == bReadiedItems` (a `None` pool evaluates the flag as `false`, skipping it when `bReadiedItems`
  is true); non-matching entries are skipped immediately without drawing `FRand()` or evaluating `PoolProbability`. For
  every matching entry, **`PoolProbability` IS tested (not bypassed)**: it unconditionally draws `r = FRand()` first,
  then evaluates `chance = AttributeInitializationDefinition.EvaluateInitializationData(ItemsToAdd[i].PoolProbability,
  Controller)` without applying `GetAmmoDropsPerPlayerMultiplier`, and fires the pool if and only if **`chance > 0.0`
  and `r <= chance`** (inclusive upper bound). When firing, it calls `ItemPool.SpawnBalancedInventoryFromPool(pool,
  game_stage, awesome, Self, SpawnedInventory)` with omitted optional arguments (no variance formula, default
  `OuterPoolChance = 1.0`, default `bInventoryMayDropOnDeath = true`), calls `inv.GiveTo(Self, pool.bAutoReadyItems)`
  for each spawned item, and clears `SpawnedInventory`.

**Draw-order detail shared with `DropLootOnDeath`:** inspecting `WillowPawn.DropLootOnDeath` shows the exact same
order: for every pool whose `bAutoReadyItems == false`, `FRand()` is drawn **before** evaluating
`PoolProbability` and **before** checking `chance > 0.0`. Thus in stock UnrealScript, a listed pool whose
`bAutoReadyItems` matches the pass still consumes one `FRand()` draw even when `chance <= 0.0`.

## 8. Single-precision draw past every interval (`pools.rs:1885,1895`)

Both `ItemPool.SpawnBalancedInventoryFromPool` and `ItemPool.SpawnBalancedInventoryFromInventoryBalanceDefinition` call
matching single-precision weighted-pick helpers (reconciling [NATIVE_LOOT.md](NATIVE_LOOT.md)'s earlier `/ 32767`
shorthand). Each draw computes `r = total_weight * (float(rand()) * (1.0 / 32767.0))` in single precision — multiplying
by the single-precision reciprocal constant `3.0518509e-05` rather than dividing by `32767.0` — and walks active
candidates in list order with a single-precision accumulator `running` starting at `0.0`: candidate `i` with weight `w`
matches when `running <= r <= running + w` (writing candidate `i` to the output parameter and returning `true`),
otherwise `running` advances by `w`.

**IEEE-754 rounding note (reciprocal multiply vs division):** in IEEE-754 single precision, `32767.0 * (1.0 / 32767.0)`
equals `1.0` exactly, so right-associated `total_weight * (float(rand()) * (1.0 / 32767.0))` evaluates to
`total_weight` at the maximum draw `rand() == 32767` (and stays at or below `total_weight` for every valid `rand()`
value). When `total_weight` and `running` sum the same positive weights in the same order, the final interval endpoint
equals `total_weight` bit-for-bit, so right-associated reciprocal multiplication lands on (or inside) the final closed
interval rather than overshooting by 1 ULP the way single-precision division `(total_weight * float(rand())) / 32767.0`
can (for example the existing two-weight fixture at `crates/ow-items/src/pools.rs:3199-3200` at `rand = 32767`, which
overshoots under division but selects candidate `1` under right-associated reciprocal multiplication).

**Past every interval (or empty list):** if no candidate matches — because the candidate list is empty, or because a
draw value `r` falls strictly past the final accumulated `running` — the helper **returns `false`** without selecting
the last candidate and without retrying. On a `false` return, that iteration of the `Quantity` loop spawns **nothing**,
sets the native's overall boolean return flag to `false`, and continues executing any remaining `Quantity` iterations.

## 9. Untagged class and struct defaults (`pools.rs:364,373,391,1346`)

### 9.1 `ItemPoolPartDefinition` check

No class or struct named `ItemPoolPartDefinition` exists in `WillowGame.upk` or `Engine.upk`. The pool classes in
`WillowGame.upk` are `ItemPoolDefinition`, `KeyedItemPoolDefinition` (extends `ItemPoolDefinition`),
`CrossDLCItemPoolDefinition` (extends `ItemPoolDefinition`), `ItemPoolListDefinition`, and `ItemPool` (which declares
the `ItemPoolInfo` struct).

### 9.2 Cooked class default objects (`WillowGame.upk`)

| Class default object | Tagged properties | Untagged fields (zero / inherited) |
|---|---|---|
| `Default__ItemPoolDefinition` | `CheatSpawnLevel = (0.0, None, None, 1.0)`, `bAutoReadyItems = true`, `bSupportsGameStageVariance = true`, `Quantity = (1.0, None, None, 1.0)` | `bDisablePhysicsDrop = false`, `bShopsHaveInfiniteQuantity = false`, `bEligibleForUncommonWeightMultiplier = false`, `BalancedItems = []`, `MinGameStageRequirement = None`, `MaxGameStageRequirement = None` |
| `Default__KeyedItemPoolDefinition` | *(none)* | Inherits all `Default__ItemPoolDefinition` fields; `Key = 0` |
| `Default__CrossDLCItemPoolDefinition` | *(none)* | Inherits all `Default__ItemPoolDefinition` fields; `BalancedItemsMirror = []` |
| `Default__ItemPoolListDefinition` | *(none)* | `ItemPoolIncludedLists = []`, `ItemPools = []` |
| `Default__AIPawnBalanceDefinition` | `DefaultExpLevel = (0.0, None, None, 1.0)`, `BaseItemGameStage = IGSS_GameStageOfBalancedActor`, `ItemGameStageOffset = (0.0, None, None, 1.0)` | `DefaultItemPoolIncludedLists = []`, `DefaultItemPoolList = []`, `PlayThroughs = []` |
| `Default__BalanceModifierDefinition` | `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs = [0.075, 0.1]`, `GearDrops_CommonWeightModifier_PT1_BaseValueOverride = (1.0, None, None, 1.0)`, `..._PT2_... = (0.35, None, None, 1.0)`, `ChestItemPool_Weight_2_Uncommon_PT1_Multiplier = (1.0, None, None, 1.0)`, `..._PT2_... = (1.0, None, None, 1.0)` | `PlaythroughToBalance = 0`, `BalanceModifiers = []` |

### 9.3 Cooked `Core.ScriptStruct` default property streams (`WillowGame.upk`, `Engine.upk`)

In UE3, an untagged struct property or an untagged field inside a struct element takes its default from the cooked
`Core.ScriptStruct` default-property stream:

| Struct | Default field values | Impact on `pools.rs` |
|---|---|---|
| `Engine.AttributeInitializationDefinition.AttributeInitializationData` | `BaseValueConstant = 0.0`, `BaseValueAttribute = None`, `InitializationDefinition = None`, `BaseValueScaleConstant = 1.0` | Resolves `pools.rs:391`: an untagged `AttributeInitializationData` struct on any class chain evaluates to `0.0` (not `NotYet`). |
| `WillowGame.ItemPool.ItemPoolInfo` | `ItemPool = None`, `PoolProbability = (0.0, None, None, 1.0)` | Resolves `pools.rs:1346,1842`: an untagged `PoolProbability` evaluates to `0.0` (the listed pool does not fire). |
| `WillowGame.ItemPoolDefinition.BalancedInventoryData` | `ItmPoolDefinition = None`, `InvBalanceDefinition = None`, `Probability = (1.0, None, None, 1.0)`, `ProbabilityDisplayString = ""`, **`bDropOnDeath = true`** | Resolves `pools.rs:1346,1359` and `PoolDrop::drop_on_death`: an untagged `Probability` evaluates to **`1.0`** (not `0.0`), and an untagged `bDropOnDeath` is **`true`** (not `None`/`false`). |
| `WillowGame.AIPawnBalanceDefinition.AIPawnPlayThroughData` | `PlayThrough = 0`, `DisplayName = ""`, `TransformedNames = []`, `OnSpawnCustomizations = []`, `AttributeStartingValues = []`, `CustomItemPoolIncludedLists = []`, `CustomItemPoolList = []`, `MeshMaterial = None` | Empty arrays fall back to `DefaultItemPoolIncludedLists` / `DefaultItemPoolList`. |
| `WillowGame.BalanceModifierDefinition.BalanceModification` | `MinEffectiveLevel = 0`, all float multipliers `= 1.0`, `AmmoDropsPerPlayerMultiplier = (1.0, None, None, 1.0)`, `GearDrops_CommonWeightModifier_PT3_BaseValueOverride = (0.075, None, None, 1.0)`, `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier = (1.0, None, None, 1.0)`, arrays `= []` | Untagged `AmmoDropsPerPlayerMultiplier` or `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier` on a `BalanceModification` element defaults to `1.0`. |

## 10. Off implementer contracts and synthetic test cases (UNVERIFIED)

**`ParityMode::Reference` is unchanged** for every item in this note (it remains the Python oracle reproduction).
**No Hub presentation stand-ins are required:** all seven gaps resolve to exact native, script, or cooked-package
rules.

**Code-path map on `origin/main` (`7292d79c`) and where mode-specific routing is required:**

- **Standalone `ow-items` roller (`crates/ow-items/src/pools.rs`):** Owns all seven `NotRead` gaps (`pools.rs:364, 373,
  391, 1346, 1479, 1495, 1598, 1801, 1830, 1885/1895`). In `roll_pool` (`pools.rs:1222-1249`), `ParityMode::Reference`
  already dispatches to `reference_drops` (rejecting `Listing::Death`, `Listing::Readied`, and `variance.is_some()` with
  `ItemError::WrongMode`), so the `Off` roller (`single_draw`, `source`, `entries`, `has_entries`, multiplier queries)
  is already Off-only; only shared `PoolData` / `DEFAULT_CHAIN` default-lookup changes need care to keep
  `ParityMode::Reference` unchanged. Because `roll_pool` returns `Result<Vec<PoolDrop>, ItemError>` with no success
  boolean, a pick miss in standalone `ow-items` skips spawning for that iteration and continues remaining `Quantity`
  iterations (no `false` boolean is returned on the standalone API). On `origin/main` (`7292d79c`), `single_draw`
  (`pools.rs:1885`) currently divides by `32_767.0` and returns `NotYet::NotRead` on an interval miss,
  `Listing::Readied` (`pools.rs:1829`) refuses with `NotRead`, and `Listing::Death` (`pools.rs:1858-1863`) currently
  evaluates `PoolProbability` before drawing `FRand()` and skips the draw at `chance <= 0.0`.
- **VM `SpawnBalancedInventoryFromPool` Off native (`crates/ow-combat/src/loot.rs:1788-1800, 1881-1900`):** Runs only on
  the `ParityMode::Off` path (`spawn_from_pool_off`), already records a failed pick (`Ok(false)`) to mark the native's
  boolean return `false` while continuing remaining `Quantity` iterations (`loot.rs:1798-1800`), and currently computes
  `total * f32::from(rand15) / 32_767.0` (`loot.rs:1788`, needing only the right-associated reciprocal-multiply update,
  with no new mode branch).
- **VM `SpawnBalancedInventoryFromInventoryBalanceDefinition` native (`crates/ow-inventory/src/spawn.rs:375-398`):**
  Calls the shared double-precision `pick_candidate` helper with **no `ParityMode` branch at that call site**
  (`spawn.rs:375-398` serves both `Reference` and `Off`). Switching the VM balance-spawn native to the single-precision
  reciprocal-multiply picker in `ParityMode::Off` (and marking its boolean return `false` on a miss while continuing
  remaining `Quantity` iterations) **requires explicit `ParityMode::Off` routing** (`vm.parity == ParityMode::Off`) so
  `ParityMode::Reference` stays unchanged.

**Preflight, residency, and partial-write discipline:** read-only pool evaluation, balance-modifier queries, and default
lookups perform zero mutations on refusal, checking residency of referenced pool, class-identifier, customization, and
balance-modifier objects only as each is dereferenced (never pre-loading unreachable entries). On mutating paths
(`WillowGlobals` class-drop init/teardown and multi-item `AddPoolItems` / `SpawnBalancedInventoryFromPool` loops),
preflight referenced targets before the first write whenever possible; as in the landed pool native
(`crates/ow-combat/src/loot.rs:1881-1886` using `ow_world::pools::Counters` and `after_partial_writes()` at
`crates/ow-world/src/pools.rs:900-945`), committed heap writes, RNG draws, and definition-store load transitions all
count as observable side effects, so any `NotYet` raised after any of those counters has moved is prefixed via
`after_partial_writes()` while preserving its `Missing` kind.

1. **Keyed pools (`pools.rs:1479`, Off):**
   - When runtime class-drop initialization has been applied over the loaded `PlayerClassIdentifierDefinition` and
     `DLCLegacyPlayerClassIdentifierDefinition` objects, populate each `KeyedItemPoolDefinition`'s `BalancedItems` by
     matching `ItemPoolKey == Key` (only when `CustomizationItemPool.BalancedItems.Length == 1`), weighting each entry
     by the class's `ClassDropInitializationDefinition` (`A * B`) and setting `bDropOnDeath = true`.
   - When no entry matches `Key` (or before initialization), treat `BalancedItems` as empty (gate fails, spawns
     nothing, zero share when nested).
   - **Synthetic tests:** keyed pool with matching `Key` rolls the associated class customization pool weighted by
     `A * B`; keyed pool with unmatched `Key` (and constant `Quantity`) returns empty with zero candidate-selection RNG
     draws (while a random `Quantity` still draws before the gate per `pools.rs:1682-1693`); nested unmatched keyed pool
     takes zero share in an outer pool.
2. **Class mod pools (`pools.rs:1495`, Off):**
   - Populate `PlayerClassIdentifiers` from all loaded `PlayerClassIdentifierDefinition` objects in the active package
     set (4 base classes when scanning `Startup.upk` alone; 6 when Tulip and Lilac startup packages are included).
   - Populate the six global class mod pools (`GlobalsDefinition.CommonClassMods`..`SlayerOfTerramorphousClassMods`),
     plus `Pool_ClassMod_00_Aster` and `Pool_ClassMod_Lobelia_All` when loaded, with one entry per qualifying class
     weighted by `A * B` (`k * f` = `k * ClassDropChance[n - 1]` for `k >= 1`, `(1 - n * f) / C` for `k == 0`, `C =
     PlayerClassIdentifiers.Length`, `bDropOnDeath = true`, matching `NATIVE_ITEM_RULES.md` section 3).
   - **Synthetic tests:** solo Maya with 4 loaded classes yields weights `0.5` (Siren) and `0.125` (each other class)
     under a non-controller context and `1 * 0.5` Siren-only under a controller context; two Sirens in a 2-player party
     (`k = 2, n = 2, f = 0.33`) yields `2 * 0.33 = 0.66` for Siren; 6 loaded classes changes non-present solo class
     weight to `(1 - 0.5) / 6`; idempotent across teardown and re-init.
3. **Uncommon chest multiplier (`pools.rs:1598`, Off):**
   - Implement section 5 directly against the loaded `BalanceModifierDefinition` table (indexed by
     `PlaythroughToBalance - 1`, length 4, indices `0..=3`, no clamp/wrap). Without a loaded slot `2`
     (`BalanceMod_PT3`) modifier, branches that consult slot `2` (PT1, PT2, and PT3) return `1.0`, while slot `3` is
     still looked up independently at `PlayThroughBasedBalanceModifiers[3]`. With `BalanceMod_PT3` loaded: PT1 = `1.0`,
     PT2 = `0.45`, PT3 = `1.0` (`stage < 50`), `0.18` (`50..=60`), `0.075` (`61..=72`), `0.0375` (`>= 73`); negative or
     out-of-range (`>= 4`) playthrough returns `1.0`; slot `3` is empty (`None`) in stock data (returning `1.0`), whereas
     a populated synthetic slot `3` (`PlaythroughToBalance = 4`) is evaluated via section 4.2 regardless of whether slot
     `2` is present; `abs(v) < 1e-8` clamps to `1.0`.
   - **Synthetic tests:** cover PT1, PT2, PT3 at stages `49`, `50`, `61`, `73`, playthrough `-1` and `4` (out of range),
     unpopulated slot `3` (stock data -> `1.0`), a populated synthetic slot `3` (`PlaythroughToBalance = 4`) with slot
     `2` (`BalanceMod_PT3`) **absent** returning a non-`1.0` stage multiplier, missing slot `2` modifier for PT1/PT2/PT3
     (`1.0`), and near-zero `< 1e-8` clamping to `1.0`.
4. **Per-player ammo multiplier (`pools.rs:1801`, Off):**
   - Implement section 6 directly: `playthrough < 2`, out-of-range `playthrough >= 4`, an unpopulated slot for the
     queried playthrough (`slot 2` absent when `playthrough == 2`, or `slot 3` unpopulated on stock data when
     `playthrough == 3`), or `GameStage < MinEffectiveLevel` all return `1.0`. For `playthrough == 2` with
     `BalanceMod_PT3` and `GameStage >= 50` (or `playthrough == 3` with a populated synthetic slot `3`, independent of
     whether slot `2` is present), evaluates `AmmoDropsPerPlayerMultiplier` (`3.0` in stock data, with no `1e-8` clamp).
   - **Synthetic tests:** PT1/PT2 return `1.0`; PT3 at stage `49` returns `1.0`; PT3 at stages `50`, `61`, `73` returns
     `3.0`; unpopulated slot `3`, `-1`, and `4` return `1.0`; a populated synthetic slot `3` (`PlaythroughToBalance =
     4`) with slot `2` (`BalanceMod_PT3`) **absent** returns a non-`1.0` stage multiplier; synthetic entry with `0.0`
     returns `0.0` (verifying no `1e-8` clamp).
5. **Readied roll (`Listing::Readied`, `pools.rs:1829-1835`, proposed follow-up Off contract):**
   - *(Current `origin/main` `7292d79c`: `Listing::Readied` refuses with `NotRead` at `pools.rs:1829`, and the standalone
     `Listing::Death` path at `pools.rs:1858-1863` currently evaluates `PoolProbability` first and skips the `FRand()`
     draw when `chance <= 0.0`. `ParityMode::Reference` rejects `Listing::Death` and `Listing::Readied` at
     `pools.rs:1232` and remains unchanged.)*
   - In the proposed Off implementation, keep listed pools where `bAutoReadyItems == true` (class default `true`). For
     each matching entry, **unconditionally draw `r = FRand()` first**, then evaluate `PoolProbability` (no
     `AmmoDrops_PerPlayer` multiplier), and fire iff `chance > 0.0` and `r <= chance` (matching section 7's script
     bytecode order for both `AddPoolItems` and `DropLootOnDeath`, so a matching entry with `chance <= 0.0`
     unconditionally consumes one `FRand()` draw).
   - **Synthetic tests:** `bAutoReadyItems == true` pool with `PoolProbability = 0.0` does not fire and unconditionally
     consumes one `FRand()` draw; non-matching `bAutoReadyItems == false` entry is skipped with zero `FRand()` draws;
     pool with `PoolProbability = 1.0` fires; `AmmoDrops_PerPlayer` initialization definition is NOT scaled by
     `GetAmmoDropsPerPlayerMultiplier` in `Listing::Readied`.
6. **Single-precision draw past every interval (`pools.rs:1885,1895`, `loot.rs:1788`, `spawn.rs:375`, Off):**
   - Use right-associated `r = total * (float(rand) * (1.0 / 32767.0))` in single precision (reciprocal constant
     `3.0518509e-05`). Apply in Off mode in `ow-items/src/pools.rs:1885` (already Off-only),
     `ow-combat/src/loot.rs:1788` (already Off-only), and `ow-inventory/src/spawn.rs:375` (requiring an explicit
     `vm.parity == ParityMode::Off` branch so `Reference`'s double-precision picker stays unchanged).
   - Return an optional candidate index (`None` when the candidate list is empty or `r` falls strictly past every
     accumulated closed interval). When `None`, skip spawning for that iteration and continue remaining `Quantity`
     iterations; on the VM natives (`loot.rs` and `spawn.rs`), also mark the native's boolean return value `false`
     (whereas standalone `ow-items::pools::roll_pool` returns `Result<Vec<PoolDrop>, ItemError>` with no boolean return).
   - **Synthetic tests:** (a) because single-precision `32767.0 * (1.0 / 32767.0) == 1.0` makes right-associated
     `total * (float(rand) * (1.0 / 32767.0))` land on `total` at `rand = 32767`, test the existing two-weight fixture at
     `crates/ow-items/src/pools.rs:3199-3200` at `rand = 32767` to confirm right-associated reciprocal multiplication
     lands on the final closed endpoint (`Some(1)`) instead of overshooting by 1 ULP as division did; (b) test the miss
     path directly on the interval-walk helper with `r` strictly past the final accumulated sum (for example
     `r = total.next_up()`) to confirm it returns `None` without selecting the last candidate or retrying; and (c) test
     loop continuation with a **gate-passing** fixture (`Quantity = 2`, non-empty candidate list) where iteration 1
     injects a picker miss (`None`) and iteration 2 returns a valid candidate hit, asserting iteration 1 spawns nothing,
     iteration 2 spawns once, and the overall VM native boolean return stays `false` (and on standalone `ow-items`,
     `roll_pool` returns the single drop from iteration 2).
7. **Untagged class and struct defaults (`pools.rs:364,373,391,1346`, Off):**
   - Extend `DEFAULT_CHAIN` so `CrossDLCItemPoolDefinition` chains to `ItemPoolDefinition`.
   - Apply cooked struct defaults from section 9.3: untagged `AttributeInitializationData` = `(0.0, None, None, 1.0)`,
     untagged `ItemPoolInfo.PoolProbability` = `(0.0, None, None, 1.0)`, untagged `BalancedInventoryData.Probability` =
     `(1.0, None, None, 1.0)`, and untagged `BalancedInventoryData.bDropOnDeath = true` (eliminating `None` on
     `PoolDrop::drop_on_death`).
   - **Synthetic tests:** untagged `ItemPoolInfo.PoolProbability` evaluates to `0.0` (never fires); untagged
     `BalancedInventoryData.Probability` evaluates to `1.0` and `bDropOnDeath` resolves to `true`; untagged
     `ItemPoolDefinition.Quantity` inherits `1.0` from `Default__ItemPoolDefinition`; untagged `CrossDLCItemPoolDefinition`
     fields inherit `Default__ItemPoolDefinition`.

## 11. Live bl-sdk confirmation checks (not yet run)

1. **Keyed pools:** after loading a save, inspect `GD_CustomItemPools_MainGame.Rewards.BanditCommon.BalancedItems` and
   an unmatched/custom `KeyedItemPoolDefinition` via bl-sdk to confirm `BalancedItems` entries match loaded
   `PlayerClassIdentifiers` + `LegacyPlayerClassIdentifiers`, each with `bDropOnDeath == true` and
   `Probability.InitializationDefinition == ClassDropInitializationDefinition`.
2. **Class mod pool fill & triggers:** inspect `WillowGlobals.PlayerClassIdentifiers` (expect 4 without Mechromancer /
   Psycho DLCs, 6 with both loaded), `WillowGlobals.bClassDropsInitialized`, and `Pool_ClassMod_01_Common.BalancedItems`
   after startup and after returning to main menu / reloading a save.
3. **Uncommon chest & per-player ammo multipliers:** call
   `BalanceModifierDefinition.GetUncommonChestItemPoolWeightMultiplier(stage)` and
   `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier(pc, stage)` in PT1, PT2, and PT3 at stages `49`, `50`,
   `61`, and `73` (confirming `1.0` / `0.45` / `1.0, 0.18, 0.075, 0.0375` for uncommon chest and `1.0` / `1.0` / `1.0,
   3.0, 3.0, 3.0` for ammo drops).
4. **Readied roll (`AddPoolItems`):** hook `WillowPawn.AddPoolItems` on an enemy spawn with a `bAutoReadyItems = true`
   pool whose `PoolProbability` is `0.0` vs `1.0` to confirm `PoolProbability` gates the roll and `FRand()` is invoked
   before the `chance > 0.0` check.
5. **Single-precision draw past interval:** invoke `ItemPool.SpawnBalancedInventoryFromPool` with crafted weights and
   RNG state that places `r` past the final accumulated interval (or inspect return value `false` with zero spawned
   items on a single-draw pool) to confirm no fallback to the last candidate and no retry.
6. **Untagged defaults:** spawn/inspect fresh default-constructed `ItemPoolInfo` and `BalancedInventoryData` structs in
   UnrealScript/bl-sdk to confirm `ItemPoolInfo.PoolProbability.BaseValueConstant == 0.0`,
   `BalancedInventoryData.Probability.BaseValueConstant == 1.0`, and `BalancedInventoryData.bDropOnDeath == true`.
