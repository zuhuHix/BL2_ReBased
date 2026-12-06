## 2026-12-05: Clean-room analysis of remaining NotRead stops in ow-world component_attach and ow-combat hit_region_cap

AI-assisted (Antigravity). Lane `ANALYST-COMPONENT-ATTACH-AND-HIT-REGION-CAP-GAPS` (docs only, clean room,
`docs/LANE_BRIEF.md`).

## Context

`crates/ow-world/src/actors/component_attach.rs` (six explicit `NotRead` sites) and
`crates/ow-combat/src/hit_region_cap.rs` (six explicit `NotRead` sites) together hold 12 explicit `NotRead` stops from
earlier partial bindings (`docs/verification/NATIVE_SPAWN_COMPONENT_ATTACH.md`, decision `2026-11-19-215`;
`docs/verification/NATIVE_LINKS_3_4_TAIL.md` section 4, decision `2026-11-26-69`). This decision records the
clean-room binary and package analysis that closes those six explicit sites per module so follow-up implementer lanes
can replace each with either the native rule or a `NotPorted` boundary error (shared helper `links34_tail::resident` at
`crates/ow-combat/src/links34_tail.rs:67` and decode-skip guards via `DefStore::is_skipped_or_inherited` can still
return `NotRead`).

## Decision

Record the complete behavior specifications and host-boundary reclassifications in
`docs/verification/NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` (with cross-pointers in
`docs/verification/NATIVE_SPAWN_COMPONENT_ATTACH.md`, `docs/verification/NATIVE_LINKS_3_4_TAIL.md`,
`docs/verification/NATIVE_INDEX.md`, and `docs/verification/GATES.md`):

1. **`crates/ow-world/src/actors/component_attach.rs` (six explicit `NotRead` sites closed):**
   - **`AllComponents` pre-pass (`PRE_PASS`):** `ForceUpdateComponents(false, false)` runs `MarkComponentsAsDirty(false)`
     when the engine's active gameplay-mode flag is set: snapshots `AllComponents` and, for non-`bStatic` actors, calls
     `BeginDeferredReattach()` (setting `bNeedsReattach = true`; ownerless entries that are attached or do not recreate
     their proxy on transform updates perform scoped `REATTACH_SCENE` per
     `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md:157`, and owned entries whose live non-template `Owner` has
     `bStatic` or `bTickIsDisabled` run immediate `ForceUpdateComponents(false)`); for `bStatic` actors, detaches
     attached entries and clears `Scene`/`Owner`. Because `instancing::apply_plan` (`instancing.rs:420`) does not remap
     `source -> actor`, `Owner == source` copies require explicit `Owner` remapping (or refusal in `plan` with
     `NotPorted`); all unsupported pre-pass cases refuse in `plan` with `NotPorted` before actor creation
     (`actors.rs:1193`), and `apply` preserves pre-existing `AllComponents` membership and scene attach records.
   - **Non-copy `Components` entry (`NOT_A_COPY`):** `UpdateComponentsInternal(false)` checks no copy guard and attaches
     every non-null entry; protecting shared uncloned components is a host instancing boundary (`NotPorted`).
   - **Duplicate `Components` entry (`LISTED_TWICE`):** Tracked explicitly in `plan` (since base Off leaves generic
     non-`AIComponent` components with `bAttached == false`): for `AIComponent` subclasses, subsequent occurrences
     clear only `bSkipChildComponentUpdate = false` with zero duplicate `AllComponents` or `publish_attach` entries;
     duplicate non-`AIComponent` entries refuse in `plan` with `NotPorted` before actor creation.
   - **Unloaded / short-slot component:** Reclassified to `NotPorted` (host residency boundary).
   - **Already-attached component (`ATTACHED`):** `ConditionalAttach` detaches and re-attaches when `bNeedsReattach` is
     true, clears `bNeedsUpdateTransform` and calls `UpdateTransform` when only `bNeedsUpdateTransform` is true, and
     does nothing when both flags are clear (clearing `bSkipChildComponentUpdate = false` at exit).
   - **Other `AIComponent` subclasses (`OTHER_AI_CLASS`):** All 5 `AIComponent` classes in the cooked packages
     (`AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`,
     `WillowAIEncounterComponent`) share identical native attach, detach, transform, and validity virtuals.
2. **`crates/ow-combat/src/hit_region_cap.rs` (six explicit `NotRead` sites closed):**
   - **Hit-region consumers (`CONSUMER`):** Exactly 3 class families implement `IHitRegionConsumer` (`WillowPawn`,
     `WillowVehicle`, `WillowInteractiveObject`), all forwarding `MyHitRegionHelper` and `HitRegionHealthScaleAttribute`
     identically to `HitRegionHelper.AddDamageToHitRegion`; `GetHealthValuesForOwner` reads `Pawn` health for pawns and
     vehicles and `WillowInteractiveObject` health when `bIsWillowInteractiveObject` is set; all other classes are
     non-consumers (exact no-op).
   - **Kismet (`KISMET`):** `hit_region_cap::plan_cap` accepts `DamageType` (from `AdjustDamage`'s `source` at
     `damage.rs:829`, distinct from `DamageTypeDefinition`), evaluates `SeqEvent_TakeHitRegionDamage.HandleDamage`
     **after** `AllowedDamageTypes` and health-cap rules, checks 6 write-free early-exit gates (`Owner`, `bEnabled`,
     `MinDamageAmount`, `IsValidDamageType`, `IsValidDamageTypeDefinition`, `bPlayerOnly`), tracks cumulative planned
     `CurrentDamage` per event `ObjRef` across repeated `GeneratedEvents` references (including accumulation without
     activation when `WorldInfo` is absent), and triggers `CheckActivate` (`NotPorted`) when `WorldInfo` is present
     and cumulative `CurrentDamage >= target - 0.001`; all planned writes dry-run in `hit_region_cap::check_commit`
     before `damage.rs:859` commits, and decode-skipped slots refuse with `NotRead` via
     `DefStore::is_skipped_or_inherited`.
   - **Damage reactions (`BEHAVIORS`):** `DamageTriggers` (`GoreTriggerData`) filters by `HealthPctDamageThreshold`,
     `DamageTypeTrigger`, and `DamageSourceTrigger` (`IsA`); firing reactions check `ShouldCensorContent()` and
     `bCensored`, raise the reaction's behavior event, invoke `PlayDamageReaction` (exact no-op on `WillowVehicle`
     regardless of `DamageSpecialMove`, and no-op on non-dying `WillowPawn` with null `DamageSpecialMove`;
     `WillowInteractiveObject` still runs its effect hook when `DamageSpecialMove` is null, and dying `WillowPawn` runs
     the `MyDeathDef` death-animation fallback), invoke `ReplicateDamageEffect` (authority
     `WillowPawn.ReplicatedGoreEffect` + `bNetDirty`, no-op on `WillowVehicle` and `WillowInteractiveObject`), and
     update `LastPctHealthForRunDamageTriggeredBehaviors[i]`. Unported behavior sequences, non-null `DamageSpecialMove`
     on `WillowPawn` or `WillowInteractiveObject` (`WillowVehicle` is exempt), `WillowInteractiveObject` effect hook,
     dying `WillowPawn` death-animation fallback, and unmodeled `bCensored` censorship suppression all refuse in
     `plan_cap` with `NotPorted`.
   - **Region death (`RegionDeathBehaviors`, `OnRegionDeath`):** `RunBehaviors` skips null entries before setting
     `bHasGored = true`, then `OnRegionDeath` raises `"OnRegionDeath"` with the censorship flag and 3 arguments.
     Unported behavior dispatch reclassifies to `NotPorted`.
   - **Independent-region damage numbers (`DAMAGE_NUMBERS`):** Exhaustive across all 12 `Controller` subclasses: exact
     no-op on all 9 non-Willow controllers; `WillowMind` forwards via `MyWillowPawn.PlayerMaster` (else no-op);
     `WillowPlayerController` (and `WillowPendingLevelPlayerController`, or mastered `WillowMind`) reclassifies to
     `NotPorted` until target eligibility and multi-match slot-selection rules for the 6-slot `0.2` s
     `RecentDamageEvents` ring buffer are established.

## Verification status

- **UNVERIFIED in the running game:** Every native behavior rule above is derived from local package and binary
  inspection; no bl-sdk live session was run.
- **Clean-room and docs-only:** No production code was edited; raw analysis output remains under ignored
  `local/analysis/comp_hit_gaps/`.
