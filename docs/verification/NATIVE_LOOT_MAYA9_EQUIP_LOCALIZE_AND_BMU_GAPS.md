# Native loot gamestage, maya9 flag and playthrough modifiers, equip residency, Object.Localize INI rules, and BlackMarketUpgrade gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-LOOT-MAYA9-EQUIP-LOCALIZE-AND-BMU-GAPS` (decision `2026-12-05-115`).
Clean-room analyst pass: documentation only, zero production Rust changes. All findings below were recovered from the
cooked packages (`tools/ghidra/class_layout.py` and core UPK subclass censuses) and read-only headless Ghidra 12.1.4
inspection of `Borderlands2.exe` under `tools/ue_lock.ps1`, written strictly in our own words. No addresses, offsets,
method-table indices, decompiler/disassembler listings, or game-derived payloads appear here; raw analysis output stays
under ignored `local/analysis/loot_maya9_equip_localize_bmu/`. **Every binary-derived rule in this document is
UNVERIFIED in the running game** (no live bl-sdk session was run).

## 1. Complete 11-site closure matrix (`origin/main` `67c36a1af`)

This pass audits all 11 remaining literal `NotYet::not_read` stops across six files on `origin/main` (`67c36a1af`).
Runtime refusals remain on `origin/main` awaiting follow-up Off implementer PRs.

| # | File and line (`67c36a1af`) | Current refusal | Native finding (own words) | Recommended Off replacement | Confidence | Status |
|---|---|---|---|---|---|---|
| 1 | `crates/ow-combat/src/loot_gamestage.rs:62` | `resident()` -> `NotRead` (`an object the store has not loaded (a load is a write)`) | Both `WillowPawn.GetGameStageForSpawnedInventory` and `SetGameStageForSpawnedInventory` (and `WillowPlayerPawn.GetGameStage`) perform strictly load-free pointer reads on already-resident objects; zero object loading occurs. | Reclassify from `NotRead` to `NotYet::layer_absent("ow-defs", ...)` (residency/preloading condition, not unread native behavior). | high | UNVERIFIED |
| 2 | `crates/ow-combat/src/loot_gamestage.rs:118` | `UVHM_OVERPOWER_CHECK` -> `NotRead` (`WillowPlayerPawn.GetGameStage: UVHM Overpower level-cap check`) | `WillowPlayerPawn.GetGameStage` compares `self.GetExpLevel()` (`WillowPlayerReplicationInfo.ExpLevel` with `DrivenVehicle` fallback, else `0`, per [NATIVE_RESOURCE_POOL_GAPS.md](NATIVE_RESOURCE_POOL_GAPS.md) section 4) against `GetMaximumPossiblePlayerLevelCap()`, which is the compile-time/static constant sum **`80`** (`50 + 11 + 11 + 8`, zero writers in the binary). If equal (`== 80`), returns `self.GetExpLevel() + GRI.OverpowerLevelModifier` (unclamped signed 32-bit addition, no DLC ownership check); otherwise falls back to `WillowPawn.GameStage`. | Implement directly in `loot_gamestage.rs`: evaluate `WillowPlayerPawn.GetExpLevel()` (reusing the rule in `NATIVE_RESOURCE_POOL_GAPS.md` section 4); if `== 80`, read scalar `IntProperty OverpowerLevelModifier` on `WillowGameReplicationInfo` and return `exp_level.wrapping_add(overpower_modifier)`; otherwise return `WillowPawn.GameStage`. | high | UNVERIFIED |
| 3 | `crates/ow-combat/src/maya9.rs:68` | `FLAG_ENTRY` -> `NotRead` (`FlagDefinition.ApplyFlagInitializationData: entry evaluation (value resolver setup and C-runtime rand)`) | Exact struct fields (`FlagToSet`, `ChanceTrue`, unused `ProbabilityTrue`, `Duration`), full 7-class `FlagValueResolver` setup audit (5 empty no-ops; only `RuleEngineFlagValueResolver` registers `FlagToSet` on its `RuleEngine` / `IFlagProvider`), `Duration` always evaluated even on failed roll, C-runtime `rand() / 32767.0f` draw, and flag-record value/edge/timestamp/duration setters (`SetValue` / `SetValueWithDuration`). | Implement the full `ApplyFlagInitializationData` loop, resolver setup (`RuleEngine` registration; no-op on the other five subclasses), and flag-record setters; for the unseeded C-runtime `rand()` draw, bind a hub-ruled deterministic/RNG policy (or `NotYet::not_ported` if the host has no C-runtime `rand()` policy yet). | high | UNVERIFIED |
| 4 | `crates/ow-combat/src/maya9.rs:120` | `PLAYTHROUGH_TABLE` -> `NotRead` (`BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects: playthrough table lookup and effect application`) | Computes effective level (max `WillowPlayerReplicationInfo.ExpLevel` across `GRI.PRIArray` capped at `80`, or `1` if none `> 0`, when `OverpowerLevelModifier <= 0`; else `80 + OverpowerLevelModifier`), clamps to `[50, max_effective_cap]` (where `max_effective_cap` is `50` unless playthrough `2` with a local `WillowPlayerController`, in which case owned DLC `LevelCapIncrease` sum clamped to `[50, 80]`, plus `min(OverpowerLevelModifier, 10)` if cap equals `80` and `OverpowerLevelModifier >= 0`), selects `WillowGlobals.PlayThroughBasedBalanceModifiers[CurrentPlaythrough]`, scans `BalanceModifiers` backwards for the last entry with `MinEffectiveLevel <= effective_level`, and applies `AttributeEffectsForPlayers` via the standard `AttributeEffectData` applier. | Implement effective-level calculation, clamp, `PlayThroughBasedBalanceModifiers` lookup, reverse `BalanceModifiers` scan, and `AttributeEffectsForPlayers` application in `maya9.rs`; if DLC ownership data is unavailable on playthrough `2` in Off, use `NotYet::layer_absent("DLC content manager", ...)` or a hub-approved owned-cap policy. | high | UNVERIFIED |
| 5 | `crates/ow-inventory/src/equip/damage_type.rs:112` | `TYPE_UNLOADED` -> `NotRead` (`WillowWeapon.StaticGetWeaponDamageType: weapon type definition is not loaded`) | `WillowWeapon.StaticGetWeaponDamageType` performs pure direct field reads (`WeaponTypeDefinition.DefaultDamageTypeDefinition`, then optional `ElementalPartDefinition.CustomDamageTypeDefinition`); zero `LoadObject` calls, zero lazy loading, zero writes. | Reclassify from `NotRead` to `NotYet::layer_absent("ow-defs", ...)` (store residency/preloading condition, not unread native behavior). | high | UNVERIFIED |
| 6 | `crates/ow-inventory/src/equip/damage_type.rs:121` | `PART_UNLOADED` -> `NotRead` (`WillowWeapon.StaticGetWeaponDamageType: elemental part definition is not loaded`) | Same load-free direct field-read implementation as site 5; zero loading and zero writes. | Reclassify from `NotRead` to `NotYet::layer_absent("ow-defs", ...)` (same residency/preloading classification). | high | UNVERIFIED |
| 7 | `crates/ow-inventory/src/equip/firing_mode.rs:117` | `load failed` -> `NotRead` (`... definition failed to load`) | `WillowWeapon.GetFiringModeDefinition` is a pure load-free three-step field fallback (`BarrelPartDefinition.CustomFiringModeDefinition`, `ElementalPartDefinition.CustomFiringModeDefinition`, `WeaponTypeDefinition.DefaultFiringModeDefinition`, else `None`); zero loading and zero writes. | Reclassify from `NotRead` to `NotYet::layer_absent("ow-defs", ...)` (store load-failure condition, not unread native behavior). | high | UNVERIFIED |
| 8 | `crates/ow-inventory/src/equip/firing_mode.rs:122` | `unloaded` -> `NotRead` (`... definition is not loaded`) | Same load-free three-step field fallback as site 7; zero loading and zero writes. | Reclassify from `NotRead` to `NotYet::layer_absent("ow-defs", ...)` (same residency/preloading classification). | high | UNVERIFIED |
| 9 | `crates/ow-world/src/world/localize.rs:222` | `Object.Localize selected array key` -> `NotRead` | Neither `Object.Localize` nor the INI config parser parses `[N]` array indices. Every trimmed key left of `=` is stored literally as a case-insensitive key name (`Key[0]=...` does not match `"Key"`, and does match `"Key[0]"` literally). Duplicate keys in a section use last-occurrence-wins. | Remove `array_base` splitting and the `L222` `NotRead` guard; match `name.eq_ignore_ascii_case(key)` literally and let later duplicate keys overwrite earlier ones. | high | UNVERIFIED |
| 10 | `crates/ow-world/src/world/localize.rs:237` | `Object.Localize selected escape/embedded quote syntax` -> `NotRead` | Full INI value parser rules recovered: `.int`/active-language whole-file `%` -> `` ` `` replacement and trailing `\\` line continuation; quoted iff trimmed value starts with `"`; quoted path strips one leading and optional single trailing `"`, escapes interior unescaped `"` (so embedded `"` survives as literal `"`), and decodes `\\`, `\"`, `\n`, plus any other `\XY` as a 2-hex-digit UTF-16 code unit; unquoted path in `.int`/active-language files replaces only `\n`, `\r`, `\t` (leaving `\\`, `\"`, and trailing `"` literal). `###` truncation confirmed case-sensitive and skipped when localization is not ready. | Replace `L228–L242` with the exact native quoted/unquoted INI parser and line-continuation / `.int` preprocessing rules, removing the `L237` `NotRead` guard completely. | high | UNVERIFIED |
| 11 | `crates/ow-attr/src/value_resolvers/blackmarket_upgrade.rs:142` | `reference_refusal` -> `NotRead` (`BlackMarketUpgradeAttributeValueResolver.{method}: Reference stub`) | `reference_refusal` is reached **only** in `ParityMode::Reference` (Off already implements the native read rule). Binary re-check also confirms exact `WillowPlayerController` context casting (raising [NATIVE_BLACKMARKET_UPGRADES.md](NATIVE_BLACKMARKET_UPGRADES.md) section 2 to high confidence) and confirms all three write overrides (`AddAttributeModifier`, `RemoveAttributeModifier`, `SetAttributeBaseValue`) are constant-false no-ops. | Reclassify `reference_refusal` from `NotYet::not_read` to `NotYet::not_ported` (Reference-only C++ stand-in gap; native behavior is already read and implemented in Off). | high | UNVERIFIED |

## 2. `WillowPlayerPawn.GetGameStage` UVHM Overpower check (`loot_gamestage.rs:62, 118`)

Extends [NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md](NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md) section 2. **All
rules below are UNVERIFIED in the running game.**

### 2.1 Level-cap constants and `GetMaximumPossiblePlayerLevelCap`

The executable stores five read-only integer constants for level and Overpower caps (zero write references anywhere in
`Borderlands2.exe`):

- Base level cap (`GetBasePlayerLevelCap`): **`50`**.
- Three DLC level-cap increments: **`11`** (UVHM Upgrade Pack 1), **`11`** (UVHM Upgrade Pack 2 / Digistruct Peak),
  and **`8`** (Commander Lilith / Fight for Sanctuary).
- `WillowPlayerController.GetMaximumPossiblePlayerLevelCap()` returns the sum **`50 + 11 + 11 + 8 = 80`** directly,
  without inspecting DLC ownership or any world/controller object.
- Two Overpower cap increments: **`8`** and **`2`**, summing to **`10`** (used by the playthrough balance cap helper in
  section 3.2, not by `WillowPlayerPawn.GetGameStage`).

### 2.2 Exact `WillowPlayerPawn.GetGameStage` rule (completing `UVHM_OVERPOWER_CHECK`)

`WillowPlayerPawn` inherits `WillowPawn.GetGameStageForSpawnedInventory()`, which dispatches to
`IBalancedActor.GetGameStage()`.

- **Inputs:** receiver `WillowPlayerPawn` (`GameStage`, `Controller`, `PlayerReplicationInfo`, `DrivenVehicle`), active
  world's persistent `WorldInfo`, and `WorldInfo.GRI` (`WillowGameReplicationInfo`: `CurrentPlaythrough`,
  `OverpowerLevelModifier`).
- **Observable results:**
  - **UVHM max-cap Overpower path:** applies only when the active world, persistent `WorldInfo`, `WillowGameReplicationInfo`
    cast of `WorldInfo.GRI`, and `WillowPlayerController` cast of `self.Controller` are all non-`None`,
    `GRI.CurrentPlaythrough + 1 > 2` in 32-bit signed arithmetic (`CurrentPlaythrough >= 2` and `< i32::MAX`, i.e.,
    UVHM), and `self.GetExpLevel() == GetMaximumPossiblePlayerLevelCap()` (`== 80`, where `GetExpLevel()` reads
    `WillowPlayerReplicationInfo.ExpLevel` from `self.PlayerReplicationInfo`, falling back to
    `self.DrivenVehicle.PlayerReplicationInfo`, else `0`, per
    [NATIVE_RESOURCE_POOL_GAPS.md](NATIVE_RESOURCE_POOL_GAPS.md) section 4).
    - When all conditions hold: returns `self.GetExpLevel() + GRI.OverpowerLevelModifier` (direct 32-bit signed
      addition, with **no** clamp and **no** DLC ownership check).
  - **Fallback path:** whenever any condition fails or `self.GetExpLevel() != 80`, delegates to base
    `WillowPawn.GetGameStage()` and returns `WillowPawn.GameStage`.
- **Side effects and observable ordering constraints:** read-only query; performs zero writes and zero lazy loads.

### 2.3 Residency check (`loot_gamestage.rs:62`)

Neither `GetGameStageForSpawnedInventory` nor `SetGameStageForSpawnedInventory` ever triggers a package or object load.
In C++, every object pointer traversed (`WillowPawn`, `WorldInfo`, `GRI`, `Controller`, `PlayerReplicationInfo`,
`DrivenVehicle`) is already resident in memory if non-null. An unloaded handle in Rust Off mode is an `ow-defs`
residency/preloading condition (`NotYet::layer_absent("ow-defs", ...)`), not unread native behavior.

### 2.4 Off implementer checklist (`loot_gamestage.rs`)

- Reclassify `resident()` (`loot_gamestage.rs:62`) from `NotYet::not_read` to `NotYet::layer_absent("ow-defs", ...)`.
- Replace `UVHM_OVERPOWER_CHECK` (`loot_gamestage.rs:118`) by evaluating `WillowPlayerPawn.GetExpLevel()` (checking
  residency of `PlayerReplicationInfo` / `DrivenVehicle` as needed via `resident()`):
  - If `exp_level == 80`: read scalar `IntProperty OverpowerLevelModifier` on `GRI` (else `VmError::Script`) and return
    `exp_level.wrapping_add(overpower_modifier)`.
  - Otherwise: fall through to reading `WillowPawn.GameStage`.
- Synthetic tests: UVHM (`CurrentPlaythrough == 2`) player pawn at level 79 returns `GameStage`; at level 80 with
  `OverpowerLevelModifier == 0`, `8`, `10`, and `-2` returns `80`, `88`, `90`, and `78`; missing/non-Willow PRI yields
  `exp_level == 0 != 80` and falls back to `GameStage`; `DrivenVehicle` PRI fallback at level 80 applies
  `OverpowerLevelModifier`.

## 3. `maya9.rs` gaps: `FlagDefinition.ApplyFlagInitializationData` and `BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects` (`maya9.rs:68, 120`)

Extends [NATIVE_MAYA9_AND_AFTER.md](NATIVE_MAYA9_AND_AFTER.md) sections 3.3 and 3.4. **All rules below are UNVERIFIED in
the running game.**

### 3.1 `FlagDefinition.ApplyFlagInitializationData` (`maya9.rs:68`)

#### Exact struct layout and unused field

`GearboxFramework.FlagDefinition.FlagDefinitionInitialization` has four fields:
- `FlagToSet` (`FlagDefinition`)
- `ChanceTrue` (`AttributeInitializationData`)
- `ProbabilityTrue` (`FloatProperty`) — **completely ignored by the native implementation**
- `Duration` (`AttributeInitializationData`)

#### Exhaustive 7-class `FlagValueResolver` setup and setter census

A core UPK census across all six core packages confirms `FlagValueResolver` has exactly **six** concrete subclasses:
four in `GearboxFramework.upk` (`MultipleFlagValueResolver`, `ObjectFunctionFlagValueResolver`,
`ObjectPropertyFlagValueResolver`, `RuleEngineFlagValueResolver`) and two in `WillowGame.upk`
(`FromContextFlagValueResolver`, `TransformedFlagValueResolver`).

All seven classes were audited in `Borderlands2.exe` for the setup virtual called before rolling and for the two setter
virtuals (`SetValue` and `SetValueWithDuration`):

| Class | Setup virtual (pre-roll) | `SetValue(flag, ctx, bool)` | `SetValueWithDuration(flag, ctx, float)` |
|---|---|---|---|
| `FlagValueResolver` (base) | empty no-op | returns false (no-op) | returns false (no-op) |
| `MultipleFlagValueResolver` | empty no-op | returns false (no-op) | returns false (no-op) |
| `TransformedFlagValueResolver` | empty no-op | returns false (no-op) | returns false (no-op) |
| `ObjectFunctionFlagValueResolver` | empty no-op | resolves flag state via function, calls flag `SetValue(val, bResetTimer=false)` | resolves flag state via function, calls flag `SetValueForDuration(dur)` |
| `ObjectPropertyFlagValueResolver` | empty no-op | resolves flag state via property, calls flag `SetValue(val, bResetTimer=false)` | resolves flag state via property, calls flag `SetValueForDuration(dur)` |
| `FromContextFlagValueResolver` | empty no-op | resolves inner context, delegates to `InnerFlag.ValueResolver.SetValue` | resolves inner context, delegates to `InnerFlag.ValueResolver.SetValueForDuration` |
| `RuleEngineFlagValueResolver` | **registers `FlagToSet` on its resolved `IFlagProvider` / `RuleEngine`** (below) | resolves flag state via `IFlagProvider`, calls flag `SetValue(val, bResetTimer=false)` | resolves flag state via `IFlagProvider`, calls flag `SetValueForDuration(dur)` |

#### Behavioral contract for `RuleEngineFlagValueResolver` setup and `ApplyFlagInitializationData`

- **Inputs:** `FlagInitData` array of `FlagDefinitionInitialization` (`FlagToSet`, `ChanceTrue`, ignored
  `ProbabilityTrue`, `Duration`), `ContextSource` object, C runtime `rand()` (`0..=32767`), and `WorldInfo.TimeSeconds`.
- **Observable results:**
  - **Empty/null fast exit:** returns immediately with zero side effects when `FlagInitData` is empty or `ContextSource`
    is `None`.
  - **Skipped entries:** each entry whose `FlagToSet` is `None`, whose `FlagToSet.ContextResolverChain` is empty, whose
    `FlagToSet.ValueResolver` is `None`, or whose `resolved_ctx = FlagToSet.ResolveContext(ContextSource)` (per
    [NATIVE_RESOLVE_CONTEXT.md](NATIVE_RESOLVE_CONTEXT.md) section 3) is `None` is skipped without rolling or writing.
  - **`RuleEngineFlagValueResolver` pre-roll setup:** resolves the `IFlagProvider` from `resolved_ctx` (the context
    itself if it is a `RuleEngine` or implements `IFlagProvider`, else via `IFlagProviderOwner` on the context or on a
    `Pawn`'s `Controller`; no-op if none) and invokes `IFlagProvider.AddFlag(FlagToSet)`. On `RuleEngine`, if
    `FlagToSet` is not already registered, appends `FlagToSet` and one zero-initialized flag-state record and indexes it
    in the lookup map (no-op if already registered). The other five `FlagValueResolver` subclasses perform no pre-roll
    setup.
  - **Roll and flag mutation per active entry:**
    - Evaluates `chance = EvaluateInitializationData(entry.ChanceTrue, resolved_ctx, None)` (`f32`), draws
      `roll = (rand() as f32) * (1.0f32 / 32767.0f32)` (range `[0.0, 1.0]`), and evaluates
      `duration = EvaluateInitializationData(entry.Duration, resolved_ctx, None)` (`f32`).
    - If `chance < roll`: invokes `entry.FlagToSet.SetValue(ContextSource, false)`.
    - Else if `(duration as f64) > 0.0001`: invokes `entry.FlagToSet.SetValueWithDuration(ContextSource, duration)`.
    - Else: invokes `entry.FlagToSet.SetValue(ContextSource, true)`.
  - **Flag-state record updates (`bValue`, `bChangedToTrue`, `bChangedToFalse`, `LastTrueTime`, `LastFalseTime`,
    `Duration`; timestamps from `WorldInfo.TimeSeconds`):**
    - **`SetValue(new_val, bResetTimer)`:**
      - `0 -> 1`: sets `bValue = 1`, `bChangedToTrue = 1`, `bChangedToFalse = 0`, `LastTrueTime = TimeSeconds`,
        `LastFalseTime = 0.0`, `Duration = 0.0`.
      - `1 -> 0`: sets `bValue = 0`, `bChangedToTrue = 0`, `bChangedToFalse = 1`, `LastTrueTime = 0.0`,
        `LastFalseTime = TimeSeconds`, `Duration = 0.0`.
      - `old == new`: leaves edge markers untouched; refreshes `LastTrueTime` (`1`) or `LastFalseTime` (`0`) to
        `TimeSeconds` only if `bResetTimer` is true; always clears `Duration = 0.0`.
    - **`SetValueForDuration(duration)`:** always sets `bValue = 1` and `Duration = duration`; on `0 -> 1` sets
      `bChangedToTrue = 1`, `bChangedToFalse = 0`, `LastTrueTime = TimeSeconds`, `LastFalseTime = 0.0`; on `1 -> 1`
      leaves edge markers untouched and refreshes `LastTrueTime = TimeSeconds`.
- **Side effects and observable ordering constraints:**
  - Entries execute sequentially in array order.
  - For every active entry, pre-roll resolver setup runs before `ChanceTrue`, `rand()`, and `Duration`; **`Duration` is
    always evaluated even when `chance < roll`** (so side-effect-bearing attribute resolvers in `Duration` still run).
  - Final `SetValue` / `SetValueWithDuration` receives the original `ContextSource` (re-running
    `ResolveContext(ContextSource)`), so any side effects from `ChanceTrue` or `Duration` are visible to the setter.

#### Off implementer note (`maya9.rs:68`)

Everything about the struct, resolver setup, evaluation order, and flag mutation is documented. The only remaining host
policy item is which RNG stream stands in for the unseeded C-runtime `rand()` in deterministic Off runs; once the hub
selects a stream (or uses `NotYet::not_ported` specifically for the CRT RNG stream when `0.0 < chance < 1.0`),
`FLAG_ENTRY` no longer needs `NotYet::not_read`.

### 3.2 `BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects` (`maya9.rs:120`)

- **Inputs:** active world, persistent `WorldInfo`, `WorldInfo.GRI` (`WillowGameReplicationInfo`: `CurrentPlaythrough`,
  `OverpowerLevelModifier`, `PRIArray`), `TargetObject`, local player controller (`GamePlayers[0].Actor`),
  `WillowDownloadableContentManager` (`DownloadableBalanceModifierDefinition` entries with `LevelCapIncrease` and
  `BalanceModifier`), and `WillowGlobals.PlayThroughBasedBalanceModifiers` (4-element array indexed by 0-based
  playthrough).
- **Observable results:**
  - **No-op conditions:** returns with zero writes if the active world, persistent `WorldInfo`,
    `WillowGameReplicationInfo` cast of `WorldInfo.GRI`, or `TargetObject` is `None`; if `GRI.CurrentPlaythrough <= 1`
    (Playthrough 1 / Normal or Playthrough 2 / TVHM); if `PlayThroughBasedBalanceModifiers[CurrentPlaythrough]` is out of
    range or `None`; or if no entry in `def.BalanceModifiers` satisfies `MinEffectiveLevel <= effective_level`.
  - **Effective level and clamp:**
    - **Raw effective level:** when `GRI.OverpowerLevelModifier <= 0`, takes the maximum `ExpLevel` across all elements
      of `GRI.PRIArray` whose exact class is `WillowPlayerReplicationInfo`, returning `min(max_exp_level, 80)` if
      `max_exp_level > 0` else `1`; when `GRI.OverpowerLevelModifier >= 1`, takes `80 + OverpowerLevelModifier`.
    - **Upper bound (`max_effective_cap`):** `50` unless `CurrentPlaythrough == 2` and the primary local player's actor
      is a `WillowPlayerController`, in which case starts at `50`, adds `dlc.LevelCapIncrease` for every
      `DownloadableBalanceModifierDefinition` owned by that local `WillowPlayerController`, clamps the sum to `[50, 80]`,
      and if that owned cap equals `80` and `OverpowerLevelModifier >= 0`, adds `min(OverpowerLevelModifier, 10)`
      (`10 = 8 + 2`).
    - **Clamped effective level:** `max(50, min(raw, max_effective_cap))`.
  - **Balance-modifier selection:**
    - If `WillowGlobals.PlayThroughBasedBalanceModifiers` is empty, populates 4 slots from
      `WillowDownloadableContentManager`'s `DownloadableBalanceModifierDefinition` list (in game mode; all loaded
      `BalanceModifierDefinition` objects in editor mode), storing each non-null `BalanceModifier` at 0-based index
      `PlaythroughToBalance - 1` (if `0 <= index < 4`; `PlaythroughToBalance` is 1-based, so UVHM `3` lands at index `2`
      matching `CurrentPlaythrough == 2`).
    - Selects the **last** entry in `def.BalanceModifiers` (scanning backwards from the end down to index `0`) whose
      `MinEffectiveLevel` (`0..=255`) satisfies `MinEffectiveLevel <= effective_level`.
  - **Effect application:** for each `effect` (`Engine.AttributeEffect.AttributeEffectData`) in
    `matched.AttributeEffectsForPlayers` whose `AttributeToModify` is non-`None` and resolves a non-`None` context via
    `AttributeToModify.ContextResolverChain` from `TargetObject`, evaluates
    `val = EvaluateInitializationData(effect.BaseModifierValue, TargetObject, None)` (against the original
    `TargetObject`), builds a transient `AttributeModifier` (`Type = effect.ModifierType`, `Value = val`), and calls
    `effect.AttributeToModify.AddModifier(resolved_ctx, modifier, false)`.
- **Side effects and observable ordering constraints:** lazy population of `WillowGlobals.PlayThroughBasedBalanceModifiers`
  persists on `WillowGlobals` when first triggered; `AttributeEffectsForPlayers` entries apply in forward array order,
  and each `BaseModifierValue` evaluates against the original `TargetObject` rather than `resolved_ctx`.

#### Off implementer note (`maya9.rs:120`)

All native logic is documented. In Off runs without a live `WillowDownloadableContentManager`, if `CurrentPlaythrough == 2`
is reached and `WillowGlobals.PlayThroughBasedBalanceModifiers` is empty or owned DLC caps cannot be queried, refuse
with `NotYet::layer_absent("DLC content manager", ...)` rather than `NotYet::not_read` (and when
`PlayThroughBasedBalanceModifiers` is already populated in synthetic/world state, the full reverse scan and
`AttributeEffectsForPlayers` applier can run directly).

## 4. Weapon equip residency guards (`damage_type.rs:112, 121` and `firing_mode.rs:117, 122`)

Extends [NATIVE_STATIC_GET_WEAPON_DAMAGE_TYPE.md](NATIVE_STATIC_GET_WEAPON_DAMAGE_TYPE.md) and
[NATIVE_WEAPON_GET_FIRING_MODE.md](NATIVE_WEAPON_GET_FIRING_MODE.md). **All rules below are UNVERIFIED in the running
game** (except the live barrel/type observations already recorded in `NATIVE_WEAPON_GET_FIRING_MODE.md` section 1).

Both natives were re-verified directly in `Borderlands2.exe`:

- **`WillowWeapon.StaticGetWeaponDamageType(WeaponDefinitionData)`:** performs pure direct field reads on
  `WeaponTypeDefinition.DefaultDamageTypeDefinition` and (if `ElementalPartDefinition` is non-null)
  `ElementalPartDefinition.CustomDamageTypeDefinition`. Zero `LoadObject` calls, zero lazy loading, zero writes.
- **`WillowWeapon.GetFiringModeDefinition()`:** pure three-way fallback reading
  `DefinitionData.BarrelPartDefinition.CustomFiringModeDefinition`, then
  `DefinitionData.ElementalPartDefinition.CustomFiringModeDefinition`, then
  `DefinitionData.WeaponTypeDefinition.DefaultFiringModeDefinition`, else `None`. Zero `LoadObject` calls, zero lazy
  loading, zero writes.

**Classification fix:** In the engine, these pointers are already resident whenever a weapon or `WeaponDefinitionData` is in
play; the native itself never decides what to do with an unloaded or load-failed handle. In Rust Off mode, the four
stops (`damage_type.rs:112`, `damage_type.rs:121`, `firing_mode.rs:117`, `firing_mode.rs:122`) represent an `ow-defs`
store residency/load-failure condition, not unread native behavior, and should be reclassified from `NotYet::not_read`
to `NotYet::layer_absent("ow-defs", ...)`.

## 5. `Object.Localize` INI parsing rules (`localize.rs:222, 237`)

Extends [NATIVE_CONTROLLER_HELPERS.md](NATIVE_CONTROLLER_HELPERS.md) (`Object.Localize`). **Every rule below is
UNVERIFIED in the running game.**

### 5.1 Array keys (`Key[N]`) and duplicate keys (`localize.rs:222`)

- **Inputs:** `SectionName`, `KeyName`, `PackageName`, and parsed INI section entries.
- **Observable results:**
  - **No `[N]` array-key parsing anywhere in `Object.Localize` or the INI cache:** each non-comment line splits at the
    **first** `'='`, trims leading/trailing ASCII space (`' '`) and tab (`'\t'`) from the key, and stores the **literal**
    key string for case-insensitive lookup (`[0]` is part of the literal key text, not an array index).
  - Consequently, `Foo[0]=Bar` does **not** match `Object.Localize(Sec, "Foo", Pkg)`, and **does** match
    `Object.Localize(Sec, "Foo[0]", Pkg)` as an ordinary key.
  - **Duplicate keys use last-occurrence-wins:** when the same case-insensitive key appears multiple times in a section,
    the last occurrence in file order wins (rather than failing as a duplicate-key error).
- **Side effects and observable ordering constraints:** later entries in a section shadow earlier entries with the same
  case-insensitive key name.

### 5.2 Whole-file preprocessing, line continuation, quotes, and escapes (`localize.rs:237`)

- **Inputs:** raw UTF-16 localization/INI file contents, the configured game name, file extension (matched
  case-insensitively against the active language or `"INT"`; let `is_loc` be true when either matches, always true for
  `.int` files), and localization readiness state.
- **Observable results:**
  - **Pre-split text normalization:** `%GAME%` is replaced with the configured game name; when `is_loc` is true, every
    `'%'` character in the file is replaced with `` '`' `` (backtick) prior to line splitting. *(Recorded from
    executable inspection; must be checked live with bl-sdk.)*
  - **Logical line splitting and `\\` continuation:** skips leading `\r` / `\n` and reads to `\r` / `\n` / NUL; if a line
    ends with **two backslashes** (`\\`), replaces the trailing `\\` and any following `\r`, `\n`, `\t`, or NUL up to the
    next non-delimiter character with spaces (`' '`) and joins the next line into the same logical line.
  - **Section headers and key/value lines:** a logical line starting with `'['` and ending with `']'` selects (or
    creates) that section case-insensitively (a line starting with `'['` without a closing `']'` is **not** a parse
    error; it falls through to key/value parsing). Lines before any section header, empty lines, lines starting with `';'`,
    and lines without `'='` are ignored. Remaining lines split at the first `'='`, trimming leading and trailing `' '`
    and `'\t'` from both key and value.
  - **Value decoding — depends solely on whether the trimmed value starts with `'"'`:**
    - **Quoted value (starts with `'"'`):**
      - Strips one leading `'"'` and, if the value has length `> 1` and ends with `'"'`, strips one trailing `'"'` (a
        missing trailing `'"'` is **not** an error).
      - Unescaped embedded `'"'` characters inside the stripped interior are **preserved as literal `'"'`** rather than
        truncating the value early.
      - Escape decoding maps `\\` -> `\`, `\"` -> `"`, `\n` -> LF (`U+000A`), and any other `\<c1><c2>` to the single
        UTF-16 code unit `(hi << 4) | lo` parsed from two hex nibbles (`0–9`, `a–f`, `A–F`; non-hex yields nibble `0`),
        advancing by 3 code units. (In particular, `\r` and `\t` inside a quoted value are **not** special-cased to
        CR/TAB — they take the 2-hex-digit rule.)
    - **Unquoted value (does not start with `'"'`):**
      - A trailing `'"'` is kept literally (not an error).
      - When `is_loc` is true, performs exactly three literal replacements in order: `\n` -> LF (`U+000A`), `\r` -> CR
        (`U+000D`), and `\t` -> TAB (`U+0009`), leaving `\\` and `\"` literal.
      - When `is_loc` is false, stores the trimmed value verbatim.
  - **Post-lookup `###` truncation:** confirmed at **high confidence**: when localization is ready, the returned string
    (whether found or a `?Lang?Package.Section.Key?` placeholder) is truncated at the first case-sensitive `"###"`
    (discarding `"###"` and everything after it). When localization is **not** ready (pre-init), `Object.Localize`
    returns `KeyName` directly **without** `"###"` splitting (minor correction to current `localize.rs:55`).
- **Side effects and observable ordering constraints:** `%GAME%` substitution precedes the `is_loc` `%` -> `` ` `` pass
  (so `%GAME%` expands before stray `%` characters become backticks), both precede `\\` line continuation and key/value
  splitting, and `"###"` truncation runs only after lookup when localization is ready.

### 5.3 Off implementer checklist (`localize.rs`)

- Remove `array_base` splitting and the `L222` `NotRead` refusal; match keys literally (case-insensitive) and let later
  duplicate keys overwrite earlier ones.
- Replace `L228–L242` with the `.int` preprocessing (`%` -> `` ` ``, trailing `\\` line continuation), quoted
  (strip outer quotes + preserve embedded `"` + `\\`/`\"`/`\n`/`\XX` decoder), and unquoted (`\n`/`\r`/`\t` replacement)
  rules, removing the `L237` `NotRead` refusal.
- Return `key.to_string()` directly without `cut("###")` when `!self.ready`.
- Synthetic tests: `Key[0]=Val` does not match `"Key"` and matches `"Key[0]"`; duplicate key last-wins; quoted value
  with `\"`, `\\`, `\n`, unescaped embedded `"`, missing trailing `"`, and `\41` hex escape (`'A'`); unquoted value
  with `\n`, `\r`, `\t`, literal `\\`, literal `\"`, and trailing `"`; `\\` line continuation; `%` -> `` ` `` on `.int`;
  `###` truncation on ready lookup vs untouched `KeyName` when not ready.

## 6. `BlackMarketUpgradeAttributeValueResolver` (`blackmarket_upgrade.rs:142`)

Extends [NATIVE_BLACKMARKET_UPGRADES.md](NATIVE_BLACKMARKET_UPGRADES.md). **All rules below are UNVERIFIED in the
running game.**

- **`reference_refusal` (`blackmarket_upgrade.rs:142`)** is only reachable in `ParityMode::Reference`; `ParityMode::Off`
  already implements the native read rule (`GetValue` / `GetBaseValue`). Because the native behavior is already read and
  implemented in Off, `reference_refusal` should be reclassified from `NotYet::not_read` to `NotYet::not_ported`
  (Reference-only C++ stand-in gap).
- **Confidence upgrades for `NATIVE_BLACKMARKET_UPGRADES.md`:**
  - The context-object cast in `GetValue` / `GetBaseValue` was confirmed as exact `WillowPlayerController` (raising
    section 2 from medium to **high** confidence).
  - All three write methods (`AddAttributeModifier`, `RemoveAttributeModifier`, `SetAttributeBaseValue`) on
    `BlackMarketUpgradeAttributeValueResolver` are constant-false no-ops (confirming the resolver is strictly read-only).

## 7. Live bl-sdk confirmation plan (deferred — requires maintainer session)

No live game session was run for this note. When a bl-sdk session is granted, verify these cases against the running
game to move rules from `UNVERIFIED` to verified:

1. **UVHM Overpower `GetGameStageForSpawnedInventory` (`loot_gamestage.rs:118`):** on a UVHM (`CurrentPlaythrough == 2`)
   `WillowPlayerPawn` at level 79 vs level 80 with `GRI.OverpowerLevelModifier` set to `0`, `4`, and `10`, confirm level
   79 returns `GameStage` and level 80 returns `80 + OverpowerLevelModifier`.
2. **`FlagDefinition.ApplyFlagInitializationData` (`maya9.rs:68`):** call with a `RuleEngineFlagValueResolver` flag
   not yet registered on a `RuleEngine` (`ChanceTrue` 1.0, `Duration` 0.0 vs `5.0`) and confirm automatic registration,
   flag-record value/edge/timestamp/duration state, and that `ProbabilityTrue` is ignored.
3. **`BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects` (`maya9.rs:120`):** call on a UVHM target
   at levels 50, 72, 80, and 80+OP8 and confirm which `BalanceModifiers` entry's `AttributeEffectsForPlayers` is applied.
4. **`Object.Localize` (`localize.rs:222, 237`):** test an `.int` section containing `Key[0]=...`, duplicate keys,
   quoted values with `\"`, `\\`, `\n`, embedded unescaped `"`, and `\41`, unquoted values with `\n`/`\r`/`\t`/`\\`,
   a `%` character, and `###` suffix, confirming exact string outputs from `Object.Localize`.
5. **`BlackMarketUpgradeAttributeValueResolver` (`blackmarket_upgrade.rs:142`):** confirm non-`WillowPlayerController`
   context returns `0.0` and write attempts (`AddAttributeModifier` / `SetAttributeBaseValue`) return `false`.
