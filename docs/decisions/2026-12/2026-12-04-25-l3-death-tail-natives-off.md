## 2026-12-04: L3/L5 death-tail natives and swapped tech-death status mapping in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-L3-DEATH-TAIL, branched from `origin/main` (`8bda5b94f`).
Clean room: implemented solely from the tracked verification notes
`docs/verification/NATIVE_L3_DEATH_TAIL.md` (PR #843, decision `2026-12-04-21`),
`docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 3 (PR #841),
`docs/verification/NATIVE_AI_MELEE.md`, and `docs/verification/NATIVE_AI_AWARENESS.md`; this lane did not read
`Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No real-game session was run. **Every rule is UNVERIFIED in
the running game.** `ParityMode::Reference` is unchanged.

- **Problem:** Past `MountDeathNotify` (#826), slice links 3 (`kill_enemy`) and 5 (`loot_drop_on_kill`) hit unbound
  or incomplete L3/L5 death-tail natives (`WillowPawn.IsCharmed`, `Pawn.IsChampion`, `WillowPawn.PlayTechDeath`,
  `WillowPawn.GetTechDeathIndexForDamageType`, `WillowMind.ActivateEventRule`, `WillowAIPawn.CheckInjured`,
  `AIComponent.SetTarget`, and `WillowAIComponent.ClearState`).
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **Shared `ITargetable.IsChampion` helper (`crates/ow-attr/src/value_resolvers/targetable.rs`, `mod.rs`):**
    exported `is_champion_off` (and included `GearboxFramework.GearboxPawn` alongside `Engine.Pawn`,
    `WillowGame.WillowPawn`, and `WillowGame.WillowPlayerPawn` as non-champion) so `TargetableAttributeValueResolver`
    and `Pawn.IsChampion` share one pure-read implementation.
  - **L3/L5 death-tail bindings (`crates/ow-combat/src/l3_death_tail.rs`, registered in `go_down.rs` and `lib.rs`):**
    1. `WillowGame.WillowPawn.IsCharmed`: pure read of scalar `CharmedParent != None` after residency check.
    2. `Engine.Pawn.IsChampion` (plus `WillowAIPawn` / `WillowVehicle`): delegates to `targetable::is_champion_off`
       (`false` on `Pawn`..`WillowPlayerPawn`; `BalanceDefinitionState.BalanceDefinition.Champion` on `WillowAIPawn`;
       `NotRead` on unread subclasses such as `WillowVehicle`).
    3. `WillowGame.WillowPawn.GetTechDeathIndexForDamageType` (replacing `go_down.rs`'s partial placeholder):
       implements `#841` section 3's exact swapped `DamageType -> EStatusEffectType` table (`1 -> 1 Ignite`,
       `2 -> 3 Shock`, `4 -> 2 Corrosive`, `7 -> 4 Amp`), scanning resident `StatusEffectComp.ActiveStatusEffects`
       and `MyDeathDef.TechDeaths[*].DamageTypeTriggers`.
    4. `WillowGame.WillowPawn.PlayTechDeath`: early-exits `false` when `MyDeathDef == None` or `bGibbed`; computes and
       writes `ForceTechDeathIndex` via `GetTechDeathIndexForDamageType` (wrapping `-1` to `255`) when out of range;
       returns `false` on normal kills (`ForceTechDeathIndex >= TechDeaths.Length`); refuses `NotRead` (with
       `after_partial_writes` when `ForceTechDeathIndex` was written) on active tech deaths.
    5. `GearboxFramework.GearboxMind.ActivateEventRule` and `WillowGame.WillowMind.ActivateEventRule`: returns `false`
       cleanly when `MyRuleEngine == None` and (on `WillowMind`) `AIComponent` is absent, unbound (`AI == None`), or
       `AIDef == None`; refuses `NotRead` on populated paths.
    6. `WillowGame.WillowAIPawn.CheckInjured`: checks `bDeleteMe || bIsDead` first and returns immediately with zero
       writes (L3/L5 post-death path); on live pawns walks `BodyClass` via `bInjuredUseParent` /
       `AnimationParentBody` (cycle-guarded), checks `bCanBeInjured` and `GetHealth() / GetMaxHealth() <
       InjuredHealthPct`, no-ops when no transition is needed, and refuses `NotRead` on live transitions.
    7. `GearboxFramework.AIComponent.SetTarget` and `GearboxFramework.AIComponent.ClearState` /
       `WillowGame.WillowAIComponent.ClearState`: exact zero-write no-ops on unchanged target / idle component when
       neither `TargetLeader` nor `FormationLeader` points at `self`, refusing `NotRead` before any write on active
       target changes, active AI state teardown, or self-pointing `TargetLeader` / `FormationLeader` links (gated on
       `NATIVE_AI_AWARENESS.md`'s undecoded shutdown state).
- **Tests (synthetic fixtures):**
  - `crates/ow-combat/src/l3_death_tail_tests.rs` (7 test functions): `IsCharmed` across `WillowPawn` /
    `WillowPlayerPawn` / `WillowAIPawn`, `IsChampion` across all pawn classes + `WillowVehicle` `NotRead`,
    `GetTechDeathIndexForDamageType` swapped Shock/Corrosive mapping (`2->3` not `2`, `4->2` not `3`, `1->1`, `7->4`),
    `PlayTechDeath` normal kills (`false` + `ForceTechDeathIndex=255`) vs active tech-death `NotRead` with
    `after_partial_writes`, `ActivateEventRule` empty vs populated `MyRuleEngine` / `AIComponent`, `CheckInjured`
    dead early exit + live parent walk + threshold no-op vs transition `NotRead`, `SetTarget` & `ClearState` idle vs
    active, non-resident receivers (`NotRead`), and `ParityMode::Reference` unchanged.
  - Updated `crates/ow-combat/src/go_down/tests.rs::tech_death_kinds_and_the_missing_component` for resolved empty
    `ActiveStatusEffects` returning `-1`.
- **Verified:** automated workspace build and tests (including `ow-cli` `pack_wiring_tests`),
  `tests/crate_edges_test.py`, `tools/leak_gate.py`, and `tools/decisions_index.py` (counts in the lane hand-back).
- **Not verified:** every rule remains UNVERIFIED in the running game; active tech-death `ProcessEvent`, populated
  `RuleEngine` / `AIDef.States` dispatch, live `CheckInjured` transitions, and active `SetTarget` / `ClearState`
  teardown remain `NotRead`.
- **Sensitive files:** none.
- **Review r1 (#847, 2026-12-04):**
  - `l3_death_tail.rs` (`ai_clear_state`): gated clearing self-pointing `TargetLeader` / `FormationLeader` links on
    `NATIVE_AI_AWARENESS.md`'s shutdown-state condition; because that shutdown flag is not yet decoded/modelled,
    self-pointing links return `NotRead` before either write, while non-self-pointing links remain a zero-write no-op.
  - `l3_death_tail.rs` (`activate_event_rule`): verifies `AIComponent.AI` residency and read-only `IAIInterface`
    implementation (`Vm::plain_interface_read_only`) before refusing with `NotRead`, returning `false` cleanly when
    the referenced object does not implement `IAIInterface`.
  - `l3_death_tail.rs` (`check_injured`): resolves both `GetHealth` and `GetMaxHealth` through load-free
    `Vm::find_loaded_method` before invoking either, returning `NotRead` without loading class code when unloaded.
  - `l3_death_tail.rs` (`struct_field`) & `targetable.rs` (`field`, `struct_field`): validate `array_dim == 1` on
    nested tech-death struct fields and champion helper fields before reading slots.
  - `l3_death_tail_tests.rs`: switched subclass tests to inherited method lookup (`find_method`), started the
    `PlayTechDeath` normal-kill test at non-255 (`5`) asserting committed write count `+1`, and added synthetic tests
    for all four MED findings.
- **Review r2 (#847, 2026-12-04):**
  - `l3_death_tail.rs` (`activate_event_rule`): require a defined `GearboxFramework.IAIInterface` layout
    (`classes.get_layout(id).is_some_and(|l| l.is_defined())`) before calling `plain_interface_read_only`, returning
    `NotRead` with zero loads/writes when `IAIInterface` is cold/declared-only; added synthetic cold-`IAIInterface` test.
  - `l3_death_tail_tests.rs`: added a spy `GetHealth` + unavailable `GetMaxHealth` test confirming 0 `GetHealth` calls
    and 0 class-code loads; replaced discarded `let _ = vm.declare_method(...)` with unwrapped base-method registration
    while exercising both inherited subclass lookup and explicit subclass bindings (`WillowAIPawn.IsChampion`,
    `WillowVehicle.IsChampion`, `WillowMind.ActivateEventRule`, `WillowAIComponent.ClearState`).
  - Updated the main `ClearState` description above to match the r1 shutdown-gate `NotRead` rule.
