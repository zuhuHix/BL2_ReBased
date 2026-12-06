## 2026-12-04: Clean-room Phase 4 kill XP and level-up natives in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-KILL-XP-AND-LEVEL-UP-OFF, branched from `origin/main`
(`418bc9673`, merged with `origin/main` `0834412`). Clean room: implemented from
`docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` (PR #848, sections 2, 4.3, 5.1, and 7; hub ruling
`2026-12-04-26`, extending `2026-12-04-05`) alone; this lane did not read the executable, `local/analysis/`, Ghidra,
or REA output. No real-game session was run. Every Off rule is **UNVERIFIED** in the running game.
`ParityMode::Reference` is completely unchanged.

- **What was decided**, in `ow-combat` (`crates/ow-combat/src/xp.rs`), `ow-balance`
  (`crates/ow-balance/src/playthrough.rs` shared resident-only validator), `ow-attr` (`crates/ow-attr/src/eval.rs` and
  resolver readers: Off-only `DefStore::is_skipped_or_inherited` guard returning `NotRead`), `ow-mission`
  (`crates/ow-mission/src/bridge.rs`), and `ow-cli` (`crates/ow-cli/src/cmd/slice_gate.rs`, zero edits to `ow-skills`):
  - **`WillowExperiencePipeline.CalculateExperiencePointsForKill`** (`calculate_experience_points_for_kill_off`, Off
    branch inside `xp::register` while Reference keeps `ow_balance::xp::kill_xp_award` unchanged): evaluates
    `GlobalsDefinition.BaseEnemyExperienceFormula` against `KilledPawn`, checks vehicle participation via
    `Pawn.GetVehicle()` (`IsInVehicle(bCheckBase = false)` — `Engine.Vehicle` only, no `DrivenVehicle` fallback),
    returns `0.0` immediately for an unoccupied `WillowVehicle` (`Seats[].SeatPawn.Controller == None`), applies
    `VehicleVSCharacterExpModifier` when the killer is in a vehicle and the victim is not, applies
    `KillerWPC.ExpScaleForCriticalHitKills` on critical kills, and performs independent first-match scans of
    `DamageTypeExpModifiers` for `DamageSource` (`IsChildOf`) and `TypeDefinition` (exact `ObjRef` equality). Tracks
    side effects (heap writes, RNG draws, lazy definition loads, global slots) from the first formula evaluation so any
    subsequent `NotYet` carries `"stopped after partial writes: "`.
  - **`WillowExperiencePipeline.AwardCombatExperienceToParty`** (`award_combat_experience_to_party_off`, Off branch
    inside `xp::register` while Reference keeps `ow_balance::xp::kill_xp` unchanged): reads `ExpAwardWeights` by
    `EffectiveNumPlayers - 1` (defaulting to bonus `0.0`, weight `1.0` when outside the table), iterates
    `GRI.PRIArray` for `WillowPlayerController` owners, applies `ExpScaleByLevelDifference` via
    `IBalancedActor.GetExpLevel()` (preflighted load-free via `Vm::implements_read_only` + `Vm::find_loaded_method`,
    with no property fallbacks), applies `BalanceModifierDefinition` combat multipliers through `ow-balance`'s shared
    resident-only validator (`ow_balance::playthrough::xp_multiplier_resident_off`: class ancestry checked strictly
    before residency, `DefStore::is_skipped_or_inherited` enforced, UVHM backward scan by `MinEffectiveLevel` for
    `pt >= 2`, over-50 attenuation from `PlayThroughBasedBalanceModifiers[2]` for `pt == 0/1`), truncates toward zero
    to signed 32-bit `i32`, preflights every player's computed `ExpEarn` grant (including scale overflow, negative cap,
    timestamp write check, and local-player/telemetry opt-in) before crediting player 1, invokes
    `WPC.ExpEarn(awarded, EES_XPCombat (1), EXPERIENCE_Combat (1))`, and records each `Credit` only after `ExpEarn`
    succeeds.
  - **Progression & level-up natives (Off only, single owner in `ow_combat::xp::register`):**
    - `get_max_exp_level_off` returns base cap `50` (DLC level-cap pack increments omitted, UNVERIFIED).
    - `get_exp_points_required_for_level_off` evaluates `GlobalsDefinition.ExpPointsRequiredForLevel` via global slot 0
      with level-1 baseline subtraction, tracking slot-0 and counter side effects so any subsequent `NotYet` carries
      `"stopped after partial writes: "`.
    - `get_exp_points_off` compares `ExpPointsLoadedFromSavedGame` against the cap first, then falls back to
      `min(trunc(ExpPool.CurrentValue), cap)`.
    - `exp_earn_off` implements `ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)` (omitted
      `ExpType` defaults to `EXPERIENCE_Generic (0)`), validates finite non-negative `cap >= 0.0` before clamping to
      `[0.0, cap]`, writes `CurrentValue` and `PoolIdleDelayStartTime` / `LastModifiedTime` only when `new_val >
      CurrentValue`, gates telemetry opt-in on `new_val > CurrentValue`, and gates the HUD/LCD update on the read-only
      local-player check (`ow_world::world::is_local_player`). When `ow_mission::bridge::MissionScript` runs on an Off
      VM where `ow_combat::xp::is_progression_registered(vm)` is true, it skips rebinding the three
      `WillowPlayerController` progression natives (zero duplicate keys, zero shadows) and observes the single
      `ExperienceResourcePool` via `ow_combat::xp::set_exp_earn_observer`.
    - `apply_exp_points_to_exp_level_off` checks `Definition`, `AssociatedProvider`/`Owner`, `PlayerReplicationInfo`,
      and `PlayerClass` (UNVERIFIED fitted), runs the bounded multi-level loop invoking `WPC.ExpLevelUp(bCheated)` with
      `WPC.bSuppressCoopLevelUpDing` tracking (UNVERIFIED fitted), and **never writes `MaxValue`**. For an unmet
      threshold, immediate cap/non-positive stop, or all-suppressed loop, it clears `bSuppressCoopLevelUpDing = false`
      and runs the pool snapshot tail (`bCreatedAndNotModified`, `LastCurrentValue`, `LastMinValue`, `LastMaxValue`).
      For an unsuppressed level-up, it increments `PRI.LevelUpCount` once and immediately stops with typed `NotRead`
      (prefixed `"stopped after partial writes: "`) at the unread post-`LevelUpCount` HUD/replication notification
      helper, leaving the pool snapshot fields untouched.
  - **Headless presentation stand-in (`2026-12-04-26`, Off only) and `NotRead` boundary:**
    `enable_headless_xp_presentation_no_op(vm)` (refused in `Reference`, opted in by `slice_gate.rs` in Off) opts in to
    labelled UNVERIFIED harness no-op log lines for the three true native presentation/telemetry hooks
    (`RecordPointsEarnedEventForPlayer`, `RecordPlayerCharacterGainedLevelEventForPlayer`, `UpdateLcdExp`) and the
    inline Leviathan XP telemetry / local-player LCD hooks inside `AwardCombatExperienceToParty` and `ExpEarn`.
    `BroadcastLocalizedMessage`, `ClientOnExpLevelChange`, and `SetNeedsUpdateOnlineGameSettings` are UnrealScript (not
    native). The unread post-`LevelUpCount` HUD/replication notification helper inside `ApplyExpPointsToExpLevel` is
    explicitly excluded from hub ruling `2026-12-04-26` (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` §§5.1 & 7 item 2) and
    always returns typed `NotRead` even when headless presentation is enabled.
  - **Strict preflight & decode-skip enforcement:** load-free residency checks (`resident`), class ancestry checks
    strictly before residency, `DefStore::is_skipped_or_inherited` checks on all branch-driving property reads
    (refusing as `LayerAbsent("ow-defs")`), `array_dim == 1` scalar checks, finite-float / non-negative cap / `i32`
    overflow checks, and `check_write_in` dry-runs before any mutation.
- **Tests** (`crates/ow-combat/src/xp_tests.rs`, `crates/ow-mission/src/bridge/tests.rs`,
  `crates/ow-cli/src/cmd/combat/pack_wiring_tests.rs`, plus existing `crates/ow-combat/src/xp/tests.rs` untouched):
  synthetic tests covering level-matched and +/-2-level kills, crit and independent damage-type multipliers, unoccupied
  vs occupied `WillowVehicle`, `GetVehicle()` (`bCheckBase = false`) vs `DrivenVehicle`, party weights, UVHM backward
  scan, over-50 attenuation, direct and inherited decode skips, ancestry-before-residency checks, party preflight
  scale-overflow and timestamp-write rejections, deferred credit recording, formula RNG/slot-0 partial-write marking,
  remote vs local controller LCD/telemetry gating, negative-cap rejection, multi-level-up `NotRead` stop with untouched
  snapshot tail vs suppressed level-up snapshot tail, and `ParityMode::Reference` unchanged.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game (every Off
  rule remains UNVERIFIED).
- **Sensitive files:** none.

### Review history (#852)

- **Opus 5.5 r1:** Reconciled playthrough multipliers (`NotRead` on missing/unpopulated, negative `CurrentPlaythrough`
  refusal), single Off ownership with `ow-mission` (zero shadows, `ExpEarn(int, EExperienceSource, optional
  EExperienceType)`), `IBalancedActor.GetExpLevel()` via `implements_read_only`, `bSuppressCoopLevelUpDing` +
  `snapshot_exp_pool_off` (no `MaxValue` write), `slice_gate.rs` Off opt-in, and true-native presentation bindings.
- **Codex Sol r1 (after merging `origin/main` `0834412`):** Restored the required `NotRead` stop immediately after
  `PRI.LevelUpCount` increment on unsuppressed level-ups (§§5.1 & 7); removed the `DrivenVehicle` fallback from kill XP
  (`bCheckBase = false`, §2.2 & §4.3); shared `#872`'s `ow-balance` playthrough validation via
  `xp_multiplier_resident_off` (ancestry before residency) and added `DefStore::is_skipped_or_inherited` checks across
  all branch-driving reads; extended party preflight to computed-amount scale overflow and timestamp write checks while
  deferring `Credit` recording until after `ExpEarn` succeeds; tracked RNG/load/heap/global-slot side effects across
  formula evaluations (`CalculateExperiencePointsForKill`, `GetExpPointsRequiredForLevel`, `GetExpPoints`, `ExpEarn`);
  gated LCD on read-only `ow_world::world::is_local_player` and telemetry opt-in on `new_val > CurrentValue`; rejected
  negative experience caps before `clamp(0.0, cap)`; and reconciled this decision note.
- **Codex Sol r2:** Stashed validated party `ExpEarnPlan`s across `vm.call` in `OffXpProgression` so native `ExpEarn`
  commits each grant once without re-evaluating its cap formula (preserving overrides and shared-pool accounting);
  removed manual archetype-chain walks in `ow-balance::playthrough::is_skipped` and `ow-combat::xp::is_prop_skipped`
  to delegate directly to `DefStore::is_skipped_or_inherited` (preserving clean whole-slot overrides); added Off-only
  `DefStore::is_skipped_or_inherited` refusal (`NotRead`) in `ow-attr`'s property/resolver readers so decode-skipped
  formula inputs (e.g. `RandomVariance`) cannot silently default; probed remote non-headless experience caps via a
  side-effect-free `ProbeCapWorld` + `load_free` so telemetry refusals leave global slot 0, RNG, loads, and heap
  unchanged while remote at-cap still succeeds; and scoped `ApplyExpPointsToExpLevel` preflight of snapshot fields and
  `PRI.LevelUpCount` to the branches that actually touch them.
- **Installed `--slice-gate` L3/L5 regression fix (Runner R JOB 159 `c106`):** Removed premature `resident(...)` calls
  on `BaseEnemyExperienceFormula` / `VehicleVSCharacterExpModifier` (`eval_init_struct_off`) and
  `ExpPointsRequiredForLevel` (`get_exp_points_required_for_level_off`) so `ow_attr::AttributeSystem::evaluate_init`
  lazy-loads cold `Origin::Resource` formula/attribute handles (`Init_BaseEnemyExperience`, etc.) inside `XpMarks`
  partial-write tracking (preserving `probe_exp_cap_side_effect_free_off`'s `load_free` guard, `slotless_refusal`, and
  Off decode-skip checks); added Off set-up `resolve_balanced_actor_tables` in `ow-combat::xp` + `slice_gate.rs`
  (matching `resolve_mind_tables` and `resolve_player_pawn_tables`) so `AwardCombatExperienceToParty`'s load-free
  `Engine.IBalancedActor` preflight sees resolved interface tables and loaded `GetExpLevel` code on `WillowAIPawn` and
  `WillowPlayerController`.
