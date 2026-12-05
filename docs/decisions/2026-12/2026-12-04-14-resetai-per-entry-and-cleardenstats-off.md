## 2026-12-04: ResetAI per-entry resets and ClearDenStats (Off)

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-RESET-AI-AND-CLEAR-DEN-STATS, stacked on
`origin/fix/rust-link14-bleed-natives` (`a070fd874`). Clean room: implemented strictly from
`docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` (#829, sections 2 and 4 only; section 3
`WillowPawn.OnShieldDepleted` and stage 10 shield depletion are intentionally excluded) and decision `2026-12-04-07`
(settled hub rulings). This lane did not read the executable or `local/analysis/`. No real-game session was run.
**Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` stays completely unchanged.

- **What was decided**, in `crates/ow-combat/src/reset_ai.rs` (registered in `ParityMode::Off`, keep-existing, called
  from `go_down::register`, replacing `bleed_natives`'s `AiRegistry` stub for `WillowGameInfo.ResetAI` and removing
  `links5_13_14::register`'s old empty-only `StatusEffectsComponent.ClearDenStats` binding so neither key is shadowed):
  - **`WillowGameInfo.ResetAI` and `IHealable` resets** (§2):
    - Walks the [`TargetableList`] VM service directly (reading an attached live `Engine.TargetableList`'s
      `FullTargetableList` array when present, else the harness entry list; never scanning `Actors::list()`).
    - Validates receiver `WillowGameInfo` residency and `bBossesRegenHealthOnReset` (scalar `PropKind::Bool`,
      `array_dim == 1`) even on an empty list.
    - Runs a strictly write-free, load-free, dispatch-free preflight across all entries before the first committed
      write: checks `WillowGame.IHealable` via load-free `Vm::implements_read_only` (refusing unloaded `IHealable` or
      unresolved interface-table entries with typed `NotRead`), refuses non-`WillowPawn` `IHealable` entries with typed
      `NotRead`, applies the boss gate (`bBossesRegenHealthOnReset` / `Controller` -> `WillowMind.AIClass.bBoss`, by
      fit) skipping boss AI completely (neither heal nor `OnReset`), follows `MyWillowMind -> AIComponent -> AIDef`,
      and gates healing on `AIDef == None || AIDef.bHealOnReset`.
    - Preflights and commits `FullyReplenishLife` (`HealthPool` refill via read-only residency-checked pool resolution
      with `KNOWN_HOOK_CLASSES` allow-list and finite `MinValue`/`MaxValue`, `MyHitRegionHelper.HitRegionDamageList`
      clear, AI `DrivenVehicle` `NotRead` refusal, AI `bInjured := 0`), `FullyReplenishShields` (skipped on
      `WillowAIPawn` when `BodyClass.bHideEmptyShieldBar` is true; includes `ShieldResourcePool` primed-state check
      across `EShieldPrimeMechanism` `0..=6` refusing toggles with typed `NotPorted` before any write),
      `RemoveAllStatusEffects` (reusing `bleed_natives`'s `ClearAllStatusEffects` preflight/commit), and
      `AIDef.OnReset(ConsumerHandle)` (checking `BehaviorProviderDefinition` / `AIBehaviorProviderDefinition` residency
      and refusing any `"OnReset"` sequence in preflight with typed `NotPorted`). Also binds standalone
      `WillowPawn`/`WillowAIPawn` `FullyReplenishLife`, `FullyReplenishShields`, and `RemoveAllStatusEffects`.
  - **Off spawn harness registration (hub ruling `2026-12-04-07`):** `crates/ow-combat/src/hit.rs` calls
    `crate::reset_ai::harness_register_targetable` in `spawn_player` and `adopt` in `ParityMode::Off` only, logging a
    harness input line (UNVERIFIED) and resolving `IHealable` interface tables at spawn time when a code layer is
    present. `ParityMode::Reference` is untouched.
  - **`StatusEffectsComponent.ClearDenStats`, `RemoveDenStat`, `WillowAIPawn.RemoveDenStat`, and
    `WillowAIPawn.TranslateToDenStat`** (§4):
    - Validates `ActiveStatusEffects` (struct array with scalar object `StatusEffectDefinition`) and `Owner` (scalar object);
      deduplicates active `StatusEffectType` bytes `1..=6` in `t = 1..=6` order and translates to `EDenStat` `2..=7`
      (`0` and unknown bytes map to `0` and are skipped even when a den tracks `0`).
    - Non-`WillowAIPawn` owners, `MyWillowMind == None`, absent [`PopulationMaster`], and unresolved or non-den
      opportunities return cleanly with zero writes.
    - When a resident `PopulationOpportunityDen` resolves via `PopulationMaster` / `PopulationOpportunityIndex` (by
      fit), preflights the primary den and strictly one-hop `SharedThreatDens` (ignoring `None` and self-entries, never
      recursing past one hop), checks `i32` underflow and dry-runs final `StatValue` writes via `Heap::check_write_in`,
      checks `PopulationAspect.DenStatRemoved` residency and loaded event lookup via `find_loaded_event`, then commits
      decrements and `DenStatRemoved(Pawn)` dispatch on `Aspect` and `Aspects` in engine order (marking any escaping
      `NotYet` after partial writes via `ow_world::pools::after_partial_writes`).
- **Tests (synthetic fixtures):** 16 synthetic unit tests in `crates/ow-combat/src/reset_ai_tests.rs` covering `#829` §5
  `ResetAI` items 1–7 and `ClearDenStats` items 1–7 on invented classes, unresolved interface-table refusal, production
  `go_down::register` wiring without shadowing, fixed-array `EventData2.EventName` rejection, and Reference unchanged.
- **Verified:** `cargo build --workspace -j 8` (0 warnings), `cargo test --workspace -j 8 --no-fail-fast` (4,254 passed,
  0 failed, 59 ignored), `python tests/crate_edges_test.py` (19/19 OK), `tools/leak_gate.py` (0 errors, 0 warnings), and
  `tools/decisions_index.py --check --baseline origin/main` (OK).
- **Not verified:** everything in the running game.
- **Sensitive files:** none.
