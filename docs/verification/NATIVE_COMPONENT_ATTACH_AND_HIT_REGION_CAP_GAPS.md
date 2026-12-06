# Native: Spawn Component Attach and Hit-Region Cap Gaps (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-COMPONENT-ATTACH-AND-HIT-REGION-CAP-GAPS`, analyst only (clean room,
`docs/LANE_BRIEF.md`; decision `2026-12-05-86`). Raw analysis output stays under ignored `local/analysis/comp_hit_gaps/`.
This note is in our own words: no decompiler output, pseudo-code, addresses, offsets, vtable indices, or listing
structure.

No bl-sdk live session was granted, so **every native behavior rule below is UNVERIFIED in the running game** until
confirmed by live checks. Another lane implements this note from the behavior specification here alone.

## 1. Scope and Closure Summary

This note closes all **12** remaining `NotRead` stops across two native modules:

- **`crates/ow-world/src/actors/component_attach.rs`** (6 `NotRead` sites):
  - 4 sites closed with exact native behavior rules (`AllComponents` pre-pass in `Actor.ForceUpdateComponents` /
    `MarkComponentsAsDirty`, duplicate entries in `Components`, already-attached components in
    `ActorComponent.ConditionalAttach`, and all 5 `AIComponent` classes sharing one identical attach/detach/transform
    implementation).
  - 2 sites reclassified as host instancing / residency boundaries (`NotPorted`, not `NotRead`).
- **`crates/ow-combat/src/hit_region_cap.rs`** (6 `NotRead` sites):
  - All 6 sites closed with exact native behavior rules: complete 3-family `IHitRegionConsumer` dispatch (`WillowPawn`,
    `WillowVehicle`, `WillowInteractiveObject` — plus exact no-op for all other actor classes), `SeqEvent_TakeHitRegionDamage`
    6-gate filtering and `CurrentDamage` accumulation, `DamageTriggers` (`GoreTriggerData`) matching and `PlayDamage` /
    `ReplicateDamageEffect` rules, `RegionDeathBehaviors` (`RunBehaviors`) null-skipping rule, `OnRegionDeath` event
    raising, and exhaustive 12-class `Controller` damage-number dispatch (exact no-op on all non-Willow controllers,
    `PlayerMaster` forwarding on `WillowMind`, and `RecentDamageEvents` ring-buffer update on `WillowPlayerController`).
  - Unported subsystem callbacks (Kismet `CheckActivate`, behavior-sequence / `BehaviorBase` / `DamageSpecialMove`
    execution, and optional `WillowPlayerController` HUD damage-number replication) reclassify cleanly to `NotPorted`.

### Sources used

1. Prior verification records: `docs/verification/NATIVE_SPAWN_COMPONENT_ATTACH.md` (decision `2026-11-19-215`) and
   `docs/verification/NATIVE_LINKS_3_4_TAIL.md` section 4 (decision `2026-11-26-69`).
2. Installed cooked packages (`Core`, `Engine`, `GameFramework`, `GearboxFramework`, `WillowGame`, `GFxUI`, `IpDrv`,
   `OnlineSubsystemSteamworks`, `AkAudio`), via `tools/ghidra/class_layout.py` and class/struct/function inspection.
3. Local read-only inspection of `Borderlands2.exe` through `tools/ghidra/run.ps1` under the machine lock.

---

## 2. `crates/ow-world/src/actors/component_attach.rs` (6 `NotRead` sites)

### 2.1 Site-by-site inventory

| # | Current site | Condition | Disposition |
|---|---|---|---|
| CA1 | `plan` (line 274, `PRE_PASS`) | Source's `AllComponents` is non-empty | Implement `MarkComponentsAsDirty` pre-pass rule (section 2.2); shared/unowned entries or unmodeled `bStatic`/non-`AIComponent` detach reclassify to `NotPorted` |
| CA2 | `plan` (line 286, `NOT_A_COPY`) | A `Components` entry is not one of this spawn's template-instanced copies | Native performs no copy guard (section 2.3); host shared-object protection reclassifies from `NotRead` to `NotPorted` |
| CA3 | `plan` (line 295, `LISTED_TWICE`) | Same component appears more than once in `Components` | Implement directly (section 2.4): second visit enters the `bAttached == true` path with both dirty bits clear, yielding a reflected no-op (no duplicate append to `AllComponents`) |
| CA4 | `plan` (line 300, unloaded / short-slot component) | Template component is an unloaded definition handle or short-slot stand-in | Reclassify to `NotPorted` (host residency / lazy-load boundary) |
| CA5 | `plan` (line 319, `ATTACHED`) | Component already has `bAttached == true` | Implement `ConditionalAttach` already-attached branches (section 2.5); unmodeled non-`AIComponent` scene detach/transform refresh reclassifies to `NotPorted` |
| CA6 | `plan` (line 324, `OTHER_AI_CLASS`) | `AIComponent` subclass other than `GearboxFramework.AIComponent` and `WillowGame.WillowAIComponent` | Implement directly for ALL `AIComponent` subclasses (section 2.6): all 5 classes share identical native attach/detach/transform/validity entries |

### 2.2 The `AllComponents` pre-pass (`ForceUpdateComponents` and `MarkComponentsAsDirty`, closes CA1)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Behavioral contract for `Engine.Actor.ForceUpdateComponents(bCollisionUpdate = false, bTransformOnly = false)` during
actor spawn (after `Location` and `Rotation` are set):

- **Inputs:** the actor's `AllComponents`, `bStatic`, `bDeleteMe`, pending-kill/template/CDO/archetype flags, each
  component's `bAttached` and `Owner` (plus `Owner.bStatic` and `Owner.bTickIsDisabled`), and the engine's active
  gameplay-mode flag (true during gameplay, false in editor commandlets).
- **Observable results:**
  - **Dynamic actors (`bStatic == false`, active gameplay):** every non-null component in `AllComponents` receives
    `bNeedsReattach = true`. Unowned components (`Owner == None`) enqueue onto the world's global deferred-reattach
    list; owned components whose live non-template `Owner` has `bStatic` or `bTickIsDisabled` trigger an immediate
    `Owner.UpdateComponentsInternal(false)`.
  - **Static actors (`bStatic == true`, active gameplay):** attached entries in `AllComponents` are detached (clearing
    `bAttached = false` and removing them from `Owner.AllComponents`), have `Scene` and `Owner` cleared to `None`, and
    the actor runs `UpdateComponentsInternal(false)` if live and non-template.
  - **Main attach pass:** when the actor is live (not `bDeleteMe`, not pending kill, and neither CDO nor archetype),
    `UpdateComponentsInternal(bCollisionUpdate = false)` runs over `Components`.
- **Side effects and observable ordering constraints:**
  - The dirty-marking pre-pass snapshots `AllComponents` and completes before the main `UpdateComponentsInternal(false)`
    pass runs, so components present in both `AllComponents` and `Components` enter the main pass with
    `bNeedsReattach == true` (which causes attach or detach-then-reattach to clear `bNeedsReattach` back to `false`).
  - `bTransformOnly = true` (outside spawn) marks `BeginDeferredUpdateTransform` instead of `BeginDeferredReattach`.

**Host implementation guidance:**

- When a spawned actor's source has non-empty `AllComponents` and `this.bStatic` is false:
  - If every non-null entry of `AllComponents` is one of this spawn's own template-instanced copies (and its `Owner` is
    either the new actor with `bTickIsDisabled == false`, or not triggering a recursive external-owner update), the
    pre-pass sets `bNeedsReattach = true` on each such copy before the `Components` attach loop runs.
  - Any copy that also appears in `Components` then has `bNeedsReattach` cleared back to `false` by `Attach` (or
    triggers detach + reattach if `bAttached` was true; section 2.5).
  - Any entry in `AllComponents` that is not one of this spawn's own copies, or a `bStatic` / `bTickIsDisabled`
    recursive update / unmodeled non-`AIComponent` detach, stops with `NotPorted` (not `NotRead`).

### 2.3 Non-copy entries in `Components` (closes CA2)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

`Engine.Actor.UpdateComponentsInternal(false)` performs **no** ownership or template-copy check on `this.Components`. It
iterates every non-null entry of `this.Components` in array order and invokes `ConditionalAttach` with the world's
scene, `this`, the actor's local-to-world transform, optional `DrawScale3D` when `bUseOrthonormalizedLighting` is set,
and `bCollisionUpdate = false`. If an entry was not cloned by sub-object instancing, the native overwrites `Owner` and
flags on that shared object.

**Host implementation guidance:**

- The native behavior is now fully read. Protecting a shared CDO/archetype/definition component from being mutated when
  `instancing::plan_components` did not clone it is a host instancing / shared-object boundary: reclassify CA2 from
  `NotRead` to `NotPorted`.

### 2.4 Duplicate entries in `Components` (closes CA3)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Behavioral contract when the same component `c` appears more than once in `Actor.Components` during
`UpdateComponentsInternal(false)`:

- **Inputs:** `Actor.Components` containing repeated references to component `c`.
- **Observable results:** the first occurrence attaches `c` (setting `Owner = actor`, `bAttached = true`, clearing
  `bNeedsReattach` and `bNeedsUpdateTransform`, and appending `c` once to `actor.AllComponents`). Every subsequent
  occurrence in the same pass observes `bAttached == true` with both dirty flags clear, leaving `Owner`, `bAttached`,
  `bNeedsReattach`, `bNeedsUpdateTransform`, and `actor.AllComponents` unchanged (never appending `c` a second time).
- **Side effects and observable ordering constraints:** `UpdateComponentsInternal` does not deduplicate up front; array
  order determines which occurrence performs the attach, and later visits only clear `bSkipChildComponentUpdate = false`
  and run the child-component update hook.

**Host implementation guidance:**

- Handle duplicate references to the same template component in `Components` directly: process the first occurrence in
  array order and treat every subsequent occurrence of the same component in that spawn pass as a reflected no-op
  (zero duplicate writes, zero duplicate `AllComponents` entries).

### 2.5 Already-attached components (`bAttached == true`, closes CA5)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Behavioral contract for `Engine.ActorComponent.ConditionalAttach(InScene, InOwner, LocalToWorld, InDrawScale3D,
bCollisionUpdate = false)`:

- **Inputs:** the target scene, `InOwner`, local-to-world transform, optional `InDrawScale3D`, and the component's
  current `bAttached`, `bNeedsReattach`, `bNeedsUpdateTransform`, `Owner`, and validity (`IsValidComponent()`).
- **Observable results (by current state):**
  - **`bAttached == false`:** performs a full attach — clears `bNeedsReattach` and `bNeedsUpdateTransform` to `false`,
    sets `Scene = InScene` and `Owner = InOwner`, applies transform/scale, and when `IsValidComponent()` holds sets
    `bAttached = true` and appends the component to `InOwner.AllComponents`.
  - **`bAttached == true`, `bNeedsReattach == true`:** detaches first (for `ActorComponent` and all 5 `AIComponent`
    classes: clears `bAttached = false`, removes the component from its prior `Owner.AllComponents` when owned, and
    clears `Scene` and `Owner` to `None`), then performs the full attach above.
  - **`bAttached == true`, `bNeedsReattach == false`, `bNeedsUpdateTransform == true`:** clears
    `bNeedsUpdateTransform = false`, applies transform/scale, and runs `UpdateTransform()` (exact no-op for all 5
    `AIComponent` classes; non-reflected render/bounds refresh for primitives); `Owner`, `Scene`, `bAttached`, and
    `AllComponents` remain unchanged.
  - **`bAttached == true`, `bNeedsReattach == false`, `bNeedsUpdateTransform == false`:** leaves `Owner`, `Scene`,
    `bAttached`, `bNeedsReattach`, `bNeedsUpdateTransform`, and `AllComponents` completely unchanged.
- **Side effects and observable ordering constraints:**
  - `bSkipChildComponentUpdate` is held `true` across the attach/reattach/transform work and cleared to `false` before
    the child-component update hook runs at exit.
  - Detach precedes reattach when both `bAttached` and `bNeedsReattach` are true, so reattaching to the same owner
    removes the prior `AllComponents` entry before appending the new one.

**Host implementation guidance:**

- `bAttached == true`, `bNeedsReattach == false`, `bNeedsUpdateTransform == false`: write only
  `bSkipChildComponentUpdate = false` (leave `Owner`, `bAttached`, and `AllComponents` unchanged).
- `bAttached == true`, `bNeedsReattach == false`, `bNeedsUpdateTransform == true`: write
  `bNeedsUpdateTransform = false` and `bSkipChildComponentUpdate = false` (for `AIComponent` subclasses this is exact;
  for non-`AIComponent` scene components, unmodeled transform/bounds update is `NotPorted` only if scene registration
  is modeled, otherwise follows the port's empty-scene rule).
- `bAttached == true`, `bNeedsReattach == true`:
  - For all 5 `AIComponent` classes (and script subclasses): detach from old `Owner.AllComponents` (if `Owner` is this
    actor, remove; if another actor, `NotPorted` to avoid mutating external actors), clear `bAttached`, then run the
    normal attach writes (`bNeedsReattach = false`, `bNeedsUpdateTransform = false`, `Owner = actor`,
    `bAttached = true`, append to `actor.AllComponents`, `bSkipChildComponentUpdate = false`).
  - For non-`AIComponent` classes requiring scene detach/reattach: reclassify from `NotRead` to `NotPorted`.

### 2.6 Complete `AIComponent` subclass hierarchy (closes CA6)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Across all 9 cooked script packages, `GearboxFramework.AIComponent` has **exactly 5** classes:

1. `GearboxFramework.AIComponent` (native)
2. `WillowGame.WillowAIComponent` (native, extends `AIComponent`)
3. `WillowGame.WillowAIBlackboardComponent` (native, extends `WillowAIComponent`)
4. `WillowGame.WillowAIDenComponent` (native, extends `WillowAIComponent`)
5. `WillowGame.WillowAIEncounterComponent` (script-only, extends `WillowAIDenComponent`)

Binary dispatch-table inspection confirms that **all 4 native classes** (and therefore `WillowAIEncounterComponent`
and any script subclass) share the **exact same** virtual entries for `SetParentToWorld`, `SetOwner`/scale, `Attach`
(`Engine.ActorComponent.Attach`: sets `bAttached = true` and appends `this` to `Owner.AllComponents`),
`UpdateTransform` (exact no-op), `Detach` (`Engine.ActorComponent.Detach`: clears `bAttached = false` and removes
`this` from `Owner.AllComponents`), and `IsValidComponent`.

**Host implementation guidance:**

- Replace the 2-class exact match (`GearboxFramework.AIComponent`, `WillowGame.WillowAIComponent`) with inheritance
  from `GearboxFramework.AIComponent` (`is_child_of`). This closes CA6 completely with zero `NotRead`.

---

## 3. `crates/ow-combat/src/hit_region_cap.rs` (6 `NotRead` sites)

### 3.1 Site-by-site inventory

| # | Current site | Condition | Disposition |
|---|---|---|---|
| HR1 | `plan_cap` (line 168, `CONSUMER`) | Victim is not a `WillowPawn` | Implement complete 3-family `IHitRegionConsumer` dispatch (`WillowPawn`, `WillowVehicle`, `WillowInteractiveObject`) + no-op for all non-consumers (section 3.2) |
| HR2 | `plan_cap` (line 179, `KISMET`) | Victim's `GeneratedEvents` contains a `SeqEvent_TakeHitRegionDamage` | Implement all 6 early-exit filters and sub-threshold `CurrentDamage` accumulation (section 3.3); Kismet `CheckActivate` execution when threshold is met reclassifies to `NotPorted` |
| HR3 | `plan_cap` (line 276, `BEHAVIORS` — firing reaction) | A `DamageTriggeredReactions` entry passes threshold/repeat checks | Implement exact `DamageTriggers` (`GoreTriggerData`) filter + `PlayDamage` / `ReplicateDamageEffect` rules (section 3.4); unported behavior-sequence / `DamageSpecialMove` execution reclassifies to `NotPorted` |
| HR4 | `plan_cap` (line 284, `BEHAVIORS` — `RegionDeathBehaviors`) | `RegionDeathBehaviors` is non-empty on region death | Implement null-element skipping (`RunBehaviors` skips null entries; section 3.5); non-null `BehaviorBase` execution when behavior runner is not wired reclassifies to `NotPorted` |
| HR5 | `plan_cap` (line 290, `BEHAVIORS` — `OnRegionDeath`) | Region's `BehaviorProviderDefinition` has non-empty `BehaviorSequences` on region death | Record full `OnRegionDeath` event contract (section 3.5); unported behavior-provider event dispatch reclassifies to `NotPorted` |
| HR6 | `plan_cap` (line 304, `DAMAGE_NUMBERS`) | Independent region with non-null instigator and `bShowDamageNumbers` true | Implement exhaustive 12-class `Controller` dispatch (section 3.6): exact no-op on non-Willow controllers and unmastered `WillowMind`; `WillowPlayerController` `RecentDamageEvents` ring-buffer write implemented or reclassified to `NotPorted` |

### 3.2 Complete `IHitRegionConsumer` dispatch and owner health lookup (closes HR1)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Across all 9 cooked script packages, **exactly 3** native class families implement `WillowGame.IHitRegionConsumer`:

1. **`WillowGame.WillowPawn`** (and all subclasses, 5 native dispatch tables):
   - Checks `this.MyHitRegionHelper != None`; if null, returns immediately (no-op).
   - Calls `MyHitRegionHelper.AddDamageToHitRegion` passing `this`, `this.ReplicatedBehaviorConsumerState`,
     `DamageSummary`, `InstigatedBy`, `DamageType`, `DamageTypeDefinition`, `HitRegion`,
     `this.HitRegionHealthScaleAttribute`, `HitLocation`, and `HitMomentum`.
2. **`WillowGame.WillowVehicle`** (and all subclasses, 5 native dispatch tables):
   - Identical: checks `this.MyHitRegionHelper != None`; if null, returns immediately (no-op).
   - Calls `MyHitRegionHelper.AddDamageToHitRegion` with `this`, `this.ReplicatedBehaviorConsumerState`, and
     `this.HitRegionHealthScaleAttribute`.
3. **`WillowGame.WillowInteractiveObject`** (and all subclasses, 13 native dispatch tables):
   - Identical: checks `this.MyHitRegionHelper != None`; if null, returns immediately (no-op).
   - Calls `MyHitRegionHelper.AddDamageToHitRegion` with `this`, `this.ConsumerHandle`, and
     `this.HitRegionHealthScaleAttribute`.

**Any other actor class** does not implement `IHitRegionConsumer`. In `WillowDamagePipeline.AdjustDamage`, the
interface cast to `IHitRegionConsumer` yields null and stage 13 does nothing (`D` unchanged, zero writes).

**Owner health lookup (`HitRegionHelper.GetHealthValuesForOwner`):**
This also resolves the previously "by fit" health pair in `NATIVE_LINKS_3_4_TAIL.md`:
- If `Owner` is a `Pawn` (covering both `WillowPawn` and `WillowVehicle`, since `Vehicle` extends `Pawn`): reads
  `Owner.GetMaxHealth()` and `Owner.GetHealth()`.
- Else if `Owner` is non-null and `Owner.bIsWillowInteractiveObject` is true (casting to `WillowInteractiveObject`):
  reads `WillowInteractiveObject.GetMaxHealth()` and `WillowInteractiveObject.GetHealth()`.

**Host implementation guidance:**

- Accept `WillowGame.WillowPawn`, `WillowGame.WillowVehicle`, and `WillowGame.WillowInteractiveObject` in `plan_cap`
  (all three declare `MyHitRegionHelper` and `HitRegionHealthScaleAttribute` with identical names and kinds).
- For any victim outside those three families, return no-op (`D` unchanged, zero writes) instead of `NotRead`.

### 3.3 `SeqEvent_TakeHitRegionDamage.HandleDamage` (closes HR2)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Behavioral contract for `Owner.GeneratedEvents` entries of class `WillowGame.SeqEvent_TakeHitRegionDamage` (no cooked
subclasses exist) notified by `HitRegionHelper.AddDamageToHitRegion`:

- **Inputs:** `Owner`, `InstigatedBy`, `DamageType` (class), `DamageTypeDefinition` (object), `Damage` (`FinalDamage`
  truncated toward zero to a 32-bit signed integer and widened back to `float`), `HitRegion`, and the event's filter and
  accumulator properties (`bEnabled`, `MinDamageAmount`, `DamageTypes`, `IgnoreDamageTypes`, `DamageTypeDefinitions`,
  `IgnoreDamageTypeDefinitions`, `DamageHitRegion`, `bPlayerOnly`, `UsePercentOfMaxHealthLimit`, `DamageThreshold`,
  `CurrentDamage`, `bActive`, `ActivationTime`).
- **Observable results:**
  - **Filtered out (zero writes):** no state changes and no activation occur if any of the six filter conditions fails:
    `Owner` is null; `bEnabled` is false; `Damage < MinDamageAmount`; `DamageType` fails `IsValidDamageType` (excluded
    by non-empty `DamageTypes` allowlist, present in `IgnoreDamageTypes`, or `DamageHitRegion` set and not equal to
    `HitRegion`); `DamageTypeDefinition` fails `IsValidDamageTypeDefinition` (excluded by non-empty
    `DamageTypeDefinitions`, present in `IgnoreDamageTypeDefinitions`, or `DamageHitRegion` set and not equal to
    `HitRegion`); or `bPlayerOnly` is true while `InstigatedBy` is null or not a player (`!InstigatedBy.IsPlayer()`).
  - **Sub-threshold accumulation:** when all six gates pass, `CurrentDamage` increases by `Damage`. With
    `target = Owner.GetMaxHealth() * HitRegion.PercentOfMaxHealthLimit` when `UsePercentOfMaxHealthLimit` is true and
    `Owner` is a `Pawn` (else `DamageThreshold`), if `CurrentDamage < target - 0.001`, the event stops with only
    `CurrentDamage` updated (no Kismet activation).
  - **Threshold met (`CurrentDamage >= target - 0.001`):** when `WorldInfo` is present, invokes
    `CheckActivate(Owner, InstigatedBy, bTest = false, ...)`. On successful activation, linked `"Damage Taken"` float
    variables are updated (adding `CurrentDamage` if the event was already active on the same `WorldInfo.TimeSeconds`,
    otherwise overwriting with `CurrentDamage`) and `CurrentDamage` resets to `0.0`. Without `WorldInfo` (or if
    `CheckActivate` fails), `CurrentDamage` keeps the accumulated value.
- **Side effects and observable ordering constraints:**
  - Entries in `Owner.GeneratedEvents` are processed in array order; all six filter gates are pure reads preceding any
    write to `CurrentDamage`, and `CurrentDamage` updates before `CheckActivate` runs.

**Host implementation guidance:**

- Evaluate all 6 write-free filter gates in `plan_cap`. If any gate filters out the event, skip it cleanly with zero
  writes and no refusal.
- If all 6 gates pass and `CurrentDamage + (int)D < target - 0.001`, either update `event.CurrentDamage` in the commit
  or stop with `NotPorted` if `hit_region_cap` does not write to Kismet event objects.
- If `CurrentDamage + (int)D >= target - 0.001`, stop with `NotPorted` (Kismet `SequenceEvent.CheckActivate` graph
  execution not ported), never `NotRead`.

### 3.4 `DamageTriggeredReactions`: `DamageTriggers` filter and `PlayDamage` (closes HR3)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Behavioral contract for each `DamageReactionData` entry `i` in `HitRegion.DamageTriggeredReactions`:

- **Inputs:** the reaction definition (`bOnlyTriggeredOnOwnerDeath`, `bDamageThreshold`, `PercentOfHealthTrigger`,
  `bRepeatableEvent`, `DamageTriggers`, `bCensored`, `EventName`, `DamageSpecialMove`), owner health/death state
  (`dies = health - D < 0.01`, `before`, `after`, `M`, `recent1`), prior trigger record
  (`LastPctHealthForRunDamageTriggeredBehaviors[i]`), `HitRegion`, `InstigatedBy`, `DamageType`, `DamageTypeDefinition`,
  `HitLocation`, `HitMomentum`, and `ShouldCensorContent()`.
- **Observable eligibility (filter contract):**
  - A reaction is eligible only when all of the following hold:
    - if `bOnlyTriggeredOnOwnerDeath` is true, `dies` must be true (and `bDamageThreshold` is ignored so no crossing
      check `before < PercentOfHealthTrigger` is required);
    - `PercentOfHealthTrigger <= after`, and either `before < PercentOfHealthTrigger` or
      `!(bDamageThreshold && !bOnlyTriggeredOnOwnerDeath)`;
    - either `LastPctHealthForRunDamageTriggeredBehaviors[i] == 0.0` or `bRepeatableEvent` is true;
    - when `reaction.DamageTriggers` (`GoreTriggerData`) is non-empty, with `recent_fraction = (M > 0.0) ? (recent1 / M) : 1.0`,
      at least one trigger entry satisfies `HealthPctDamageThreshold <= recent_fraction`,
      `DamageTypeTrigger` is absent or equals `DamageTypeDefinition`, and `DamageSourceTrigger` is absent or
      `DamageType` is equal to or a subclass of `DamageSourceTrigger`.
  - Ineligible reactions are skipped with zero writes, zero behaviors, and zero replication.
- **Observable results when a reaction fires (`PlayDamage`):**
  - **Uncensored effects (`!ShouldCensorContent() || !reaction.bCensored`):**
    - Raises the specialized behavior event `reaction.EventName` on `HitRegion.BehaviorProviderDefinition` through the
      consumer handle with 5 arguments `(InstigatedBy, local_hit_location, HitMomentum, DamageType,
      DamageTypeDefinition)` where `local_hit_location` is `HitLocation` transformed into `Owner`'s local space.
    - Invokes `IHitRegionConsumer.PlayDamageReaction`: on `WillowPawn`, a null `DamageSpecialMove` is a no-op, while a
      non-null `DamageSpecialMove` plays at rate `1.0` via `SpecialMoveComponent` (or sets `CurrentDeathAnimation` and
      updates `bShouldRagdollAfterDeathAnim` from `MyDeathDef` when dying without an override); on
      `WillowInteractiveObject`, notifies its effect hook and plays `DamageSpecialMove` when non-null; on
      `WillowVehicle`, exact no-op.
  - **Replication (`IHitRegionConsumer.ReplicateDamageEffect`):** exact no-op on `WillowInteractiveObject` and
    `WillowVehicle` (and non-authority `WillowPawn`). On authority `WillowPawn` (`Role == ROLE_Authority`, enum value 3),
    resets `ReplicatedGoreEffect.HitRegion = HitRegion` and `GoreDataIndex = 0` whenever `HitRegion`, `InstigatedBy`,
    `Momentum`, or bit 0 (heal flag `0` for damage) differs from the stored record; sets bit `1 << (reaction_index + 1)`
    in `GoreDataIndex`; updates `HitLocation`, `InstigatedBy`, `Momentum`; and marks `bNetDirty = true`.
  - **Record update:** updates `LastPctHealthForRunDamageTriggeredBehaviors[i] = after` on the hit-region record in
    `HitRegionDamageList`.
- **Side effects and observable ordering constraints:**
  - Reactions evaluate in array order; for a firing reaction, behavior event and `PlayDamageReaction` run before
    `ReplicateDamageEffect`, and `LastPctHealthForRunDamageTriggeredBehaviors[i]` is written afterward by re-locating the
    hit-region record (tolerating list mutations during callbacks).

**Host implementation guidance:**

- Implement the exact `DamageTriggers` filter (and the `bOnlyTriggeredOnOwnerDeath` interaction with
  `bDamageThreshold`) directly in `plan_cap` so non-matching reactions never stop.
- When a reaction does fire: if `HitRegion.BehaviorProviderDefinition` is null (or has no sequences) AND
  `reaction.DamageSpecialMove` is null, the remaining reflected writes (`ReplicatedGoreEffect` + `bNetDirty` on
  authority `WillowPawn`, and `LastPctHealthForRunDamageTriggeredBehaviors[i] = after`) can be applied directly.
  Otherwise, reclassify unported behavior-sequence / `DamageSpecialMove` dispatch from `NotRead` to `NotPorted`.

### 3.5 Region death: `RegionDeathBehaviors` and `OnRegionDeath` (closes HR4, HR5)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Behavioral contract when a hit region dies (`left <= 0.001` and `!record.bHasGored`):

- **Inputs:** the dying hit-region record, `HitRegion.RegionDeathBehaviors`, `HitRegion.BehaviorProviderDefinition`,
  `Owner`, `Owner.Instigator`, `InstigatedBy`, `HitLocation`, `HitMomentum`, and `ShouldCensorContent()`.
- **Observable results:**
  - `record.Damage` is clamped to `M` and `record.bHasGored` becomes `true`.
  - Every non-null `BehaviorBase` in `HitRegion.RegionDeathBehaviors` runs in index order with context `Owner` and
    instigator `Owner.Instigator` (null entries are skipped; an empty or all-null list is an exact no-op).
  - The `"OnRegionDeath"` behavior event is raised on `HitRegion.BehaviorProviderDefinition` through the consumer handle
    with the `ShouldCensorContent()` flag and 3 arguments `(InstigatedBy, local_hit_location, HitMomentum)` (exact no-op
    when `BehaviorProviderDefinition` is null or `BehaviorSequences` is empty).
- **Side effects and observable ordering constraints:**
  - `record.Damage = M` and `RegionDeathBehaviors` execute *before* `record.bHasGored = true` is stored, and
    `OnRegionDeath` runs *after* `record.bHasGored = true` (so re-entrant handlers during `OnRegionDeath` observe
    `bHasGored == true`).

**Host implementation guidance:**

- Ignore null entries in `RegionDeathBehaviors` (only a non-null `BehaviorBase` triggers behavior execution).
- When a non-null `RegionDeathBehaviors` entry or non-empty `BehaviorProviderDefinition.BehaviorSequences` is reached
  and the behavior runner is not wired into `hit_region_cap`, stop with `NotPorted` (not `NotRead`).

### 3.6 Independent-region damage-number notification across all 12 `Controller` classes (closes HR6)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Behavioral contract when `HitRegion.bUseIndependentHealth` is true, `InstigatedBy` is non-null, and
`HitRegion.bShowDamageNumbers` is true (dispatched with `(FinalDamage, Owner, DamageTypeDefinition, HitLocation,
Flags = 0)` before `FinalDamage` is zeroed):

- **Inputs:** `InstigatedBy` (one of the 12 cooked `Controller` subclasses), `FinalDamage`, `Owner`,
  `DamageTypeDefinition`, `HitLocation`, `Flags = 0`, `WorldInfo.TimeSeconds`, and `WillowPlayerController`'s 6-slot
  `RecentDamageEvents` ring buffer (`CurrentPlayerRecentDamageEventIndex`).
- **Observable results across all 12 `Controller` classes:**
  - **Exact no-op (9 classes):** `Engine.Controller`, `Engine.AIController`, `Engine.PlayerController`, `Engine.Admin`,
    `Engine.DebugCameraController`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxAIController`,
    `GearboxFramework.GearboxMind`, and `GearboxFramework.GearboxPlayerController` perform zero reads and zero writes.
  - **`WillowGame.WillowMind` (1 class):** forwards identically to `MyWillowPawn.PlayerMaster` when `MyWillowPawn` is a
    `WillowAIPawn` with a non-null `PlayerMaster`; otherwise an exact write-free no-op.
  - **`WillowGame.WillowPlayerController` and `WillowGame.WillowPendingLevelPlayerController` (2 classes):**
    - Substitutes `Owner.Location` when `HitLocation == (0, 0, 0)` and `Owner` is non-null; performs zero writes if
      targetability/display eligibility on `Owner` fails. (Because `Flags == 0`, bit 2 resist-feedback cooldown entries
      do not run.)
    - **Coalesce:** if any of the 6 `RecentDamageEvents` slots has `bDirty == true`, matching `DamageTypeDefinition` and
      `DamagedActor == Owner`, and `WorldInfo.TimeSeconds - DamageTime <= 0.2`, adds `FinalDamage` to
      `TotalDamageForDamageType`, updates `DamageEventFlags`, and marks `bNetDirty = true`.
    - **Insert (when no slot coalesces):** at `idx = CurrentPlayerRecentDamageEventIndex`, if
      `RecentDamageEvents[idx].bDirty` is false, populates that slot (`DamageTypeDefinition` cast to
      `WillowDamageTypeDefinition`, `DamageLocation`, `TotalDamageForDamageType = FinalDamage`,
      `DamageTime = WorldInfo.TimeSeconds`, `DamagedActor = Owner`, `DamageEventFlags = 0`, `bDirty = true`), marks
      `bNetDirty = true`, and advances `CurrentPlayerRecentDamageEventIndex = (idx + 1) % 6`; if `bDirty` is already
      true, drops the event with a diagnostic log and writes nothing.
- **Side effects and observable ordering constraints:**
  - Notification runs while `FinalDamage` still holds its positive independent-region value, before `AddDamageToHitRegion`
    zeroes `FinalDamage`. Coalescing takes precedence over ring-buffer insertion.

**Host implementation guidance:**

- For any instigator outside `WillowPlayerController` (including `WillowPendingLevelPlayerController`) and `WillowMind`
  — or for a `WillowMind` whose `MyWillowPawn` is null, not a `WillowAIPawn`, or has `PlayerMaster == None` — this step
  is an **exact write-free no-op**!
- For a `WillowPlayerController` (or a `WillowMind` forwarding to a non-null `PlayerMaster`), either implement the
  exact `RecentDamageEvents[6]` / `CurrentPlayerRecentDamageEventIndex` / `bNetDirty` write when `WorldInfo` and
  targetability are available, or stop with `NotPorted` (HUD damage-number replication ring buffer not wired), never
  `NotRead`.

---

## 4. Existing Unit Tests Touching Reclassified `NotRead` Sites

An implementer lane updating `component_attach.rs` and `hit_region_cap.rs` should expect to update these existing test
assertions that currently expect `NotRead`:

- **`crates/ow-world/src/actors/component_attach_tests.rs`:**
  - Line 245 (`NOT_A_COPY`): reclassifies to `NotPorted`.
  - Line 258 (`PRE_PASS`): now exercises the `MarkComponentsAsDirty` pre-pass (or `NotPorted` for unowned/static cases).
  - Lines 268, 326 (`ATTACHED`): now exercises the `ConditionalAttach` already-attached branches (no-op / transform
    clear / `AIComponent` reattach, or `NotPorted` for unmodeled non-`AIComponent` scene detach).
  - Line 275 (unloaded / short-slot stand-in): reclassifies to `NotPorted`.
  - Line 281 (`OTHER_AI_CLASS`): now attaches cleanly for all `AIComponent` subclasses.
  - Lines 292, 299 (`LISTED_TWICE`): now succeeds with zero duplicate writes and a single `AllComponents` entry.
- **`crates/ow-combat/src/hit_region_cap_tests.rs`:**
  - Line 132 / line 183 (`DAMAGE_NUMBERS`): no-op for non-`WillowPlayerController` / unmastered `WillowMind` instigator;
    implemented or `NotPorted` for `WillowPlayerController`.
  - Lines 206, 215, 244 (`BEHAVIORS`): `DamageTriggers` non-match now succeeds; non-null `RegionDeathBehaviors` /
    `OnRegionDeath` sequences / firing behavior-or-special-move reactions reclassify to `NotPorted`.
  - Line 254 (`KISMET`): filtered-out `SeqEvent_TakeHitRegionDamage` now succeeds; threshold-met Kismet activation
    reclassifies to `NotPorted`.
  - Line 258 (`CONSUMER`): `WillowVehicle` and `WillowInteractiveObject` are now accepted consumers, and non-consumer
    classes return no-op instead of `NotRead`.

---

## 5. Verification Plan (for a future live bl-sdk session)

All rules in sections 2 and 3 are currently **UNVERIFIED** in the running game. When a live bl-sdk session is granted:

1. **Component attach:** Spawn an actor whose `Components` contains a `WillowAIDenComponent` or
   `WillowAIBlackboardComponent` and verify `Owner`, `bAttached == true`, and single membership in `AllComponents`;
   verify `ConditionalAttach` on an already-attached component with `bNeedsReattach == false` leaves `AllComponents`
   unchanged.
2. **Hit-region consumers:** Deal tracked hit-region damage to a `WillowVehicle` and a `WillowInteractiveObject` and
   inspect `MyHitRegionHelper.HitRegionDamageList`.
3. **Hit-region `DamageTriggers` & `SeqEvent_TakeHitRegionDamage`:** Hit a region with a non-matching damage type and
   verify neither `LastPctHealthForRunDamageTriggeredBehaviors` nor `CurrentDamage` changes.
4. **Independent-region damage numbers:** Deal independent-region damage from a `WillowPlayerController` vs an
   unmastered `WillowMind` and inspect `WillowPlayerController.RecentDamageEvents` and
   `CurrentPlayerRecentDamageEventIndex`.
