# `WillowGameInfo.ResetAI`, `WillowPawn.OnShieldDepleted`, and `StatusEffectsComponent.ClearDenStats` (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-RESET-AI-AND-SHIELD-DEPLETED (decision 2026-12-04-07), the
analyst half of the clean room: **another lane implements this note.** Raw output stays under ignored
`local/analysis/raisd/`. This note is in our own words: no decompiler output, pseudo-code, addresses, offsets or
listing structure. **Every rule here is UNVERIFIED in the running game.**

**Why.** Three bounded unread native paths on the combat slice:
1. **`WillowGameInfo.ResetAI` per-entry AI reset:** hub ruling 2026-12-04-05 declined a slice no-op over non-empty AI
   lists (link 14 has the live adult bullymong when Maya respawns). Reading the per-entry loop and the `IHealable` and
   `AIDefinition.OnReset` virtuals lets link 14 run real `ResetAI` behavior instead of stopping at `NotRead`.
2. **`WillowPawn.OnShieldDepleted` and stage 10 shield depletion:** `WillowDamagePipeline.AdjustDamage`'s shield stage
   refuses at `DEPLETED` (`NotRead`) whenever a hit takes a victim's shield to 0 (`#822`, NATIVE_LINKS_3_4_TAIL.md
   section 9). Reading `SetShieldStrength`'s `ShieldResourcePool` value-change hook, `WillowPawn.OnShieldDepleted` and
   `WillowAIPawn.OnShieldDepleted` supplies the evidence to clear that stop.
3. **`StatusEffectsComponent.ClearDenStats` per-type clear:** NATIVE_LINKS_5_13_14_TAIL.md section 4 read only the
   empty-`ActiveStatusEffects` path and left the per-type virtual unread (`NotRead` on any active status effect such as
   incendiary damage on links 3, 4 or 13). Reading `RemoveDenStat` through `WillowAIPawn` and `PopulationOpportunityDen`
   closes that gap end to end.

## 1. Evidence

- **bl-sdk live reads:** none. No session was granted.
- **The script** (`research/script_disasm.py` and cooked package export tables in `WillowGame.upk` and
  `GearboxFramework.upk`): interface method lists for `IHealable`, `IDamageable`, `IAIInterface` and
  `IBehaviorConsumer`; enums `SkillDefinition.ESkillEventType`, `WillowAIPawn.EDenStat`,
  `StatusEffectDefinition.EStatusEffectType`, `WillowDamageTypeDefinition.EDamageType`,
  `BodyClassDefinition.ECloakStyle`, `ShieldDefinition.EShieldPrimeMechanism`; script bodies of
  `WillowShield.ShieldTriggered` and `WillowShield.ShieldPrimedStateChanged`; property lists of `GearboxMind` and
  `WillowMind`; and confirmation that `WillowGameInfo.ResetAI`, `WillowPawn.OnShieldDepleted`,
  `WillowAIPawn.OnShieldDepleted`, `WillowPawn.OnShieldFull`, `WillowPawn.FullyReplenishLife`,
  `WillowPawn.FullyReplenishShields`, `WillowAIPawn.RemoveAllStatusEffects`, `StatusEffectsComponent.ClearDenStats` and
  `StatusEffectsComponent.RemoveDenStat` are pure native functions with no script bytecode.
- **The natives:** Ghidra 12.1.4, headless and read-only, under `tools/ue_lock.ps1`. Read:
  - `WillowGameInfo.ResetAI`, `GearboxEngineGlobals.GetTargetableList`, `IHealable` query helper, `WillowAIPawn` cast
    helper, `AIDefinition.OnReset`, `WillowPawn.GetBehaviorConsumerHandle`, `Pawn.IsBoss` (`WillowPawn`,
    `WillowPlayerPawn`, `WillowAIPawn`), `IHealable` virtuals (`FullyReplenishLife`, `FullyReplenishShields`,
    `RemoveAllStatusEffects`) on `WillowPawn`, `WillowPlayerPawn` and `WillowAIPawn`, `HitRegionHelper` list clear, and
    `StatusEffectsComponent.ClearAllStatusEffects` (including its array-clearing helpers);
  - `WillowDamagePipeline`'s stage 10 shield-depletion branch, `WillowPawn.SetShieldStrength`,
    `ResourcePool.SetCurrentValue` and `ResourcePool` / `HealthResourcePool` / `ShieldResourcePool` value-change
    virtuals, `WillowShield` primed-state update (including exact branch inspection of `EShieldPrimeMechanism` cases),
    `WillowPawn.OnShieldDepleted` (shared with `WillowPlayerPawn`), `WillowAIPawn.OnShieldDepleted`,
    `WillowPawn.OnShieldFull`, `WillowPawn.CanCloak`, `WillowPawn.Uncloak`, `WillowAIPawn.Uncloak`,
    `BodyClassDefinition.GetCloakBody`, `AIClassDefinition.OnUncloak`, `Skill.NotifySkillEvent` and
    `SkillDefinition.OnShieldDepleted` / `OnShieldDepletedAfterBeingFull`, and `CombatMusicManager`'s shield-down
    threat hook;
  - `StatusEffectsComponent.ClearDenStats`, `StatusEffectsComponent.RemoveDenStat` and `AddDenStat`,
    `WillowAIPawn.TranslateToDenStat`, `WillowAIPawn.RemoveDenStat` and `AddDenStat`, `WillowMind.GetDen`, and
    `PopulationOpportunityDen.RemoveStat` and `AddStat`;
  - primary and secondary interface virtual tables resolved through the registration-to-constructor chain
    (docs/NATIVE_ANALYSIS.md) for `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`, `WillowMind`, `WillowGameInfo`,
    `StatusEffectsComponent`, `ResourcePool`, `HealthResourcePool`, `ShieldResourcePool`, `CombatMusicManager` and
    `PopulationOpportunityDen`.
- **Field places:** `tools/ghidra/class_layout.py` confirmed:
  - `Engine.TargetableList` (`FullTargetableList`), `WillowGame.WillowGameInfo` (`bBossesRegenHealthOnReset`),
    `GearboxFramework.AIDefinition` (`bHealOnReset`), `GearboxFramework.AIComponent` (`AIDef`),
    `WillowGame.AIClassDefinition` (`bBoss`), `WillowGame.HitRegionHelper` (`HitRegionDamageList`),
    `WillowGame.WillowPawn` (`HealthPool`, `ShieldArmor`, `BodyClass`, `StatusEffectComp`, `MyHitRegionHelper`,
    `ConsumerHandle`, `bCloaked`, `bCloakedReplicated`, `EquippedItems[4]`), `GearboxFramework.GearboxPawn`
    (`SMComponent`), `Engine.Pawn` (`Controller`, `DrivenVehicle`), `WillowGame.WillowAIPawn` (`MyWillowMind`,
    `bInjured`, `AIClass`; constructor interface-vtable layout confirms a uniform native shift between `class_layout.py`
    and the binary on `WillowAIPawn`'s own subclass fields);
  - `Engine.ResourcePool` (`MaxValue`, `MinValue`, `CurrentValue`, `bIsAuthoritative`,
    `bHasPoolBeenFullSinceLastBeingDepleted`, `AssociatedProvider`), `WillowGame.WillowShield` (`ShieldDef`,
    `bPrimed`), `WillowGame.ShieldDefinition` (`ShieldPrimeMechanism`), `WillowGame.BodyClassDefinition`
    (`bHideEmptyShieldBar`, `bCloakUseParentData`, `bCloakingRequiresShields`, `bVehicleBlockingActor`,
    `AnimationParentBody`, `CloakStyle`, `LostShieldAnim`, `LostShieldDamageTriggers`, `CloakEffect`, `UnCloakEffect`),
    `WillowGame.WillowDamageTypeDefinition` (`DamageType`), `WillowGame.CombatMusicManager`
    (`LastTimeAddedShieldDownThreat`, `CombatMusicParams`), `WillowGame.CombatMusicParameters`
    (`ThreatFromShieldDown`, `TimeBetweenShieldDownThreats`);
  - `Engine.ActorComponent` (`Owner`), `WillowGame.StatusEffectsComponent` (`ActiveStatusEffects`),
    `WillowGame.StatusEffectDefinition` (`StatusEffectType`), `GearboxFramework.PopulationOpportunity` (`Aspect`,
    `Aspects`), `WillowGame.PopulationOpportunityDen` (`SharedThreatDens`, `TrackedStat`, `StatValue`).
  - **By fit (`UNVERIFIED`):** `class_layout.py` stops on `GearboxMind.DynamicFlagDefLookup` (a `MapProperty`), so
    the field identities `GearboxMind.AIComponent`, `GearboxMind.PopulationOpportunityIndex`, and `WillowMind.AIClass`
    are fitted and remain `UNVERIFIED` (names come from package property exports; the callee types `AIComponent`,
    `PopulationMaster` opportunity lookup, and `AIClassDefinition.bBoss` are evidence for the fit, not live proof).

## 2. `WillowGameInfo.ResetAI()` (per-entry AI reset)

Completes NATIVE_DOWN_TIMERS.md's low-confidence outline (and supersedes its guess that `ResetAI` clears
`AIComponent.Targets` and `CurrentTarget` directly in C++).

### 2.1 What `WillowGameInfo.ResetAI` does, in order

1. Fetches `GearboxEngineGlobals` and calls `GetTargetableList()` to obtain the world's `Engine.TargetableList`. If
   either is None, or `TargetableList.FullTargetableList` is empty, returns immediately with no writes.
2. Iterates `TargetableList.FullTargetableList` (an array of `ITargetable` interface pairs, each holding an `Actor`
   object and its `ITargetable` interface pointer) in index order from 0 to `len - 1`.
3. For each entry `(actor, targetable)`:
   - Queries `actor` for the `WillowGame.IHealable` interface (must yield a non-None `IHealable` whose owning object
     equals `actor`). Otherwise skips the entry.
   - **Boss gate:** if `WillowGameInfo.bBossesRegenHealthOnReset` is false, calls `ITargetable.IsBoss()` on the entry:
     - on `WillowPawn` and `WillowPlayerPawn`: always returns `false`;
     - on `WillowAIPawn`: casts `Pawn.Controller` to `WillowMind` and checks whether `WillowMind.AIClass` (by fit) is
       non-None and has `AIClassDefinition.bBoss` set; returns `true` if so, `false` otherwise.
     - If `bBossesRegenHealthOnReset` is false **and** `IsBoss()` returns `true`: skips the entry completely (neither
       the heal steps nor `OnReset` run).
   - Casts `actor` to `WillowAIPawn` (yields None for non-AI healables such as `WillowPlayerPawn`, `WillowVehicle` or
     other `IHealable` actors).
   - **AI definition lookup:** when `actor` is a `WillowAIPawn`, follows `WillowAIPawn.MyWillowMind` ->
     `GearboxMind.AIComponent` (by fit) -> `AIComponent.AIDef` (`GearboxFramework.AIDefinition`). If any link is None
     (or `actor` is not a `WillowAIPawn`), `ai_def` is None.
   - **Heal gate:** runs the three `IHealable` resets below iff `ai_def` is None **or** `ai_def.bHealOnReset` is true:
     1. **`IHealable.FullyReplenishLife()`:**
        - **`WillowPawn` / `WillowPlayerPawn`:** if `HealthPool` resolves to a valid `ResourcePool` with
          `bIsAuthoritative` set, calls `SetCurrentValue(GetMaxValue(false))` (clamped to `[MinValue, MaxValue]`,
          updating `LastUpdateTime`, and calling the pool's value-change hook, which is empty on `ResourcePool` and
          `HealthResourcePool`). Then, if `MyHitRegionHelper` is non-None, empties
          `MyHitRegionHelper.HitRegionDamageList`.
        - **`WillowAIPawn` override:** runs `WillowPawn.FullyReplenishLife()` first; then, if `DrivenVehicle` is
          non-None and implements `IHealable` (and is not the pawn itself), recursively calls
          `IHealable.FullyReplenishLife()` on `DrivenVehicle`; finally clears `WillowAIPawn.bInjured := 0`.
     2. **`IHealable.FullyReplenishShields()`** (guarded by the shield-bar flag): runs unless `actor` is a
        `WillowAIPawn` whose `BodyClass` is non-None with `BodyClassDefinition.bHideEmptyShieldBar` set:
        - **`WillowPawn` / `WillowPlayerPawn` / `WillowAIPawn` (shares `WillowPawn`'s body via thunk):** if
          `ShieldArmor` resolves to a valid `ResourcePool` with `bIsAuthoritative` set, calls
          `SetCurrentValue(GetMaxValue(false))` (which on a `ShieldResourcePool` triggers its value-change hook; see
          section 3.1).
     3. **`IHealable.RemoveAllStatusEffects()`:**
        - **`WillowPawn` / `WillowPlayerPawn`:** if `StatusEffectComp` is non-None, calls
          `StatusEffectsComponent.ClearAllStatusEffects(false)`.
        - **`WillowAIPawn` override:** runs `WillowPawn.RemoveAllStatusEffects()` first; then, if `DrivenVehicle` is
          non-None and implements `IHealable` (and is not the pawn itself), recursively calls
          `IHealable.RemoveAllStatusEffects()` on `DrivenVehicle`.
   - **`OnReset` behavior event (runs even when `bHealOnReset` is false):** if `ai_def` is non-None (so `actor` is a
     `WillowAIPawn` with a mind, `AIComponent` and `AIDef`), fetches `ConsumerHandle` through
     `IBehaviorConsumer.GetBehaviorConsumerHandle()` (reads `WillowPawn.ConsumerHandle`) and calls
     `AIDefinition.OnReset(ConsumerHandle)`, which raises the `"OnReset"` behavior event on `ai_def`'s behavior
     provider with no extra arguments. (Target and provocation clearing happens inside behaviors bound to `"OnReset"`,
     such as `Behavior_AIResetProvocation`, not in C++ inside `ResetAI`.)

### 2.2 Proposed Off answer for `WillowGameInfo.ResetAI()`

Keep `ParityMode::Reference` unchanged. Check the world's `TargetableList` directly (never substitute a scan of live
actors for `TargetableList` registration).

- **No `TargetableList` or empty `FullTargetableList`:** check receiver `WillowGameInfo` resident and
  `bBossesRegenHealthOnReset` declared as scalar `PropKind::Bool` (`array_dim == 1`, else `VmError::Script`), then
  return nothing (no-op).
- **Non-empty `FullTargetableList`, Preflight** (strictly write-free, load-free and dispatch-free across every entry
  before the first committed write):
  - `WillowGameInfo` resident; `bBossesRegenHealthOnReset` declared as scalar `PropKind::Bool` (`array_dim == 1`) with
    `Value::Bool`, else `VmError::Script`;
  - for each entry in `FullTargetableList`:
    - entry actor None -> skip; unloaded -> typed `NotRead`;
    - if actor's class does not implement `IHealable` -> skip;
    - if actor implements `IHealable` and is NOT a `WillowPawn` (e.g. `WillowVehicle` or `WillowInteractiveObject`) ->
      typed `NotRead`, "WillowGameInfo.ResetAI: non-WillowPawn IHealable entry";
    - for a `WillowAIPawn` when `bBossesRegenHealthOnReset` is false: validate `Controller` (`array_dim == 1`, object);
      if non-None, must be resident (`NotRead`); if it is a `WillowMind`, validate `AIClass` (`array_dim == 1`, object,
      resident if non-None) and `AIClassDefinition.bBoss` (`array_dim == 1`, bool, else `VmError::Script`). If
      `bBoss` is true, mark entry skipped;
    - for each non-skipped `WillowAIPawn`: validate `MyWillowMind` -> `AIComponent` -> `AIDef` chain (each non-None
      object must be resident, else typed `NotRead`; wrong kind or `array_dim != 1` -> `VmError::Script`), and when
      `AIDef` is non-None validate `bHealOnReset` (`array_dim == 1`, bool) and `ConsumerHandle` (scalar struct);
    - when the entry will heal (`ai_def` None or `bHealOnReset` true):
      - `HealthPool` (`array_dim == 1` `ResourcePoolReference`): if valid, validate pool residency (`NotRead`),
        `bIsAuthoritative` (`array_dim == 1`, bool), finite `MinValue` and `MaxValue` (`array_dim == 1`, float, else
        `VmError::Script`), and dry-run writing `CurrentValue` (and `LastUpdateTime` if tracked) via
        `Heap::check_write_in`;
      - `MyHitRegionHelper` (`array_dim == 1`, object): if non-None, resident (`NotRead`), declares
        `HitRegionDamageList` as array of structs, and dry-run writing empty array via `Heap::check_write_in`;
      - for `WillowAIPawn`: validate `DrivenVehicle` (`array_dim == 1`, object; if non-None -> typed `NotRead`,
        "WillowAIPawn.FullyReplenishLife: DrivenVehicle recursion") and dry-run writing `bInjured := 0` (`array_dim ==
        1`, byte) via `Heap::check_write_in`;
      - shield replenish: for `WillowAIPawn`, validate `BodyClass` (`array_dim == 1`, object, resident if non-None) and
        `BodyClassDefinition.bHideEmptyShieldBar` (`array_dim == 1`, bool). When shields will replenish, validate
        `ShieldArmor` pool residency, `bIsAuthoritative`, finite `MinValue` and `MaxValue`, dry-run `CurrentValue` via
        `Heap::check_write_in`, and inspect the `ShieldResourcePool` primed-state path (section 3.3: if a `WillowShield`
        is equipped at `EquippedItems[0]` and its `bPrimed` would toggle, refuse with typed `NotPorted` unless
        `ShieldPrimedStateChanged` dispatch is wired);
      - `StatusEffectComp` (`array_dim == 1`, object): if non-None, must be resident (`NotRead`) and pass
        `ClearAllStatusEffects`'s dispatch-free preflight (including `Heap::check_write_in` dry-runs on `OngoingEffects`
        and `bStatusEffectsCleared`; non-empty status effects or emitters -> typed `NotRead` until non-empty clear is
        ported);
    - for `AIDef.OnReset` (whenever `ai_def` is non-None): check `AIDef.BehaviorProviderDefinition` and
      `AIDef.AIBehaviorProviderDefinition` residency (`NotRead` if unloaded). If either provider holds an `"OnReset"`
      sequence that the port's behavior kernel cannot yet dispatch cleanly, refuse in preflight with typed `NotPorted`
      before any write.
- **Commit:** apply each non-skipped entry in `FullTargetableList` order: `HealthPool` refill, `HitRegionDamageList`
  clear, `bInjured := 0` (on `WillowAIPawn`), `ShieldArmor` refill (and primed-state update if applicable),
  `ClearAllStatusEffects(false)`, and `AIDef.OnReset(ConsumerHandle)` behavior dispatch. Any escaping `NotYet` after
  the first committed write preserves its typed kind, record and partial-writes evidence mark.
- **Combat-world note (link 14, hub ruling `2026-12-04-07`):** `ow-combat` does not yet populate an
  `Engine.TargetableList` when spawning Maya or the adult bullymong. With no `TargetableList` installed, `ResetAI` is
  an honest empty-list no-op under this rule; under settled hub ruling `2026-12-04-07` (Off only, logged as a harness
  input, Reference unchanged, UNVERIFIED), an approved Off-only spawn-harness follow-up registers targetable pawns into
  `TargetableList.FullTargetableList` so the same binding runs the real per-entry reset over the live adult bullymong
  on link 14.

## 3. `WillowPawn.OnShieldDepleted` and Stage 10 Shield Depletion

Clears `#822` / NATIVE_LINKS_3_4_TAIL.md section 9's `DEPLETED` `NotRead` on `WillowDamagePipeline.AdjustDamage` stage
10, and documents `WillowPawn.OnShieldDepleted` and `WillowAIPawn.OnShieldDepleted` for standalone calls too.

### 3.1 Exact Stage 10 depletion sequence (when `S_after <= 0.0`)

Inside `WillowDamagePipeline.AdjustDamage` stage 10 (after computing `S_before`, `dealt = min(effective, S_before)`,
`S_after = S_before - dealt`, `DamageSeverityPercent`, `RecentDamage`, and `Controller.NotifyRecentDamage`):

1. **`DamageableInt.SetShieldStrength(S_after)` runs FIRST** (before `OnShieldDepleted`):
   - `WillowPawn.SetShieldStrength` resolves `ShieldArmor` via `IsResourcePoolValid` and calls
     `ResourcePool.SetCurrentValue(S_after)`.
   - `ResourcePool.SetCurrentValue` (when `bIsAuthoritative` is set): clamps `S_after` to `[MinValue, MaxValue]`
     (truncating to integer first when the pool definition's integer flag is set), writes `CurrentValue`, records
     `LastUpdateTime := WorldInfo.TimeSeconds`, and calls the pool's `OnValueChanged` virtual. Note:
     `SetCurrentValue` does **not** clear `bHasPoolBeenFullSinceLastBeingDepleted`.
   - **`ShieldResourcePool` `OnValueChanged` override:** checks that the pool's definition/outer field is non-None,
     casts `AssociatedProvider` to `Controller`, casts `Controller.Pawn` to `WillowPawn`, and casts
     `WillowPawn.EquippedItems[0]` (the shield equipment slot) to `WillowShield`. If a `WillowShield` is found and its
     `ShieldDef` is non-None, updates `WillowShield.bPrimed` from `ShieldDef.ShieldPrimeMechanism`:
     - `0` (`SPM_NoPrime`): `false`;
     - `1` (`SPM_PrimeOnFull`): `CurrentValue == MaxValue`;
     - `2` (`SPM_PrimeOnEmptyAfterFullRecharge`): `CurrentValue <= MinValue` or
       `!bHasPoolBeenFullSinceLastBeingDepleted` (verified directly from the compiled comparison and jump instructions;
       UNVERIFIED in game);
     - `3` (`SPM_PrimeOnEmpty`): `CurrentValue <= MinValue`;
     - `4` (`SPM_AlwaysPrimed`): `true`;
     - `5` (`SPM_PrimedWhenNotEmpty`): `CurrentValue > MinValue`;
     - `6` (`SPM_PrimedWhenNotEmptyAfterFullRecharge`): `CurrentValue > MinValue` and
       `bHasPoolBeenFullSinceLastBeingDepleted`;
     - any other value: `false`.
     If `bPrimed` changed, calls script event `WillowShield.ShieldPrimedStateChanged()`, which on a `WillowPlayerPawn`
     calls `ResetShieldPrimeCachedValues(Self)`, when `bPrimed` and `ShieldDef` are set calls
     `ShieldDef.OnShieldPrimed(ConsumerHandle, Owner)`, and sets `bNetDirty := true`.
2. **Remaining incoming damage** is computed: `raw_after = 0.0` if combined shield factor `<= 0.0`, else
   `(effective - dealt) / factor`.
3. **If `S_after <= 0.0`:** extracts `DamageType` byte from `WillowDamageTypeDef.DamageType` (or `0`,
   `DAMAGE_TYPE_Unknown`, when `WillowDamageTypeDef` is None) and calls
   `DamageableInt.OnShieldDepleted(DamageInstigator, DamageType)` (section 3.2).
4. **Stage 10 tail writes:** `DamageSummary.DamageDealtToShields := dealt`, `DamageSummary.ShieldReduction :=
   raw_before - raw_after`, and working `IncomingDamage := raw_after`.

### 3.2 What `OnShieldDepleted` does (`WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`)

**`WillowPawn.OnShieldDepleted(Controller DamageInstigator, EDamageType DamageType)`** (shared identically with
`WillowPlayerPawn`):
1. **Skill events and combat music** (only when the world and `WorldInfo` exist, `WorldInfo.Game` is a
   `WillowGameInfo`, and `ShieldArmor` resolves to a valid `ResourcePool`):
   - Calls `Game.GetSkillManager()` (lazy-creates `GlobalSkillManager` on authority if None). When non-None:
     - if the `ShieldArmor` pool has `bHasPoolBeenFullSinceLastBeingDepleted` set: calls
       `SkillEffectManager.NotifySkillEvent(10 [SEVT_ShieldDepletedAfterBeingFull], Pawn.Controller, DamageInstigator,
       None, None, None)` (in `Skill.NotifySkillEvent`, case 10 calls
       `SkillDefinition.OnShieldDepletedAfterBeingFull(ConsumerHandle, SkillInstigator)`, raising behavior event
       `"OnShieldDepletedAfterBeingFull"`);
     - unconditionally calls `SkillEffectManager.NotifySkillEvent(31 [SEVT_ShieldDepleted], Pawn.Controller,
       DamageInstigator, None, None, None)` (in `Skill.NotifySkillEvent`, case 31 calls
       `SkillDefinition.OnShieldDepleted(ConsumerHandle, SkillInstigator)`, raising behavior event
       `"OnShieldDepleted"`).
   - Checks `Pawn.IsHumanControlled()` (checks `Controller` or, when None, `DrivenVehicle.Controller` for its
     `bIsPlayer` flag). When true, calls `Game.GetCombatMusicManager()` (lazy-creates `GlobalCombatMusicManager` if
     None) and invokes its shield-down threat method:
     - reads `WorldInfo.TimeSeconds` and `CombatMusicManager.CombatMusicParams`;
     - if `CombatMusicParams` is non-None **and** `TimeSeconds - LastTimeAddedShieldDownThreat >=
       CombatMusicParams.TimeBetweenShieldDownThreats`: writes `LastTimeAddedShieldDownThreat := TimeSeconds` and calls
       the manager's unread threat-addition virtual with `CombatMusicParams.ThreatFromShieldDown` (the same
       threat-model virtual used by `CombatMusicManager.PlayerDamagedByEnemy` in
       `crates/ow-combat/src/combat_music.rs`).
2. **Cloak check** (always runs, even if `Game` or `ShieldArmor` was absent): calls `CanCloak()` virtual:
   - returns `false` if the engine's global cloak flag is 0 or `BodyClass` is None;
   - otherwise walks `BodyClass` along `AnimationParentBody` while `bCloakUseParentData` is true (`GetCloakBody()`);
   - returns `false` if that cloak body has `bCloakingRequiresShields` set **and** `GetMaxShieldStrength() > 0`
     **and** `GetShieldStrength() < 0.0001`; otherwise returns `true`.
   - When `CanCloak()` returns `false`, calls `Uncloak()` virtual:
     - **`WillowPawn` / `WillowPlayerPawn`:** if `BodyClass` is non-None **and** `bCloaked != 0`, clears `bCloaked :=
       0` (and `bCloakedReplicated := 0` on authority), fetches `GetCloakBody()`, and when `CloakStyle !=
       CLOAKSTYLE_None` stops/plays `CloakEffect` / `UnCloakEffect` and (for `CLOAKSTYLE_Hide`) unhides and refreshes
       cloak visibility. **When `bCloaked == 0` (ordinary uncloaked pawn): returns immediately with no writes and no
       calls.**
     - **`WillowAIPawn` override:** saves `was_cloaked = bCloaked`; if `BodyClass` is non-None and
       `BodyClassDefinition.bVehicleBlockingActor` is set, calls `SetVehicleRBActorEnabled(true)`; calls
       `WillowPawn.Uncloak()`; finally, if `AIClass` is non-None and `was_cloaked != 0`, calls
       `AIClassDefinition.OnUncloak(ConsumerHandle)` (raising behavior event `"OnUncloak"`).

**`WillowAIPawn.OnShieldDepleted(Controller DamageInstigator, EDamageType DamageType)` override:**
1. Calls `WillowPawn.OnShieldDepleted(DamageInstigator, DamageType)` first.
2. If `BodyClass` is non-None and `SMComponent` is non-None: walks `BodyClass` along `AnimationParentBody` until a body
   class with a non-None `LostShieldAnim` is found (stopping if the chain reaches None).
3. If a `LostShieldAnim` is found and `DamageType` is present in that body class's `LostShieldDamageTriggers` byte
   array, calls `SMComponent.Play(LostShieldAnim, 1.0, ...)`.

*(Companion read: `WillowPawn.OnShieldFull()` calls `Game.GetSkillManager()` and, when non-None,
`SkillEffectManager.NotifySkillEvent(32 [SEVT_ShieldFull], Pawn.Controller, None, None, None, None)`.)*

### 3.3 Proposed Off answer for Stage 10 depletion and `WillowPawn.OnShieldDepleted`

Keep `ParityMode::Reference` unchanged. Add events **10** (`OnShieldDepletedAfterBeingFull`), **31**
(`OnShieldDepleted`) and **32** (`OnShieldFull`) to the read-handler set of `SkillEffectManager.NotifySkillEvent`
(matching events 30, 34, 37, 38 and 39: matching active skill with no damage data -> typed `NotPorted`, empty active
skills and empty `DeferredSkillActivationList` -> sets `bAllowSkillActivation := true`).

**Preflight** (strictly write-free, load-free and dispatch-free, run BEFORE the first shield-stage write, including
`SetShieldStrength`, `RecentDamage` and `DamageSummary` writes, or at entry of standalone `OnShieldDepleted`):
- **Receiver and class:** victim must be a resident `WillowPawn` (subclasses `WillowPlayerPawn` and `WillowAIPawn`
  supported; non-`WillowPawn` `IDamageable` such as `WillowVehicle` or `WillowInteractiveObject` -> typed `NotRead`,
  "OnShieldDepleted: non-WillowPawn IDamageable").
- **Pool and math validation (`VmError::Script` on any mismatch):** `ShieldArmor` declared as scalar
  `ResourcePoolReference` (`array_dim == 1`); resolved pool resident (`NotRead` if unloaded); `bIsAuthoritative`,
  `bHasPoolBeenFullSinceLastBeingDepleted` declared as scalar bools (`array_dim == 1`); `MinValue`, `MaxValue`,
  `CurrentValue` declared as scalar floats (`array_dim == 1`) with finite stored values, finite positive `MaxValue`
  (`MaxValue > 0.0`), and finite computed `S_after`, `dealt` and `DamageSeverityPercent`; dry-run writing
  `CurrentValue` (and `LastUpdateTime` if tracked) via `Heap::check_write_in`.
- **`ShieldResourcePool` primed-state check (dispatch-free):** inspect `AssociatedProvider` -> `Pawn` ->
  `EquippedItems[0]` (`WillowShield`). Any non-None object along that chain must be resident (`NotRead`) with matching
  scalar declarations (`VmError::Script`). When `EquippedItems[0]` is None (or not a `WillowShield`, or `ShieldDef` is
  None): no-op. When a `WillowShield` with `ShieldDef` is equipped: compute `new_bPrimed` from
  `ShieldDef.ShieldPrimeMechanism` (section 3.1); if `new_bPrimed == bPrimed`, no-op; if `bPrimed` would toggle,
  either refuse in preflight with typed `NotPorted` ("ShieldResourcePool.OnValueChanged: ShieldPrimedStateChanged") or
  dry-run `bPrimed` via `Heap::check_write_in` and dispatch `ShieldPrimedStateChanged` during commit.
- **`DamageType` byte (in stage 10):** when `WillowDamageTypeDef` is non-None, must be resident (`NotRead`) and
  declare `DamageType` as scalar byte (`array_dim == 1`, else `VmError::Script`); when None, uses `0`.
- **Skill manager path (dispatch-free; do NOT call `GetSkillManager` during preflight):** inspect `WorldInfo` ->
  `Game` -> `GlobalSkillManager` and `Pawn.Controller` without dispatch. Any unloaded object -> typed `NotRead`;
  mistyped declaration (`array_dim != 1`) -> `VmError::Script`. If `GlobalSkillManager` is None (would lazily spawn),
  refuse lazy creation before mutation with typed `NotRead` (or defer to commit with partial-writes tracking). When
  `GlobalSkillManager` is resident: preflight `NotifySkillEvent` for event 10 (only if
  `bHasPoolBeenFullSinceLastBeingDepleted` is true) and event 31, including `Heap::check_write_in` dry-run on
  `bAllowSkillActivation` (matching active skill -> `NotPorted` before any write; non-empty
  `DeferredSkillActivationList` -> `NotRead` unless drained in commit).
- **Combat music path (when `IsHumanControlled()` is true; dispatch-free):** check `Controller` (and `DrivenVehicle`
  if `Controller` is None) residency and `bIsPlayer` declaration (`array_dim == 1`, bool). When human-controlled,
  inspect `Game.GlobalCombatMusicManager` without dispatch:
  - if `GlobalCombatMusicManager` is None: either refuse lazy creation in preflight (`NotRead`) or run
    `combat_music.rs`'s preflighted lazy-creation check and defer creation to commit;
  - when resident: validate `CombatMusicParams` (`array_dim == 1`, object, resident if non-None) and
    `LastTimeAddedShieldDownThreat` (`array_dim == 1`, float, finite). If `CombatMusicParams` is None: no-op.
    Otherwise validate `TimeBetweenShieldDownThreats` and `ThreatFromShieldDown` (`array_dim == 1`, float, finite) and
    `WorldInfo.TimeSeconds` (finite). If `TimeSeconds - LastTimeAddedShieldDownThreat < TimeBetweenShieldDownThreats`:
    no-op. If cooldown has elapsed: dry-run `LastTimeAddedShieldDownThreat := TimeSeconds` via `Heap::check_write_in`;
    when `#801`'s explicit Off-only `ThreatModelNoOp` harness setting is **off**, return typed `NotRead`,
    "CombatMusicManager.AddShieldDownThreat: the threat model"; when `ThreatModelNoOp` is **enabled** (settled hub
    ruling `2026-12-04-07`, Off only, Reference unchanged, UNVERIFIED), proceed to commit the cooldown timestamp and
    log the harness input.
- **Cloak path:** validate `BodyClass` (`array_dim == 1`, object, resident if non-None) and `bCloaked` (`array_dim ==
  1`, byte). When `BodyClass` is None or `bCloaked == 0` (and for `WillowAIPawn`, `BodyClass` is None or
  `!BodyClass.bVehicleBlockingActor`): clean no-op! Otherwise: typed `NotRead`, "WillowPawn.Uncloak: active cloak or
  vehicle-blocking body".
- **`WillowAIPawn` `LostShieldAnim` path:** validate `SMComponent` (`array_dim == 1`, object). If `BodyClass` is
  non-None and `SMComponent` is non-None: walk `AnimationParentBody` (guarded against cycles; each visited body class
  must be resident, else `NotRead`, and declare `AnimationParentBody`, `LostShieldAnim` and `LostShieldDamageTriggers`
  with exact kinds, else `VmError::Script`). If no `LostShieldAnim` is found, or `DamageType` is not in
  `LostShieldDamageTriggers`: clean no-op! If a `LostShieldAnim` would play: typed `NotPorted`,
  "WillowAIPawn.OnShieldDepleted: LostShieldAnim special move" (before any write, or delegate to
  `SpecialMoveComponent.Play` in commit).

**Commit** (in exact native order matching section 3.1, only after preflight passes):
1. When called from `AdjustDamage` stage 10: commit `DamageSeverityPercent`, `RecentDamage`, and
   `Controller.NotifyRecentDamage` first (in their native pre-`SetShieldStrength` place, preserving existing
   tracker and notification guards).
2. Commit `DamageableInt.SetShieldStrength(S_after)`: write `ShieldArmor` pool `CurrentValue` (and `LastUpdateTime` if
   tracked), plus `WillowShield.bPrimed` / `ShieldPrimedStateChanged` if wired.
3. When `S_after <= 0.0`, run `OnShieldDepleted` side effects: `NotifySkillEvent` for event 10 (if
   `bHasPoolBeenFullSinceLastBeingDepleted`) and event 31; then when human-controlled and cooldown has elapsed (only
   when `ThreatModelNoOp` is enabled under settled hub ruling `2026-12-04-07`), write
   `LastTimeAddedShieldDownThreat := TimeSeconds` and log the harness input.
4. When called from `AdjustDamage` stage 10: commit the stage 10 damage-summary tail
   (`DamageSummary.DamageDealtToShields := dealt`, `DamageSummary.ShieldReduction := raw_before - raw_after`, and
   working `IncomingDamage := raw_after`) **after** `OnShieldDepleted` side effects complete.
5. Any escaping `NotYet` after the first committed write preserves its typed kind, record, and partial-writes mark.

## 4. `StatusEffectsComponent.ClearDenStats()` (per-type clear)

Completes NATIVE_LINKS_5_13_14_TAIL.md section 4 (which read only the empty-`ActiveStatusEffects` path and left the
per-type virtual unread).

### 4.1 What `ClearDenStats` -> `RemoveDenStat` -> `PopulationOpportunityDen.RemoveStat` does

1. **`StatusEffectsComponent.ClearDenStats()`:** considers each `EStatusEffectType` in ascending enum order from
   `STATUS_EFFECT_Unknown` (0) through `STATUS_EFFECT_Healing` (6). Whenever at least one entry in
   `ActiveStatusEffects` holds a non-None `StatusEffectDef` of that type, it invokes
   `StatusEffectsComponent.RemoveDenStat` once for that distinct type (so duplicate active entries of the same type
   trigger only a single removal for that type, and types not present in `ActiveStatusEffects` are skipped).
2. **`StatusEffectsComponent.RemoveDenStat(EStatusEffectType Type)`:**
   - Casts `ActorComponent.Owner` to `WillowAIPawn`. If `Owner` is None or not a `WillowAIPawn` (for example Maya's
     `WillowPlayerPawn`), returns immediately with no writes.
   - Translates `Type` via `WillowAIPawn.TranslateToDenStat(Type)`:
     - `1` (`STATUS_EFFECT_Ignite`) -> `2` (`DenStat_OnFire`);
     - `2` (`STATUS_EFFECT_Corrosive`) -> `3` (`DenStat_Corrosive`);
     - `3` (`STATUS_EFFECT_Shock`) -> `4` (`DenStat_Shocked`);
     - `4` (`STATUS_EFFECT_Amp`) -> `5` (`DenStat_Slagged`);
     - `5` (`STATUS_EFFECT_Slow`) -> `6` (`DenStat_Slowed`);
     - `6` (`STATUS_EFFECT_Healing`) -> `7` (`DenStat_Healing`);
     - `0` (`STATUS_EFFECT_Unknown`) or any other value -> `0` (`DenStat_None`).
   - If the translated `EDenStat` is `0` (`DenStat_None`), returns immediately.
   - Otherwise calls `WillowAIPawn.RemoveDenStat(DenStat)`.
3. **`WillowAIPawn.RemoveDenStat(EDenStat Stat)`:**
   - Reads `WillowAIPawn.MyWillowMind`. If None, returns immediately.
   - Calls `WillowMind.GetDen()`: fetches `GearboxEngineGlobals` -> `PopulationMaster` -> looks up the
     `PopulationOpportunity` indexed by `GearboxMind.PopulationOpportunityIndex` (by fit) and casts it to
     `PopulationOpportunityDen`. If any step returns None, returns immediately.
   - Otherwise calls `PopulationOpportunityDen.RemoveStat(Stat, Self, bPropagateToSharedDens = true)`.
4. **`PopulationOpportunityDen.RemoveStat(EDenStat Stat, WillowAIPawn Pawn, bool bPropagateToSharedDens)`:**
   - When `bPropagateToSharedDens` is true: iterates `Den.SharedThreatDens`; for each non-None entry that is not the
     current den itself, calls `entry.RemoveStat(Stat, Pawn, bPropagateToSharedDens = false)` (strictly one hop: shared
     dens do not recurse further).
   - If `Stat == Den.TrackedStat`:
     1. Decrements `Den.StatValue := Den.StatValue - 1`.
     2. If `Den.Aspect` is non-None: fires script event `PopulationAspect.DenStatRemoved(Pawn)` on `Den.Aspect`.
     3. Iterates `Den.Aspects`: for each non-None entry, fires script event `PopulationAspect.DenStatRemoved(Pawn)`.

*(Symmetry check: `StatusEffectsComponent.AddDenStat` follows the exact same `WillowAIPawn` cast, `TranslateToDenStat`
table, `WillowMind.GetDen()` lookup and one-hop `SharedThreatDens` propagation into `PopulationOpportunityDen.AddStat`,
which increments `StatValue`, activates any `WillowSeqEvent_DenStat` in `GeneratedEvents` whose count matches
`StatValue`, and calls `DenStatAdded(Pawn)` on `Aspect` and `Aspects`.)*

### 4.2 Proposed Off answer for `StatusEffectsComponent.ClearDenStats()`

Keep `ParityMode::Reference` unchanged. Replaces NATIVE_LINKS_5_13_14_TAIL.md section 4's non-empty `NotRead`.

- **Preflight** (strictly write-free, load-free and dispatch-free):
  - receiver `StatusEffectsComponent` resident; declares `ActiveStatusEffects` (array of structs whose element layout
    declares scalar `StatusEffectDef` as `PropKind::Object`, `array_dim == 1`) and `Owner` (scalar `PropKind::Object`,
    `array_dim == 1`), else `VmError::Script`;
  - if `ActiveStatusEffects` is empty: return nothing (no-op);
  - for every element of `ActiveStatusEffects`: if `StatusEffectDef` is non-None, must be resident (`NotRead`) and
    declare `StatusEffectType` as scalar `PropKind::Byte` (`array_dim == 1`, stored `Value::Byte` / int in `0..=255`,
    else `VmError::Script`);
  - collect the unique translated `EDenStat` values (`2..=7`) for types `t` in `1..=6` present in
    `ActiveStatusEffects`, ordered by `t` (`1..=6`). If none translate to a non-zero `EDenStat` (e.g. only
    `STATUS_EFFECT_Unknown`): return nothing;
  - check `Owner`: if None -> return nothing; if unloaded -> typed `NotRead`; if not a `WillowAIPawn` (such as Maya's
    `WillowPlayerPawn`) -> return nothing;
  - on a `WillowAIPawn`: validate `MyWillowMind` (`array_dim == 1`, object, else `VmError::Script`). If None -> return
    nothing; if unloaded -> typed `NotRead`;
  - validate `PopulationOpportunityIndex` (`array_dim == 1`, int, else `VmError::Script`) on `MyWillowMind`. Look up
    the den via the world's `PopulationMaster` service (if no `PopulationMaster` is installed in the VM world, or the
    index resolves to None or a non-`PopulationOpportunityDen`, as on the current combat slice): return nothing cleanly;
  - when a resident `PopulationOpportunityDen` IS resolved:
    - validate `SharedThreatDens` (array of objects), `TrackedStat` (`array_dim == 1`, byte), `StatValue`
      (`array_dim == 1`, int), `Aspect` (`array_dim == 1`, object) and `Aspects` (array of objects) on the primary den
      and on every non-None distinct entry of `SharedThreatDens` (unloaded den or aspect -> typed `NotRead`; mistyped
      declaration or `array_dim != 1` -> `VmError::Script`);
    - compute the exact total decrement per den (one per matching `EDenStat` in the unique set, accounting for a den
      appearing more than once in `SharedThreatDens` if applicable); check against `i32` underflow (`VmError::Script`)
      and dry-run each final `StatValue` write via `Heap::check_write_in`;
    - if any matching den has a non-None `Aspect` or non-None entry in `Aspects`, either refuse in preflight with typed
      `NotPorted` ("PopulationOpportunityDen.RemoveStat: PopulationAspect.DenStatRemoved") or dispatch
      `DenStatRemoved(Pawn)` during commit (preserving partial-writes evidence if a script event stops).
- **Commit:** for each unique translated `EDenStat` (in `t = 1..=6` order), apply the one-hop `SharedThreatDens`
  decrements then the primary den's decrement (and `DenStatRemoved` script events if wired).
- **Standalone helpers (optional follow-up):** the same preflight/commit logic covers
  `WillowAIPawn.TranslateToDenStat` (pure byte mapping), `StatusEffectsComponent.RemoveDenStat` and
  `WillowAIPawn.RemoveDenStat`.

## 5. Tests (synthetic fixtures)

**`WillowGameInfo.ResetAI`:**
1. No `TargetableList` or empty `FullTargetableList`: returns nothing, no writes; mistyped `bBossesRegenHealthOnReset`
   (or fixed array `array_dim > 1`): `VmError::Script`.
2. Non-boss `WillowAIPawn` in `FullTargetableList` with `AIDef.bHealOnReset = true`, damaged `HealthPool`, damaged
   `ShieldArmor`, non-empty `HitRegionDamageList`, `bInjured = 1`, empty `StatusEffectComp` and no `OnReset` sequences:
   refills `HealthPool` and `ShieldArmor` to `MaxValue`, clears `HitRegionDamageList`, sets `bInjured = 0`, sets
   `bStatusEffectsCleared = true` and 7 zeroed `OngoingEffects`.
3. `WillowAIPawn` with `BodyClass.bHideEmptyShieldBar = true`: refills `HealthPool` and clears `bInjured`, leaves
   `ShieldArmor` untouched.
4. Boss `WillowAIPawn` (`WillowMind.AIClass.bBoss = true`): with `bBossesRegenHealthOnReset = false`, skipped completely
   (pools, `bInjured` and `OnReset` untouched); with `bBossesRegenHealthOnReset = true`, reset runs normally.
5. `WillowAIPawn` with `AIDef.bHealOnReset = false`: pools, `HitRegionDamageList`, `bInjured` and `StatusEffectComp`
   stay untouched; `AIDef.OnReset` still runs (or triggers its preflight `NotPorted` if `OnReset` has unhandled
   sequences).
6. Preflight refusals before any write: unloaded entry or `MyWillowMind` / `AIDef` -> typed `NotRead`; non-`WillowPawn`
   `IHealable` or non-None `DrivenVehicle` -> typed `NotRead`; non-empty `StatusEffectComp` -> typed `NotRead`;
   non-finite `MaxValue` or fixed-array declaration (`array_dim > 1`) -> `VmError::Script`.
7. Reference: unchanged.

**`WillowPawn.OnShieldDepleted` and stage 10 depletion:**
1. Stage 10 hit taking `ShieldArmor` to 0 on an uncloaked `WillowPlayerPawn` with `EquippedItems[0]` None, empty
   `ActiveSkills` / `DeferredSkillActivationList`, `CombatMusicParams` None (or cooldown active): sets
   `ShieldArmor.CurrentValue := 0`, updates `RecentDamage` and `DamageSummary`, sets
   `SkillEffectManager.bAllowSkillActivation := true`, and does not stop at `DEPLETED`.
2. `bHasPoolBeenFullSinceLastBeingDepleted` true vs false: when true, notifies event 10 and event 31 (a skill listening
   to event 10 stops with `NotPorted` before any write); when false, notifies only event 31.
3. `ShieldResourcePool` primed-state check: `EquippedItems[0]` holding a `WillowShield` across all 7
   `EShieldPrimeMechanism` values (including `SPM_PrimeOnEmptyAfterFullRecharge` with both flag values); when `bPrimed`
   does not change -> passes; when `bPrimed` would toggle -> typed `NotPorted` before any write (or updates `bPrimed`
   and runs `ShieldPrimedStateChanged` in commit).
4. Human-controlled pawn with `CombatMusicParams` set: inside `TimeBetweenShieldDownThreats` cooldown -> no-op; past
   cooldown with `ThreatModelNoOp` off -> typed `NotRead` before any write; past cooldown with `ThreatModelNoOp`
   enabled (settled hub ruling `2026-12-04-07`) -> writes `LastTimeAddedShieldDownThreat` and logs harness input.
5. Cloaked pawn (`bCloaked != 0`) or `WillowAIPawn` with `BodyClass.bVehicleBlockingActor = true`: typed `NotRead`
   before any write.
6. `WillowAIPawn` with `LostShieldAnim` (direct or via `AnimationParentBody`) and matching `DamageType` in
   `LostShieldDamageTriggers`: typed `NotPorted` before any write; non-matching `DamageType` or `SMComponent` None:
   clean no-op; cyclic `AnimationParentBody` chain: terminates safely without hanging.
7. Preflight hygiene: unloaded `GlobalSkillManager` or `GlobalCombatMusicManager` never lazily created during
   preflight; invalid `MaxValue` (`0.0`, negative, `NaN`, infinity) or `array_dim > 1` -> `VmError::Script` before any
   write.
8. Reference: unchanged.

**`StatusEffectsComponent.ClearDenStats`:**
1. Empty `ActiveStatusEffects`: returns nothing.
2. Non-empty `ActiveStatusEffects` (e.g. `STATUS_EFFECT_Ignite`) on a `WillowPlayerPawn` (non-`WillowAIPawn` `Owner`):
   returns nothing, no writes.
3. Non-empty `ActiveStatusEffects` on a `WillowAIPawn` with `MyWillowMind` None or no `PopulationMaster` / no den
   resolved: returns nothing, no writes.
4. `WillowAIPawn` with duplicate `STATUS_EFFECT_Ignite` entries and a resolved `PopulationOpportunityDen` with
   `TrackedStat = DenStat_OnFire` and `StatValue = 3`, plus one `SharedThreatDens` den also tracking `DenStat_OnFire`
   (and a second-hop shared den): decrements the primary den and first-hop shared den by 1 each (once per unique type,
   not per entry), leaves the second-hop den untouched, and does not loop on a self-entry or mutual pair.
5. `STATUS_EFFECT_Unknown` (0): translates to `DenStat_None` (0) and does not decrement a den whose `TrackedStat == 0`.
6. Den with non-None `Aspect` or `Aspects` entry -> typed `NotPorted` before any write (unless script dispatch is
   wired); unloaded `StatusEffectDef` / `Owner` / `MyWillowMind` / shared den -> typed `NotRead`; mistyped field or
   `array_dim > 1` -> `VmError::Script`; `i32::MIN` underflow -> `VmError::Script`, nothing written.
7. Reference: unchanged.

## Open questions and settled hub rulings

1. **UNVERIFIED:** every rule above, including `EShieldPrimeMechanism` case 2 (`SPM_PrimeOnEmptyAfterFullRecharge`)
   primed-state polarity observed in the binary.
2. **By fit (`UNVERIFIED`):** `GearboxMind.AIComponent`, `GearboxMind.PopulationOpportunityIndex`, and
   `WillowMind.AIClass` (all sit after `GearboxMind.DynamicFlagDefLookup`, where `class_layout.py` stops on
   `MapProperty`; callee types are evidence for the fit, not live proof).
3. **Not read:** `IHealable` overrides on `WillowVehicle` and `WillowInteractiveObject`; `IDamageable.OnShieldDepleted`
   overrides on `WillowVehicle` and `WillowInteractiveObject`; `CombatMusicManager`'s threat-addition virtual (shared
   with `PlayerDamagedByEnemy`); `WillowPawn.Uncloak`'s coordinated effect and visibility refresh when `bCloaked != 0`;
   where `ResourcePool.bHasPoolBeenFullSinceLastBeingDepleted` is cleared after depletion (not inside
   `SetCurrentValue`).
4. **Settled hub rulings (decision `2026-12-04-07`, `ParityMode::Off` only, `ParityMode::Reference` unchanged,
   UNVERIFIED in game):**
   - **Approved (`ThreatModelNoOp` extension):** extend `#801`'s explicit Off-only `ThreatModelNoOp` harness setting
     (`crates/ow-combat/src/combat_music.rs`) to `CombatMusicManager`'s shield-down threat call inside
     `WillowPawn.OnShieldDepleted`: keeps typed `NotRead` when `ThreatModelNoOp` is off, and when enabled writes
     `LastTimeAddedShieldDownThreat := TimeSeconds` and logs a harness input.
   - **Approved (`Engine.TargetableList` spawn-harness follow-up):** an approved Off-only spawn-harness follow-up
     registers targetable pawns into `Engine.TargetableList` (logged as a harness input) so link 14 exercises
     `WillowGameInfo.ResetAI` over the live adult bullymong instead of taking an artificially empty list.

## Live checks that would confirm the rules (bl-sdk, the RTSE way; none run, no session granted)

1. **`WillowGameInfo.ResetAI`.** Damage an adult bullymong in Southern Shelf (without killing it), bleed out and
   respawn, and read `HealthPool.CurrentValue`, `ShieldArmor.CurrentValue`, `MyHitRegionHelper.HitRegionDamageList`,
   `bInjured`, and `AIDef.bHealOnReset` before and after `HandlePlayerDeathResurrection`: expect full health/shield,
   empty hit-region damage list and `bInjured == 0` when `bHealOnReset` is true, and unchanged health on a boss with
   `bBossesRegenHealthOnReset == false`.
2. **`WillowPawn.OnShieldDepleted` and `ShieldResourcePool`.** Equip a shield on Maya, take a shield-depleting hit,
   and hook `SkillEffectManager.NotifySkillEvent` and `WillowShield.ShieldPrimedStateChanged`: verify
   `ShieldPrimedStateChanged` runs before `OnShieldDepleted`, event 10 fires only when
   `bHasPoolBeenFullSinceLastBeingDepleted` was true, event 31 always fires, and
   `CombatMusicManager.LastTimeAddedShieldDownThreat` advances when cooldown has elapsed.
3. **`StatusEffectsComponent.ClearDenStats`.** Ignite an enemy spawned from a `PopulationOpportunityDen` tracking
   `DenStat_OnFire`, kill it, and read `Den.StatValue` on the den and its `SharedThreatDens` before and after
   `StatusEffectsComponent.OwnerDied`: expect a decrement of 1 per active status-effect type on the den and its direct
   shared dens.
