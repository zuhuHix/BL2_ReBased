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
    absent or each manager is `None`/empty (or the interface does not match), the entire notification is an **exact
    no-op** with zero writes, resolving Open Question 6 uniformly across all actors;
  - **`GearboxMind`'s two engine lookups (`LOOKUPS_NOT_READ`):** `AGearboxMind::PostScriptDestroyed` calls
    `GetGearboxEngineGlobals()` and reads `GearboxGlobals.TheAIFactory`, then discards the returned pointer with zero
    calls or writes — exact dead-code no-op;
  - **`RuleEngine` teardown (`RULE_ENGINE_NOT_READ`):** stops/clears `RunningRules`, releases `CurRuleSet` and
    `RuleSetStack` to `TheAIFactory` when non-None, clears `RuleSetStack`, and writes `MyRuleEngine = None`; exact
    parity when `RunningRules` is empty and (`TheAIFactory == None` or `CurRuleSet == None` & `RuleSetStack` empty),
    else typed `NotRead`;
  - **L3/L5 class coverage:** `WillowWeapon`, `WillowInventory`, `WillowPickup`, `WillowProjectile`,
    `InteractionProxy`, `PawnInteractionProxy`, and `ResourcePoolManager` inherit `Actor`'s post-script destroy
    unchanged; `WillowPawn`, `WillowAIPawn`, and `WillowPlayerPawn` inherit `Pawn`'s unchanged;
  - **Remaining `destroy_preflight` guards:** `Touching` runs `AActor::EndTouch(Other, bNoNotifySelf = true)` (skips
    self `UnTouch`, removes `Other` from `this.Touching`, checks `Engine.SeqEvent_Touch` in `GeneratedEvents`,
    dispatches `Other.UnTouch(this)` and removes `this` from `Other.Touching`); `Base`/`Attached` delegate to
    `SetBase(None, (0, 0, 1), None, 'None')` (`NATIVE_ACTOR_SETBASE.md`); re-entrant destroy stays typed `NotRead`.
- **Approved Hub Ruling (`2026-12-05-07`, extending `2026-12-04-05`, `ParityMode::Off` only, gated by explicit
  `HeadlessPresentation` setting, logged as harness inputs, `ParityMode::Reference` unchanged, UNVERIFIED):**
  - **No stand-in is needed for current L3/L5 headless worlds** where the four `WillowGlobals` managers are
    absent/empty.
  - **R1 (approved):** if a future headless world populates `TheEffectsCoordinator.Processes` or
    `TheGFxManager.MoviePools` (on an `IGFxActorMovie` actor), `Actor.Destroy` emits a headless presentation diagnostic
    log and skips those two pure visual/UI manager cleanups when `HeadlessPresentation` is enabled (or refuses
    write-free with typed `NotPorted` when disabled), while keeping `ThePopulationMaster` and `TheTargetableList` as
    typed `NotRead` whenever non-empty on matching actors (regardless of `HeadlessPresentation`).
