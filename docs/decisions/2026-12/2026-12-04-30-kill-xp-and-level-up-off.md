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

### Review r1 (#852)

Rebased onto `origin/main` (`5ecc6d8`) and reconciled all 10 Opus 5.5 r1 findings against reconciled PR #848 (`081f626`,
`docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md`):

1. **HIGH-1 (playthrough multiplier):** `current_playthrough_off` and `combat_playthrough_multiplier_off` refuse
   negative `CurrentPlaythrough` (`VmError::Script`) and refuse typed `NotRead` (never silently returning `1.0`) when
   `pt >= 2` or `player_level >= 50` and `WillowGlobals`, `PlayThroughBasedBalanceModifiers`, slot `pt`/`2`,
   `BalanceModifiers`, or `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs` is absent/unpopulated; uses 0-based
   `pt` indexing (`PlaythroughToBalance - 1`) and plain `FloatProperty` fields.
2. **MED-2 (single Off owner & reconciled `ExpEarn` signature):** deleted dead `register_xp_progression_off`. In
   `ParityMode::Off`, `ow_combat::xp::register` (inside `ow_combat::hit::Pack`) is the single owner of all five
   progression natives (`ExpEarn`, `GetMaxExpLevel`, `GetExpPointsRequiredForLevel`, `GetExpPoints`,
   `ApplyExpPointsToExpLevel`) with exact `WillowGame.upk` signature `ExpEarn(int Exp, EExperienceSource Source,
   optional EExperienceType ExpType)` (omitted `ExpType` -> `EXPERIENCE_Generic (0)`, `type_scale = 1.0`;
   `AwardCombatExperienceToParty` passes `(awarded: i32, 1, 1)`). When `ow_mission::bridge::MissionScript` runs on an
   Off VM where `ow_combat::xp::is_progression_registered(vm)` is true (the `combat::world()` + `MissionBridge` order),
   it skips rebinding the three `WillowPlayerController` progression natives (zero duplicate keys, zero shadows),
   attaches an observer via `ow_combat::xp::set_exp_earn_observer`, and routes `set_player_experience` /
   `update_experience_pool` through the single `ExperienceResourcePool` in `WPC.ExpPool`. Standalone `ow-mission`
   worlds (without `hit::Pack`) and all `ParityMode::Reference` worlds are unchanged.
3. **MED-3 (`IBalancedActor.GetExpLevel()`):** replaced `GetGameStage` and removed all made-up property fallbacks
   (`GameStage` / `PRI.ExpLevel` / `WillowAIPawn.ExpLevel`). `AwardCombatExperienceToParty` preflights and calls
   `IBalancedActor.GetExpLevel()` via load-free `Vm::implements_read_only` + `Vm::find_loaded_method` (refusing
   `NotRead` when `Engine.IBalancedActor` or `GetExpLevel` is missing or unresolved). `CalculateExperiencePointsForKill`
   no longer invokes `GetExpLevel()`. Added a `ScriptToy` interface-backed test exercising `implements_read_only` +
   `GetExpLevel()`.
4. **MED-4 & LOW-6 (`ApplyExpPointsToExpLevel` guard & pool snapshot tail):** replaced invented `bSuppressLevelUpCount`
   with reconciled `WillowPlayerController.bSuppressCoopLevelUpDing` (`UNVERIFIED (fitted)`), removed the invented
   `MaxValue` write, and implemented `snapshot_exp_pool_off` (clears `ResourcePool.bCreatedAndNotModified` when
   `abs(CurrentValue - LastCurrentValue) > 0.0001` in double precision, then writes `LastCurrentValue`, `LastMinValue`,
   `LastMaxValue`, never touching `MaxValue`) running unconditionally even when `did_level_up == false`. Undeclared
   `PRI.LevelUpCount` is now refused in preflight with zero writes.
5. **MED-5 (`slice_gate.rs`):** opted in `ow_combat::xp::enable_headless_xp_presentation_no_op(&mut world.vm)?;` in
   `crates/ow-cli/src/cmd/slice_gate.rs` (`run_combat`, Off only; Reference unchanged).
6. **LOW-7..LOW-10:** moved `require_headless_presentation` before the cap evaluation in `exp_earn_off` (zero
   global-slot or heap writes on refusal); preflighted all party players (`IBalancedActor`, `PlayThroughBasedBalanceModifiers`,
   `ExpEarn`, `ExpPool`, and headless opt-in) before crediting any player in `AwardCombatExperienceToParty`; confirmed
   via `Engine.upk` / `WillowGame.upk` disassembly that `Actor.BroadcastLocalizedMessage`,
   `WillowPlayerController.ClientOnExpLevelChange`, and `WillowPlayerController.SetNeedsUpdateOnlineGameSettings` are
   UnrealScript (not native) and bound only the three true native presentation/telemetry hooks
   (`RecordPointsEarnedEventForPlayer`, `RecordPlayerCharacterGainedLevelEventForPlayer`, `UpdateLcdExp`); simplified
   `get_max_exp_level_off` to return `BASE_MAX_EXP_LEVEL` (`50`) directly with DLC level-cap pack omission explicitly
   labeled `UNVERIFIED`.
- **Tests added/updated:** `crates/ow-combat/src/xp_tests.rs` (HIGH-1, MED-2..MED-4, LOW-6..LOW-10, Reference
  invariance), `crates/ow-mission/src/bridge/tests.rs` (`off_combat_pack_and_mission_script_share_single_xp_owner`),
  and `crates/ow-cli/src/cmd/combat/pack_wiring_tests.rs` (declared all five Off progression natives + three true
  native presentation hooks).
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game (all rules
  remain UNVERIFIED).
