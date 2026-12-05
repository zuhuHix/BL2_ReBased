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

During actor spawn, world actor spawning calls `Engine.Actor.ForceUpdateComponents(bCollisionUpdate = false, bTransformOnly = false)`
after setting `Location` and `Rotation`:

1. **Gameplay gate:** When the engine's active gameplay-mode flag is set (always true during gameplay, false in editor
   commandlets), `ForceUpdateComponents` first invokes `MarkComponentsAsDirty(bTransformOnly = false)`:
   - Copies `this.AllComponents` into a temporary local snapshot array.
   - Iterates each non-null component `c` in the snapshot in order:
     - **When `this.bStatic` is false (all spawned dynamic actors):** calls `c.BeginDeferredReattach()` (because
       `bTransformOnly` is false; if `bTransformOnly` were true it would call `BeginDeferredUpdateTransform()`):
       - Sets `c.bNeedsReattach = true`.
       - If `c.Owner` is null: adds `c` to the world's global deferred-reattach list.
       - If `c.Owner` is non-null and (`c.Owner.bStatic` is true OR `c.Owner.bTickIsDisabled` is true), and `c.Owner`
         passes the actor guards (`!bDeleteMe`, not pending kill, not class default object, not archetype): calls
         `c.Owner.UpdateComponentsInternal(false)` immediately.
     - **When `this.bStatic` is true:** if `c.bAttached` is true, calls `c.Detach(false)` (for `ActorComponent` /
       `AIComponent`: clears `c.bAttached = false` and removes `c` from `c.Owner.AllComponents`), then clears
       `c.Scene = None` and `c.Owner = None`. After finishing the snapshot loop, if `!this.IsTemplate()` and the actor
       guards pass, calls `this.UpdateComponentsInternal(false)`.
2. **Actor guards and main pass:** `ForceUpdateComponents` then checks `!this.bDeleteMe`, not pending kill, and neither
   class-default nor archetype flags, and calls `this.UpdateComponentsInternal(bCollisionUpdate = false)`.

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

`Engine.Actor.UpdateComponentsInternal(false)` does **not** deduplicate `this.Components`; it calls `ConditionalAttach` once
per non-null slot in array order. On the second visit to a component `c` that was already attached on its first visit:

1. The first visit's `Attach` cleared `c.bNeedsReattach = false` and `c.bNeedsUpdateTransform = false`, set
   `c.Owner = actor`, and (for any valid `ActorComponent` whose own `Attach()` runs, including all `AIComponent`
   classes and primitive components in the engine) set `c.bAttached = true` and appended `c` once to
   `actor.AllComponents`.
2. On the second visit, `ConditionalAttach` sees `c.bAttached == true`, `c.bNeedsReattach == false`, and
   `c.bNeedsUpdateTransform == false`. It skips both detach/reattach and transform refresh completely, clears
   `c.bSkipChildComponentUpdate = false`, and runs the child-component update virtual.
3. Crucially, `c` is **not** appended to `actor.AllComponents` a second time, and `Owner`, `bAttached`,
   `bNeedsReattach`, and `bNeedsUpdateTransform` are unchanged.

**Host implementation guidance:**

- Handle duplicate references to the same template component in `Components` directly: process the first occurrence in
  array order and treat every subsequent occurrence of the same component in that spawn pass as a reflected no-op
  (zero duplicate writes, zero duplicate `AllComponents` entries).

### 2.5 Already-attached components (`bAttached == true`, closes CA5)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

`Engine.ActorComponent.ConditionalAttach(InScene, InOwner, LocalToWorld, InDrawScale3D, bCollisionUpdate)` executes the
following exact sequence when `bCollisionUpdate` is false:

1. Sets `this.bSkipChildComponentUpdate = true`.
2. Checks `this.bAttached`:
   - **If `this.bAttached` is true:**
     - **If `this.bNeedsReattach` is true:**
       1. Calls `this.Detach(bWillReattach = true)`. For `ActorComponent` and all 5 `AIComponent` classes, `Detach`
          clears `this.bAttached = false` and, when `this.Owner != None`, removes `this` from `this.Owner.AllComponents`.
       2. Clears `this.Scene = None` and `this.Owner = None`.
       3. Falls through to full `Attach(InScene, InOwner, LocalToWorld, InDrawScale3D)` (step 3 below).
     - **Else if `this.bNeedsUpdateTransform` is true:**
       1. Calls `ConditionalUpdateTransform(LocalToWorld, InDrawScale3D)`: clears `this.bNeedsUpdateTransform = false`,
          sets parent-to-world transform and owner scale, and (since `this.bAttached` is true) calls virtual
          `UpdateTransform()`. For all 5 `AIComponent` classes, `UpdateTransform()` is an exact no-op; for primitives,
          it updates non-reflected render/bounds state. `Owner`, `Scene`, `bAttached`, and `AllComponents` are
          untouched.
     - **Else (neither `bNeedsReattach` nor `bNeedsUpdateTransform` is set):**
       - Does nothing inside step 2 (`Owner`, `Scene`, `bAttached`, `bNeedsReattach`, `bNeedsUpdateTransform`, and
         `AllComponents` are all untouched).
   - **If `this.bAttached` is false:**
     - Runs full `Attach(InScene, InOwner, LocalToWorld, InDrawScale3D)`: clears `bNeedsReattach = false` and
       `bNeedsUpdateTransform = false`, writes `Scene = InScene` and `Owner = InOwner`, sets transform/scale, and when
       `IsValidComponent()` returns true runs the component's own `Attach()` virtual (`bAttached = true` and append
       to `Owner.AllComponents`).
3. Clears `this.bSkipChildComponentUpdate = false`, and runs the child-component update virtual.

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

In step 8 of `HitRegionHelper.AddDamageToHitRegion`, the helper iterates `Owner.GeneratedEvents` in array order. For
each non-null entry whose class is `WillowGame.SeqEvent_TakeHitRegionDamage` (or any subclass; none exist in the cooked
packages), it calls `HandleDamage(Owner, InstigatedBy, DamageType, DamageTypeDefinition, (int)FinalDamage, HitRegion)`
(truncating `FinalDamage` toward zero to a 32-bit signed integer before widening back to `float` inside `HandleDamage`):

1. **Six write-free early-exit gates (in exact order; if any fails, returns with zero writes):**
   1. `Owner` is null.
   2. `this.bEnabled` (on `SequenceEvent`) is false.
   3. `Damage < this.MinDamageAmount` (float comparison).
   4. `IsValidDamageType(DamageType, HitRegion)` is false:
      - If `this.DamageTypes` is non-empty and does not contain `DamageType` (exact class pointer match): false.
      - Else if `this.IgnoreDamageTypes` is non-empty and contains `DamageType`: false.
      - Else if `this.DamageHitRegion` is non-null and `this.DamageHitRegion != HitRegion`: false.
      - Otherwise true.
   5. `IsValidDamageTypeDefinition(DamageTypeDefinition, HitRegion)` is false:
      - If `this.DamageTypeDefinitions` is non-empty and does not contain `DamageTypeDefinition` (exact object match):
        false.
      - Else if `this.IgnoreDamageTypeDefinitions` is non-empty and contains `DamageTypeDefinition`: false.
      - Else if `this.DamageHitRegion` is non-null and `this.DamageHitRegion != HitRegion`: false.
      - Otherwise true.
   6. `this.bPlayerOnly` (on `SequenceEvent`) is true AND (`InstigatedBy` is null OR `!InstigatedBy.IsPlayer()`).
2. **Accumulation and threshold check:**
   - Adds `Damage` to `this.CurrentDamage` (`this.CurrentDamage += Damage`).
   - Computes `target`:
     - If `this.UsePercentOfMaxHealthLimit` is true AND `Owner` is a `Pawn`:
       `target = Owner.GetMaxHealth() * HitRegion.PercentOfMaxHealthLimit`.
     - Otherwise: `target = this.DamageThreshold`.
   - If `this.CurrentDamage < target - 0.001`: returns immediately (only `this.CurrentDamage` was updated; Kismet is
     **not** activated).
3. **Kismet activation (only when `this.CurrentDamage >= target - 0.001`):**
   - If the world or `WorldInfo` is null, returns without activating (keeping the updated `CurrentDamage`).
   - Checks whether the event was already activated on the current frame (`this.bActive` set AND
     `this.ActivationTime == WorldInfo.TimeSeconds`).
   - Calls `this.CheckActivate(Owner, InstigatedBy, bTest = false, ...)`.
   - If activation succeeds: iterates linked `"Damage Taken"` float variables (adding `this.CurrentDamage` if
     already activated this frame, else overwriting with `this.CurrentDamage`) and resets `this.CurrentDamage = 0.0`.

**Host implementation guidance:**

- Evaluate all 6 write-free filter gates in `plan_cap`. If any gate filters out the event, skip it cleanly with zero
  writes and no refusal.
- If all 6 gates pass and `CurrentDamage + (int)D < target - 0.001`, either update `event.CurrentDamage` in the commit
  or stop with `NotPorted` if `hit_region_cap` does not write to Kismet event objects.
- If `CurrentDamage + (int)D >= target - 0.001`, stop with `NotPorted` (Kismet `SequenceEvent.CheckActivate` graph
  execution not ported), never `NotRead`.

### 3.4 `DamageTriggeredReactions`: `DamageTriggers` filter and `PlayDamage` (closes HR3)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

#### 3.4.1 Exact `DamageTriggers` filter (`GoreTriggerData`)

For each `DamageReactionData` entry `i` in `HitRegion.DamageTriggeredReactions`:

1. Skip if `bOnlyTriggeredOnOwnerDeath` is true and `dies` (`health - D < 0.01`) is false.
2. Check threshold and repeatability:
   - `threshold_mode = bDamageThreshold && !bOnlyTriggeredOnOwnerDeath` (note: when `bOnlyTriggeredOnOwnerDeath` is
     true, `bDamageThreshold` is ignored so the crossing check `before < trigger` is not required).
   - Must satisfy `PercentOfHealthTrigger <= after`, AND (`before < PercentOfHealthTrigger` OR `!threshold_mode`), AND
     (`LastPctHealthForRunDamageTriggeredBehaviors[i] == 0.0` OR `bRepeatableEvent`).
3. **If `reaction.DamageTriggers` (array of `BodyHitRegionDefinition.GoreTriggerData`) is non-empty:**
   - Compute `recent_fraction = (M > 0.0) ? (recent1 / M) : 1.0`.
   - Scan `reaction.DamageTriggers` in order; the reaction fires **only if** at least one `GoreTriggerData` entry
     satisfies **all three**:
     1. `entry.HealthPctDamageThreshold <= recent_fraction`,
     2. `entry.DamageTypeTrigger == None` OR `entry.DamageTypeTrigger == DamageTypeDefinition`,
     3. `entry.DamageSourceTrigger == None` OR `DamageType` is equal to or a subclass of `entry.DamageSourceTrigger`.
   - If no entry matches, skip this reaction completely (zero writes, zero behaviors, zero replication).

#### 3.4.2 Firing reaction execution (`PlayDamage`)

When a reaction passes all checks above:

1. **Gore censorship check (`ShouldCensorContent`):** Queries the per-frame cached engine censorship flag (false in
   uncensored builds / headless Off).
   - If `!ShouldCensorContent()` OR `!reaction.bCensored`:
     - **Behavior event:** Raises the specialized behavior event named by `reaction.EventName` (inherited from
       `IBehaviorProvider.SpecializedBehaviorEvent`) on `HitRegion.BehaviorProviderDefinition` through the consumer
       handle with 5 arguments: `(InstigatedBy, local_hit_location, HitMomentum, DamageType, DamageTypeDefinition)`,
       where `local_hit_location` is `HitLocation` transformed into `Owner`'s local space (`WorldToLocal`).
     - **Consumer reaction hook (`WillowGame.IHitRegionConsumer.PlayDamageReaction`):**
       - **`WillowPawn`:** If `reaction.DamageSpecialMove` is null, exact no-op. Otherwise, when `!dies` (or the pawn
         has no death-special-move override), plays `reaction.DamageSpecialMove` via `SpecialMoveComponent` (play rate
         1.0); when dying without override, sets `this.CurrentDeathAnimation = reaction.DamageSpecialMove` and updates
         `this.bShouldRagdollAfterDeathAnim` from `this.MyDeathDef`.
       - **`WillowInteractiveObject`:** If `reaction.DamageSpecialMove` is non-null, notifies its special-move/effect
         hook and plays `reaction.DamageSpecialMove` on its `SpecialMoveComponent` (if non-null).
       - **`WillowVehicle`:** Exact no-op.
2. **Replication hook (`WillowGame.IHitRegionConsumer.ReplicateDamageEffect`):**
   - **`WillowPawn`:** Only when `this.Role == ROLE_Authority` (enum value 3):
     - If `ReplicatedGoreEffect.HitRegion != HitRegion`, OR `ReplicatedGoreEffect.InstigatedBy != InstigatedBy`, OR
       `ReplicatedGoreEffect.Momentum != HitMomentum`, OR bit 0 of `ReplicatedGoreEffect.GoreDataIndex` differs from
       the heal flag (`0` for damage): resets `ReplicatedGoreEffect.HitRegion = HitRegion` and
       `ReplicatedGoreEffect.GoreDataIndex = 0`.
     - Sets bit `1 << (reaction_index + 1)` in `ReplicatedGoreEffect.GoreDataIndex` (since `reaction_index != -1`).
     - Writes `ReplicatedGoreEffect.HitLocation = HitLocation`, `ReplicatedGoreEffect.InstigatedBy = InstigatedBy`,
       `ReplicatedGoreEffect.Momentum = HitMomentum`, and sets `this.bNetDirty = true`.
   - **`WillowInteractiveObject` and `WillowVehicle`:** Exact no-op.
3. **Record update:** Re-fetches the hit-region record in `HitRegionDamageList` (by `BodyHitRegion == HitRegion`) and
   writes `LastPctHealthForRunDamageTriggeredBehaviors[i] = after`.

**Host implementation guidance:**

- Implement the exact `DamageTriggers` filter (and the `bOnlyTriggeredOnOwnerDeath` interaction with
  `bDamageThreshold`) directly in `plan_cap` so non-matching reactions never stop.
- When a reaction does fire: if `HitRegion.BehaviorProviderDefinition` is null (or has no sequences) AND
  `reaction.DamageSpecialMove` is null, the remaining reflected writes (`ReplicatedGoreEffect` + `bNetDirty` on
  authority `WillowPawn`, and `LastPctHealthForRunDamageTriggeredBehaviors[i] = after`) can be applied directly.
  Otherwise, reclassify unported behavior-sequence / `DamageSpecialMove` dispatch from `NotRead` to `NotPorted`.

### 3.5 Region death: `RegionDeathBehaviors` and `OnRegionDeath` (closes HR4, HR5)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

When `left <= 0.001` and `!record.bHasGored`:

1. Sets `record.Damage = M`.
2. **Runs `HitRegion.RegionDeathBehaviors` (`GearboxFramework.BehaviorBase.RunBehaviors`):**
   - Iterates `HitRegion.RegionDeathBehaviors` in index order, skipping any null (`None`) element.
   - For each non-null `BehaviorBase`, runs it with context `Owner` and instigator `Owner.Instigator`.
   - Note: if `RegionDeathBehaviors` is empty or contains only null (`None`) entries, this step is an exact no-op.
3. Sets `record.bHasGored = true`.
4. **Raises `OnRegionDeath` (`WillowGame.BodyHitRegionDefinition.OnRegionDeath`):**
   - Evaluates `ShouldCensorContent()`.
   - Raises the `"OnRegionDeath"` behavior event on `HitRegion.BehaviorProviderDefinition` through the consumer handle
     with the censorship flag and 3 arguments: `(InstigatedBy, local_hit_location, HitMomentum)`.
   - If `BehaviorProviderDefinition` is null or its `BehaviorSequences` array is empty, this is an exact no-op.

**Host implementation guidance:**

- Ignore null entries in `RegionDeathBehaviors` (only a non-null `BehaviorBase` triggers behavior execution).
- When a non-null `RegionDeathBehaviors` entry or non-empty `BehaviorProviderDefinition.BehaviorSequences` is reached
  and the behavior runner is not wired into `hit_region_cap`, stop with `NotPorted` (not `NotRead`).

### 3.6 Independent-region damage-number notification across all 12 `Controller` classes (closes HR6)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

When `HitRegion.bUseIndependentHealth` is true, if `InstigatedBy` is non-null and `HitRegion.bShowDamageNumbers` is
true, `AddDamageToHitRegion` invokes the controller's damage-number virtual with
`(FinalDamage, Owner, DamageTypeDefinition, HitLocation, Flags = 0)` before setting `FinalDamage = 0.0`.

Across all **12** `Controller` subclasses in the cooked script packages, there are **only 3** behaviors:

1. **Exact no-op (9 classes):** `Engine.Controller`, `Engine.AIController`, `Engine.PlayerController`, `Engine.Admin`,
   `Engine.DebugCameraController`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxAIController`,
   `GearboxFramework.GearboxMind`, `GearboxFramework.GearboxPlayerController` — all share an empty virtual function
   that returns immediately with zero reads and zero writes.
2. **`WillowGame.WillowMind` (1 class — `PlayerMaster` forward):**
   - Casts `this.MyWillowPawn` to `WillowGame.WillowAIPawn`.
   - If non-null and `MyWillowPawn.PlayerMaster` (`WillowPlayerController`) is non-null, forwards the identical call to
     `PlayerMaster`.
   - Otherwise exact no-op (zero writes).
3. **`WillowGame.WillowPlayerController` and `WillowGame.WillowPendingLevelPlayerController` (2 classes —
   `RecentDamageEvents` ring buffer):**
   - Reads `WorldInfo.TimeSeconds` and casts `DamageTypeDefinition` to `WillowDamageTypeDefinition`.
   - If `HitLocation == (0, 0, 0)` and `Owner` is non-null, substitutes `Owner.Location`.
   - Queries `ITargetable` on `this`; if the interface is present, checks whether `Owner` is hostile/targetable (or
     whether `DamageTypeDefinition` overrides display). If not eligible, returns with zero writes.
   - (Bit 2 of `Flags`, which records resist-feedback cooldown entries, is not set here because `Flags == 0`.)
   - **Coalescing pass:** Scans all 6 slots of the fixed array `this.RecentDamageEvents[0..6]`
     (`WillowDamageTypeDefinition.PlayerRecentDamageEventData`):
     - If a slot has `bDirty == true`, `DamageTypeDefinition == DamageTypeDefinition`, `DamagedActor == Owner`, and
       `WorldInfo.TimeSeconds - DamageTime <= 0.2`: adds `FinalDamage` to `slot.TotalDamageForDamageType`, updates
       `slot.DamageEventFlags`, and sets `this.bNetDirty = true`.
   - **Insert pass (when no slot coalesced):**
     - Reads `idx = this.CurrentPlayerRecentDamageEventIndex`.
     - If `this.RecentDamageEvents[idx].bDirty` is false: writes `DamageTypeDefinition` (the cast
       `WillowDamageTypeDefinition`), `DamageLocation`, `TotalDamageForDamageType = FinalDamage`,
       `DamageTime = WorldInfo.TimeSeconds`, `DamagedActor = Owner`, `DamageEventFlags = 0`, `bDirty = true`; sets
       `this.bNetDirty = true`; and advances `CurrentPlayerRecentDamageEventIndex = (idx + 1) % 6`.
     - If `this.RecentDamageEvents[idx].bDirty` is already true: logs a dropped-damage-number message and writes
       nothing.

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
