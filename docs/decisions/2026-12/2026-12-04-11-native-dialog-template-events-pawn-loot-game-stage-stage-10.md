## 2026-12-04: Native dialog templates, pawn loot game stage, stage 10 ShieldVar fallback, and BehaviorKernel allocators

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-DIALOG-TEMPLATE-AND-LOOT-GAMESTAGE`, docs only: no
production code or test baseline changed. All rules are **UNVERIFIED in the running game** (no live bl-sdk session was
taken).

- **Why.** Four bounded native questions sat open across links 3, 5, 14, Maya's Phaselock, and `shield_stage.rs`:
  1. `WillowDialogGlobalsDefinition.TriggerTemplateEvent` and `StaticTriggerTemplateEvent` (link 3 `AddKillStreakScore`,
     link 14 `StartInjuredDeathSequence`) were still unread in `NATIVE_INDEX.md`.
  2. `WillowPawn.GetGameStageForSpawnedInventory` and `SetGameStageForSpawnedInventory` (link 3 / link 5 loot level)
     had unread base, player, and AI-setter bodies, and `NATIVE_LOOT_SPAWN.md` flagged fitted field placement on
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
    `NATIVE_LOOT.md`, `NATIVE_LOOT_SPAWN.md`, `NATIVE_LINKS_3_4_TAIL.md`, and `NATIVE_BEHAVIOR_PROVIDERS.md`.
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
    `max(NewGameStage, 1)` into it. Both `WillowPawn.GameStage` and `WillowAIPawn.GameStageForSpawnedInventory` are
    identified by layout fit, UNVERIFIED (fitted).
  - `WillowPawn`'s `IDamageable.SetShieldStrength` does nothing when `ShieldArmor` has no valid pool: it never writes
    `ShieldVar`, `ShieldMaxVar`, or `bHasShieldVar`. When `ShieldArmor` is invalid and `ShieldVar > 0`, stage 10 runs
    identical absorption math using `ShieldVar` and `ShieldMaxVar`, skips the pool write, and still feeds summary,
    `RecordRecentDamage`, `NotifyRecentDamage`, and `OnShieldDepleted`.
  - In `BehaviorKernel`, among the five paths examined (`ActivateBehaviorEvent`, thread stepping,
    `IsBehaviorSequenceEnabled`, `ProcessReplicatedBehaviorEvent`, and `ProcessReplicatedBehaviorConsumerState`), only
    `ProcessReplicatedBehaviorConsumerState` reads a sequence's slot number (`slot < 32`); the server-side replication
    packer was not traced, so treating `BeginNondeterministicProviderRegistration` as a single-player / headless Off
    no-op is an inference from those examined paths (`UNVERIFIED` in game). `ForceUnregisterBehaviorConsumer` marks the
    consumer unregistered (state `1`), appends `PID` to `ProcessDeathList`, clears the debug watch `PID` (not an
    execution current-consumer `PID`), stops running threads, drops pending entries in `ProviderRemovalList` (pending
    removals, not deferred registrations), runs a per-consumer cleanup (notifying sequence owners, decrementing unique
    `Providers` refcounts into `ProvidersIndexFreeList`, releasing object variables into `ObjectVariablesIndexFreeList`,
    releasing dynamic behaviors), and writes `-1` to the caller's handle. Every kernel tick drains
    `ProviderRemovalList`, then drains `ProcessDeathList` pushing freed entries onto `Processes`'s LIFO free list
    (`FirstFreeIndex`), then ticks active threads. Thus a `PID` is not reused within the same tick, and is reused in
    LIFO order after the next kernel tick drains `ProcessDeathList`.
- **Off contracts and open items:**
  - Exact write-free, load-free preflights and contracts for all four items are specified in
    `NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (`ParityMode::Reference` unchanged).
  - Unread branches kept `NotRead`: `WillowPlayerPawn.GetGameStage` UVHM Overpower cap check, stage 10 `ShieldVar > 0`
    with `ShieldMaxVar <= 0` and `absorbed > 0`, and `NATIVE_BEHAVIOR_PROVIDERS.md` open question 4 (replication-only).
- **Hub ruling (2026-12-04):** Agreed with the analyst recommendation for `WillowDialogGlobalsDefinition.TriggerTemplateEvent`
  and `StaticTriggerTemplateEvent` (Off only, Reference unchanged, UNVERIFIED): implement the exact C++ no-op when
  `EventTag`, `DefaultTemplateGroup`, or `GearboxGlobals.TheDialogManager` is absent, and keep typed `NotRead` when
  both a live `WillowDialogManager` and non-None `DefaultTemplateGroup` are present until `TriggerGroupEvent` is ported
  (no headless stand-in over a live dialog manager).
- **Pre-review hygiene (#833):** rebased onto `origin/main` (`5ecc6d82e`), tightened clean-room phrasing across the
  verification note, `NATIVE_LOOT_SPAWN.md`, `NATIVE_INDEX.md`, `GATES.md`, and this decision, standardized fitted field
  labels to `identified by layout fit, UNVERIFIED (fitted)`, removed the stale open question and inaccurate
  `NATIVE_DAMAGE_DEATH.md` mention, and kept the settled hub ruling inlined.
- **Review r1 (#833):** rewrote §§4.2–4.3 in plain own-words prose (removing residual integer-size wording and
  assignment-style numbered steps) and tightened the pre-review note above; clarified native `TriggerGroupEvent` vs Off
  typed `NotRead` in `GATES.md`; matched stage 10 `ShieldVar` fallback guards and post-depletion summary tail
  (`DamageSeverityPercent`, `WillowDamageTypeDefinition` tracker gate, `Instigator` notify gate); added sequence-owner
  cleanup callback order and pre-mutation typed `NotRead` refusal to §4.4; replaced stale `PID`-reuse and queue/sweep
  text in `NATIVE_BEHAVIOR_PROVIDERS.md`; narrowed §4.1's slot-reader claim to the five examined paths and labeled the
  single-player Off conclusion an inference (`UNVERIFIED` in game) across the note, decision, `NATIVE_INDEX.md`, and
  `NATIVE_BEHAVIOR_PROVIDERS.md`; cited `NATIVE_SETTINGS_FILL.md` §3 for `GetCurrPlaythrough`; and replaced the stale
  plain-write/open-question text in `NATIVE_LOOT.md`.
- **Review r2 (#833):** placed `DamageSeverityPercent`, `RecordRecentDamage`, and absorption notification before
  `SetShieldStrength` / depletion in §§3.2–3.3 (reserving the post-depletion tail for `DamageDealtToShields`,
  `ShieldReduction`, and carried damage); checked consumer registration state before callback scanning/teardown in §4.4
  so missing/free/already-unregistered handles take the handle-only path and added the duplicate-handle test; updated
  `NATIVE_BEHAVIOR_PROVIDERS.md` line 43 and §4 to the §4.4 contract; and clarified `GATES.md` to name all three
  non-None preconditions (`EventTag`, `DefaultTemplateGroup`, live `WillowDialogManager`).
