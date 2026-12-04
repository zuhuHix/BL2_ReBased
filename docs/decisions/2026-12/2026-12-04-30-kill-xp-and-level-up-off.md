## 2026-12-04: Clean-room Phase 4 kill XP and level-up natives in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-KILL-XP-AND-LEVEL-UP-OFF, branched from `origin/main`
(`418bc9673`). Clean room: implemented from `docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` (PR #848,
sections 2, 5.1, and 7; hub ruling `2026-12-04-26`, extending `2026-12-04-05`) alone; this lane did not read the
executable, `local/analysis/`, Ghidra, or REA output. No real-game session was run. Every Off rule is UNVERIFIED in
the running game. `ParityMode::Reference` is completely unchanged.

- **What was decided**, in `ow-combat` (`crates/ow-combat/src/xp.rs`, zero edits to `ow-attr` or `ow-skills`):
  - **`WillowExperiencePipeline.CalculateExperiencePointsForKill`** (`calculate_experience_points_for_kill_off`, Off
    branch inside `xp::register` while Reference keeps `ow_balance::xp::kill_xp_award` unchanged): evaluates
    `GlobalsDefinition.BaseEnemyExperienceFormula` against `KilledPawn`, returns `0.0` immediately for an unoccupied
    `WillowVehicle` (`Seats[].SeatPawn.Controller == None`), applies `VehicleVSCharacterExpModifier` when the killer
    is in a vehicle and the victim is not, applies `KillerWPC.ExpScaleForCriticalHitKills` on critical kills, and
    performs independent first-match scans of `DamageTypeExpModifiers` for `DamageSource` (`IsChildOf`) and
    `TypeDefinition` (exact `ObjRef` equality).
  - **`WillowExperiencePipeline.AwardCombatExperienceToParty`** (`award_combat_experience_to_party_off`, Off branch
    inside `xp::register` while Reference keeps `ow_balance::xp::kill_xp` unchanged): reads `ExpAwardWeights` by
    `EffectiveNumPlayers - 1` (defaulting to bonus `0.0`, weight `1.0` when outside the table), iterates
    `GRI.PRIArray` for `WillowPlayerController` owners, applies `ExpScaleByLevelDifference` via
    `IBalancedActor.GetGameStage()`, applies `BalanceModifierDefinition` combat multipliers (UVHM backward scan by
    `MinEffectiveLevel` for `pt > 1`; over-50 attenuation from `PlayThroughBasedBalanceModifiers[2]` for `pt == 0/1`),
    truncates toward zero to signed 32-bit `i32`, and invokes `WPC.ExpEarn(awarded, EXPERIENCE_Combat, true)`.
  - **Progression & level-up natives (Off only):** implemented `get_max_exp_level_off` (base cap `50`),
    `get_exp_points_required_for_level_off` (slot-0 curve evaluation with level-1 baseline subtraction),
    `get_exp_points_off`, `exp_earn_off` (type/all scaling, `[0.0, cap]` clamping, `CurrentValue` and
    `LastModifiedTime` commit), and `apply_exp_points_to_exp_level_off` (bounded multi-level loop invoking
    `WPC.ExpLevelUp`, incrementing `PRI.LevelUpCount`, and refreshing `MaxValue`). `ApplyExpPointsToExpLevel`,
    `GetExpPoints`, and the presentation stand-ins are bound in Off inside `xp::register` (zero overlap with
    `ow-mission::MissionScript`); `ExpEarn`, `GetExpPointsRequiredForLevel`, and `GetMaxExpLevel` are additionally
    exposed via standalone `register_xp_progression_off` (Off only, keep-existing).
  - **Headless presentation stand-in (`2026-12-04-26`, Off only):** `enable_headless_xp_presentation_no_op(vm)` (refused
    in `Reference`) opts in to labelled UNVERIFIED harness no-op log lines for Leviathan XP/skill-point telemetry
    (`RecordPointsEarnedEventForPlayer` and inline XP events), HUD/LCD updates (`UpdateLcdExp`,
    `BroadcastLocalizedMessage`, `ClientOnExpLevelChange`, post-level-up notification), and
    `SetNeedsUpdateOnlineGameSettings`. Without opt-in, every presentation hook refuses with typed `NotRead` before any
    write.
  - **Strict preflight:** load-free residency checks (`resident`), `array_dim == 1` scalar checks, and finite-float
    and `i32` overflow checks before any mutation.
- **Tests** (`crates/ow-combat/src/xp_tests.rs`, plus existing `crates/ow-combat/src/xp/tests.rs` untouched): synthetic
  tests covering level-matched and +/-2-level kills, crit and independent damage-type multipliers, unoccupied vs
  occupied `WillowVehicle` and killer-in-vehicle adjustments, party weights, UVHM backward scan, over-50 attenuation,
  truncation toward zero, multi-level-up in a single `ExpEarn` + `ApplyExpPointsToExpLevel`, preflight rejections with
  zero writes, and `ParityMode::Reference` unchanged.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
