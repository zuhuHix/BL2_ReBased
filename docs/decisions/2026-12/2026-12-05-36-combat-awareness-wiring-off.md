## 2026-12-05: Wire `ow_ai::awareness::vm::Pack`, `CombatAwarenessHost`, and `adopt` `AIDef`/`TargetingDef` binding in Off

AI-assisted (Antigravity). Lane `IMPL-COMBAT-AWARENESS-WIRING` (`fix/rust-combat-awareness-wiring`), wiring the existing
`ow_ai::awareness::vm::Pack` (`NATIVE_AI_AWARENESS.md`, partly confirmed live in `AI_AWARENESS_LIVE.md`) into the Off
combat slice world per approved Hub Ruling L3-R1. No executable, `local/analysis/`, Ghidra, or REA output was read. No
new dependency (`ow-cli` already depends on `ow-ai`) and no loosened bounds check.

- **Why:** Vertical-slice link 3 (`kill_enemy`) cleared `WillowAIPawn.AddHitLocation` cleanly and reached
  `WillowMind.NotifyAttackedBy(object,bool)` inside `WillowAIPawn.TakeDamage`. `WillowMind.NotifyAttackedBy`,
  `WillowMind.IsAwareOfTarget`, and `WillowAIComponent.GetThreatLevel` are already implemented in
  `crates/ow-ai/src/awareness/vm.rs` and just needed Off-only pack registration, `AIDef`/`TargetingDef` binding during
  `adopt`, and a `Host` adapter in `slice_gate::run_combat`.
- **Cooked UPK verification (`Ice_Dynamic.upk`, `GearboxFramework.upk`, `Engine.upk`):**
  - `GD_PrimalBeastBaby.Character.CharClass_PrimalBeastBaby` (`baby` in L3) sets `AIDef =
    GD_PrimalBeastBaby.Character.AIDef_PrimalBeastBaby`, whose `TargetingDef = GD_AI_Targeting.Targeting_ShortRange`
    (in `GearboxFramework.upk`, export 7085).
  - All 5 `Knowledge` iterators (`WillowTI_CalcThreat`, `WillowTI_CalcCanFire`, `WillowTI_CalcExposure`,
    `WillowTI_CalcDistances`, `WillowTI_CalcCombat`) and all 6 `Prioritization` iterators
    (`WillowTI_PrioritizeIdle`, `WillowTI_PrioritizeAttacking`, `TargetIteratorPrioritizeNearbyTarget`,
    `TargetIteratorPrioritizeExposedTargets`, `TargetIteratorPrioritizePreviousTarget`, `TI_PrioritizeBonus`) on
    `Targeting_ShortRange` are already implemented in `ow_ai::awareness::vm::settings()`, and `CanTargetIf` /
    `StopTargetingIf` / `CanTargetFriendliesIf` are all `None`.
  - Verified `Actor.bCanTarget` (`BoolProperty`; `Default__Pawn.bCanTarget == true`), matching `ow-combat/src/down.rs`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; every new harness binding UNVERIFIED):**
  - `crates/ow-cli/src/cmd/combat.rs` (`world`, Off only): registers `ow_ai::awareness::vm::Pack` with zero native
    shadows (`ParityMode::Reference` unchanged). Callers that do not call `ow_ai::awareness::vm::install` still get
    honest `NotYet { LayerAbsent }`.
  - `crates/ow-combat/src/hit.rs` (`adopt`, Off only): right after instantiating `WillowAIComponent`, loads and binds
    `AIComponent.AIDef` from `AIClass.AIDef` and `AIComponent.TargetingDef` from `AIDef.TargetingDef` when declared and
    present, logging a `harness input:` line for each (UNVERIFIED).
  - `crates/ow-combat/src/reset_ai.rs`: exposes read-only `pub fn targetables(vm: &Vm) -> Result<Vec<ObjRef>, VmError>`
    over `TargetableList` (both enemy and player pawns are already registered via `harness_register_targetable`).
  - `crates/ow-cli/src/cmd/slice_gate.rs` (`run_combat`, Off only, approved Hub Ruling L3-R1): installs
    `CombatAwarenessHost` via `ow_ai::awareness::vm::install` over the preloaded `GD_Globals.General.Globals`:
    - `targetables` delegates to `ow_combat::reset_ai::targetables(vm)`.
    - `can_be_targeted` reads `Actor.bCanTarget` (`false` if undeclared).
    - `exposure` logs `AWARENESS_EXPOSURE_NO_LEVEL_LINE` and returns `1.0` ONLY when
      `ow_world::placement::collision_model(vm)?.is_some_and(|m| m.holds_no_geometry())` (mapless `NoLevel` world); on
      `--map` routes or worlds without `NoLevel`, refuses honestly with
      `NotYet::layer_absent("AI line-of-sight exposure", "level visibility raycast", "NATIVE_AI_AWARENESS.md")`.
  - Synthetic unit tests added in `crates/ow-cli/src/cmd/slice_gate_tests.rs`,
    `crates/ow-cli/src/cmd/combat/pack_wiring_tests.rs`, and `crates/ow-combat/src/hit/tests.rs`.
- **Verification status:** every newly wired harness rule (`adopt` `AIDef`/`TargetingDef` binding and `NoLevel`
  exposure = `1.0`) is **UNVERIFIED** in the running game; verified by synthetic unit tests, full workspace build/test
  suite, `tests/crate_edges_test.py`, and `tools/leak_gate.py`.
- **Follow-up (2026-12-05, JOB 123 L3 + L14 stops):**
  - `crates/ow-combat/src/hit.rs` (`adopt`, Off only; `ParityMode::Reference` unchanged): right after binding `AIDef`
    and `TargetingDef`, preloads `AIDef.BehaviorProviderDefinition` and `AIDef.AIBehaviorProviderDefinition` when
    declared and non-`None`, logging a `harness input:` line for each (UNVERIFIED), so `reset_ai.rs`
    `preflight_ai_def_on_reset` sees the provider resident on L14 `bleed_out_respawn`. Cooked `Ice_Dynamic.upk` check
    confirmed both `GD_PrimalBeastAdult.Character.AIDef_PrimalBeastAdult.AIBehaviorProviderDefinition_0` (export 238)
    and `GD_PrimalBeastBaby.Character.AIDef_PrimalBeastBaby.AIBehaviorProviderDefinition_0` (export 239) have zero
    `"OnReset"` events in `BehaviorSequences` (`EventData` empty; `EventData2` lists only `AISeqOp_Action_*`,
    `OnBehaviorSequenceEnabled`, and `DeathBreathFX`).
  - `crates/ow-ai/src/awareness/vm.rs` (`mind_attacked_by`, Off only; `ParityMode::Reference` unchanged): implements
    the documented `WillowMind.NotifyAttackedBy` precondition from `docs/verification/NATIVE_AI_AWARENESS.md`
    (UNVERIFIED in the running game) — when `mind.Pawn` is `None`, `mind.AIComponent` is `None`, or `AIComponent` is
    not a `WillowGame.WillowAIComponent`, returns `Ok(())` no-op instead of `VmError::Script` (while still returning
    `VmError::Script` if the class does not declare `Pawn` or `AIComponent`). Triggered in L3 (`kill_enemy`) because
    `WillowAIPawn.TakeDamage` runs `WillowPawn.TakeDamage` (which kills the pawn -> `WillowMind.PawnDied` ->
    `GearboxMind.PawnDied` -> `Controller.PawnDied` -> `UnPossess()` clearing `mind.Pawn = None` while leaving
    `WillowAIPawn.MyWillowMind` set) and then calls `MyWillowMind.NotifyAttackedBy(attackerPawn, true)` at bytecode
    offset 521.
