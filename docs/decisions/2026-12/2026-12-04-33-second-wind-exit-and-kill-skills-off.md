## 2026-12-04: Clean-room Second Wind exit, kill-skill activation, and headless presentation stand-ins in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-SECOND-WIND-EXIT-AND-KILL-SKILLS, branched from `origin/main`
(`0c70b77e0`). Clean room: implemented from `docs/verification/NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` (PR #851,
decision `2026-12-04-29`, sections 3 and 4) and Hub rulings 1 and 2 (`2026-12-04-29`, extending `2026-12-04-05`) alone;
this lane did not read the executable, `local/analysis/`, Ghidra, or REA output. No real-game session was run. Every Off
rule is UNVERIFIED in the running game. `ParityMode::Reference` is completely unchanged.

- **What was decided**, in `ow-combat` (`crates/ow-combat/src/second_wind.rs`, `crates/ow-combat/src/second_wind_tests.rs`,
  `crates/ow-combat/src/lib.rs`, `crates/ow-combat/src/go_down.rs`, `crates/ow-combat/src/down.rs`,
  `crates/ow-combat/src/down/tests.rs`, `crates/ow-combat/src/hit.rs`, `crates/ow-combat/src/l13_injured_tail.rs`,
  `crates/ow-combat/src/l13_injured_tail_tests.rs`), `ow-skills` (`crates/ow-skills/src/tree.rs`,
  `crates/ow-skills/src/tree/init.rs`), and `ow-cli` (`crates/ow-cli/src/cmd/combat/pack_wiring_tests.rs`, with zero
  edits to `damage.rs`, `shield_stage.rs`, `xp.rs`, or `ow-mission`):
  - **`Actor.SetCanTarget(bool)`:** validates receiver residency, `Engine.Actor` class, bool argument, scalar bool
    `bCanTarget`, and `Heap::check_write_in` before writing `Actor.bCanTarget` with zero other mutations.
  - **`WillowPawn` / `WillowPlayerPawn` / `WillowAIPawn` `SetRevivePct(float)` and `GetRevivePct()`:** base `WillowPawn`
    returns `0.0` / no-op; `WillowPlayerPawn` reads and writes `WillowPlayerReplicationInfo.RevivePct` (`-1.0` on Second
    Wind exit and non-increasing or non-authority writes commit directly), gating the authority upward-crossing
    (`pct > old_pct`) dialog trigger under Hub ruling 1 without reading unread dialog/threshold fields (refusing
    write-free with typed `NotRead` when opt-in is off, or logging `UNVERIFIED: threshold field unread in #851 §3.2.2`
    and committing `PRI.RevivePct` when enabled); `WillowAIPawn` reads and writes its own `RevivePct` float
    (`UNVERIFIED` (fitted)).
  - **`WillowPlayerController.NotifyInstinctSkillAction(EInstinctSkillActions)`:** validates receiver residency,
    `WillowPlayerController` class, byte argument, and enum resolution for `ISA_KilledEnemy` first; every non-kill
    action (including `ISA_FriendWentDown` == 10) returns immediately with zero writes without reading kill-skill
    fields. On `ISA_KilledEnemy`, validates controller fields (`KillSkillTimeRemaining`,
    `DurationOfLastKillSkillActivation`, `KillSkillDurationMultiplier` as float or float attribute, `PlayerSkillTree`,
    all `UNVERIFIED` (fitted), plus `bNetDirty`), queries `PlayerSkillTree.HasTrainedASkillOfType(3)` via load-free
    method lookup (snapshotting mutation counters before dispatch so any override write marks subsequent `NotYet`
    refusals `after_partial_writes`): with no Kill skills, zeroes `KillSkillTimeRemaining` and invokes
    `UpdateKillSkills(false)` only when previously positive; with a Kill skill, computes
    `GlobalsDefinition.KillSkillDurationsPerPlayers[EffectiveNumPlayers - 1].Duration * KillSkillDurationMultiplier`
    (validating `WillowGame.GlobalsDefinition.KillSkillDuration` struct identity plus both `Players` and `Duration`
    slots; fallback `EffectiveNumPlayers = 1` when world/game is absent, `0.0` when globals are absent or index is out
    of range), writes `KillSkillTimeRemaining`, sets `DurationOfLastKillSkillActivation` and invokes
    `UpdateKillSkills(true)` on activation from `<= 0.0` (rolling back `KillSkillTimeRemaining` to `0.0` if
    `UpdateKillSkills(true)` returns false), and marks `bNetDirty = true`.
  - **Explicit opt-in headless Off presentation and telemetry stand-ins (Hub rulings 1 and 2 of `2026-12-04-29`):**
    `second_wind::enable_headless_second_wind_presentation_no_op(&mut vm)` (Off only; refused in `Reference` and if
    called twice) logs a setup harness-input line and enables labelled UNVERIFIED harness-input no-op stand-ins for
    `WillowHUDGFxMovie.DisplaySecondWind`, `WillowHUDGFxMovie.DisplayGenericRevive`,
    `WillowPlayerStats.IncrementPlayerSecondWindStat`, and `WillowPlayerPawn.SetRevivePct`'s authority upward-threshold
    dialog trigger (`WillowPawn.SetInstanceDataOwnerVisibility` and `WillowPlayerPawn.UpdateInjuredOverrideAnimNode` are
    owned exclusively by `l13_injured_tail` from PR `#881`). Without opt-in, every non-empty stand-in refuses write-free
    with typed `NotYet { NotPorted }`.
  - **`LocalPlayer.ClearPostProcessSettingsOverride(optional float)`:** stays typed `NotYet { NotRead }` whenever a
    resident `LocalPlayer` is present, even when `HeadlessSecondWindPresentationNoOp` is enabled.
  - **Production wiring & Reference preservation:** `go_down::register` calls `second_wind::register(&mut vm)` so
    `ow_combat::hit::Pack` binds all 12 unique `second_wind` keys cleanly in `ParityMode::Off` with zero shadowed keys
    (the 6 prior lenient stand-ins in `down.rs` and `hit.rs` are gated to `ParityMode::Reference` only, keeping
    Reference unchanged), and `ow_skills::tree::register_has_trained_a_skill_of_type` binds
    `WillowGame.PlayerSkillTree.HasTrainedASkillOfType` idempotently across both `tree::Pack` and `tree::init::Pack` so
    `ow-cli`'s Off combat world binds it with zero duplicate keys and zero `native_shadows()`.
- **Tests** (`crates/ow-combat/src/second_wind_tests.rs`, `crates/ow-combat/src/down/tests.rs`): 14 synthetic tests in
  `second_wind_tests.rs` plus `can_target_and_the_revive_percentage` in `down/tests.rs` covering §4 test oracles 6-9,
  write-free and load-free preflight rejections (`array_dim != 1`, non-finite floats, mistyped receivers, unloaded
  objects), partial-writes prefix on `UpdateKillSkills` `NotYet`, `LocalPlayer.ClearPostProcessSettingsOverride` staying
  `NotRead` under opt-in, `#851` §2.3 `DamageCauserType` classification and silent no-ops, `hit::Pack`-alone Off
  wiring, and `ParityMode::Reference` invariance.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game (fitted
  field identities `WillowAIPawn.RevivePct`, `KillSkillTimeRemaining`, `DurationOfLastKillSkillActivation`,
  `KillSkillDurationMultiplier`, and `PlayerSkillTree`; unread dialog/threshold field in `#851` §3.2.2; unread
  owner-visibility ignore flag field name in `#851` §3.2.5).
- **Sensitive files:** none.
- **Review r1 (#855, 2026-12-04):**
  - **HIGH-1 & HIGH-2 (`go_down.rs`, `down.rs`, `hit.rs`, `down/tests.rs`, `second_wind_tests.rs`):** wired
    `crate::second_wind::register(vm)?` in `go_down::register` and gated the 6 prior lenient stand-ins in `down.rs`
    (`Actor.SetCanTarget`, `WillowPawn`/`WillowPlayerPawn` `SetRevivePct`/`GetRevivePct`) and `hit.rs`
    (`WillowPlayerController.NotifyInstinctSkillAction`) to `ParityMode::Reference` only so `hit::Pack` binds all 14
    strict `second_wind` rules in Off with zero shadowing while leaving Reference byte-for-byte unchanged. Updated
    `down/tests.rs` and `second_wind_tests.rs` to test `hit::Pack` alone in both modes.
  - **MED-3 (clean room, `second_wind.rs`, `second_wind_tests.rs`):** removed the undocumented dialog/threshold field
    names from `SetRevivePct`; authority upward crossings (`new_pct > old_pct`) refuse write-free with typed `NotRead`
    when opt-in is off and log Hub ruling 1 (`UNVERIFIED: threshold field unread in #851 §3.2.2`) + commit when on.
  - **MED-4 (`second_wind.rs`, `second_wind_tests.rs`):** aligned `IncrementPlayerSecondWindStat` with `#851` §2.3
    `DamageCauserType` classification (values 1-7 and 12-16 and status elements 1/2/4 log under Ruling 2; values 0 and
    8-11 and non-matching status elements are silent no-ops).
  - **LOW-5 (`second_wind.rs`):** documented that `#851` §3.2.5's per-entry owner-visibility ignore flag on
    `ComponentData` is unread (no field name recorded; conservatively counts resident `PrimitiveComponent` entries).
  - **LOW-6 (`second_wind.rs`):** added comment noting `HasTrainedASkillOfType` runs before write dry-runs under the
    assumption its target native is read-only.
- **Unification with PR `#881` (`l13_injured_tail.rs`, 2026-12-05, merge of `origin/main` `522a8f0`):**
  - Eliminated all 3 shared native keys between `second_wind` and `l13_injured_tail` with zero `native_shadows()` in
    both registration orders (`ParityMode::Off` only; `ParityMode::Reference` unchanged):
    - `WillowPawn.SetInstanceDataOwnerVisibility` and `WillowPlayerPawn.UpdateInjuredOverrideAnimNode` are owned
      exclusively by `l13_injured_tail` (removed duplicates from `second_wind`, leaving 12 unique keys in
      `second_wind::ALL_KEYS`).
    - `WillowPlayerController.NotifyInstinctSkillAction` is owned exclusively by `second_wind` (full `ISA_KilledEnemy`
      implementation; removed `l13_injured_tail`'s temporary `NotRead` stub and updated `l13_injured_tail_tests.rs`).
- **Review r2 (#855, 2026-12-05):**
  - **HIGH (`ow-skills/src/tree.rs`, `ow-skills/src/tree/init.rs`, `ow-cli/src/cmd/combat/pack_wiring_tests.rs`):**
    added idempotent `ow_skills::tree::register_has_trained_a_skill_of_type` (marker service matching
    `register_all_skills_of_type`) called by both `tree::Pack` and `tree::init::Pack` so `ow-cli`'s Off combat world
    binds `PlayerSkillTree.HasTrainedASkillOfType` with zero duplicate keys and zero `native_shadows()`, plus added
    an Off combat-world kill-path test.
  - **MED-2 (`second_wind.rs`, `l13_injured_tail_tests.rs`):** restored `#881` `ISA_KilledEnemy` enum resolution and
    immediate return for non-kill actions (including `ISA_FriendWentDown` == 10) before reading kill-skill fields;
    restored the minimal L13 test fixture without kill-skill properties.
  - **MED-3 (`second_wind.rs`, `second_wind_tests.rs`):** snapshotted `Counters::read(vm)` before dispatching
    `HasTrainedASkillOfType` and wrapped all post-dispatch errors through `counted_prefix` so an override mutation
    marks any subsequent `NotYet` refusal `after_partial_writes`.
  - **MED-4 (`second_wind.rs`, `second_wind_tests.rs`):** validated `WillowGame.GlobalsDefinition.KillSkillDuration`
    struct identity and checked each selected row's `s.ty == elem_sid` plus both `Players` and `Duration` slots.
  - **MED-5 (`second_wind.rs`, `second_wind_tests.rs`):** refused non-`Engine.Actor` `DamageCauser` interface
    implementers write-free with typed `NotYet { NotRead }` where `#851` §2.3's interface-to-actor getter is
    unavailable instead of silently falling through to `Unknown`.
  - **LOW-6 (this decision file):** removed the two `#881`-owned natives from the Second Wind summary, corrected
    14 -> 12 keys, and recorded `.Duration` in the duration formula.
