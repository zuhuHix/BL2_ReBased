## 2026-12-05: Record WillowPawn.TryFullBodyGib gib test and GearboxEngineGlobals.GetGearboxEngineGlobals

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-TRY-FULL-BODY-GIB`, analyst only. Docs only:
no code, no dependency, and no bounds check changed.

- **Why:** Exploratory probe `probe-14-of-14` showed link 13 (`go_down`, Maya taking a fatal melee
  swing into FFYL / `Injured`) stopping on `WillowPawn.TryFullBodyGib`'s `GIB_TEST`
  (`crates/ow-combat/src/bcyl_tail.rs`). Reading the gib test, `DeathTime` window, `FullBodyGib`
  execution contract, `WillowPlayerPawn` override, and `GetGearboxEngineGlobals` gives the follow-up
  implementation lane clean-room behavioral rules to replace `GIB_TEST` and `THE_GIB` (both still
  present on `origin/main`).
- **What:**
  - the new note `docs/verification/NATIVE_TRY_FULL_BODY_GIB.md`;
  - two new rows in `docs/verification/NATIVE_INDEX.md` (`TryFullBodyGib` and `GetGearboxEngineGlobals`);
  - docs-only rows in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings under `tools/ue_lock.ps1` against
  `Borderlands2.exe` (`AWillowPawn::execTryFullBodyGib`, `AWillowPawn::TryFullBodyGib`,
  `BodyClassDeathDefinition` `GibTriggers` scan, `AWillowPawn::FullBodyGib`,
  `AWillowPlayerPawn::FullBodyGib`, `UGearboxEngineGlobals::execGetGearboxEngineGlobals`,
  `UGearboxGlobals::execGetGearboxGlobals`, and `UWillowGlobals::execGetWillowGlobals`), plus
  `research/script_disasm.py` (`WillowPawn.PlayHit`, `WillowPawn.CheckGoToDyingState`,
  `WillowPlayerPawn.injured.CheckGoToDyingState`) and `tools/ghidra/class_layout.py`
  (`BodyClassDeathDefinition`, `BodyHitRegionDefinition.GoreTriggerData`, `WillowPawn`) against
  installed `WillowGame.upk`. Raw output stays under ignored `local/analysis/try_full_body_gib/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **`WillowPawn.TryFullBodyGib` eligibility:** After early exits for already-gibbed pawns or an
    absent `MyDeathDef`, the routine computes the damage fraction as `1.0` when maximum health is
    zero or negative and `Damage / MaxHealth` otherwise. Unless `bDidServerGibPawn` is already true,
    it requires non-positive current health, a matching `BodyHitRegionDefinition.GoreTriggerData`
    entry in `MyDeathDef.GibTriggers` (threshold at or below the damage fraction, absent or exact
    `DamageTypeTrigger`, and absent or superclass `DamageSourceTrigger`), and an absolute difference
    between `WorldInfo.TimeSeconds` and `Pawn.DeathTime` strictly below `0.0001`. When any gate
    fails, it returns `false` with zero writes — predicted to clear Maya's link 13 FFYL hit and
    non-gibbing enemy kills without writing state.
  - **`FullBodyGib` execution and `CheckGoToDyingState` dispatch (addendum
    `ANALYST-FULL-BODY-GIB-EXECUTION`, §1.5):** `WillowPlayerPawn` overrides `FullBodyGib` to never
    gib player pawns, dispatching `CheckGoToDyingState()` once inside the override before
    `TryFullBodyGib` dispatches `CheckGoToDyingState()` a second time (leaving `bGibbed` false; in
    state `injured`, `WillowPlayerPawn.injured.CheckGoToDyingState` unhides the pawn, clears
    `bGibbed`, calls `DeRezGear()`, and calls `HandlePlayerDeathResurrection` with reason `Gibbed`
    when `InjuredDeadState` is zero). `WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`, and
    `DeployableTurretActor` share the base `WillowPawn::FullBodyGib` behavior (no `WillowAIPawn`
    override) followed by one `CheckGoToDyingState()` dispatch: unless gore censorship is active
    (`ShouldCensorContent()` via `Default__GameInfo.GoreLevel` or local profile settings) together
    with `MyDeathDef.bCensorGibs`, it marks `bGibbed` true, dispatches
    `BodyClassDeathDefinition.OnDeathGib` via `BehaviorKernel`, calls `Actor.SetHidden(true)`,
    unregisters from `TheTargetableList` when present, and stops `GearboxPawn.DyingScream` (pure
    Wwise audio stop — no component or attachment teardown exists in `FullBodyGib`, and an empty
    `DyingScream` is a native no-op). Even when censored, off-client worlds set `bDidServerGibPawn`,
    `bNetDirty`, and `bSkipHiddenReplication` (correcting an earlier `bForceNetUpdate` mention), and
    a `WillowPlayerController` instigator with non-`None` `PlayerStats` increments
    `'STAT_PLAYER_NUM_GIB_KILLS'` by `1` (exact no-op when `PlayerStats` is absent). Preflight is
    scoped to the scheduled branch (censored gibs do not inspect uncensored targets or audio), and
    any error after any committed mutation carries `after_partial_writes`. Overkill link 3/5 shots
    are predicted to take this path when they satisfy the trigger and death-time window.
  - **`GearboxEngineGlobals.GetGearboxEngineGlobals()`:** Returns the exact same globals singleton
    object as `GearboxGlobals.GetGearboxGlobals()` and `WillowGlobals.GetWillowGlobals()` (`None`
    when absent).
- **Hub rulings:** Zero new Hub rulings are needed. `Actor.SetHidden(true)`'s `ForceUpdateComponents`
  skip uses existing approved `HeadlessPresentation` (`2026-12-04-05`); empty `DyingScream` is a
  native no-op while an active non-empty `DyingScream` remains a typed `LayerAbsent` / `NotPorted`
  refusal in Off without extending `2026-12-04-05`; `TheTargetableList` follows `2026-12-05-07`
  (no-op when absent or empty, typed `NotRead` when populated); `PlayerStats.IncrementIntStat`
  follows Approved Hub Ruling R2 in `2026-12-05-06` (no-op when absent, strict typed `NotRead` when
  present).
- **Mode split:** `ParityMode::Reference` remains unchanged; all follow-up changes are scoped to
  `ParityMode::Off` with synthetic-only tests (`AGENTS.md` rule 9).
