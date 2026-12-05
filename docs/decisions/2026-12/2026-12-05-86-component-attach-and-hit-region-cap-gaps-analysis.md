## 2026-12-05: Clean-room analysis of remaining NotRead stops in ow-world component_attach and ow-combat hit_region_cap

AI-assisted (Antigravity). Lane `ANALYST-COMPONENT-ATTACH-AND-HIT-REGION-CAP-GAPS` (docs only, clean room,
`docs/LANE_BRIEF.md`).

## Context

`crates/ow-world/src/actors/component_attach.rs` (6 `NotRead` sites) and `crates/ow-combat/src/hit_region_cap.rs`
(6 `NotRead` sites) together hold 12 remaining `NotRead` stops from earlier partial bindings
(`docs/verification/NATIVE_SPAWN_COMPONENT_ATTACH.md`, decision `2026-11-19-215`;
`docs/verification/NATIVE_LINKS_3_4_TAIL.md` section 4, decision `2026-11-26-69`). This decision records the
clean-room binary and package analysis that closes all 12 `NotRead` stops so follow-up implementer lanes can replace
every remaining `NotRead` in both files with either the exact native rule or a `NotPorted` boundary error.

## Decision

Record the complete behavior specifications and host-boundary reclassifications in
`docs/verification/NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` (with cross-pointers in
`docs/verification/NATIVE_SPAWN_COMPONENT_ATTACH.md`, `docs/verification/NATIVE_LINKS_3_4_TAIL.md`,
`docs/verification/NATIVE_INDEX.md`, and `docs/verification/GATES.md`):

1. **`crates/ow-world/src/actors/component_attach.rs` (6 of 6 `NotRead` sites closed):**
   - **`AllComponents` pre-pass (`PRE_PASS`):** `ForceUpdateComponents(false, false)` runs `MarkComponentsAsDirty(false)`
     when the engine's active gameplay-mode flag is set: snapshots `AllComponents` and, for non-`bStatic` actors, calls
     `BeginDeferredReattach()` (setting `bNeedsReattach = true`, with immediate `UpdateComponentsInternal(false)` only
     if `Owner` has `bStatic` or `bTickIsDisabled`); for `bStatic` actors, detaches attached entries and clears
     `Scene`/`Owner`.
   - **Non-copy `Components` entry (`NOT_A_COPY`):** `UpdateComponentsInternal(false)` checks no copy guard and attaches
     every non-null entry; protecting shared uncloned components is a host instancing boundary (`NotPorted`).
   - **Duplicate `Components` entry (`LISTED_TWICE`):** Second visit enters `ConditionalAttach` with `bAttached == true`
     and both dirty bits clear, yielding an exact reflected no-op (no duplicate append to `AllComponents`).
   - **Unloaded / short-slot component:** Reclassified to `NotPorted` (host residency boundary).
   - **Already-attached component (`ATTACHED`):** `ConditionalAttach` detaches and re-attaches when `bNeedsReattach` is
     true, clears `bNeedsUpdateTransform` and calls `UpdateTransform` when only `bNeedsUpdateTransform` is true, and
     does nothing when both flags are clear (clearing `bSkipChildComponentUpdate = false` at exit).
   - **Other `AIComponent` subclasses (`OTHER_AI_CLASS`):** All 5 `AIComponent` classes in the cooked packages
     (`AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`,
     `WillowAIEncounterComponent`) share identical native attach, detach, transform, and validity virtuals.
2. **`crates/ow-combat/src/hit_region_cap.rs` (6 of 6 `NotRead` sites closed):**
   - **Hit-region consumers (`CONSUMER`):** Exactly 3 class families implement `IHitRegionConsumer` (`WillowPawn`,
     `WillowVehicle`, `WillowInteractiveObject`), all forwarding `MyHitRegionHelper` and `HitRegionHealthScaleAttribute`
     identically to `HitRegionHelper.AddDamageToHitRegion`; `GetHealthValuesForOwner` reads `Pawn` health for pawns and
     vehicles and `WillowInteractiveObject` health when `bIsWillowInteractiveObject` is set; all other classes are
     non-consumers (exact no-op).
   - **Kismet (`KISMET`):** `SeqEvent_TakeHitRegionDamage.HandleDamage` checks 6 write-free early-exit gates (`Owner`,
     `bEnabled`, `MinDamageAmount`, `IsValidDamageType`, `IsValidDamageTypeDefinition`, `bPlayerOnly`), accumulates
     `CurrentDamage`, and triggers `CheckActivate` (`NotPorted` if Kismet graph execution is not ported) only when
     `CurrentDamage >= target - 0.001`.
   - **Damage reactions (`BEHAVIORS`):** `DamageTriggers` (`GoreTriggerData`) filters by `HealthPctDamageThreshold`,
     `DamageTypeTrigger`, and `DamageSourceTrigger` (`IsA`); firing reactions check `ShouldCensorContent()` and
     `bCensored`, raise the reaction's behavior event, invoke `PlayDamageReaction` (`DamageSpecialMove`, no-op on
     `WillowVehicle` or when null), invoke `ReplicateDamageEffect` (authority `WillowPawn.ReplicatedGoreEffect` +
     `bNetDirty`, no-op on `WillowVehicle` and `WillowInteractiveObject`), and update
     `LastPctHealthForRunDamageTriggeredBehaviors[i]`. Unported behavior/special-move execution reclassifies to
     `NotPorted`.
   - **Region death (`RegionDeathBehaviors`, `OnRegionDeath`):** `RunBehaviors` skips null entries before setting
     `bHasGored = true`, then `OnRegionDeath` raises `"OnRegionDeath"` with the censorship flag and 3 arguments.
     Unported behavior dispatch reclassifies to `NotPorted`.
   - **Independent-region damage numbers (`DAMAGE_NUMBERS`):** Exhaustive across all 12 `Controller` subclasses: exact
     no-op on all 9 non-Willow controllers; `WillowMind` forwards via `MyWillowPawn.PlayerMaster` (else no-op);
     `WillowPlayerController` (and `WillowPendingLevelPlayerController`) coalesces or inserts into the 6-slot
     `RecentDamageEvents` ring buffer (`CurrentPlayerRecentDamageEventIndex`, `bNetDirty`), implemented or reclassified
     to `NotPorted`.

## Verification status

- **UNVERIFIED in the running game:** Every native behavior rule above is derived from local package and binary
  inspection; no bl-sdk live session was run.
- **Clean-room and docs-only:** No production code was edited; raw analysis output remains under ignored
  `local/analysis/comp_hit_gaps/`.
