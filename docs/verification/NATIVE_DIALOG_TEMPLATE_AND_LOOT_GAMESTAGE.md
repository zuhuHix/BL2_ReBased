# Native dialog templates, pawn loot game stage, stage 10 ShieldVar fallback, and BehaviorKernel allocators (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-DIALOG-TEMPLATE-AND-LOOT-GAMESTAGE, decision
2026-12-04-11. Read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock)
and matched against the cooked packages with `tools/ghidra/class_layout.py`, written in our own words. No decompiler
output, pseudo-code, addresses, offsets or listing structure is reproduced here, and raw output stays under ignored
`local/analysis/dtlg/`. **Every rule is UNVERIFIED in the running game.** No live bl-sdk session was taken.

**Clean room.** This pass writes documentation only; no production code is changed. An implementer codes the Off
rules from this note alone, keeping `ParityMode::Reference` unchanged.

## Summary

| Native / path | Script / internal shape | Slice relevance | Confidence | Status |
|---|---|---|---|---|
| `WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent` / `TriggerTemplateEvent` | `static native function StaticTriggerTemplateEvent(GearboxDialogEventTag EventTag, optional Object Instigator, optional Object Other, optional Object ObjectParameter)` and virtual instance `TriggerTemplateEvent(...)` | Link 3 (`AddKillStreakScore`), Link 14 (`StartInjuredDeathSequence`) | high | UNVERIFIED |
| `WillowPawn.GetGameStageForSpawnedInventory` / `SetGameStageForSpawnedInventory` | `native function int GetGameStageForSpawnedInventory()` and `native function SetGameStageForSpawnedInventory(int NewGameStage)` (`WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`) | Link 3 / Link 5 enemy loot level | high (base, AI, non-UVHM player), medium (fields identified by layout fit, UNVERIFIED (fitted)) | UNVERIFIED |
| `WillowDamagePipeline.AdjustDamage` stage 10 `ShieldVar` fallback | `WillowPawn` `IDamageable` shield accessors when `ShieldArmor` resolves to no pool and `ShieldVar` is positive | `crates/ow-combat/src/shield_stage.rs` `SHIELD_VAR` refusal | high | UNVERIFIED |
| `BehaviorKernel` slot counter 32, `ProcessDeathList` drain, `PID` reuse, unregister sweep, `Providers` and `ObjectVariables` allocators | Internal kernel tables and tick order behind `BeginNondeterministicProviderRegistration`, `ForceUnregisterBehaviorConsumer`, `RegisterBehaviorConsumer` | Maya Phaselock (`Skill.Activate` / `Skill.Deactivate`), `NATIVE_BEHAVIOR_PROVIDERS.md` open questions 1 to 3 | high (tick drain, LIFO reuse, refcounted providers, per-consumer sweep), medium-high (slot readers) | UNVERIFIED |

## 1. `WillowDialogGlobalsDefinition.TriggerTemplateEvent` and `StaticTriggerTemplateEvent`

Extends [NATIVE_DIALOG.md](NATIVE_DIALOG.md) and [NATIVE_LINKS_3_4_TAIL.md](NATIVE_LINKS_3_4_TAIL.md) section 8
(which read `WillowDialogGlobalsDefinition.Get`).

### 1.1 Exact C++ behavior

Both execs read four object parameters (`EventTag`, `Instigator`, `Other`, `ObjectParameter`) and return nothing.

- **`StaticTriggerTemplateEvent`:**
  1. If `EventTag` is None, returns immediately with zero reads and zero writes.
  2. Fetches the engine globals singleton (`GearboxGlobals`), reads `TheGlobalsDefinition`, reads its `Dialog` field,
     and casts it to `WillowDialogGlobalsDefinition`. If any link is None or the cast fails, returns immediately with
     zero writes.
  3. Calls the virtual `TriggerTemplateEvent(EventTag, Instigator, Other, ObjectParameter)` on that dialog globals
     definition.
- **`TriggerTemplateEvent` (virtual on `WillowDialogGlobalsDefinition`):**
  1. If `EventTag` is None, returns immediately with zero reads and zero writes.
  2. Fetches the engine globals singleton (`GearboxGlobals`), reads `TheDialogManager`, and casts it to
     `WillowDialogManager`.
  3. Checks that both `self.DefaultTemplateGroup` (`GearboxDialogTemplateGroup`) and the cast `WillowDialogManager`
     are non-None. If either is None, returns immediately with zero writes and zero calls.
  4. Otherwise calls `WillowDialogManager.TriggerGroupEvent(self.DefaultTemplateGroup, EventTag, Instigator, Other,
     ObjectParameter, None)` (passing None for the optional reuse event-data argument).

### 1.2 Gameplay writes vs dialog playback

- **When `EventTag` is None, `DefaultTemplateGroup` is None, or no `WillowDialogManager` is installed** (including
  the headless combat world, which spawns no dialog manager): both natives are **exact no-ops** with zero writes,
  zero loads, zero random draws, and zero callbacks.
- **When a `WillowDialogManager` IS present and `DefaultTemplateGroup` is non-None:** `TriggerGroupEvent` runs the
  template group's dialog graph ([NATIVE_DIALOG.md](NATIVE_DIALOG.md)). Even when no audio device is available (so
  `GearboxDialogComponent.Talk` declines to start audio), graph traversal before `Talk` can still mutate
  dialog-manager state (pooled `GearboxDialogEventData`, `bOncePerSession` played-tag tracking, chance/random-branch
  draws, and talker registration). It does not directly write pawn health, shield, or combat state, but dialog nodes
  can dispatch further dialog events.

### 1.3 Off preflight and commit contract

`ParityMode::Reference` is unchanged. Off is strictly read-only, load-free, and dispatch-free on every branch it
accepts:

1. **Early None tag:** if `EventTag` is None, return immediately with no reads or writes.
2. **Receiver resolution (`StaticTriggerTemplateEvent` only):**
   - Look up the engine globals singleton (`GearboxGlobals` / `WillowGlobals`). If absent, return immediately.
   - Require the globals singleton to be resident (else `NotRead`).
   - Read `TheGlobalsDefinition` (declared scalar object, `array_dim == 1`, else `VmError::Script`). If None, return
     immediately.
   - Require `TheGlobalsDefinition` to be resident (else `NotRead`). Read `Dialog` (declared scalar object,
     `array_dim == 1`, else `VmError::Script`). If None, return immediately.
   - Require `Dialog` to be resident (else `NotRead`). If it is not a `WillowDialogGlobalsDefinition` (`is_a`),
     return immediately. Proceed as `TriggerTemplateEvent` with `Dialog` as receiver.
3. **Instance checks (`TriggerTemplateEvent`):**
   - Require the receiver to be resident (else `NotRead`) and a `WillowDialogGlobalsDefinition` (else
     `VmError::Script`).
   - Read `DefaultTemplateGroup` (declared scalar object, `array_dim == 1`, else `VmError::Script`). If None, return
     immediately (exact no-op).
4. **Dialog manager check:**
   - Look up the engine globals singleton; if absent, return immediately (exact no-op).
   - Require the globals singleton to be resident (else `NotRead`), and read `TheDialogManager` (declared scalar
     object, `array_dim == 1`, else `VmError::Script`). If None, return immediately (exact no-op; this is the path
     taken by links 3 and 14 in the headless combat world).
   - If `TheDialogManager` is non-None, require it to be resident (else `NotRead`). If it is not a
     `WillowDialogManager` (`is_a`), return immediately (exact no-op).
5. **Live dialog manager dispatch (settled hub ruling `2026-12-04-11`):**
   - When both `DefaultTemplateGroup` and a resident `WillowDialogManager` are non-None, return typed `NotRead`
     ("WillowDialogGlobalsDefinition.TriggerTemplateEvent: TriggerGroupEvent dispatch with a live
     WillowDialogManager") until `TriggerGroupEvent` is ported (settled hub ruling `2026-12-04-11`, Off only,
     `Reference` unchanged, UNVERIFIED: no headless stand-in over a live dialog manager).

**Synthetic tests to write:**
- `StaticTriggerTemplateEvent` and `TriggerTemplateEvent` with `EventTag = None` (immediate no-op even without
  globals).
- `StaticTriggerTemplateEvent` with missing `TheGlobalsDefinition`, missing `Dialog`, or non-Willow `Dialog`
  (immediate no-op).
- `TriggerTemplateEvent` with `DefaultTemplateGroup = None` (immediate no-op).
- `TriggerTemplateEvent` with `DefaultTemplateGroup` set and `TheDialogManager = None` or non-`WillowDialogManager`
  (immediate no-op, zero writes).
- `TriggerTemplateEvent` with non-resident globals, receiver, or `TheDialogManager` (returns `NotRead` without
  loading).
- `TriggerTemplateEvent` with both `DefaultTemplateGroup` and a resident `WillowDialogManager` set (returns typed
  `NotRead` per settled hub ruling `2026-12-04-11`).
- Wrong property kind or `array_dim != 1` on `TheGlobalsDefinition`, `Dialog`, `DefaultTemplateGroup`, or
  `TheDialogManager` (returns `VmError::Script`).

## 2. `WillowPawn.GetGameStageForSpawnedInventory` and `SetGameStageForSpawnedInventory`

Extends [NATIVE_LOOT.md](NATIVE_LOOT.md) and [NATIVE_LOOT_SPAWN.md](NATIVE_LOOT_SPAWN.md).

### 2.1 Exact C++ behavior across `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn`

Both script entry points dispatch virtually on `WillowPawn`:

- **`WillowPawn` (base implementation):**
  - `SetGameStageForSpawnedInventory(int NewGameStage)`: empty no-op; writes nothing.
  - `GetGameStageForSpawnedInventory()`: delegates to `IBalancedActor.GetGameStage()`. On `WillowPawn`, that returns
    the pawn's `GameStage` integer field.
- **`WillowPlayerPawn`:**
  - `SetGameStageForSpawnedInventory(int NewGameStage)`: inherits `WillowPawn`'s empty no-op.
  - `GetGameStageForSpawnedInventory()`: inherits `WillowPawn`'s delegation to `IBalancedActor.GetGameStage()`, which
    `WillowPlayerPawn` overrides:
    1. Checks that the world exists, `WorldInfo` exists, and `WorldInfo.GRI` casts to `WillowGameReplicationInfo`.
    2. Calls `GRI.GetCurrPlaythrough()` (which reads `WillowGameReplicationInfo.CurrentPlaythrough`,
       [NATIVE_SETTINGS_FILL.md](NATIVE_SETTINGS_FILL.md) section 3). Checks whether `CurrentPlaythrough + 1 > 2`
       (playthrough 2 or higher, i.e., UVHM, excluding signed wraparound at `i32::MAX`).
    3. Checks that the pawn's `Controller` casts to `WillowPlayerController`.
    4. Compares `self.GetExpLevel()` (`IBalancedActor` experience-level virtual) against the global maximum possible
       player level cap (base 50 plus installed level-cap DLC increments, the same helper called by
       `WillowPlayerController.GetMaximumPossiblePlayerLevelCap`). If equal, returns
       `self.GetExpLevel() + GRI.OverpowerLevelModifier`.
    5. On every other branch (including playthrough 0 and 1 in the vertical slice, missing world or GRI, non-player
       controller, or level below cap), falls back to `WillowPawn`'s `IBalancedActor.GetGameStage()`, returning
       `WillowPawn.GameStage`.
- **`WillowAIPawn` (overrides both pawn virtuals):**
  - `GetGameStageForSpawnedInventory()`: returns `WillowAIPawn.GameStageForSpawnedInventory` (plain integer read).
  - `SetGameStageForSpawnedInventory(int NewGameStage)`: clamps values below 2 to 1 (if `NewGameStage < 2`, stores
    1, else stores `NewGameStage`) and writes `WillowAIPawn.GameStageForSpawnedInventory`.

**Field identification note:** `WillowPawn.GameStage` and `WillowAIPawn.GameStageForSpawnedInventory` are identified by
layout fit, UNVERIFIED (fitted) (extends [NATIVE_LOOT_SPAWN.md](NATIVE_LOOT_SPAWN.md)).

### 2.2 Off preflight and commit contract

`ParityMode::Reference` is unchanged. Require the receiver to be resident (else `NotRead`) and a `WillowPawn` (else
`VmError::Script`).

- **`GetGameStageForSpawnedInventory` (strictly read-only, load-free, dispatch-free):**
  - If `is_a(receiver, WillowAIPawn)`: read `GameStageForSpawnedInventory` (declared scalar `IntProperty`,
    `array_dim == 1`, else `VmError::Script`) and return it.
  - Else if `is_a(receiver, WillowPlayerPawn)`:
    - Look up `WorldInfo` from the world service; if present, require it to be resident (else `NotRead`), and read
      `GRI` (declared scalar object, `array_dim == 1`, else `VmError::Script`).
    - If `GRI` is non-None, require it to be resident (else `NotRead`). If `is_a(GRI, WillowGameReplicationInfo)`:
      read `CurrentPlaythrough` (declared scalar `IntProperty`, `array_dim == 1`, else `VmError::Script`).
    - If `CurrentPlaythrough.wrapping_add(1) > 2` (i.e., `CurrentPlaythrough >= 2` and `CurrentPlaythrough < i32::MAX`):
      read `Controller` on the pawn (declared scalar object, `array_dim == 1`, else `VmError::Script`); if non-None,
      require it to be resident (else `NotRead`); if `is_a(Controller, WillowPlayerController)`, return `NotRead`
      ("WillowPlayerPawn.GetGameStage: UVHM Overpower level-cap check"), because the DLC level-cap globals and
      `WillowPlayerPawn.GetExpLevel` native body were not read in this pass. *(Read since, 2026-12-05, decision
      `2026-12-05-115`: [NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md](NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md)
      section 2 confirms `GetMaximumPossiblePlayerLevelCap()` is the static constant sum `80` (`50 + 11 + 11 + 8`, zero
      writers, no DLC ownership check), `WillowPlayerPawn.GetExpLevel()` reads `WillowPlayerReplicationInfo.ExpLevel`
      with `DrivenVehicle` fallback or `0`, matching `== 80` returns `exp_level + GRI.OverpowerLevelModifier` unclamped,
      and the residency check at `loot_gamestage.rs:62` is a load-free `ow-defs` residency guard -> `LayerAbsent`.)*
    - Otherwise (all playthrough 0 and 1 runs, missing world/GRI, or non-player controller): read `GameStage`
      (declared scalar `IntProperty`, `array_dim == 1`, else `VmError::Script`) and return it.
  - Else (plain `WillowPawn` or other non-AI, non-player subclass): read `GameStage` (declared scalar `IntProperty`,
    `array_dim == 1`, else `VmError::Script`) and return it.
- **`SetGameStageForSpawnedInventory(int NewGameStage)`:**
  - If `is_a(receiver, WillowAIPawn)`:
    - Preflight (write-free): verify `GameStageForSpawnedInventory` is declared scalar `IntProperty`
      (`array_dim == 1`, else `VmError::Script`), compute `clamped` as `1` when `NewGameStage < 2` else
      `NewGameStage`, and dry-run `Heap::check_write_in` for `GameStageForSpawnedInventory` with
      `Value::Int(clamped)`.
    - Commit: write `Value::Int(clamped)` to `GameStageForSpawnedInventory`.
  - Else (`WillowPawn`, `WillowPlayerPawn`, or other non-AI `WillowPawn`): no-op (writes nothing).

**Synthetic tests to write:**
- `WillowAIPawn`: `SetGameStageForSpawnedInventory` with `-5`, `0`, `1` stores `1`; with `2` and `15` stores `2` and
  `15`; `GetGameStageForSpawnedInventory` reads back the stored value.
- `WillowPawn` and `WillowPlayerPawn` (playthrough 0 and 1, or no `WorldInfo`/GRI, or non-player controller):
  `SetGameStageForSpawnedInventory` is a no-op (does not touch `GameStage`), and `GetGameStageForSpawnedInventory`
  returns `GameStage`.
- `WillowPlayerPawn` with `WillowGameReplicationInfo.CurrentPlaythrough == 2` and a resident
  `WillowPlayerController`: returns `NotRead` without writing anything; with `CurrentPlaythrough == i32::MAX` (signed
  wrap) or non-`WillowPlayerController`, falls back to `GameStage`.
- Non-resident receiver, `WorldInfo`, `GRI`, or `Controller` (when reached): returns `NotRead` without loading.
- Wrong property kind or `array_dim != 1` on `GameStage`, `GameStageForSpawnedInventory`, `GRI`,
  `CurrentPlaythrough`, or `Controller`: returns `VmError::Script`.

## 3. `WillowDamagePipeline.AdjustDamage` stage 10 `ShieldVar` fallback

Resolves the `SHIELD_VAR` refusal in `crates/ow-combat/src/shield_stage.rs` and extends
[NATIVE_DAMAGE_DEATH.md](NATIVE_DAMAGE_DEATH.md) stage 10 and [NATIVE_LINKS_3_4_TAIL.md](NATIVE_LINKS_3_4_TAIL.md)
section 9.

### 3.1 Exact C++ shield accessors on `WillowPawn`

`WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` share one `IDamageable` shield implementation:

- **`GetShieldStrength()`:** reads the current value of `ShieldArmor` if `ShieldArmor` resolves to a valid pool;
  otherwise returns `ShieldVar` converted to `float`.
- **`GetMaxShieldStrength()`:** reads the max value of `ShieldArmor` if `ShieldArmor` resolves to a valid pool;
  otherwise returns `ShieldMaxVar` converted to `float`.
- **`SetShieldStrength(float NewVal)`:** checks whether `ShieldArmor` resolves to a valid pool. When valid, writes
  the pool's current value. **When `ShieldArmor` has no valid pool, it does nothing at all:** `ShieldVar`,
  `ShieldMaxVar`, and `bHasShieldVar` are never written by `SetShieldStrength`.
- **`UpdateShieldVars()` (separate authority replication helper):** only runs on authority (`Role == ROLE_Authority`)
  to mirror a valid `ShieldArmor` pool into replicated integer fields `ShieldVar`, `ShieldMaxVar`, and
  `bHasShieldVar` (scaling down to `i32::MAX` if `MaxValue` exceeds `2.1474836e9`). Stage 10 does not write
  `ShieldVar` through `SetShieldStrength`.

### 3.2 Exact stage 10 behavior when `ShieldArmor` has no pool and `ShieldVar > 0`

Because stage 10 talks to the victim strictly through `IDamageable` (`GetShieldStrength`, `GetMaxShieldStrength`,
`SetShieldStrength`):

1. **No-shield fast exit:** when `ShieldArmor` resolves to no pool and `ShieldVar <= 0`, `GetShieldStrength()` is
   non-positive, so stage 10 does not apply (matches existing `shield_stage.rs`).
2. **Positive `ShieldVar` entry:** when `ShieldArmor` resolves to no pool and `ShieldVar > 0`, `GetShieldStrength()`
   returns `S_before = ShieldVar as f32 > 0.0` and `GetMaxShieldStrength()` returns
   `S_max = ShieldMaxVar as f32`.
3. **Identical stage 10 math and resist notification:** healing check, shield-penetration roll, `ShieldDamageModifier`
   (on `WillowGame.WillowDamageTypeDefinition`, else `1.0`), pawn damage-type resistance,
   `effective = damage * factor * pawn_modifier`, `absorbed = effective.min(S_before)`, and
   `new_value = S_before - absorbed` all run identically to the pool-backed path. Resist feedback runs before
   absorption feedback when `DamageTypeDef` is a `WillowDamageTypeDefinition`, `Instigator` is non-None, and the
   combined multiplier is below `WillowDamagePipeline.ResistDamageReductionThreshold`.
4. **Recent-damage tracking and absorption notification (before `SetShieldStrength` / depletion):** when
   `absorbed > 0.0`, stage 10 computes `DamageSeverityPercent = absorbed / S_max` (with `S_max` from `ShieldMaxVar`),
   runs `RecordRecentDamage` (`DamagedPawn.RecentDamage`, using `2026-12-04-05`'s tracker contract) gated on
   `DamageTypeDef` being a `WillowGame.WillowDamageTypeDefinition`, and runs `NotifyRecentDamage` gated on `Instigator`
   being non-None (in resist-then-absorption order).
5. **Write-back no-op and depletion:** `SetShieldStrength(new_value)` sees an invalid `ShieldArmor` reference and
   writes nothing (`ShieldVar` stays unchanged). When `new_value <= 0.0`, `OnShieldDepleted` runs (`2026-12-04-07`),
   where its `ShieldArmor`-gated skill-event and combat-music block is skipped (no valid pool) and only the cloak / AI
   lost-shield animation checks execute.
6. **Post-depletion summary tail:** after depletion, stage 10 records summary `DamageDealtToShields` and
   `ShieldReduction` and computes carried working damage `carry = (effective - absorbed) / factor` when `factor > 0.0`
   (else `0.0`).

### 3.3 Off preflight and commit contract (`crates/ow-combat/src/shield_stage.rs`)

`ParityMode::Reference` is unchanged.

- Change `ShieldPlan.pool` from `ObjRef` to `Option<ObjRef>` (`Some(pool)` for a valid resolved pool, `None` for the
  `ShieldVar` fallback).
- In `plan_shield`:
  - When `resolve_resident(vm, r)?` returns `None`:
    - Read `ShieldVar` (declared scalar `IntProperty`, `array_dim == 1`, else `VmError::Script`).
    - If `ShieldVar <= 0`, return `Ok(None)`.
    - Otherwise set `shield = ShieldVar as f32` and `pool = None`, and continue into the exact same healing,
      shield-penetration, player-instigator, `ShieldDamageModifier`, pawn-resistance, `effective`, `absorbed`,
      `new_value`, `carry`, and resist-notification computation as the pool path.
  - Pool commit preflight (`preflight_commit`) runs **only when `pool` is `Some(p)` and `absorbed != 0.0`**. When
    `pool` is `None`, no pool write occurs, so `preflight_commit` is skipped and the nominal `absorbed` shield damage
    feeds `DamageSeverityPercent`, recent-damage tracking, and summary updates.
  - When `pool` is `None` and `absorbed > 0.0`: read `ShieldMaxVar` (declared scalar `IntProperty`,
    `array_dim == 1`, else `VmError::Script`) as the max-shield divisor for `DamageSeverityPercent`. If
    `ShieldMaxVar <= 0`, refuse before any write with `NotRead` ("AdjustDamage stage 10: ShieldVar hit with
    non-positive ShieldMaxVar") so Off neither commits NaN/infinity nor invents a clamp. If `ShieldMaxVar > 0`,
    require `DamageSeverityPercent = absorbed / (ShieldMaxVar as f32)` to be finite (else `VmError::Script`), gate
    `RecordRecentDamage` on `DamageTypeDef` being a `WillowGame.WillowDamageTypeDefinition`, and gate
    `NotifyRecentDamage` on `Instigator` being non-None (matching the pool path's guards and resist-then-absorption
    order before `SetShieldStrength` / depletion).
  - When `new_value <= 0.0`, run the same `OnShieldDepleted` preflight/routing as the pool path (followed by the
    post-depletion `DamageDealtToShields`, `ShieldReduction`, and `carry` tail).
- In `check_commit` and `commit_shield`: when `plan.pool` is `None`, skip the pool write while preserving the commit
  order (resist notification, `WillowDamageTypeDefinition`-gated `RecentDamage` write and `Instigator`-gated absorption
  notification, skipped pool write / depletion routing, then post-depletion `DamageDealtToShields`, `ShieldReduction`,
  and carried damage).

**Synthetic tests to write:**
- No valid `ShieldArmor` pool and `ShieldVar <= 0`: stage 10 returns `Ok(None)` and writes nothing.
- No valid `ShieldArmor` pool and `ShieldVar > 0` with `ShieldMaxVar > 0`, non-depleting hit (`absorbed > 0`):
  `DamageDealtToShields`, `ShieldReduction`, and carried damage match the pool math, `ShieldVar` is unchanged after
  commit, and `RecentDamageTracker` receives the shield-side update using `ShieldMaxVar`.
- No valid `ShieldArmor` pool and `ShieldVar > 0` with zero `ShieldDamageModifier` (`absorbed == 0`): no pool write,
  no tracker write, `ShieldVar` unchanged.
- No valid `ShieldArmor` pool and `ShieldVar > 0` with `ShieldMaxVar <= 0` and `absorbed > 0`: refuses cleanly with
  `NotRead` before any write.
- Depleting `ShieldVar` hit (`new_value <= 0.0`): routes to `OnShieldDepleted` with `ShieldArmor` invalid (no pool
  write, `ShieldVar` unchanged).
- Wrong property kind or `array_dim != 1` on `ShieldVar` or `ShieldMaxVar`: returns `VmError::Script`.

## 4. `BehaviorKernel` open questions 1 to 3 (`PID` reuse, `ProcessDeathList` drain, unregister sweep, allocators)

Resolves open questions 1, 2, and 3 of [NATIVE_BEHAVIOR_PROVIDERS.md](NATIVE_BEHAVIOR_PROVIDERS.md) and decision
2026-11-16-50's open allocator item for Maya's Phaselock (`Skill.Activate` / `Skill.Deactivate`).

### 4.1 Open question 1: who reads a sequence's slot number (32 = none)

- In `IntializeBehaviorProviderForConsumer`, each initialized sequence record receives a slot number: `0` through
  `31` while the consumer's "gets slot numbers" flag is set and its slot counter is below 32 (incrementing the
  counter each time), or `32` ("no slot") otherwise. `BeginNondeterministicProviderRegistration` sets the consumer's
  slot counter to `32` so all later sequences get `32`.
- Among the five kernel paths examined (`ActivateBehaviorEvent`, thread stepping, `IsBehaviorSequenceEnabled`,
  `ProcessReplicatedBehaviorEvent`, and `ProcessReplicatedBehaviorConsumerState`), only
  `ProcessReplicatedBehaviorConsumerState` reads the sequence slot number: for each sequence with `slot < 32`, it tests
  bit `slot` in the replicated sequence-enabled bitmask (one flag per slot `0..31`) and starts or stops the sequence to
  match server state.
- `ProcessReplicatedBehaviorEvent` matches sequences by list position rather than slot number; `ActivateBehaviorEvent`,
  `IsBehaviorSequenceEnabled`, and thread stepping do not read the slot number.
- **Scope and inference caveat (`UNVERIFIED` in game):** the server-side replication packer that constructs
  `ReplicatedBehaviorConsumerState` (the counterpart of `ProcessReplicatedBehaviorConsumerState`) was not traced, and
  no live session was run. That `BeginNondeterministicProviderRegistration`'s Off no-op (after handle check, handle
  unchanged) has no gameplay impact in single-player and headless Off is therefore an **inference from the five examined
  paths, `UNVERIFIED` in game**.

### 4.2 Open question 2: `ProcessDeathList` drain timing, `Processes` allocator, and `PID` reuse

- **Consumer `PID` allocation (`RegisterBehaviorConsumer`):** the kernel's `Processes` table tracks occupied consumer
  records, an active count, a high-water mark, and a LIFO free list (`FirstFreeIndex`, with `-1` meaning empty).
  Registering a consumer pops and occupies the head of `FirstFreeIndex` whenever the free list is non-empty; otherwise
  it allocates the next sequential `PID` at the high-water mark and advances it.
- **Immediate effects of `ForceUnregisterBehaviorConsumer` (correcting two labels in `NATIVE_BEHAVIOR_PROVIDERS.md`):**
  when called on an already-unregistered consumer (state `1`), the kernel leaves its internal tables untouched and still
  writes `-1` to the caller's by-reference handle. On a live consumer, it transitions the consumer to the unregistered
  state (`1`) and queues its `PID` onto `ProcessDeathList` without returning that `PID` to `FirstFreeIndex` yet. If the
  kernel's debug watch `PID` matches this consumer, the watch `PID` resets to `-1` (the `bwatch` and `bunwatch` console
  commands show this field is the debug watch `PID`, not an active-execution "current consumer `PID`"). The kernel then
  stops every running thread belonging to the consumer (releasing per-thread state and marking each thread finished in
  state `2`), drops any queued entries for that consumer from `ProviderRemovalList` when its pending-removal count is
  non-zero and resets that count to `0` (`ProviderRemovalList` queues pending provider removals from
  `RemoveBehaviorProviderFromConsumer`, not deferred registrations), runs the per-consumer cleanup sweep (section 4.3),
  and writes `-1` into the caller's by-reference handle (even when the incoming handle named no live consumer).
- **Kernel tick drain order:** each `BehaviorKernel` tick executes three phases in order:
  - First, it drains `ProviderRemovalList`: for each queued `(PID, ProviderIndex)` whose consumer is still active, it
    stops threads owned by that provider, notifies sequence owners, clears that provider's dynamic behaviors and object
    variables, decrements `Providers[ProviderIndex]`'s reference count, removes that provider's sequences from the
    consumer, and resets the consumer's pending-removal count to `0`.
  - Second, it drains `ProcessDeathList` from head to tail: for each queued `PID` still in range and occupied, it
    returns the consumer record to the free state (`0`), resets its stored `PID` to `-1`, clears the consumer reference
    and remaining per-consumer lists (sequences, dynamic behaviors, variables), decrements the active process count,
    marks the entry free, and pushes `PID` onto the head of `FirstFreeIndex`, then empties `ProcessDeathList`.
  - Third, it ticks `ActiveThreads`, discarding threads already in finished state (`2`) or belonging to a freed consumer
    and advancing the remaining active threads.
- **Observable `PID` reuse (Maya's Phaselock `Skill.Activate` / `Skill.Deactivate`):**
  - **Within the same tick** (no kernel tick between `ForceUnregisterBehaviorConsumer` and the next
    `RegisterBehaviorConsumer`), the unregistered `PID` remains occupied in state `1` inside `ProcessDeathList` and is
    **not reused**; the next registration pops a previously drained free `PID` or advances the high-water mark.
  - **After a kernel tick drains `ProcessDeathList`** (such as across Phaselock cooldown), the freed `PID` sits at the
    head of `FirstFreeIndex` and is **reused in LIFO order**. When multiple consumers unregister before a single tick,
    head-to-tail draining onto the LIFO stack means the last consumer drained is handed out first.

### 4.3 Open question 3: unregister sweep contents and `Providers` / `ObjectVariables` allocators

- **Deduplicated `Providers` allocator (`Providers` and `ProvidersIndexFreeList`):** each entry in `Providers` pairs a
  provider definition with a reference count. Acquiring a provider scans `Providers` for an existing entry matching that
  definition and increments its reference count when found, sharing one index across consumers; otherwise it reuses a
  freed index popped from `ProvidersIndexFreeList` (or appends a new entry when the free list is empty) with reference
  count `1`. Releasing a provider decrements its reference count and, when the count reaches `0` or below, clears the
  definition reference and pushes the index onto `ProvidersIndexFreeList`.
- **Per-consumer unregister cleanup (end of `ForceUnregisterBehaviorConsumer`):** the sweep operates solely on the
  unregistering consumer rather than scanning unrelated consumers. In observable order, it clears the consumer object
  reference on the record; walks the consumer's sequence list and invokes each sequence's cleanup notification callback
  with `(PID, sequence)` whenever the sequence's provider definition supplies a non-None sequence owner/callback object;
  releases each unique provider index referenced by those sequences once (decrementing its reference count in
  `Providers`, returning the index to `ProvidersIndexFreeList` at `0` or below) and marks each sequence's provider index
  as `-1`; clears every object-typed variable belonging to the consumer in `ObjectVariables` and pushes those indices
  onto `ObjectVariablesIndexFreeList`; and releases each non-None runtime object in the consumer's dynamic-behavior /
  event list while clearing its reference. Remaining per-consumer container storage and the `Processes` entry itself are
  reclaimed during the next tick's `ProcessDeathList` drain (section 4.2).

### 4.4 Off contract for `ow-behavior`

`ParityMode::Reference` is unchanged.

- Track `Processes` with an explicit `ProcessDeathList` queue and a LIFO `free_pids` stack:
  - `RegisterBehaviorConsumer`: pop from `free_pids` if non-empty, else allocate `next_pid` (`high_water_mark`) and
    increment it.
  - `ForceUnregisterBehaviorConsumer`:
    - **Preflight before any kernel mutation:** first verify the caller's by-reference `BehaviorConsumerHandle.PID`
      target is writable (`Heap::check_write_in` / valid lvalue). Next check whether the consumer record for `PID` is
      still **registered (state `2`)**. If `PID` is missing, out of range, free (state `0`), or already unregistered
      (state `1` — e.g., a second handle pointing at a `PID` still awaiting `ProcessDeathList` drain), take the
      **handle-only path**: skip callback scanning and kernel teardown, do **not** queue `PID` onto `ProcessDeathList`
      again, and write only `-1` into the caller's handle. Only when the consumer is still registered (state `2`),
      inspect its sequence list for any sequence whose provider definition has a non-None sequence owner/callback
      object; if any such cleanup callback is unported in Off, return typed `NotRead`
      ("BehaviorKernel.ForceUnregisterBehaviorConsumer: sequence-owner cleanup callback") **before** mutating any
      kernel state (`Processes`, `ProcessDeathList`, debug watch `PID`, threads, `ProviderRemovalList`, `Providers`,
      `ObjectVariables`, or the caller's handle).
    - **Commit order (registered state `2` consumer when preflight passes):** mark the consumer unregistered (state
      `1`), append `PID` to `ProcessDeathList` (not `free_pids`), clear the debug watch `PID` if equal, stop all
      running threads for `PID`, drop `PID`'s entries from `ProviderRemovalList` (resetting its pending-removal count
      to `0`), clear the consumer object pointer, run any ported sequence-owner cleanup callbacks in sequence-list
      order with `(PID, sequence)`, release unique provider refcounts into `ProvidersIndexFreeList` (marking sequence
      provider indices `-1`), release object-variable entries into `ObjectVariablesIndexFreeList`, release dynamic
      behaviors, and write `-1` into the caller's handle.
  - Kernel tick: drain `ProviderRemovalList`, then drain `ProcessDeathList` (returning records to free state `0` and
    pushing each freed `PID` onto `free_pids` in drain order), then tick active threads.
- Track `Providers` with `(ProviderDef, RefCount)` deduplication and `ProvidersIndexFreeList`, and
  `ObjectVariables` with `ObjectVariablesIndexFreeList`.
- Keep `BeginNondeterministicProviderRegistration` as a handle-checked no-op in Off (handle unchanged; optional slot
  counter `32` may be stored without affecting single-player execution, an inference from section 4.1 that remains
  `UNVERIFIED` in game).

**Synthetic tests to write:**
- Same-tick `Register`, then `ForceUnregister`, then `Register` (no tick in between): second `Register` gets a fresh
  `PID` (not the just-unregistered one), and caller handle is `-1`.
- Cross-tick `Register`, then `ForceUnregister`, then kernel tick, then `Register`: second `Register` reuses the
  released `PID`.
- Multi-death LIFO: unregister `PID` A then `PID` B, run one kernel tick, then two `Register` calls return B then A.
- Shared provider refcount: two consumers initialize the same provider (`RefCount == 2`), unregistering the first
  leaves `RefCount == 1` (slot stays allocated), unregistering the second drops `RefCount` to 0 and returns the slot
  to `ProvidersIndexFreeList`, and a third consumer reuses that provider slot.
- Object variable cleanup: consumer with an object-typed variable releases its entry to `ObjectVariablesIndexFreeList`
  immediately on `ForceUnregisterBehaviorConsumer`.
- Sequence-owner cleanup refusal: consumer with a sequence whose provider definition has a non-None unported sequence
  owner/callback refuses with typed `NotRead` before mutating kernel tables, `ProcessDeathList`, threads, or the
  caller's handle.
- Duplicate handle to an already-unregistered `PID` (two handles holding the same `PID` within one tick): calling
  `ForceUnregisterBehaviorConsumer` on handle A transitions the consumer to state `1`, queues `PID` once onto
  `ProcessDeathList`, and writes `-1` to handle A; calling `ForceUnregisterBehaviorConsumer` on handle B before any
  kernel tick takes the handle-only path (writes `-1` to handle B without scanning callbacks or queueing `PID` a second
  time), and after one kernel tick `free_pids` contains that `PID` once.
- `BeginNondeterministicProviderRegistration` on a registered `PID`, `-1`, and unknown `PID`: returns with handle
  unchanged and zero gameplay side effects.

## 5. Live bl-sdk confirmation checks (for a future real-game session)

No real-game session was run. To move rules from `UNVERIFIED` to confirmed in a future session:

1. **Dialog template events:** call `WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent` with None tag and with
   a valid tag when `DefaultTemplateGroup` is temporarily cleared; confirm zero dialog triggers and zero writes.
2. **Pawn loot game stage:** read `GetGameStageForSpawnedInventory()` on a spawned bullymong (`WillowAIPawn`) and on
   Maya (`WillowPlayerPawn`) in Normal (playthrough 0) and UVHM + OP levels; call `SetGameStageForSpawnedInventory(0)`
   and `(12)` on both and confirm AI clamps `< 2` to `1` while player pawn is unchanged.
3. **Stage 10 `ShieldVar` fallback:** observe `ShieldVar` before and after a non-depleting hit on a pawn whose
   `ShieldArmor` pool reference is invalid while `ShieldVar > 0`; confirm shield absorption math runs and `ShieldVar`
   is not written by `SetShieldStrength`.
4. **`BehaviorKernel` `PID` reuse:** cast Maya's Phaselock (`Skill.Activate`), record `ConsumerHandle.PID`, let
   Phaselock end (`Skill.Deactivate`, confirming `PID == -1`), wait for cooldown ticks, cast again, and verify
   whether the new `PID` reuses a previously drained slot in LIFO order.

## 6. Settled hub rulings and open items

- **Settled hub ruling (Item 1, decision `2026-12-04-11`, `ParityMode::Off` only, `ParityMode::Reference` unchanged,
  UNVERIFIED in game):** implement the exact C++ no-op when `EventTag`, `DefaultTemplateGroup`, or
  `GearboxGlobals.TheDialogManager` is absent, and keep typed `NotRead` when both a live `WillowDialogManager` and
  non-None `DefaultTemplateGroup` are present until `TriggerGroupEvent` is ported (no headless stand-in over a live
  dialog manager).
- **Remaining unread branches (all kept `NotRead` in Off):**
  - `WillowPlayerPawn.GetGameStage` UVHM Overpower level-cap check (`CurrentPlaythrough >= 2` with a
    `WillowPlayerController`): DLC level-cap globals and `WillowPlayerPawn.GetExpLevel` native body were not read.
  - `AdjustDamage` stage 10 `ShieldVar > 0` with `ShieldMaxVar <= 0` and `absorbed > 0`: kept `NotRead` rather than
    dividing by zero or inventing a clamp.
  - `NATIVE_BEHAVIOR_PROVIDERS.md` open question 4: which virtual on `IBehaviorConsumer` sets the "gets slot
    numbers" flag (replication-only; does not affect single-player or headless Off).
