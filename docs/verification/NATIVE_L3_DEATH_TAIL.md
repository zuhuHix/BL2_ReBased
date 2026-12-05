# L3 death-chain tail natives: IsCharmed, IsChampion, PlayTechDeath, ActivateEventRule, CheckInjured (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-L3-DEATH-TAIL-NATIVES, decision
`docs/decisions/2026-12/2026-12-04-21-record-l3-death-tail-natives.md`. Read from the game executable with Ghidra
(`tools/ghidra/run.ps1 -ReadOnly` and local read-only scripts under the machine lock). Field names come from the cooked
packages (`tools/ghidra/class_layout.py`). Written in our own words: no decompiler output, pseudo-code, addresses,
offsets, or listing structure is reproduced here, and raw output stays under ignored `local/analysis/`. **Every rule is
UNVERIFIED in the running game.** Section 8 gives the bl-sdk checks that would confirm them.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules from this note
alone.

## 1. Summary

This note resolves all five remaining unread L3/L5 death-chain natives listed in `COMBAT_DEATH.md` lines 99 and 108 to
111, starting with Runner R's exact L3/L5 stop (`WillowPawn.IsCharmed()`):

| Native | Virtual / overrides | Rule summary | Confidence | Status |
|---|---|---|---|---|
| `WillowPawn.IsCharmed()` | non-virtual (`native final`); no `WillowPlayerPawn` or `WillowAIPawn` override | Returns `CharmedParent != None` (pure read; zero writes, loads, or draws) | high | UNVERIFIED |
| `Pawn.IsChampion()` | shared native entry point across `Pawn`, `WillowAIPawn`, `WillowVehicle` | Dispatches directly to `ITargetable.IsChampion()` (`NATIVE_TARGETABLE_RESOLVER.md` section 3: `false` on `Pawn`/`GearboxPawn`/`WillowPawn`/`WillowPlayerPawn`; `BalanceDefinitionState.BalanceDefinition.DoesSpawnChampion()` on `WillowAIPawn`) | high | UNVERIFIED |
| `WillowPawn.PlayTechDeath(DamageType, HitInfo)` | non-virtual entry; internal virtual helper differs on `WillowPlayerPawn` | Gates on `MyDeathDef != None`, `!bGibbed`, `ForceTechDeathIndex` vs `TechDeaths.Length` (calling `GetTechDeathIndexForDamageType`), and censorship/`bCensorGibs`; returns `false` on normal kills; when active, runs death-def event, sets `bShouldRagdollAfterDeathAnim`, and raises a script event | high (gates, order), medium (active script event name unread) | UNVERIFIED |
| `WillowMind.ActivateEventRule(EventName)` | virtual override of `GearboxMind.ActivateEventRule` | Calls `MyRuleEngine.ActivateEventRule(EventName, None, None, false)` when `MyRuleEngine != None` (else `false`); then on `WillowMind`, if `AIComponent` has bound `AI` and non-None `AIDef`, notifies `CurrentState` and other `AIDef.NodeList` entries | high (gates), low (rule engine / node-list internals) | UNVERIFIED |
| `WillowAIPawn.CheckInjured(...)` | non-virtual on `WillowAIPawn` | First check calls `IsDead()` (`bDeleteMe` or `bIsDead`) and returns immediately with zero writes; on live pawns, walks `BodyClass` via `bInjuredUseParent`, checks `bCanBeInjured`, compares `GetHealth() / GetMaxHealth() < InjuredHealthPct`, transitions `bInjured`, runs `OnInjured`/`OnUninjured`, and launches injured special move | high (dead exit, gates, threshold), medium (entry/recovery helpers) | UNVERIFIED |

## 2. `WillowPawn.IsCharmed()`

`WillowPawn.IsCharmed()` is a non-virtual native (`native final`) with no overrides on `WillowPlayerPawn` or
`WillowAIPawn`. Its entire body is a single pointer test:

- Returns `true` when `WillowPawn.CharmedParent` is non-None, and `false` when `CharmedParent` is None.
- `CharmedParent` is identified by layout fit, `UNVERIFIED (fitted)`.
- Reads only `CharmedParent`. Writes nothing, loads nothing, draws nothing.

## 3. `Pawn.IsChampion()`

`Pawn.IsChampion()` (shared native entry point for `Pawn`, `WillowAIPawn`, and `WillowVehicle`) takes no arguments and
directly calls the pawn's `ITargetable.IsChampion()` virtual method.

That virtual method is already completely read across the combat pawn hierarchy in `NATIVE_TARGETABLE_RESOLVER.md`
section 3 and implemented in `crates/ow-attr/src/value_resolvers/targetable.rs`:

- `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`: always returns `false`.
- `WillowAIPawn`: reads `BalanceDefinitionState.BalanceDefinition`, casts to `AIPawnBalanceDefinition`, and returns
  `DoesSpawnChampion()` (which checks its `Champion` field; `false` when None).
- `WillowVehicle` and other subclasses outside the four combat pawn classes: not read (`NotRead`).

## 4. `WillowPawn.PlayTechDeath(DamageType, HitInfo)`

`WillowPawn.PlayTechDeath` is a non-virtual entry point that runs the following gates in order before dispatching an
internal pawn virtual helper:

1. **Early gates:** returns `false` if `MyDeathDef` is None or `bGibbed` is true.
2. **Index lookup:** reads `ForceTechDeathIndex` (a `WillowPawn` property, default `255`). If
   `ForceTechDeathIndex >= MyDeathDef.TechDeaths.Length`, computes
   `ForceTechDeathIndex = GetTechDeathIndexForDamageType(DamageType)` (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 3,
   wrapping `-1` to `255`).
3. **Censorship gate:** checks a cached global low-violence/censorship flag (true when a censorship engine flag is
   positive) AND `MyDeathDef.bCensorGibs`. When both are true, returns `false`.
4. **Bounds check:** if `ForceTechDeathIndex >= MyDeathDef.TechDeaths.Length`, returns `false`. On any normal
   non-elemental kill (such as L3/L5's shotgun kill with `DmgType_Normal`), `GetTechDeathIndexForDamageType` returns
   `-1` (`255`), so step 4 returns `false` cleanly without entering the active tech-death helper.
5. **Active tech-death helper** (only when `ForceTechDeathIndex < MyDeathDef.TechDeaths.Length` and not censored):
   - **`WillowPawn` and `WillowAIPawn` (shared body):** re-checks `!bGibbed`; fires the tech-death behavior event on
     `MyDeathDef`'s provider for `MyDeathDef.TechDeaths[ForceTechDeathIndex]`; sets
     `WillowPawn.bShouldRagdollAfterDeathAnim = true`; raises an unread script event via `ProcessEvent` on the pawn
     with the tech-death entry, `HitInfo.BoneName`, `TakeHitLocation`, and `MyDeathDef.bMotorizeRagdollOnTechDeath`;
     and returns `true`.
   - **`WillowPlayerPawn` override:** raises a player-specific unread script event via `ProcessEvent` (zero arguments)
     and returns `true`.

## 5. `WillowMind.ActivateEventRule(EventName)`

`GearboxMind.ActivateEventRule(name EventName)` and `WillowMind.ActivateEventRule(name EventName)` share one native
entry point that dispatches to a virtual method overridden by `WillowMind`:

1. **`GearboxMind` base virtual:**
   - If `MyRuleEngine` (`GearboxMind.MyRuleEngine`) is None, returns `false` with no side effects.
   - Otherwise calls `MyRuleEngine.ActivateEventRule(EventName, None, None, false)` and returns its boolean result.
2. **`WillowMind` override:**
   - Calls `GearboxMind`'s base virtual first and keeps its boolean return value as the final return value.
   - Then, if `AIComponent` (`GearboxMind.AIComponent`) is non-None, runs `AIComponent`'s rule-notification helper:
     - **Gate:** requires `AIComponent.AI` (`IAIInterface`, both object and interface pointers non-null) AND
       `AIComponent.AIDef` (`AIDefinition`) to be non-None. When either is absent, does nothing.
     - **Dispatch (when both are present):** if `AIComponent.CurrentState` has a non-None state object, forwards
       `EventName` to it; then iterates `AIDef.NodeList` and invokes an unread `ProcessEvent` with `EventName` on every
       other entry whose state object is non-None.
   - Returns the boolean result saved from step 1.

## 6. `WillowAIPawn.CheckInjured(HitLocation, Momentum, DamageType, bForceNoSpecialMove, InstigatedBy)`

`WillowAIPawn.CheckInjured` is a non-virtual native on `WillowAIPawn`.

### 6.1 Post-death early exit (L3/L5 path)

Its very first statement calls `IsDead()` (already read: `bDeleteMe` or `bIsDead`). **When `IsDead()` is true,
`CheckInjured` returns immediately with zero property writes, zero behavior calls, and zero side effects.** This
completely explains the live call order in `COMBAT_DEATH.md` lines 85 and 99 where `CheckInjured` runs after death on
the dying bullymong.

### 6.2 Live-pawn path (when `IsDead()` is false)

1. **Null guards:** returns immediately if `BodyClass` is None or `MyWillowMind` is None.
2. **Parent-chain walk:** starting at `BodyClass`, follows `AnimationParentBody` while `bInjuredUseParent` is set and
   a parent exists.
3. **Capability gate:** returns immediately if the resolved `BodyClassDefinition.bCanBeInjured` is false.
4. **Threshold check:** reads the current `bInjured` state (a `WillowAIPawn` property, identified by layout fit,
   `UNVERIFIED (fitted)`) and compares `GetHealth() / GetMaxHealth()` against
   `resolved_body.InjuredHealthPct`.
5. **Recovery branch (previously injured and health ratio is no longer below threshold):**
   - Clears `bInjured` to `0`;
   - Calls an internal injured-exit helper (argument `1`, unread audio/state update);
   - Runs `BehaviorBase.RunBehaviors(resolved_body.OnUninjured, self, InstigatedBy, self)`;
   - Calls `SetDefaultStance()` (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 5).
6. **Entry branch (not previously injured and health ratio is below threshold):**
   - Sets `bInjured` to `1`;
   - Calls an internal injured-entry helper (argument `1`, unread audio/state update);
   - Runs `BehaviorBase.RunBehaviors(resolved_body.OnInjured, self, InstigatedBy, self)`.
7. **Injured special-move branch:** when the pawn just transitioned into `bInjured` (was `0`, now non-zero),
   `bForceNoSpecialMove` is false, `bLeaping` is false, `bInKnockback` is false, and
   `MyWillowMind.AIComponent.OnHold()` is false, calls `SetDefaultStance()`, two AI pawn virtuals (unread), and
   launches the injured special move with `(HitLocation, Momentum, DamageType, InstigatedBy)`.

## 7. Off contracts and synthetic test cases (UNVERIFIED)

**`ParityMode::Reference` is unchanged** for all five natives.

1. **`WillowPawn.IsCharmed()` (Off):**
   - Preflight verifies `CharmedParent` is declared as an object property on the receiver's class chain; returns
     `CharmedParent != None`. Zero writes, loads, or draws.
   - **Synthetic tests:** `CharmedParent == None` returns `false`; `CharmedParent == Some(other)` returns `true`;
     works identically on `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn`.
2. **`Pawn.IsChampion()` (Off):**
   - Delegate to the existing `ITargetable.IsChampion` rule (`crates/ow-attr/src/value_resolvers/targetable.rs`) for
     `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn`; refuse `NotRead` on unread classes
     (such as `WillowVehicle`).
   - **Synthetic tests:** `WillowPawn` and `WillowPlayerPawn` return `false`; `WillowAIPawn` with non-champion balance
     returns `false` and with champion balance returns `true`; unknown subclass returns `NotRead`.
3. **`WillowPawn.PlayTechDeath(DamageType, HitInfo)` (Off):**
   - Preflight validates receiver residency and declarations for `MyDeathDef`, `bGibbed`, and `ForceTechDeathIndex`
     (plus `MyDeathDef` residency when non-`None`, refusing write-free with `NotRead` if unloaded).
   - Return `false` (zero writes) if `MyDeathDef == None` or `bGibbed` is true.
   - Compute the effective index **before writing `ForceTechDeathIndex`**: start with `ForceTechDeathIndex`; when it is
     at least `MyDeathDef.TechDeaths.Length`, compute the candidate index via
     `GetTechDeathIndexForDamageType(DamageType)` (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 3, wrapping `-1` to
     unsigned byte `255`).
   - In non-censored mode (headless default censorship = false), if the effective index is strictly less than
     `MyDeathDef.TechDeaths.Length`, refuse **write-free** with `NotRead` (before mutating `ForceTechDeathIndex`,
     since the active tech-death `ProcessEvent` and provider event are unread; no L3/L5 normal kill reaches this
     branch).
   - Otherwise (effective index at least `MyDeathDef.TechDeaths.Length`), commit `ForceTechDeathIndex` (if recomputed)
     and return `false`.
   - **Synthetic tests:** `MyDeathDef == None` or `bGibbed` returns `false`; normal damage type (`DmgType_Normal`) with
     default `ForceTechDeathIndex = 255` writes `255` and returns `false`; matching active status effect +
     `TechDeaths` trigger refuses `NotRead` **write-free** (leaving `ForceTechDeathIndex` unchanged).
4. **`WillowMind.ActivateEventRule(EventName)` (Off):**
   - Register for `GearboxMind` and `WillowMind` (requiring resident receiver, and resident `AIComponent` when non-`None`
     on `WillowMind`, refusing write-free with `NotRead` if unloaded).
   - When `MyRuleEngine == None` and (for `WillowMind`) either `AIComponent == None`, `AIComponent.AI` is unbound, or
     `AIComponent.AIDef == None`: exact no-op returning `false`.
   - When `MyRuleEngine != None` or `AIComponent` has both bound `AI` and non-None `AIDef`: refuse write-free with
     `NotRead` until `RuleEngine.ActivateEventRule` and `AIDef.NodeList` dispatch are read.
   - **Synthetic tests:** `WillowMind` with `MyRuleEngine == None` and `AIComponent.AIDef == None` returns `false`;
     `MyRuleEngine != None` refuses `NotRead`; `AIComponent` with bound `AI` and non-None `AIDef` refuses `NotRead`.
5. **`WillowAIPawn.CheckInjured(...)` (Off):**
   - Require resident `WillowAIPawn` receiver. If `bDeleteMe` or `bIsDead` is true: exact early-return no-op (covers
     L3/L5 post-death call; requires no residency on `BodyClass` or `MyWillowMind`).
   - Else if `BodyClass == None` or `MyWillowMind == None`: exact no-op (no residency needed on `MyWillowMind` until a
     live transition inspects `AIComponent.OnHold()`). Otherwise require `BodyClass` and each walked
     `AnimationParentBody` (while `bInjuredUseParent` is true, with cycle guard) to be resident (refusing write-free
     with `NotRead` if unloaded). If resolved `bCanBeInjured` is false, or if the current `bInjured` state already
     matches whether `GetHealth() / GetMaxHealth() < InjuredHealthPct` (with `GetMaxHealth() > 0.0`): exact no-op (no
     state transition).
   - Else (a live transition into or out of `bInjured`, or non-positive `GetMaxHealth()` on a live injurable pawn):
     refuse write-free with `NotRead` until the injured entry/exit helpers and injured special-move launcher are read.
   - **Synthetic tests:** dead pawn (`bIsDead == true`) returns cleanly with zero writes even if `BodyClass` has
     `bCanBeInjured == true` and `Health == 0`; live pawn above `InjuredHealthPct` with `bInjured == 0` no-ops; live
     pawn below `InjuredHealthPct` with `bCanBeInjured == true` refuses `NotRead` write-free.

## 8. Live bl-sdk confirmation checks (not yet run)

1. **`IsCharmed`:** inspect `CharmedParent` and call `IsCharmed()` on a Thoughtlocked enemy vs an uncharmed enemy.
2. **`IsChampion`:** call `Pawn.IsChampion()` on Maya, a normal Bullymong, and a Badass/Champion enemy.
3. **`PlayTechDeath`:** kill a Bullymong with `DmgType_Normal` (expect `false`, `ForceTechDeathIndex == 255`) vs an
   ignited Bullymong with `DmgType_Incendiary_Impact` (expect `true`, `bShouldRagdollAfterDeathAnim == true`).
4. **`ActivateEventRule` and `CheckInjured`:** hook `CheckInjured` during a lethal kill vs a non-lethal hit below 20%
   HP on a Bullymong to confirm immediate return when `bIsDead` is true and `bInjured == 1` on a live hit below
   `InjuredHealthPct`.
