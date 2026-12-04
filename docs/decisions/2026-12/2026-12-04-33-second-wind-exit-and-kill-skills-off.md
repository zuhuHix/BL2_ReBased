## 2026-12-04: Clean-room Second Wind exit, kill-skill activation, and headless presentation stand-ins in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-SECOND-WIND-EXIT-AND-KILL-SKILLS, branched from `origin/main`
(`0c70b77e0`). Clean room: implemented from `docs/verification/NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` (PR #851,
decision `2026-12-04-29`, sections 3 and 4) and Hub rulings 1 and 2 (`2026-12-04-29`, extending `2026-12-04-05`) alone;
this lane did not read the executable, `local/analysis/`, Ghidra, or REA output. No real-game session was run. Every Off
rule is UNVERIFIED in the running game. `ParityMode::Reference` is completely unchanged.

- **What was decided**, in `ow-combat` (`crates/ow-combat/src/second_wind.rs`, `crates/ow-combat/src/second_wind_tests.rs`,
  and a 1-line `pub mod second_wind;` in `crates/ow-combat/src/lib.rs`, with zero edits to `go_down.rs`, `damage.rs`,
  `shield_stage.rs`, `xp.rs`, `ow-cli`, or `ow-mission`):
  - **`Actor.SetCanTarget(bool)`:** validates receiver residency, `Engine.Actor` class, bool argument, scalar bool
    `bCanTarget`, and `Heap::check_write_in` before writing `Actor.bCanTarget` with zero other mutations.
  - **`WillowPawn` / `WillowPlayerPawn` / `WillowAIPawn` `SetRevivePct(float)` and `GetRevivePct()`:** base `WillowPawn`
    returns `0.0` / no-op; `WillowPlayerPawn` reads and writes `WillowPlayerReplicationInfo.RevivePct` (`-1.0` on Second
    Wind exit and non-increasing writes never trigger dialog), gating the authority upward-threshold `DET_HealedPlayer`
    dialog trigger (`HealedPlayerReviveTriggerValue` + resident `WillowDialogManager`) under Hub ruling 1 while always
    committing `PRI.RevivePct` when allowed (refusing write-free with typed `NotPorted` when opt-in is off);
    `WillowAIPawn` reads and writes its own `RevivePct` float (`UNVERIFIED` (fitted)).
  - **`WillowPlayerController.NotifyInstinctSkillAction(EInstinctSkillActions)`:** preflights receiver residency,
    `WillowPlayerController` class, byte argument, and controller fields (`KillSkillTimeRemaining`,
    `DurationOfLastKillSkillActivation`, `KillSkillDurationMultiplier` as float or float attribute, `PlayerSkillTree`,
    all `UNVERIFIED` (fitted), plus `bNetDirty`). Action `!= 2` (`ISA_KilledEnemy`) returns immediately with zero writes.
    Action `2` queries `PlayerSkillTree.HasTrainedASkillOfType(3)` via load-free method lookup: with no Kill skills,
    zeroes `KillSkillTimeRemaining` and invokes `UpdateKillSkills(false)` only when previously positive; with a Kill
    skill, computes `GlobalsDefinition.KillSkillDurationsPerPlayers[EffectiveNumPlayers - 1] *
    KillSkillDurationMultiplier` (fallback `EffectiveNumPlayers = 1` when world/game is absent, `0.0` when globals are
    absent or index is out of range), writes `KillSkillTimeRemaining`, sets `DurationOfLastKillSkillActivation` and
    invokes `UpdateKillSkills(true)` on activation from `<= 0.0` (rolling back `KillSkillTimeRemaining` to `0.0` if
    `UpdateKillSkills(true)` returns false), and marks `bNetDirty = true`.
  - **Explicit opt-in headless Off presentation and telemetry stand-ins (Hub rulings 1 and 2 of `2026-12-04-29`):**
    `second_wind::enable_headless_second_wind_presentation_no_op(&mut vm)` (Off only; refused in `Reference` and if
    called twice) logs a setup harness-input line and enables labelled UNVERIFIED harness-input no-op stand-ins for
    `WillowHUDGFxMovie.DisplaySecondWind`, `WillowHUDGFxMovie.DisplayGenericRevive`,
    `WillowPawn.SetInstanceDataOwnerVisibility` (clean no-op when no `PrimitiveComponent` entries exist),
    `WillowPlayerPawn.UpdateInjuredOverrideAnimNode` (clean no-op when `Mesh` is `None`),
    `WillowPlayerStats.IncrementPlayerSecondWindStat`, and `WillowPlayerPawn.SetRevivePct`'s authority upward-threshold
    dialog trigger. Without opt-in, every non-empty stand-in refuses write-free with typed `NotYet { NotPorted }`.
  - **`LocalPlayer.ClearPostProcessSettingsOverride(optional float)`:** stays typed `NotYet { NotRead }` whenever a
    resident `LocalPlayer` is present, even when `HeadlessSecondWindPresentationNoOp` is enabled.
  - **Clean registration:** `second_wind::register(&mut vm)` binds all 14 unique keys in `ParityMode::Off` only
    (keep-existing via `bind_fn`, zero duplicate keys against existing packs; `ParityMode::Reference` binds nothing).
- **Tests** (`crates/ow-combat/src/second_wind_tests.rs`): 14 synthetic tests covering §4 test oracles 6-9, write-free
  and load-free preflight rejections (`array_dim != 1`, non-finite floats, mistyped receivers, unloaded objects),
  partial-writes prefix on `UpdateKillSkills` `NotYet`, `LocalPlayer.ClearPostProcessSettingsOverride` staying `NotRead`
  under opt-in, duplicate-key / pack-coexistence safety, and `ParityMode::Reference` invariance.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game (and fitted
  field identities `WillowAIPawn.RevivePct`, `KillSkillTimeRemaining`, `DurationOfLastKillSkillActivation`,
  `KillSkillDurationMultiplier`, and `PlayerSkillTree`).
- **Sensitive files:** none.
