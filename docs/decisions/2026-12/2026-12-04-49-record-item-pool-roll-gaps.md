## 2026-12-04: Record item pool roll gaps (keyed pools, class mod fill, balance modifiers, readied rolls, interval miss, defaults)

AI-assisted (Antigravity). Analyst lane `ANALYST-ITEM-POOL-ROLL-GAPS` (docs only, clean room). Record:
[NATIVE_ITEM_POOL_ROLL_GAPS.md](../../verification/NATIVE_ITEM_POOL_ROLL_GAPS.md). Status: UNVERIFIED in the running
game (static Ghidra, UnrealScript bytecode, and cooked-package analysis only).

## Context

Seven remaining `NotYet::NotRead` sites in `crates/ow-items/src/pools.rs` blocked full Phase 4 loot-pool rolling in
`ParityMode::Off`:

1. `pools.rs:1479` — `KeyedItemPoolDefinition` with empty `BalancedItems`.
2. `pools.rs:1495` — runtime fill trigger and class-identifier source for global class mod pools (`2026-11-13-04`).
3. `pools.rs:1598` — `BalanceModifierDefinition.GetUncommonChestItemPoolWeightMultiplier` rules and cooked values.
4. `pools.rs:1801` — `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier` for playthrough index `>= 2` and
   out-of-range playthrough handling.
5. `pools.rs:1830` — `Listing::Readied` (`bAutoReadyItems` pools in `WillowPawn.AddPoolItems`) probability gating.
6. `pools.rs:1895` — single-precision weighted draw when rounding leaves `r` strictly past every interval.
7. `pools.rs:364,373,391,1346` — untagged class and struct defaults (`ItemPoolDefinition`, `KeyedItemPoolDefinition`,
   `CrossDLCItemPoolDefinition`, `ItemPoolInfo`, `BalancedInventoryData`, `AttributeInitializationData`).

## Decision

Record the clean-room analysis and `ParityMode::Off` implementer contracts in
[NATIVE_ITEM_POOL_ROLL_GAPS.md](../../verification/NATIVE_ITEM_POOL_ROLL_GAPS.md), with `ParityMode::Reference`
unchanged and no production code modified in this lane:

1. **Keyed pools:** no roll-time special case in `SpawnBalancedInventoryFromPool`; `WillowGlobals`'s guarded class-drop
   build indexes loaded `KeyedItemPoolDefinition` objects by `Key` and appends matching single-entry pools from
   `PlayerClassIdentifiers[*].CharacterCustomizations` and `LegacyPlayerClassIdentifiers[*].CharacterCustomizations`
   weighted by each class's `ClassDropInitializationDefinition` (`bDropOnDeath = true`). Unmatched keys stay empty
   (gate fails, zero candidate-selection draws, zero share when nested). Legacy entries also populate per-class
   `AsterClassMods` and `LobeliaClassMods`.
2. **Class mod pool runtime fill:** `WillowGlobals` populates `PlayerClassIdentifiers`, `PlayerNameIdentifiers`, and
   `LegacyPlayerClassIdentifiers` by scanning all loaded instances in memory (4 base classes in `Startup.upk`, plus
   Mechromancer and Psycho in `Tulip_Startup_SF.upk` / `Lilac_Startup_SF.upk` / `Anemone_Startup_SF.upk` when loaded).
   Triggered during `WillowGlobals` initialization (guarded by `bClassDropsInitialized`) and undone during
   `WillowGlobals` cleanup (clearing the guard so it re-runs on subsequent initialization). DLC mount/unmount refreshes
   the identifier arrays and clears cached `PlayThroughBasedBalanceModifiers`.
3. **Uncommon chest multiplier:** `GetUncommonChestItemPoolWeightMultiplier(GameStage)` reads local player 0's 0-based
   playthrough (`0` if absent); for `>= 2` scans `PlayThroughBasedBalanceModifiers[playthrough].BalanceModifiers`
   backwards for `MinEffectiveLevel <= GameStage` and evaluates `ChestItemPool_Weight_2_Uncommon_PT3_Multiplier` with
   no context (`0.18` at 50, `0.075` at 61, `0.0375` at 73 in `Gladiolus_Startup_SF.upk` `BalanceMod_PT3`); for `0`/`1`
   evaluates PT1 (`1.0`) / PT2 (`0.45`) fields on index `2` (`BalanceMod_PT3`); missing object, unmatched stage (`< 50`
   in PT3), unpopulated slot `3` on stock data, negative or out-of-range (`>= 4`) playthrough, or `abs(result) < 1e-8`
   returns `1.0`.
4. **Per-player ammo multiplier:** `GetAmmoDropsPerPlayerMultiplier(Context, GameStage)` returns `1.0` when no active
   world/player or `playthrough < 2` (including negative); for `>= 2` indexes `PlayThroughBasedBalanceModifiers`
   directly (no clamp/wrap; out-of-range `>= 4` returns `1.0`, and slot `3` returns `1.0` on stock data because no stock
   modifier populates it, while a populated synthetic slot `3` is evaluated), scans backwards for `MinEffectiveLevel <=
   GameStage` (unmatched `< 50` returns `1.0`), and evaluates `AmmoDropsPerPlayerMultiplier` with `Context` (`3.0` for
   levels 50, 61, 73 in `BalanceMod_PT3`, with no `1e-8` clamp).
5. **Readied roll (`WillowPawn.AddPoolItems`):** tests `PoolProbability` identically to `DropLootOnDeath` (`FRand()`
   drawn first, then `PoolProbability` evaluated, firing iff `chance > 0.0` and `r <= chance` — unconditionally
   consuming one `FRand()` draw for matching zero-chance entries in both script functions), omitting
   `GetAmmoDropsPerPlayerMultiplier`, then calls `GiveTo(Self, pool.bAutoReadyItems)`.
6. **Single-precision interval miss:** both `SpawnBalancedInventoryFromPool` and
   `SpawnBalancedInventoryFromInventoryBalanceDefinition` use `r = total * (float(rand()) * (1.0 / 32767.0))` in single
   precision (reciprocal constant `3.0518509e-05`) and return `false` when no candidate matches (neither selecting the
   last entry nor retrying); the iteration spawns nothing, marks the overall return value `false`, and continues
   remaining `Quantity` iterations.
7. **Untagged defaults:** cooked class and `Core.ScriptStruct` defaults settle all untagged struct/field cases:
   `AttributeInitializationData = (0.0, None, None, 1.0)`, `ItemPoolInfo.PoolProbability = (0.0, None, None, 1.0)`,
   `BalancedInventoryData.Probability = (1.0, None, None, 1.0)` and `bDropOnDeath = true`, `Default__ItemPoolDefinition`
   `Quantity = (1.0, None, None, 1.0)` / `bAutoReadyItems = true` / `bSupportsGameStageVariance = true`, and
   `KeyedItemPoolDefinition` / `CrossDLCItemPoolDefinition` inherit `Default__ItemPoolDefinition` with no overrides. No
   `ItemPoolPartDefinition` class or struct exists in cooked packages.

## Verification and open items

- **Verified:** nothing in the running game; every rule stays `UNVERIFIED` until confirmed via bl-sdk (section 11 of
  the verification note).
- **No Hub rulings required:** all seven gaps resolve to exact native, UnrealScript, or cooked-package rules with zero
  presentation stand-ins.
- **No code changed**, so no runtime test or measured gate baseline moved.
