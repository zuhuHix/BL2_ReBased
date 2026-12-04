# Item pool roll gaps: keyed pools, class mod pool fill, balance modifiers, readied rolls, interval miss, and untagged defaults (2026-12-04)

AI-assisted (Antigravity), analyst lane `ANALYST-ITEM-POOL-ROLL-GAPS`, decision
`docs/decisions/2026-12/2026-12-04-NNN-record-item-pool-roll-gaps.md`. Read from the game executable with Ghidra
(`tools/ghidra/run.ps1 -ReadOnly` under the machine lock), from UnrealScript bytecode with `research/script_disasm.py`,
and from cooked packages (`WillowGame.upk`, `Engine.upk`, `Startup.upk`, and installed DLC packages) with `ow-package`
and `tools/ghidra/class_layout.py`. Written in our own words: no decompiler output, pseudo-code, addresses, or listing
structure is reproduced here, and raw output stays under ignored `local/analysis/itempools/`. **Every rule is UNVERIFIED
in the running game.** Section 11 gives the bl-sdk checks that would confirm them.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules from this note
alone.

## 1. Summary

This note closes all seven remaining `NotYet::NotRead` loot-pool roll gaps in `crates/ow-items/src/pools.rs` (Phase 4
loot path), extending [NATIVE_LOOT.md](NATIVE_LOOT.md) and [NATIVE_ITEM_RULES.md](NATIVE_ITEM_RULES.md):

| Gap | `pools.rs` site | Rule summary | Confidence | Status |
|---|---|---|---|---|
| 1 | Keyed pools (`pools.rs:1479`) | `KeyedItemPoolDefinition` has no roll-time special case; it rolls strictly over `BalancedItems`. During `WillowGlobals` initialization (`bClassDropsInitialized`), a build pass indexes loaded keyed pools by `Key` and appends matching entries from `PlayerClassIdentifiers[*].CharacterCustomizations` and `LegacyPlayerClassIdentifiers[*].CharacterCustomizations` weighted by each class's `ClassDropInitializationDefinition`. Unmatched keys leave `BalancedItems` empty (pool gate fails, zero draws, zero share when nested). | high | UNVERIFIED |
| 2 | Class mod pool runtime fill (`pools.rs:1495`, dec `2026-11-13-04`) | `WillowGlobals` populates `PlayerClassIdentifiers`, `PlayerNameIdentifiers`, and `LegacyPlayerClassIdentifiers` by scanning all loaded instances in memory (all loaded installed classes, not only active players: 4 in `Startup.upk`, plus Mechromancer and Psycho in `Tulip_Startup_SF.upk` / `Lilac_Startup_SF.upk` / `Anemone_Startup_SF.upk`). Triggered during `WillowGlobals` initialization (guarded by `bClassDropsInitialized`), undone by `WillowGlobals` teardown (clears guard so it can re-run on the next initialization cycle). DLC mount/unmount refreshes the identifier arrays and clears cached balance modifiers. | high | UNVERIFIED |
| 3 | Uncommon chest multiplier (`pools.rs:1598`) | `BalanceModifierDefinition.GetUncommonChestItemPoolWeightMultiplier(GameStage)`: reads local player 0's 0-based playthrough index (`0` if no active world/player). For `playthrough >= 2`, scans `PlayThroughBasedBalanceModifiers[playthrough].BalanceModifiers` backwards for the first entry with `MinEffectiveLevel <= GameStage` and evaluates `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier` with no context (`0.18` at 50, `0.075` at 61, `0.0375` at 73 in `BalanceMod_PT3`). For `playthrough == 0` or `1`, evaluates `ChestItemPool_Weight_2_Uncommon_PT1_Multiplier` (`1.0`) or `_PT2_Multiplier` (`0.45`) from index `2` (`BalanceMod_PT3`). Missing object, unmatched stage (`< 50` in PT3), negative or out-of-range playthrough, or `abs(result) < 1e-8` yields `1.0`. | high | UNVERIFIED |
| 4 | Per-player ammo multiplier (`pools.rs:1801`) | `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier(Context, GameStage)`: returns `1.0` when no active world/player or `playthrough < 2` (including negative). For `playthrough >= 2`, looks up `PlayThroughBasedBalanceModifiers[playthrough]` directly (no clamping or wrapping; index `3` or `>= 4` returns `1.0`), scans `BalanceModifiers` backwards for `MinEffectiveLevel <= GameStage`, and evaluates `AmmoDropsPerPlayerMultiplier` with `Context` (`3.0` for levels 50, 61, 73 in `BalanceMod_PT3`; no `1e-8` clamp; unmatched stage `< 50` returns `1.0`). | high | UNVERIFIED |
| 5 | `bAutoReadyItems` readied roll (`pools.rs:1830`) | Script `WillowPawn.AddPoolItems(ItemsToAdd, bReadiedItems)` DOES test `PoolProbability`: for each entry whose `ItemPool.bAutoReadyItems == bReadiedItems`, draws `r = FRand()`, evaluates `chance = EvaluateInitializationData(PoolProbability, Controller)` (no `AmmoDrops_PerPlayer` multiplier), fires iff `chance > 0.0 && r <= chance`, calls `SpawnBalancedInventoryFromPool`, and calls `GiveTo(Self, pool.bAutoReadyItems)`. Both `AddPoolItems` and `DropLootOnDeath` draw `FRand()` before testing `chance > 0.0`. | high (script bytecode) | UNVERIFIED |
| 6 | Single-precision draw past every interval (`pools.rs:1895`) | Both `SpawnBalancedInventoryFromPool` and `SpawnBalancedInventoryFromInventoryBalanceDefinition` use the same weighted-pick helper (`r = total * (float)rand() * (1.0f / 32767.0f)`). If rounding leaves `r` strictly past every accumulated closed interval, the draw returns `false` (neither selecting the last entry nor retrying): that `Quantity` iteration spawns nothing, sets the overall boolean return value to `false`, and continues remaining iterations. | high | UNVERIFIED |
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

1. **Index loaded keyed pools:** scans every currently loaded `KeyedItemPoolDefinition` object in memory and inserts
   `(pool.Key -> pool)` into a temporary map.
2. **Pass 1 — Base `WillowGlobals.PlayerClassIdentifiers`:** for each non-None `PlayerClassIdentifierDefinition` in
   `WillowGlobals.PlayerClassIdentifiers`, iterates its `CharacterCustomizations` array (`CustomizationItemData`:
   `ItemPoolKey`, `CustomizationItemPool`):
   - Skips any entry whose `CustomizationItemPool` is `None`, or whose `CustomizationItemPool.BalancedItems.Length != 1`,
     or whose `ItemPoolKey` is not present in the keyed-pool map.
   - On a match (`keyed_pool`):
     - Writes `BaseValueConstant = 1.0` and `BaseValueScaleConstant = 1.0` on `CustomizationItemPool.BalancedItems[0].Probability`.
     - Appends a new `BalancedInventoryData` entry to `keyed_pool.BalancedItems`:
       - `ItmPoolDefinition = CustomizationItemPool`
       - `InvBalanceDefinition = None`
       - `Probability`: `BaseValueConstant = 1.0`, `BaseValueAttribute = None`,
         `InitializationDefinition = class_id.ClassDropInitializationDefinition`, `BaseValueScaleConstant = 1.0`
       - `bDropOnDeath = true`
3. **Pass 2 — DLC `WillowGlobals.LegacyPlayerClassIdentifiers`:** for each non-None
   `DLCLegacyPlayerClassIdentifierDefinition` in `WillowGlobals.LegacyPlayerClassIdentifiers`:
   - Resolves `AssociatedPlayerClassIdentifierPath` to a loaded `PlayerClassIdentifierDefinition`. If not loaded,
     skips the legacy entry.
   - Iterates `CharacterCustomizations` (`LegacyCustomizationItemData`: `ItemPoolDefPath`, `ItemPoolKey`,
     `CustomizationItemPool`) with the exact same `BalancedItems.Length == 1` check, inner probability write
     (`BaseValueConstant = 1.0`, `BaseValueScaleConstant = 1.0`), and append to `keyed_pool.BalancedItems` using the
     associated `PlayerClassIdentifierDefinition.ClassDropInitializationDefinition`.
   - Afterwards, if the legacy object has a non-None `AsterClassMods`, copies it onto
     `associated_class.AsterClassMods`; if it has a non-None `LobeliaClassMods`, copies it onto
     `associated_class.LobeliaClassMods`. (This supplies the per-class `LobeliaClassMods` references left open in
     `NATIVE_ITEM_RULES.md` section 3.)

**Fallback when `Key` is missing (or before build / after teardown):** no entries are appended to `BalancedItems`, so
the keyed pool stays empty. At roll time, an empty `KeyedItemPoolDefinition` fails the pool gate (no reachable entry),
returns `false`, spawns nothing, and draws no random number. When referenced as a nested pool inside an outer pool, its
empty `BalancedItems` causes the outer pool to treat it as absent and give it zero share (matching `NATIVE_LOOT.md`).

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

1. **`WillowGlobals` initialization (overrides `GearboxGlobals` initialization):**
   - Outside editor-only mode, calls the identifier-array refresh (section 3.1), populating `PlayerClassIdentifiers`,
     `PlayerNameIdentifiers`, and `LegacyPlayerClassIdentifiers` from all currently loaded packages.
   - Ensures `GlobalsDefinition` is loaded; then, if `WillowGlobals.bClassDropsInitialized` is `false`:
     1. Allocates each `PlayerClassIdentifiers[i].ClassDropInitializationDefinition` (`A * B`, where `A` uses
        `PlayerControllerAttributeContextResolver` + `PlayerClassAttributeValueResolver` and `B` uses
        `ClassDropWeightValueResolver`, as recorded in `NATIVE_ITEM_RULES.md` section 3).
     2. Runs the keyed customization pool build and legacy `AsterClassMods`/`LobeliaClassMods` attachment (section 2.2).
     3. Runs the class mod pool build: empties and repopulates the six global class mod pools referenced on
        `GlobalsDefinition` (`CommonClassMods` through `SlayerOfTerramorphousClassMods`), plus
        `GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_00_Aster` (first associating the 6 per-class Aster pools onto
        each class's `AsterClassMods` via each pool's single class mod balance) and
        `GD_Lobelia_Itempools.ClassModPools.Pool_ClassMod_Lobelia_All` when loaded. Each appended entry sets
        `ItmPoolDefinition = per_class_pool`, `InvBalanceDefinition = None`, `Probability = (BaseValueConstant = 0.0,
        BaseValueAttribute = None, InitializationDefinition = class_id.ClassDropInitializationDefinition,
        BaseValueScaleConstant = 1.0)`, `bDropOnDeath = true`. (Only classes with all six base per-class pools non-None
        are added to the six base pools; Aster and Lobelia entries require the corresponding per-class pool to be
        non-None.)
     4. Sets `WillowGlobals.bClassDropsInitialized = true`.
2. **`WillowGlobals` cleanup / teardown (overrides `GearboxGlobals` cleanup):**
   - If `WillowGlobals.bClassDropsInitialized` is `true`, runs the matching teardown (clears
     `ClassDropInitializationDefinition`, empties the 6 global class mod pools + Aster/Lobelia pools, empties all loaded
     `KeyedItemPoolDefinition` pools) and resets `WillowGlobals.bClassDropsInitialized = false`.
   - Also clears `WillowGlobals.PlayThroughBasedBalanceModifiers`.
   - Because teardown clears `bClassDropsInitialized`, the build **can run again** on a subsequent initialization cycle
     (for example after teardown and reload), and cannot double-populate within one cycle because the build first
     empties each global pool and is guarded by `bClassDropsInitialized`.
3. **DLC mount / unmount refresh callback:**
   - When the DLC manager mounts or refreshes downloadable content, its refresh callback invokes `WillowGlobals` helpers
     that re-run the identifier-array refresh (`PlayerClassIdentifiers`, `PlayerNameIdentifiers`,
     `LegacyPlayerClassIdentifiers`) and clear `PlayThroughBasedBalanceModifiers` (so playthrough balance modifiers are
     lazily re-indexed on next query). It does not itself re-run the guarded `bClassDropsInitialized` pool fill.

## 4. Shared playthrough balance-modifier lookup (`BalanceModifierDefinition`)

Both `GetUncommonChestItemPoolWeightMultiplier` (section 5) and `GetAmmoDropsPerPlayerMultiplier` (section 6) share two
internal helpers:

### 4.1 `WillowGlobals` playthrough modifier table (`PlayThroughBasedBalanceModifiers`)

Given a 0-based `playthrough_index`:

1. If no active world or no `WillowGlobals` exists, returns `None`.
2. If `WillowGlobals.PlayThroughBasedBalanceModifiers` is empty, lazily allocates 4 null entries (indices `0..=3`,
   matching `GlobalsDefinition.MaxAllowedPlayThroughs = 4`):
   - In normal game runs, iterates active DLC `DownloadableBalanceModifierDefinition` entries and registers each
     non-None `BalanceModifier` at index `BalanceModifier.PlaythroughToBalance - 1` when that index is in `0..=3`.
   - In editor builds, scans all loaded `BalanceModifierDefinition` objects and places each at
     `PlaythroughToBalance - 1` when in `0..=3`.
3. If `0 <= playthrough_index < PlayThroughBasedBalanceModifiers.Length`, returns
   `PlayThroughBasedBalanceModifiers[playthrough_index]`; otherwise returns `None`. **There is no clamping and no
   wrapping.**

### 4.2 `BalanceModification` stage lookup

Given `(playthrough_index, game_stage)`:

1. Looks up `mod_def = GetBalanceModifierForPlaythrough(playthrough_index)`. If `None` or `mod_def.BalanceModifiers`
   is empty, returns `None`.
2. Scans `mod_def.BalanceModifiers` **backwards** from the last entry (`len - 1` down to `0`) and returns the first
   entry whose `MinEffectiveLevel <= game_stage`.
3. If no entry has `MinEffectiveLevel <= game_stage` (for example `game_stage < 50` against stock `BalanceMod_PT3`),
   returns `None`.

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

`BalanceModifierDefinition.GetUncommonChestItemPoolWeightMultiplier(int GameStage)` executes in this exact order:

1. Sets `playthrough = 0` and `result = 1.0`.
2. If an active world exists, local player 0 exists, and its actor casts to `WillowPlayerController`, reads
   `playthrough = controller.GetCurrentPlaythrough()`. Otherwise `playthrough` remains `0`.
3. **If `playthrough >= 2`:**
   - Looks up the `BalanceModification` entry via section 4.2 for `(playthrough, GameStage)`.
   - If found, evaluates `entry.ChestItemPool_Weight_2_Uncommon_PT3_Multiplier` with **no context** (`None`) and stores
     the float into `result`. If not found (`None`), `result` stays `1.0`.
4. **Else (`playthrough < 2`):**
   - Looks up `mod_def = GetBalanceModifierForPlaythrough(2)` (hardcoded index `2`, i.e., PT3's
     `BalanceModifierDefinition`).
   - If `mod_def != None`:
     - If `playthrough == 0`: evaluates `mod_def.ChestItemPool_Weight_2_Uncommon_PT1_Multiplier` with no context.
     - Else if `playthrough == 1`: evaluates `mod_def.ChestItemPool_Weight_2_Uncommon_PT2_Multiplier` with no context.
     - Else (`playthrough < 0`): leaves `result = 1.0`.
5. **Near-zero guard:** if `abs(result) < 1e-8`, replaces `result = 1.0`.
6. Returns `result`.

**Player count:** player count is not directly read by this native (it would matter only if an
`AttributeInitializationData` referenced a player-count attribute, which stock `BalanceMod_PT3` does not).

**Call site in `SpawnBalancedInventoryFromPool`:** consulted only on nested-pool entries when the outer pool's
`bEligibleForUncommonWeightMultiplier` is `true` and the entry's `Probability.InitializationDefinition` is non-None
with object name `Weight_2_Uncommon`; multiplies the evaluated entry weight in single precision. Census across
`Startup.upk` (826 pools), `Gladiolus_Startup_SF.upk` (39 pools), and `Lobelia_Startup_SF.upk` (36 pools) found **0**
pools setting `bEligibleForUncommonWeightMultiplier = true`.

## 6. Per-player ammo multiplier (`GetAmmoDropsPerPlayerMultiplier`, `pools.rs:1801`)

`BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier(Object Context, int GameStage)` executes in this exact
order:

1. Checks active world, local player 0, and cast to `WillowPlayerController`; reads `playthrough =
   controller.GetCurrentPlaythrough()`. If any check fails, returns `1.0`.
2. **Playthrough guard:** if `playthrough < 2` (covers negative values, `0`, and `1`), returns `1.0`.
3. **For `playthrough >= 2`:**
   - Looks up the `BalanceModification` entry via section 4.2 for `(playthrough, GameStage)`.
   - Because section 4.1 indexes `PlayThroughBasedBalanceModifiers[playthrough]` directly without clamping or wrapping,
     any unpopulated entry (`playthrough == 3` on stock data) or out-of-range index (`playthrough >= 4`) yields `None`
     and returns `1.0`. Similarly, any `GameStage < 50` on stock `BalanceMod_PT3` matches no `MinEffectiveLevel` entry
     and returns `1.0`.
   - When an entry matches, evaluates `entry.AmmoDropsPerPlayerMultiplier` with the caller's `Context` and returns it
     directly (**no `abs(result) < 1e-8` guard**, unlike `GetUncommonChestItemPoolWeightMultiplier`).

**Call-site detail (`WillowPawn.DropLootOnDeath`, script):** `DropLootOnDeath` checks `PoolProbability`'s
`InitializationDefinition.Name == 'AmmoDrops_PerPlayer'`, caches `GetAmmoDropsPerPlayerMultiplier(Controller,
GetGameStage())` on the first such pool per death (note: passes `GetGameStage()`, not `GetGameStageForSpawnedInventory()`),
and multiplies the evaluated `PoolProbability` by that cached float.

## 7. `bAutoReadyItems` readied roll (`WillowPawn.AddPoolItems`, `pools.rs:1830`)

Disassembling `WillowPawn.AddDefaultInventory` and `WillowPawn.AddPoolItems(out array<ItemPoolInfo> ItemsToAdd, bool
bReadiedItems)` from `WillowGame.upk` settles the readied roll completely:

1. `WillowPawn.AddDefaultInventory` calls `AddPoolItems(ItemPoolList, true)`, then if `Weapon == None` calls
   `AddDefaultWeapon()`, then calls `RefreshPawnGearLikenessComponents()`.
2. `WillowPawn.AddPoolItems(ItemsToAdd, bReadiedItems)` executes:
   - Reads `game_stage = GetGameStageForSpawnedInventory()` and `awesome = GetAwesomeLevel()`.
   - Loops `i` from `0` to `ItemsToAdd.Length - 1`:
     1. Reads `pool = ItemsToAdd[i].ItemPool`.
     2. Checks **`pool.bAutoReadyItems == bReadiedItems`** (if `pool == None`, the null-context bool evaluates to
        `false`, so it is skipped when `bReadiedItems == true`). Non-matching pools skip immediately without calling
        `FRand()` or evaluating `PoolProbability`.
     3. **`PoolProbability` IS tested (not bypassed):**
        - Draws **`r = FRand()`** first (unconditionally, before evaluating `PoolProbability` or checking `chance > 0.0`).
        - Evaluates `chance = AttributeInitializationDefinition.EvaluateInitializationData(ItemsToAdd[i].PoolProbability, Controller)`.
        - Does **not** apply `GetAmmoDropsPerPlayerMultiplier` (unlike `DropLootOnDeath`).
        - Fires the pool if and only if **`chance > 0.0 && r <= chance`** (inclusive upper bound).
     4. When firing, calls `ItemPool.SpawnBalancedInventoryFromPool(pool, game_stage, awesome, Self, SpawnedInventory)`
        with omitted optional arguments (no variance formula, default `OuterPoolChance = 1.0`, default
        `bInventoryMayDropOnDeath = true`).
     5. For each spawned item `inv` in `SpawnedInventory`, calls `inv.GiveTo(Self, pool.bAutoReadyItems)`, then clears
        `SpawnedInventory`.

**Draw-order detail shared with `DropLootOnDeath`:** disassembling `WillowPawn.DropLootOnDeath` shows the exact same
instruction order: for every pool whose `bAutoReadyItems == false`, `FRand()` is drawn **before** evaluating
`PoolProbability` and **before** checking `chance > 0.0`. Thus in stock UnrealScript, a listed pool whose
`bAutoReadyItems` matches the pass still consumes one `FRand()` draw even when `chance <= 0.0`.

## 8. Single-precision draw past every interval (`pools.rs:1895`)

Both `ItemPool.SpawnBalancedInventoryFromPool` and `ItemPool.SpawnBalancedInventoryFromInventoryBalanceDefinition` call
matching single-precision weighted-pick helpers:

1. Draws `r = total_weight * (float)rand() * (1.0f / 32767.0f)` (`3.051851e-05` in single precision; multiplies by the
   single-precision reciprocal rather than dividing by `32767.0f`).
2. Initializes `running = 0.0f` and walks active candidates in list order.
3. For each candidate `i` with weight `w`:
   - If `running <= r && r <= running + w`, writes candidate `i` to the output parameter and returns `true`.
   - Otherwise `running += w`.
4. **Past every interval (or empty list):** if single-precision rounding leaves `r` strictly greater than the final
   accumulated `running` (or if there are no candidates), the loop terminates without matching and the helper **returns
   `false`**. It does **not** select the last candidate and does **not** retry.
5. **Caller behavior on `false` (both spawn natives):** that iteration of the `Quantity` loop spawns **nothing**, sets
   the native's overall boolean return flag to `false`, and continues to the next iteration of the `Quantity` loop
   (remaining draws still run).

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

### 9.3 Cooked `UScriptStruct` default property streams (`WillowGame.upk`, `Engine.upk`)

In UE3, an untagged struct property or an untagged field inside a struct element takes its default from the cooked
`UScriptStruct` default-property stream:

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

1. **Keyed pools (`pools.rs:1479`, Off):**
   - When runtime class-drop initialization has been applied over the loaded `PlayerClassIdentifierDefinition` and
     `DLCLegacyPlayerClassIdentifierDefinition` objects, populate each `KeyedItemPoolDefinition`'s `BalancedItems` by
     matching `ItemPoolKey == Key` (only when `CustomizationItemPool.BalancedItems.Length == 1`), weighting each entry
     by the class's `ClassDropInitializationDefinition` (`A * B`) and setting `bDropOnDeath = true`.
   - When no entry matches `Key` (or before initialization), treat `BalancedItems` as empty (gate fails, spawns
     nothing, zero share when nested).
   - **Synthetic tests:** keyed pool with matching `Key` rolls the associated class customization pool weighted by
     `A * B`; keyed pool with unmatched `Key` returns empty with zero RNG draws; nested unmatched keyed pool takes zero
     share in an outer pool.
2. **Class mod pools (`pools.rs:1495`, Off):**
   - Populate `PlayerClassIdentifiers` from all loaded `PlayerClassIdentifierDefinition` objects in the active package
     set (4 base classes when scanning `Startup.upk` alone; 6 when Tulip and Lilac startup packages are included).
   - Populate the six global class mod pools (`GlobalsDefinition.CommonClassMods`..`SlayerOfTerramorphousClassMods`),
     plus `Pool_ClassMod_00_Aster` and `Pool_ClassMod_Lobelia_All` when loaded, with one entry per qualifying class
     weighted by `A * B` (`ClassDropChance[n - 1]` for `k >= 1`, `(1 - n * f) / C` for `k == 0`, `C =
     PlayerClassIdentifiers.Length`, `bDropOnDeath = true`).
   - **Synthetic tests:** solo Maya with 4 loaded classes yields weights `0.5` (Siren) and `0.125` (each other class)
     under a non-controller context and `1 * 0.5` Siren-only under a controller context; 6 loaded classes changes
     non-present class weight to `(1 - 0.5) / 6`; idempotent across teardown and re-init.
3. **Uncommon chest multiplier (`pools.rs:1598`, Off):**
   - Implement section 5 directly against the loaded `BalanceModifierDefinition` table (indexed by
     `PlaythroughToBalance - 1`, length 4, no clamp/wrap). Without a loaded PT3 `BalanceModifierDefinition`, all
     playthroughs return `1.0`. With `BalanceMod_PT3` loaded: PT1 = `1.0`, PT2 = `0.45`, PT3 = `1.0` (`stage < 50`),
     `0.18` (`50..=60`), `0.075` (`61..=72`), `0.0375` (`>= 73`); negative or `>= 3` playthrough returns `1.0`;
     `abs(v) < 1e-8` clamps to `1.0`.
   - **Synthetic tests:** cover PT1, PT2, PT3 at stages `49`, `50`, `61`, `73`, playthrough `-1` and `3`, missing PT3
     modifier, and near-zero `< 1e-8` clamping to `1.0`.
4. **Per-player ammo multiplier (`pools.rs:1801`, Off):**
   - Implement section 6 directly: `playthrough < 2`, `playthrough >= 4`, unpopulated index (e.g. `3`), missing
     `BalanceMod_PT3`, or `GameStage < MinEffectiveLevel` all return `1.0`. For `playthrough == 2` with `BalanceMod_PT3`
     and `GameStage >= 50`, evaluates `AmmoDropsPerPlayerMultiplier` (`3.0` in stock data, with no `1e-8` clamp).
   - **Synthetic tests:** PT1/PT2 return `1.0`; PT3 at stage `49` returns `1.0`; PT3 at stages `50`, `61`, `73` returns
     `3.0`; playthrough `3` and `-1` return `1.0`; synthetic entry with `0.0` returns `0.0` (verifying no `1e-8` clamp).
5. **Readied roll (`Listing::Readied`, `pools.rs:1830`, Off):**
   - Keep listed pools where `bAutoReadyItems == true` (class default `true`).
   - Evaluate `PoolProbability` (no `AmmoDrops_PerPlayer` multiplier), draw `r = FRand()` before testing `chance > 0.0`
     (matching script bytecode order; note `DropLootOnDeath` shares this draw order), and fire iff `chance > 0.0 && r <=
     chance`.
   - **Synthetic tests:** `bAutoReadyItems == true` pool with `PoolProbability = 0.0` does not fire (and consumes one
     `FRand()` if matching script draw order); pool with `PoolProbability = 1.0` fires; `AmmoDrops_PerPlayer`
     initialization definition is NOT scaled by `GetAmmoDropsPerPlayerMultiplier` in `Listing::Readied`.
6. **Single-precision draw past every interval (`pools.rs:1895`, Off):**
   - Use `r = total * (rand as f32) * (1.0f32 / 32_767.0f32)` (single-precision reciprocal multiply).
   - Return `Option<usize>` (`None` when `r` falls past every accumulated closed interval). When `None`, skip spawning
     for that iteration, mark the pool roll's success boolean `false`, and continue remaining `Quantity` iterations.
   - **Synthetic tests:** construct weights where single-precision rounding puts `r` strictly past the last accumulated
     interval (e.g. `rand = 32767` with non-exact binary fractions summing below `total`), verifying that iteration yields
     zero drops without erroring or selecting the last candidate, and a second `Quantity` iteration still runs.
7. **Untagged class and struct defaults (`pools.rs:364,373,391,1346`, Off):**
   - Extend `DEFAULT_CHAIN` to include `CrossDLCItemPoolDefinition -> Some("ItemPoolDefinition")`.
   - Apply cooked struct defaults from section 9.3: untagged `AttributeInitializationData` = `(0.0, None, None, 1.0)`,
     untagged `ItemPoolInfo.PoolProbability` = `(0.0, None, None, 1.0)`, untagged `BalancedInventoryData.Probability` =
     `(1.0, None, None, 1.0)`, and untagged `BalancedInventoryData.bDropOnDeath = true` (eliminating `None` on
     `PoolDrop::drop_on_death`).
   - **Synthetic tests:** untagged `ItemPoolInfo.PoolProbability` evaluates to `0.0` (never fires); untagged
     `BalancedInventoryData.Probability` evaluates to `1.0` and `bDropOnDeath` resolves to `Some(true)`; untagged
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
