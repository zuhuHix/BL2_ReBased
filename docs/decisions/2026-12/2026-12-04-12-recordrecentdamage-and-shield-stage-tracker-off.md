## 2026-12-04: RecordRecentDamage and shield-stage RecentDamage tracker in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-RECENT-DAMAGE-SHIELD, branched from
`origin/fix/rust-links-5-13-14-tail` (`a4f761df8`). Clean room: implemented from
`docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` (#827, section 3) and decision `2026-12-04-05` alone; this
lane did not read the executable, `local/analysis/`, Ghidra or REA output. No session was run. Every rule is UNVERIFIED
in the running game. Off only; Reference unchanged. `crates/ow-combat/src/run.rs` and link 13-14 bleed natives are not
touched here.

- **What was decided**, in `ow-combat` (`recent_damage.rs`, `shield_stage.rs`, `damage.rs`, `hit.rs`):
  - **`Engine.DamageTypeDefinition.RecordRecentDamage`** (`recent_damage::record_recent_damage_off`, dispatched in Off
    from `hit.rs` while Reference keeps its existing behavior unchanged): write-free, load-free preflight enforcing the
    exact struct type `Engine.DamageTypeDefinition.RecentDamageTracker`, `array_dim == 1` on any aliased destination
    property (`NativeCall::arg_property(0)`) and on `TotalDamage`, `HealthDamage`, and `ShieldDamage`, finite `Damage`,
    stored floats, and computed sums, and `NativeCall::check_out(0, &updated)` (mapping malformed out storage to
    `VmError::Script`) before committing `c.set_out(0, updated)`. Arguments 2 and 3 (`DamageInstigator`,
    `DamageTypeDefinition`) are ignored without loading.
  - **Shield-stage `AdjustDamage` tracking** (`shield_stage.rs` and `damage.rs`):
    - Replaces `#822`'s conservative `TRACKER` refusal on positive non-depleting shield hits with full write-free,
      load-free preflight and commit of `DamagedPawn.RecentDamage` (`TotalDamage += dealt`, `ShieldDamage += dealt`)
      when `WillowDamageTypeDef` is non-None, plus finite positive `max_shield > 0.0` and finite
      `DamageSeverityPercent = dealt / max_shield` validation (`VmError::Script` on fixed arrays, wrong struct type,
      non-finite/overflowing sums, or non-positive/non-finite `max_shield`).
    - Preflights `Controller.NotifyRecentDamage`: None -> no-op; non-resident -> `NotRead` (never loaded); `WillowMind`
      -> checks `MyWillowPawn` (or `Pawn`) -> `WillowAIPawn.PlayerMaster` (None -> no-op; `WillowPlayerController` ->
      player case); non-player `Controller` -> no-op; `WillowPlayerController` -> logged harness no-op when
      `HeadlessRecentDamageHudNoOp` is explicitly enabled (hub ruling `2026-12-04-05`), else typed `NotRead`
      (`HUD_FEEDBACK`).
    - Preserves `#822`'s unresolved shield-penetration refusal (`SHIELD_PENETRATION`) for player bullet hits before any
      shield-stage write; `HeadlessRecentDamageHudNoOp` never bypasses it.
- **Tests** (`recent_damage_tests.rs`, `shield_stage_tests.rs`, `run/tests.rs`): synthetic tests covering `#827` section
  7 items 1 to 6 (`RecordRecentDamage` health/shield/omitted paths, ignored cold objects, fixed arrays via bytecode out
  alias and struct field, non-out declaration, wrong struct type, non-finite/overflow, shield-stage AI hit committing
  `RecentDamage` and `DamageSeverityPercent`, `WillowDamageTypeDef` None, unloaded objects, `WillowPlayerController` and
  `WillowMind.PlayerMaster` HUD toggle vs preserved bullet shield-penetration refusal, invalid `max_shield`, and
  Reference unchanged).
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
- **Review r1 (#834):** rebased cleanly onto `origin/main` (`8bda5b94f`, keeping both `protection_timer` and
  `recent_damage` in `crates/ow-combat/src/lib.rs`); gated shield-stage `RecentDamage` and resist feedback on the cast
  `WillowGame.WillowDamageTypeDefinition` (`WillowDamageTypeDef`), not base `Engine.DamageTypeDefinition`; read
  `WillowDamagePipeline.ResistDamageReductionThreshold` as a strict scalar float and evaluated resist feedback
  independently of positive absorption, emitting resist-then-absorption headless log lines in order; derived
  `RecentDamage`, `DamageSeverityPercent`, and absorption notify from the preflighted actual stored shield delta
  `S_before - S_after` (matching `ow_world::pools::stored_value` clamping, integer truncation, and authority); required
  `DamageSeverityPercent` as a declared scalar float (`array_dim == 1`) on `DamageEventSummary` before committing a
  positive shield hit (`check_severity_field`); added `NativeCall::arg_out_array_dim` in `ow-vm/src/api.rs` so nested
  `Place::In` fixed-array aliases (`Holder.Trackers[0]`) are also rejected as `VmError::Script`; and exercised
  production `hit::Pack` in the Reference-mode test. Reference remains unchanged; every rule remains UNVERIFIED in
  game.
- **Review r2 (#834):** read `ShieldDamageModifier` only from the cast `WillowGame.WillowDamageTypeDefinition`
  (`willow_dt`, defaulting to `1.0` when `willow_dt` is `None`) so a base `Engine.DamageTypeDefinition` without
  `ShieldDamageModifier` absorbs with factor `1.0` and skips `RecentDamage` and resist notify; moved
  `ShieldDamageModifier` onto `WillowGame.WillowDamageTypeDefinition` in the synthetic fixtures (`recent_damage_tests.rs`,
  `shield_stage_tests.rs`, `run/tests.rs`); and added rejection tests for `ResistDamageReductionThreshold` declared as
  a fixed array, non-float, or holding non-finite values (`NaN`, `inf`, `-inf`) with zero writes. Reference remains
  unchanged; every rule remains UNVERIFIED in game.
