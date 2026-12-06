# Native: Spawn Component Attach and Hit-Region Cap Gaps (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-COMPONENT-ATTACH-AND-HIT-REGION-CAP-GAPS`, analyst only (clean room,
`docs/LANE_BRIEF.md`; decision `2026-12-05-86`). Raw analysis output stays under ignored `local/analysis/comp_hit_gaps/`.
This note is in our own words: no decompiler output, pseudo-code, addresses, offsets, vtable indices, or listing
structure.

No bl-sdk live session was granted, so **every native behavior rule below is UNVERIFIED in the running game** until
confirmed by live checks. Another lane implements this note from the behavior specification here alone.

## 1. Scope and Closure Summary

This note closes **six explicit `NotRead` sites per module** (**12 explicit sites** total; shared helper
`links34_tail::resident` at `crates/ow-combat/src/links34_tail.rs:67` and decode-skip guards via
`DefStore::is_skipped_or_inherited` at `crates/ow-defs/src/store.rs:2216` can still return `NotRead`):

- **`crates/ow-world/src/actors/component_attach.rs`** (six explicit `NotRead` sites):
  - 4 sites closed with native behavior rules (`AllComponents` pre-pass in `Actor.ForceUpdateComponents` /
    `MarkComponentsAsDirty` reconciled with `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md`, duplicate entries in
    `Components`, already-attached components in `ActorComponent.ConditionalAttach`, and all 5 `AIComponent` classes
    sharing one identical attach/detach/transform implementation), with unsupported pre-pass/duplicate/scene paths
    refused in `plan` before actor instantiation (`crates/ow-world/src/actors.rs:1193`).
  - 2 sites reclassified as host instancing / residency boundaries (`NotPorted`, not `NotRead`).
- **`crates/ow-combat/src/hit_region_cap.rs`** (six explicit `NotRead` sites):
  - All six explicit sites closed with native behavior rules: complete 3-family `IHitRegionConsumer` dispatch
    (`WillowPawn`, `WillowVehicle`, `WillowInteractiveObject` — plus exact no-op for all other actor classes),
    `SeqEvent_TakeHitRegionDamage` 6-gate filtering and `CurrentDamage` accumulation (evaluated after allowed-damage
    and cap rules), `DamageTriggers` (`GoreTriggerData`) matching and `PlayDamage` / `ReplicateDamageEffect` reaction
    boundaries, `RegionDeathBehaviors` (`RunBehaviors`) null-skipping rule, `OnRegionDeath` event raising, and
    exhaustive 12-class `Controller` damage-number dispatch (exact no-op on all 9 non-Willow controllers and unmastered
    `WillowMind`, with `WillowPlayerController` / mastered `WillowMind` marked `NotPorted` until target eligibility and
    multi-match slot selection are established).
  - Unported subsystem callbacks (Kismet `CheckActivate`, behavior-sequence / `BehaviorBase` / `DamageSpecialMove` /
    `WillowInteractiveObject` effect hook / dying `WillowPawn` death-animation fallback / unmodeled `bCensored`
    suppression, and `WillowPlayerController` HUD damage-number replication) reclassify cleanly to `NotPorted`.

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
| CA1 | `plan` (line 274, `PRE_PASS`) | Source's `AllComponents` is non-empty | Implement `MarkComponentsAsDirty` pre-pass rule for supported dynamic self-owned copies (section 2.2, reconciled with `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md:155`); ownerless deferred-scene (`REATTACH_SCENE`), shared/external-owner, `bStatic`/`bTickIsDisabled`, or non-`AIComponent` detach paths refuse in `plan` with `NotPorted` before actor creation |
| CA2 | `plan` (line 286, `NOT_A_COPY`) | A `Components` entry is not one of this spawn's template-instanced copies | Native performs no copy guard (section 2.3); host shared-object protection reclassifies from `NotRead` to `NotPorted` |
| CA3 | `plan` (line 295, `LISTED_TWICE`) | Same component appears more than once in `Components` | Track first-visit explicitly in `plan` (section 2.4): for `AIComponent` subclasses (where Off sets `bAttached = true` and appends once to `AllComponents`), second visit clears `bSkipChildComponentUpdate = false` with no duplicate `AllComponents` append or `publish_attach`; for non-`AIComponent` classes (where base Off leaves `bAttached == false` under the empty-scene rule), refuse duplicate entries in `plan` with `NotPorted` before actor creation |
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
    `bNeedsReattach = true` via `BeginDeferredReattach()`. Per the landed sibling analysis
    ([NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md](NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md) section
    2.2, line 155):
    - **Ownerless (`Owner == None`):** performs a scoped deferred scene reattach (`REATTACH_SCENE`) whenever the
      component is attached (or does not recreate its proxy on transform updates) and holds a non-zero `Scene` — this
      is a deferred scene effect, not merely a reflected flag write.
    - **Owned (`Owner != None`):** whenever a live, non-template `Owner` has `bStatic` or `bTickIsDisabled`, triggers
      an immediate `Owner.ForceUpdateComponents(false)`.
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

**Host implementation guidance (reconciled with `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md:155`, planned in `component_attach::plan` before actor creation at `crates/ow-world/src/actors.rs:1193`):**

- **All unsupported pre-pass cases MUST refuse in `component_attach::plan` before `actors.rs:1194` instantiates the
  actor**, so no partial actor or component copies are left behind:
  - **Supported (noting `instancing::apply_plan` does NOT remap `source -> actor`):** `instancing::apply_plan`
    (`crates/ow-world/src/actors/instancing.rs:420`) remaps component references and inherited aliases, but its swap
    table has no `source -> actor` entry — so a template component with `Owner == source` keeps `Owner == source` on
    its copy unless explicitly remapped. Therefore:
    - An unattached `AIComponent` copy with `Owner == None` in `source.AllComponents` (which carries no render scene
      proxy and has no deferred `REATTACH_SCENE` effect) is supported directly when `source.bStatic == false` and
      `source.bTickIsDisabled == false`.
    - A template-instanced copy in `source.AllComponents` whose template has `Owner == source` (with
      `source.bStatic == false` and `source.bTickIsDisabled == false`) is supported **only if** the implementer
      explicitly remaps `copy.Owner` from `source` to `actor` before running the pre-pass (or, if `Owner` is not
      remapped, refuses `Owner == source` in `plan` with `NotPorted` so the pre-pass never operates on an un-remapped
      `source` owner).
    - In these supported cases, the pre-pass marks `bNeedsReattach = true` on each such copy before the `Components`
      loop runs; any copy also listed in `Components` then clears `bNeedsReattach` back to `false` on attach (or
      detaches and reattaches if `bAttached` was true; section 2.5).
  - **Unsupported (refuse in `plan` with `NotPorted`, never `NotRead`):**
    - `source.bStatic == true` with non-empty `AllComponents`;
    - any entry in `AllComponents` that is not one of this spawn's own template-instanced copies;
    - any entry with `Owner == None` that has a deferred scene effect (`REATTACH_SCENE`: any attached ownerless entry,
      or any ownerless non-`AIComponent` component when scene-proxy recreation is unmodeled — reconciling with
      `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md:157`);
    - any owned entry whose `Owner` is an external actor (not `source`), any `Owner == source` entry if `Owner` is not
      remapped to `actor`, or any entry whose `Owner` has `bStatic` or `bTickIsDisabled`;
    - any non-`AIComponent` entry requiring scene detach/reattach.
- **Preserving `AllComponents` membership and scene bookkeeping in `apply` (`crates/ow-world/src/actors/component_attach.rs:346`):**
  - `component_attach::apply` currently initializes an empty `Vec` and overwrites `actor.AllComponents` from scratch.
    When pre-existing `AllComponents` entries are supported, `apply` MUST start from `actor`'s existing `AllComponents`
    list (already remapped to this spawn's copies by `apply_plan`), removing an entry only on explicit detach and
    appending only on fresh attach, so pre-existing entries not detached are never silently dropped.
  - Likewise preserve scene attach-record bookkeeping (`publish_attach` called once per attached copy; never duplicating
    or dropping attach records on already-attached or pre-existing entries).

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

**Host implementation guidance (explicit first-visit tracking in `plan`, before actor creation at `actors.rs:1193`):**

- Base Off leaves generic non-`AIComponent` components with `bAttached == false` under the empty-scene rule
  (`component_attach.rs:356`), so the host **cannot** infer native second-visit state from `bAttached` alone:
  - **For `AIComponent` subclasses** (where Off models `bAttached = true` and `AllComponents` membership): track
    visited template components explicitly in `plan`. The first occurrence in `Components` runs the normal attach
    (setting `Owner`, `bAttached = true`, appending once to `AllComponents`, and publishing one attach record); every
    subsequent occurrence of that same component in the same spawn pass writes only `bSkipChildComponentUpdate = false`
    (zero duplicate `Owner`/`bAttached` writes, zero duplicate `AllComponents` entries, and zero duplicate
    `publish_attach` calls).
  - **For non-`AIComponent` classes** (where base Off leaves `bAttached == false` and does not model `Scene` or
    `IsValidComponent()`): refuse duplicate entries in `plan` with **`NotPorted`** before the actor is created, rather
    than guessing whether native `ConditionalAttach` took the attached no-op path or re-ran scene attachment.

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
| HR6 | `plan_cap` (line 304, `DAMAGE_NUMBERS`) | Independent region with non-null instigator and `bShowDamageNumbers` true | Implement exhaustive 12-class `Controller` dispatch (section 3.6): exact no-op on all 9 non-Willow controllers and unmastered `WillowMind`; `WillowPlayerController` (and mastered `WillowMind`) reclassifies to `NotPorted` until target eligibility and multi-match slot selection are established |

### 3.2 Complete `IHitRegionConsumer` dispatch and owner health lookup (closes HR1)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Behavioral contract for `IHitRegionConsumer` across all 9 cooked script packages:

- **Inputs:** the damaged victim actor (`Owner`), its `MyHitRegionHelper` object, its `HitRegionHealthScaleAttribute`,
  and its behavior-consumer state (`ReplicatedBehaviorConsumerState` on pawns and vehicles, or `ConsumerHandle` on
  interactive objects), together with the damage summary, instigator, damage type/definition, hit region, hit location,
  and hit momentum.
- **Observable results:**
  - **Consumer families (3 native families):** `WillowGame.WillowPawn` (5 native dispatch tables),
    `WillowGame.WillowVehicle` (5 native dispatch tables), and `WillowGame.WillowInteractiveObject` (13 native dispatch
    tables) are the only classes in the cooked packages implementing `WillowGame.IHitRegionConsumer`. On every class in
    these three families, an absent `MyHitRegionHelper` is an exact write-free no-op; when `MyHitRegionHelper` is
    present, hit-region damage tracking routes through `MyHitRegionHelper` using the consumer's
    `HitRegionHealthScaleAttribute` and its behavior-consumer state (`ReplicatedBehaviorConsumerState` for pawns and
    vehicles, `ConsumerHandle` for interactive objects).
  - **Non-consumers (all other actor classes):** do not implement `WillowGame.IHitRegionConsumer`; stage 13 does
    nothing (`FinalDamage` unchanged, zero reads/writes on hit-region state).
  - **Owner health lookup (`HitRegionHelper.GetHealthValuesForOwner`):** resolves the previously "by fit" health pair
    in `NATIVE_LINKS_3_4_TAIL.md`: for any `Engine.Pawn` subclass (which covers both `WillowPawn` and `WillowVehicle`,
    since `Vehicle` extends `Pawn`), reads the pawn's max health and current health; otherwise, when `Owner` is
    non-null and `Owner.bIsWillowInteractiveObject` is true (casting to `WillowInteractiveObject`), reads the
    interactive object's max health and current health.
- **Side effects and observable ordering constraints:** non-consumers and consumers with `MyHitRegionHelper == None`
  perform zero heap writes, zero loads, and zero random draws.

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

**Host implementation guidance (write-free, load-free preflight in `plan_cap` + dry-run in `hit_region_cap::check_commit` before `damage.rs:859` commits any stage):**

- **Pass `DamageType` class into stage-13 preflight (`crates/ow-combat/src/damage.rs:829`):** extend
  `hit_region_cap::plan_cap` to accept `DamageType` (the damage-type class already available in `AdjustDamage`'s
  `source`, distinct from `DamageTypeDefinition`), which is required by both `SeqEvent_TakeHitRegionDamage`
  `IsValidDamageType` filtering here and `DamageTriggers` `DamageSourceTrigger` (`IsA`) filtering in section 3.4.
- **Evaluation order (MUST run AFTER `AllowedDamageTypes` and health-cap reduction):** move the `GeneratedEvents` /
  `SeqEvent_TakeHitRegionDamage` planning in `hit_region_cap::plan_cap` (`crates/ow-combat/src/hit_region_cap.rs:176`)
  **after** the region's `AllowedDamageTypes` check and health-cap calculation (matching `NATIVE_LINKS_3_4_TAIL.md:118`).
  Evaluate the 6 filter gates against the post-cap, allowed `FinalDamage` (`D` truncated toward zero to `i32` and cast
  back to `f32`) so blocked or zeroed damage is never accumulated into `CurrentDamage`.
- **Residency and decode-skip taint checks (write-free, load-free):** for every `SeqEvent_TakeHitRegionDamage` entry
  (and any referenced filter/instigator object read during gating), verify residency without loading (note shared
  helper `links34_tail::resident` at `crates/ow-combat/src/links34_tail.rs:67` currently returns `NotRead`; either
  reclassify residency to `NotPorted` or document that `links34_tail::resident` remains outside the 6 explicit sites),
  and check `DefStore::is_skipped_or_inherited` (`crates/ow-defs/src/store.rs:2216`) on every read property
  (`GeneratedEvents`, `bEnabled`, `MinDamageAmount`, `DamageTypes`, `IgnoreDamageTypes`, `DamageTypeDefinitions`,
  `IgnoreDamageTypeDefinitions`, `DamageHitRegion`, `bPlayerOnly`, `UsePercentOfMaxHealthLimit`, `DamageThreshold`,
  `CurrentDamage`), refusing write-free with `NotRead` if any slot was skipped during decode.
- **Cumulative event tracking, outcome planning, and missing-`WorldInfo` branch:**
  - Maintain a per-event planned accumulator map (`ObjRef -> f32`, initialized from `event.CurrentDamage`) across the
    `GeneratedEvents` walk so repeated references to the **same** `SeqEvent_TakeHitRegionDamage` object accumulate
    cumulatively in preflight (two visits that individually stay sub-threshold but cumulatively satisfy
    `cumulative >= target - 0.001` with `WorldInfo` present MUST refuse with `NotPorted` rather than each appearing
    sub-threshold).
  - If any of the 6 filter gates rejects the event, skip it with zero writes and no refusal.
  - If all 6 gates pass and `cumulative < target - 0.001`: record the updated cumulative `CurrentDamage` for that event
    in `CapPlan` (or stop with `NotPorted` if `hit_region_cap` declines to mutate Kismet event objects).
  - If all 6 gates pass and `cumulative >= target - 0.001`:
    - **When `WorldInfo` is absent:** native updates `event.CurrentDamage` without calling `CheckActivate`; record that
      updated cumulative `CurrentDamage` write in `CapPlan` (or stop with `NotPorted` if Kismet event writes are not
      enabled).
    - **When `WorldInfo` is present:** stop in `plan_cap` with **`NotPorted`** (Kismet `SequenceEvent.CheckActivate`
      graph execution not ported), never `NotRead`.
- **Dry-run every planned write before commit:** validate every planned write (including any planned Kismet
  `CurrentDamage` update, `ReplicatedGoreEffect` / `bNetDirty` write, and `HitRegionDamageList` write) inside
  `hit_region_cap::check_commit` (`crates/ow-combat/src/damage.rs:883`) before `AdjustDamage` commits any stage or
  draws RNG, so no failure can happen mid-commit.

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
    - Invokes `IHitRegionConsumer.PlayDamageReaction`:
      - on `WillowVehicle`: exact no-op;
      - on `WillowPawn`: plays `DamageSpecialMove` at rate `1.0` via `SpecialMoveComponent` when non-null; when dying
        (`dies == true`), can also update `CurrentDeathAnimation` and `bShouldRagdollAfterDeathAnim` from `MyDeathDef`
        (the pawn death-animation fallback); only when non-dying (or without a death-animation fallback) AND
        `DamageSpecialMove == None` is it a pure no-op;
      - on `WillowInteractiveObject`: invokes its interactive-object effect hook **even when `DamageSpecialMove` is
        null**, and also plays `DamageSpecialMove` when non-null.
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

**Host implementation guidance (explicit reaction boundary — safe commits vs preflight `NotPorted`):**

- Implement the exact `DamageTriggers` filter (and the `bOnlyTriggeredOnOwnerDeath` interaction with
  `bDamageThreshold`) directly in `plan_cap` (checking `DefStore::is_skipped_or_inherited` on read properties ->
  `NotRead` if decode-skipped) so non-matching reactions skip cleanly with zero writes.
- When a reaction **does** fire, classify by which side effects can actually run — **do NOT treat `DamageSpecialMove ==
  None` as a blanket no-op across all consumers**:
  - **Proven safe to commit directly (all writes planned in `CapPlan` and dry-run in `check_commit` before
    `damage.rs:859` commits):**
    1. `reaction.bCensored == false` (so `ShouldCensorContent()` cannot suppress behavior/`PlayDamageReaction`; if
       `bCensored == true` and censorship state is unmodeled, refuse in `plan_cap` with `NotPorted`);
    2. `HitRegion.BehaviorProviderDefinition` is null or has empty `BehaviorSequences` (no behavior event runs); AND
    3. `PlayDamageReaction` is proven no-op for this consumer:
       - `WillowVehicle`: always an exact no-op **regardless of `reaction.DamageSpecialMove`** (consumer precedence
         applies first); OR
       - `WillowPawn`: `reaction.DamageSpecialMove == None` AND `!dies` (no death-animation fallback from `MyDeathDef`).
    - Under those conditions, the only remaining observable effects are `ReplicateDamageEffect` (`ReplicatedGoreEffect`
      + `bNetDirty` on authority `WillowPawn`; no-op on `WillowVehicle` and non-authority `WillowPawn`) and
      `LastPctHealthForRunDamageTriggeredBehaviors[i] = after`.
  - **MUST refuse in `plan_cap` with `NotPorted` (never `NotRead`):**
    - `reaction.bCensored == true` (when `ShouldCensorContent()` is not modeled);
    - non-empty `HitRegion.BehaviorProviderDefinition.BehaviorSequences` (behavior event dispatch not ported);
    - non-null `reaction.DamageSpecialMove` on `WillowPawn` or `WillowInteractiveObject` (`WillowVehicle` is exempt
      because `WillowVehicle.PlayDamageReaction` is an exact no-op regardless of `DamageSpecialMove`);
    - any uncensored firing reaction on `WillowInteractiveObject` (interactive-object effect hook runs even when
      `DamageSpecialMove` is null);
    - any uncensored firing reaction on a dying `WillowPawn` (`dies == true`, where the `CurrentDeathAnimation` /
      `MyDeathDef` death-animation fallback applies).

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
    - Records HUD damage-number events in a fixed **6-slot** replicated ring buffer (`RecentDamageEvents`, indexed by
      `CurrentPlayerRecentDamageEventIndex`) using a **`0.2`-second** coalescing window (`WorldInfo.TimeSeconds`),
      substituting `Owner.Location` when `HitLocation` is the zero vector and suppressing writes entirely if target
      display eligibility on `Owner` fails (with `Flags == 0`, resist-feedback cooldown entries do not apply).
    - **Observable coalesce outcome:** when an active (`bDirty`) entry for the same `Owner` and `DamageTypeDefinition`
      falls within `0.2` seconds of `WorldInfo.TimeSeconds`, the new damage is summed into that existing slot and
      replication is marked dirty without advancing the ring index.
    - **Observable insert outcome:** when no active slot coalesces and the current ring slot is free (`!bDirty`), that
      slot records the new damage event (timestamped at `WorldInfo.TimeSeconds` and marked dirty), replication is
      marked dirty, and the ring index advances modulo **6**.
    - **Observable drop outcome:** when no slot coalesces and the current ring slot is already dirty, the event is
      dropped with a diagnostic log and no buffer slot or ring index changes.
- **Side effects and observable ordering constraints:**
  - Notification runs while `FinalDamage` still holds its positive independent-region value, before `AddDamageToHitRegion`
    zeroes `FinalDamage`. Coalescing takes precedence over ring-buffer insertion.
  - **Open details (preventing direct write port today):** `Owner` target/display eligibility rules and tie-breaking
    when multiple slots could match a coalesce query are not yet fully specified here.

**Host implementation guidance:**

- For any instigator outside `WillowPlayerController` (including `WillowPendingLevelPlayerController`) and `WillowMind`
  — or for a `WillowMind` whose `MyWillowPawn` is null, not a `WillowAIPawn`, or has `PlayerMaster == None` — this step
  is an **exact write-free no-op**.
- For a `WillowPlayerController` (or a `WillowMind` forwarding to a non-null `PlayerMaster`), stop in `plan_cap` with
  **`NotPorted`** (HUD damage-number replication write path withheld until target eligibility and multi-match
  slot-selection rules are established), never `NotRead`.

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
  - Lines 292, 299 (`LISTED_TWICE`): now succeeds for `AIComponent` duplicates (zero duplicate writes, single
    `AllComponents` entry, single `publish_attach`) and refuses non-`AIComponent` duplicates in `plan` with `NotPorted`.
- **`crates/ow-combat/src/hit_region_cap_tests.rs`:**
  - Line 132 is the shared `not_read` assertion helper; line 183 (`DAMAGE_NUMBERS`) uses an `Engine.Actor` instigator
    fixture, which is neither `WillowPlayerController` nor `WillowMind` and therefore becomes a write-free no-op under
    the 12-class rule (add a `WillowPlayerController` and mastered `WillowMind` fixture to test the `NotPorted`
    refusal).
  - Lines 206, 215, 244 (`BEHAVIORS`): `DamageTriggers` non-match now succeeds; non-null `RegionDeathBehaviors`,
    `OnRegionDeath` sequences, non-null `DamageSpecialMove`, unmodeled `bCensored` reactions, `WillowInteractiveObject`
    uncensored reactions, and dying `WillowPawn` death-animation fallback reactions reclassify to `NotPorted`.
  - Line 254 (`KISMET`): filtered-out `SeqEvent_TakeHitRegionDamage` (evaluated after `AllowedDamageTypes` and cap) now
    succeeds; threshold-met Kismet activation with `WorldInfo` present reclassifies to `NotPorted` (and add a
    missing-`WorldInfo` accumulation case plus decode-skip `NotRead` tests).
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
