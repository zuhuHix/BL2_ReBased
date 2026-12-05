## 2026-12-05: Record Actor.Destroy engine notification, GearboxMind destroy tail, and EndTouch

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-ACTOR-DESTROY-ENGINE-NOTIFICATION`, analyst only. Docs only:
no code, no dependency, and no bounds check changed.

- **Why:** Link 3 (`kill_enemy`) reached `WillowMind.Destroy()` and stopped on `NOTIFICATION_NOT_READ`
  (`"the actor step's engine notification at destroy"`) in `crates/ow-world/src/actors.rs`, with `LOOKUPS_NOT_READ`
  and `RULE_ENGINE_NOT_READ` immediately behind it. Reading the full `PostScriptDestroyed` chain across all L3/L5
  actor classes plus `AActor::EndTouch` and `SetBase(None)` in `UWorld::DestroyActor` lets the follow-up
  implementation lane unblock `Actor.Destroy` for links 3 and 5 in one pass.
- **What:**
  - the new note `docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md`;
  - "Read since (2026-12-05)" updates in `docs/verification/NATIVE_ACTOR_DESTROY_CONTROLLER.md` (§2 step 4, §5.2,
    and Open Questions 1, 2, and 6);
  - one updated row and three new rows in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings under `tools/ue_lock.ps1` against `Borderlands2.exe`
  (`UWorld::DestroyActor`, `AActor::PostScriptDestroyed`, `AController::PostScriptDestroyed`,
  `APlayerController::PostScriptDestroyed`, `APawn::PostScriptDestroyed`, `AGearboxMind::PostScriptDestroyed`,
  `AWillowMind::PostScriptDestroyed`, `WillowGlobals` / `GearboxGlobals` / `GearboxEngineGlobals`
  `NotifyActorDestroyed`, `WillowEffectCoordinator::PopAllEffects`, `PopulationMaster` and `WillowPopulationMaster`
  actor-destroyed tracking, `GFxMovieManager::UnregisterTarget`, `TargetableList::UnRegisterTargetable`,
  `RuleEngine` teardown, `AActor::EndTouch`, and class dispatch verification for `WillowWeapon`, `WillowInventory`,
  `WillowPickup`, `WillowProjectile`, `WillowAIPawn`, `InteractionProxy`, `PawnInteractionProxy`, and
  `ResourcePoolManager`), `tools/ghidra/class_layout.py`, and cooked package interface census (`Engine.upk`,
  `GearboxFramework.upk`, `WillowGame.upk`). Raw output stays under ignored `local/analysis/destroy_notif/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **Actor step's engine notification (`NOTIFICATION_NOT_READ`):** `AActor::PostScriptDestroyed` fetches
    `GearboxEngineGlobals` (`WillowGlobals`) and invokes `NotifyActorDestroyed(Actor)` across four nullable
    managers: (1) `WillowGlobals.TheEffectsCoordinator` (`PopAllEffects` over `Processes`), (2)
    `GearboxGlobals.ThePopulationMaster` (`VehicleSpawnStationSlots` on `WillowPopulationMaster` and
    `OpportunityList` on `PopulationMaster`), (3) `GearboxGlobals.TheGFxManager` (`UnregisterTarget` over
    `MoviePools`, gated on `GearboxFramework.IGFxActorMovie`, declared only on `WillowInteractiveObject` and
    `WillowPlayerPawn`), and (4) `GearboxEngineGlobals.TheTargetableList` (`UnRegisterTargetable` over
    `FullTargetableList` and `TargetableAllegianceMap`, gated on `Engine.ITargetable`, declared on `Pawn` subclasses,
    `WillowInteractiveObject`, and `WillowProjectile`, and **not** on `WillowMind` / `Controller` / `WillowWeapon` /
    `WillowInventory` / `WillowPickup` / `InteractionProxy` / `ResourcePoolManager`). When the globals object is
    absent or each manager is `None` or empty (for `TheTargetableList`, requiring both an empty `FullTargetableList`
    and no allegiance entry in `TargetableAllegianceMap`) or the interface does not match, the entire notification is
    an **exact no-op** with zero writes, resolving Open Question 6 uniformly across all actors;
  - **`GearboxMind`'s two engine lookups (`LOOKUPS_NOT_READ`):** `AGearboxMind::PostScriptDestroyed` calls
    `GetGearboxEngineGlobals()` and reads `GearboxGlobals.TheAIFactory`, then discards the returned pointer with zero
    calls or writes — exact dead-code no-op;
  - **`RuleEngine` teardown (`RULE_ENGINE_NOT_READ`):** stops and clears `RunningRules`, releases `CurRuleSet` and
    `RuleSetStack` to `TheAIFactory` when non-`None`, clears `RuleSetStack`, and clears `MyRuleEngine` to `None`; exact
    parity when `RunningRules` contains no non-`None` entries (empty or all `None`) and either `TheAIFactory` is `None`
    or both `CurRuleSet` is `None` and `RuleSetStack` is empty, else typed `NotRead`;
  - **L3/L5 class coverage:** `WillowWeapon`, `WillowInventory`, `WillowPickup`, `WillowProjectile`,
    `InteractionProxy`, `PawnInteractionProxy`, and `ResourcePoolManager` inherit `Actor`'s post-script destroy
    unchanged; `WillowPawn`, `WillowAIPawn`, and `WillowPlayerPawn` inherit `Pawn`'s unchanged;
  - **Remaining `destroy_preflight` guards:** reciprocal `Touching` pairs run `AActor::EndTouch` with self notification
    suppressed (skipping the destroyed actor's own `UnTouch`, removing the neighbor from the destroyed actor's
    `Touching` list, checking `Engine.SeqEvent_Touch` in both actors' `GeneratedEvents`, dispatching probe-aware
    `UnTouch` to the neighbor, and removing the destroyed actor from the neighbor's `Touching` list); `Base`/`Attached`
    delegate to `SetBase(None)` for `set_base.rs`'s `READ_CLASSES` first-native-class allowlist; re-entrant destroy
    stays typed `NotRead`; two-phase preflight and point-of-use live re-checks preserve `after_partial_writes` after
    `bPendingDelete` and at `Dying.BeginState`.
- **Approved Hub Ruling (`2026-12-05-07`, extending `2026-12-04-05`, `ParityMode::Off` only, gated by explicit
  `HeadlessPresentation` setting, logged as harness inputs, `ParityMode::Reference` unchanged, UNVERIFIED):**
  - **No stand-in is needed for current L3/L5 headless worlds** where the four `WillowGlobals` managers are
    absent/empty.
  - **R1 (approved):** if a future headless world populates `TheEffectsCoordinator.Processes` or
    `TheGFxManager.MoviePools` (on an `IGFxActorMovie` actor), `Actor.Destroy` skips those two pure visual/UI manager
    cleanups and emits a headless presentation diagnostic log **only when the skip executes at `PostScriptDestroyed`**
    (never during preflight) when `HeadlessPresentation` is enabled; when `HeadlessPresentation` is disabled,
    `destroy_preflight` refuses write-free with typed `NotPorted` (marked `after_partial_writes` at `Dying.BeginState`),
    and a live re-check after `Destroyed()` finding a newly active presentation manager refuses with typed `NotPorted`
    marked `after_partial_writes`. `ThePopulationMaster` and `TheTargetableList` (whenever `FullTargetableList` is
    non-empty or `TargetableAllegianceMap` holds an entry on an `ITargetable` actor) remain typed `NotRead` regardless
    of `HeadlessPresentation`.
- **Review r1 (#880):** Updated `EndTouch` to preflight both actors' `GeneratedEvents`, preserve the existing
  destroyed-event guard, use probe-aware `ow_vm::states::send_world_event`, and add self-side `SeqEvent_Touch`,
  suppressed-probe, and one-sided-touch fixtures; applied settled Ruling R1 across §6 and
  `NATIVE_ACTOR_DESTROY_CONTROLLER.md` §5.2 (keeping current Rust refusals clearly distinguished); required both empty
  `FullTargetableList` and empty `TargetableAllegianceMap` for `TheTargetableList` no-op with a map-only `NotRead`
  fixture; specified load-free preflight vs post-`Destroyed()` point-of-use re-checks, `after_partial_writes`
  boundaries, R1 execution-only log timing, and `Dying.BeginState` error marking; aligned §4.2 with `set_base.rs:52`'s
  `READ_CLASSES` allowlist and destroy-level unbase fixtures; rewrote §4.1 untouch behavior in plain behavioral prose
  and cleaned decision/index shorthand; fixed layer count ("four"), `RunningRules` all-`None` alignment, and `GATES.md`
  evidence-vs-runtime wording.
- **Review r2 (#880):** Required every non-`None` candidate in `Touching` to be resident before reading its `Touching`
  in both preflight and live phases (`NotRead`, preserving `after_partial_writes` at point of use) while keeping
  `GeneratedEvents` checks limited to reciprocal pairs; limited R1's "write-free refusal" to preflight and specified
  `NotPorted` with `after_partial_writes` on post-`Destroyed()` live re-check failures; labeled the existing §5.2
  refusal and generic-path omission in `NATIVE_ACTOR_DESTROY_CONTROLLER.md` as current Rust behavior pointing to the
  settled uniform Off contract and execution-only R1 logging; specified a resident, non-`bWorldGeometry` base in the
  receiver-unbase fixture (`set_base.rs:410`).
