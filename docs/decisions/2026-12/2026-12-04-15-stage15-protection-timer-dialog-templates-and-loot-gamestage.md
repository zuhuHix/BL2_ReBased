## 2026-12-04: Stage 15 protection timer wiring, dialog template events, and pawn loot game stage in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-STAGE15-AND-DIALOG-TEMPLATES, branched from
`origin/fix/rust-combat-add-modifier-prot-timer` (`963d3ca`). Clean room: implemented from
`docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (#833, sections 1 and 2), hub ruling `2026-12-04-11`,
`docs/verification/NATIVE_DOWN_TIMERS.md`, and `docs/verification/NATIVE_DAMAGE_DEATH.md` (stage 15) alone; this lane
did not read the executable, `local/analysis/`, Ghidra or REA output. No session was run. Every rule is UNVERIFIED in
the running game. Off only; Reference unchanged. Stage 10 of `shield_stage.rs`, `run.rs`, and link 13-14 bleed natives
are untouched.

- **What was decided**, in `ow-combat`:
  - **Stage 15 protection timer start (`protection_timer.rs`, `shield_stage.rs` stage 15, `damage.rs`):**
    - Extracted shared write-free, load-free, RNG-free `preflight_enable_with_health` / `check_enable_commit` /
      `commit_enable` helpers in `protection_timer.rs`.
    - In Off `AdjustDamage` stage 15 (`plan_protection`, `check_protection_commit`, `commit_protection`), when an AI
      hit would drop a `WillowPlayerPawn` below `max_health * ProtectionTimerThreshold` with `bIsProtectionTimerActive`
      false, preflight validates all `EnableProtectionTimer` preconditions (resident globals/definition, positive finite
      duration, finite pct/span, `Timers` service when `!bStatic`, and `Heap::check_write_in`) alongside stage 10,
      stage 13, and `DamageSummary` before any commit or RNG draw.
    - On commit, runs `EnableProtectionTimer` (`bIsProtectionTimerActive = true`, one-shot `ProtectionTimerElapsed`
      timer when `!bStatic`, `CrtStream::StatusEffect` draw, `MinimumHealthMaintainedByProtectionTimer = floor`),
      clamps the triggering hit so post-hit health does not drop below `floor`, and stores `ProtectionTimerReduction`
      and `FinalDamage` in `DamageSummary`.
  - **`WillowDialogGlobalsDefinition.TriggerTemplateEvent` and `StaticTriggerTemplateEvent` (`dialog_templates.rs`,
    wired from `go_down.rs` in place of the old `StaticTriggerTemplateEvent` refusal stub):**
    - Read-only, load-free preflight in Off (Reference binds nothing). Exact no-op (zero writes) when `EventTag` is
      None, `DefaultTemplateGroup` is None, or `GearboxGlobals.TheDialogManager` is absent or not a
      `WillowDialogManager` (and for `StaticTriggerTemplateEvent`, when globals, `TheGlobalsDefinition`, or `Dialog` is
      absent or not a `WillowDialogGlobalsDefinition`).
    - Per hub ruling `2026-12-04-11`, returns typed `NotRead` (`LIVE_DIALOG_MANAGER`) when both `DefaultTemplateGroup`
      and a resident `WillowDialogManager` are non-None.
  - **`WillowPawn` / `WillowPlayerPawn` / `WillowAIPawn` `GetGameStageForSpawnedInventory` and
    `SetGameStageForSpawnedInventory` (`loot_gamestage.rs`, wired from `go_down.rs`; `death.rs` keeps its Reference-only
    binding so Off has zero shadow):**
    - `WillowAIPawn`: reads scalar `IntProperty` `GameStageForSpawnedInventory` and clamps writes to `max(NewGameStage,
      1)` (`NewGameStage < 2 => 1`) after `Heap::check_write_in`.
    - `WillowPawn` and `WillowPlayerPawn`: `SetGameStageForSpawnedInventory` is an exact no-op; `GetGameStageForSpawnedInventory`
      returns scalar `GameStage`, except `WillowPlayerPawn` with `WorldInfo.GRI` (`WillowGameReplicationInfo`) where
      `CurrentPlaythrough.wrapping_add(1) > 2` and a resident `WillowPlayerController` returns `NotRead`
      (`UVHM_OVERPOWER_CHECK`).
- **Tests:** synthetic unit tests in `dialog_templates_tests.rs`, `loot_gamestage_tests.rs`, `shield_stage_tests.rs`,
  and `run/tests.rs` (including end-to-end `AdjustDamage` stage 15 arming, clamping, `ProtectionTimerReduction`, 2 s
  timer expiry, refusal atomicity, and Reference unchanged).
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
- **Review r1 (#837):** aligned stage 15 with `docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 2
  (decision `2026-12-04-19`; UNVERIFIED in game): entry guards check `!DamageInstigator.bIsPlayer` and bypass
  `DamageInstigator.Pawn` when `IsA(Engine.Vehicle)`; arming requires `cutoff > 1.0`, pre-hit `health >= cutoff`
  (blocking post-expiry re-arming on lethal hits), and post-hit `health - working < cutoff`; clamping computes
  `max(0.0, min(working, health - floor))`. Added `FinalDamage` to `damage::STAGE_FIELDS` so `check_stage_fields`
  rejects missing or fixed-array `FinalDamage` before reset or stage-15 arming/RNG; enforced strict scalar
  (`array_dim == 1`) readers on all five stage-15 fields; added a declared slot to `WillowDialogManager` in
  `dialog_templates_tests.rs` so the cold-manager test exercises residency refusal. Reference remains unchanged.
- **Review r2 (#837):** tightened stage 15's victim guard (`has_protection_timer_victim`) to require BOTH a resident
  `WillowGame.WillowPawn` (`DamagedWillowPawn`) AND a resolved `WillowGame.IProtectionTimer` interface via
  `Vm::implements_read_only` (with `resolve_player_pawn_tables` wired at set-up in `ow-cli`'s `slice_gate.rs` and
  refusing unresolved entries as `NotRead`, while non-`WillowPlayerPawn` `WillowPawn`s stay faithful to
  `protection_timer.rs` and never arm); moved the `IsProtectionTimerActive` check ahead of `GlobalsDefinition` and the
  three arming fields so an already-active timer clamps without reading `GlobalsDefinition`; checked `cutoff > 1.0` in
  extended precision (`f64::from(max_health) * f64::from(threshold) > 1.0`) while keeping `f32` `cutoff` for
  `health >= cutoff && remaining < cutoff`; and kept a non-empty shield pool in `run/tests.rs` so the shield-plan and
  hit-region-tracker refusal assertions both run. Reference remains unchanged; every rule remains UNVERIFIED in game.
- **Runner R `c76` follow-up (`go_down` link in `crates/ow-cli/src/cmd/slice_gate.rs`):** inserted `"tick:2.1"` between
  swing 1 and swing 2 of `go_down`. Observed on `c76`: swing 1 now arms the 2.0 s protection timer, so zero-delay swings
  2-3 stayed clamped at the floor (matching `NATIVE_DOWN_TIMERS.md:236`); `"tick:2.1"` lets `ProtectionTimerElapsed`
  fire before swing 2.
