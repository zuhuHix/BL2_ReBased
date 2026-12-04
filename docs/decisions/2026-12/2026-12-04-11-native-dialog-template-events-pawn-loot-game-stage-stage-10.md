## 2026-12-04: Native dialog templates, pawn loot game stage, stage 10 ShieldVar fallback, and BehaviorKernel allocators

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-DIALOG-TEMPLATE-AND-LOOT-GAMESTAGE`, docs only: no
production code or test baseline changed. All rules are **UNVERIFIED in the running game** (no live bl-sdk session was
taken).

- **Why.** Four bounded native questions sat open across links 3, 5, 14, Maya's Phaselock, and `shield_stage.rs`:
  1. `WillowDialogGlobalsDefinition.TriggerTemplateEvent` and `StaticTriggerTemplateEvent` (link 3 `AddKillStreakScore`,
     link 14 `StartInjuredDeathSequence`) were still unread in `NATIVE_INDEX.md`.
  2. `WillowPawn.GetGameStageForSpawnedInventory` and `SetGameStageForSpawnedInventory` (link 3 / link 5 loot level)
     had unread base, player, and AI-setter bodies, and `NATIVE_LOOT_SPAWN.md` flagged an unexplained offset shift on
     `WillowAIPawn`.
  3. `crates/ow-combat/src/shield_stage.rs` refused every `AdjustDamage` stage 10 hit where `ShieldArmor` resolves to
     no pool and `ShieldVar > 0` (`SHIELD_VAR`) because the fallback write rule had not been read.
  4. `NATIVE_BEHAVIOR_PROVIDERS.md` left open questions 1 to 3 (sequence slot counter 32 readers, `ProcessDeathList`
     drain timing and `PID` reuse, and unregister sweep plus `Providers` allocator) for Maya's Phaselock
     (`Skill.Activate` / `Skill.Deactivate`).
- **What was written.**
  - New note
    [NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md](../../verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md)
    with full own-words rules, Off preflight/commit contracts (`ParityMode::Reference` unchanged), synthetic test lists,
    live confirmation checks, and open items.
  - Updated rows in `docs/verification/NATIVE_INDEX.md` and added short "Read since" pointers in `NATIVE_DIALOG.md`,
    `NATIVE_LOOT.md`, `NATIVE_LOOT_SPAWN.md`, `NATIVE_DAMAGE_DEATH.md`, `NATIVE_LINKS_3_4_TAIL.md`, and
    `NATIVE_BEHAVIOR_PROVIDERS.md`.
  - Docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only Ghidra 12.1.4 readings under `tools/ue_lock.ps1` (dialog template event execs and
  virtuals, `GearboxDialogManager.TriggerGroupEvent`, `WillowPawn` / `WillowPlayerPawn` / `WillowAIPawn` loot game
  stage virtuals and `IBalancedActor` getters, `WillowGameReplicationInfo.GetCurrPlaythrough`, `WillowPawn`
  `IDamageable` shield accessors and `UpdateShieldVars`, and `BehaviorKernel` tick, `ProcessDeathList` drain,
  `ProviderRemovalList` drain, `ForceUnregisterBehaviorConsumer` per-consumer sweep, `Processes`/`Providers`/
  `ObjectVariables` allocators, and sequence slot-number paths); `tools/ghidra/class_layout.py` against cooked
  packages. Raw output stays under ignored `local/analysis/dtlg/`.
- **Findings** (UNVERIFIED in game):
  - `StaticTriggerTemplateEvent` and `TriggerTemplateEvent` return immediately with zero writes when `EventTag` is
    None, `DefaultTemplateGroup` is None, or `GearboxGlobals.TheDialogManager` is absent or not a
    `WillowDialogManager` (exact no-op in headless combat worlds). When both are set, `TriggerTemplateEvent` delegates
    straight to `WillowDialogManager.TriggerGroupEvent(DefaultTemplateGroup, EventTag, Instigator, Other,
    ObjectParameter, None)`.
  - `WillowPawn` and `WillowPlayerPawn` share an empty no-op `SetGameStageForSpawnedInventory` and delegate
    `GetGameStageForSpawnedInventory` to `IBalancedActor.GetGameStage()`: `WillowPawn` returns `GameStage`;
    `WillowPlayerPawn` checks UVHM (`CurrentPlaythrough + 1 > 2`), `WillowPlayerController`, and `GetExpLevel() ==
    GetMaximumPossiblePlayerLevelCap()` to return `GetExpLevel() + GRI.OverpowerLevelModifier`, otherwise falling back
    to `WillowPawn.GameStage`. `WillowAIPawn` overrides both to read `GameStageForSpawnedInventory` and write
    `max(NewGameStage, 1)` into it. The layout lag on `WillowPawn.GameStage` and
    `WillowAIPawn.GameStageForSpawnedInventory` comes from MSVC SIMD alignment padding on `WillowPawn.InterpRelRotStart`
    (`FQuat`); both fitted field identities remain `UNVERIFIED` in the running game.
  - `WillowPawn`'s `IDamageable.SetShieldStrength` does nothing when `ShieldArmor` has no valid pool: it never writes
    `ShieldVar`, `ShieldMaxVar`, or `bHasShieldVar`. When `ShieldArmor` is invalid and `ShieldVar > 0`, stage 10 runs
    identical absorption math using `ShieldVar` and `ShieldMaxVar`, skips the pool write, and still feeds summary,
    `RecordRecentDamage`, `NotifyRecentDamage`, and `OnShieldDepleted`.
  - In `BehaviorKernel`, only `ProcessReplicatedBehaviorConsumerState` (among core execution, event, and replication
    paths) reads a sequence's slot number (`slot < 32`), confirming `BeginNondeterministicProviderRegistration`'s Off
    no-op for single-player / headless Off. `ForceUnregisterBehaviorConsumer` marks `state := 1`, appends `PID` to
    `ProcessDeathList`, clears the debug watch `PID` (not an execution current-consumer `PID`), stops running threads,
    drops pending entries in `ProviderRemovalList` (pending removals, not deferred registrations), runs a per-consumer
    cleanup (notifying sequence owners, decrementing unique `Providers` refcounts into `ProvidersIndexFreeList`,
    releasing object variables into `ObjectVariablesIndexFreeList`, releasing dynamic behaviors), and writes `-1` to
    the caller's handle. Every kernel tick drains `ProviderRemovalList`, then drains `ProcessDeathList` pushing freed
    slots onto `Processes`'s intrusive LIFO free list (`FirstFreeIndex`), then ticks active threads. Thus a `PID` is
    not reused within the same tick, and IS reused in LIFO order after the next kernel tick drains `ProcessDeathList`.
- **Proposed Off rules and open items:**
  - Exact write-free, load-free preflights and contracts for all four items are specified in
    `NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (`ParityMode::Reference` unchanged).
  - **Hub question (Item 1):** Keep `TriggerTemplateEvent` / `StaticTriggerTemplateEvent` as `NotRead` when a live
    `WillowDialogManager` and `DefaultTemplateGroup` are both present (recommended, since headless combat worlds have
    no dialog manager and already take the exact C++ no-op), or add that live-manager branch to `2026-12-04-05`'s
    logged Off headless presentation stand-in?
  - Unread branches kept `NotRead`: `WillowPlayerPawn.GetGameStage` UVHM Overpower cap check, stage 10 `ShieldVar > 0`
    with `ShieldMaxVar <= 0` and `absorbed > 0`, and `NATIVE_BEHAVIOR_PROVIDERS.md` open question 4 (replication-only).
- **Hub ruling (2026-12-04):** Agreed with the analyst recommendation for `WillowDialogGlobalsDefinition.TriggerTemplateEvent`
  and `StaticTriggerTemplateEvent` (Off only, Reference unchanged, UNVERIFIED): implement the exact C++ no-op when
  `EventTag`, `DefaultTemplateGroup`, or `GearboxGlobals.TheDialogManager` is absent, and keep typed `NotRead` when
  both a live `WillowDialogManager` and non-None `DefaultTemplateGroup` are present until `TriggerGroupEvent` is ported
  (no headless stand-in over a live dialog manager).
- **Pre-review hygiene (#833):** rebased onto `origin/main` (`4995de804`), stripped exact byte-displacement and record
  storage-width figures from the verification note, `NATIVE_LOOT_SPAWN.md`, `GATES.md`, and this decision, explicitly
  labeled the fitted `GameStage`/`GameStageForSpawnedInventory` identities `UNVERIFIED`, and inlined the settled hub
  ruling into `NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md`.
