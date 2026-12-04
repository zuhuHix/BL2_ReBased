## 2026-12-04: Maya context resolvers and expression evaluators in Off

AI-assisted (Antigravity). Lane IMPL-MAYA-RESOLVERS-AND-EVALUATORS, branched from `origin/main` (`418bc9673`). Clean
room: implemented from `docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` (PR #848, sections 3, 4, 5.2, and 5.3)
alone; this lane did not read the executable, `local/analysis/`, Ghidra, or REA output. No real-game session was run.
**Every rule is UNVERIFIED in the running game.** `ParityMode::Off` only; `ParityMode::Reference` is unchanged. Only
`crates/ow-attr/` and `crates/ow-skills/` (plus this decision file) were modified; `crates/ow-combat/` and
`crates/ow-cli/` are untouched.

- **What was decided**, in `crates/ow-attr/` (`api.rs`, `context_resolvers/maya.rs`, `actors.rs`, `pending.rs`,
  `mod.rs`):
  - Added two `#[non_exhaustive]` `EngineQuery` variants: `EngineQuery::StatusEffectsComponent` (section 3.3) and
    `EngineQuery::CurrentProficiencySkillDefinition` (section 3.4).
  - **`WillowGame.SkillAttributeContextResolver` (section 3.1, Off):** `None` returns `None`; non-`Engine.Controller`
    or `WorldInfo == None` returns `Source` unchanged; `Controller` resolves `WorldInfo.Game` (`WillowGameInfo`) and
    `GlobalSkillManager` (refusing `NotPorted` when `GlobalSkillManager == None` on `ROLE_Authority`, returning `None`
    when non-authority), then scans `SkillEffectManager.ActiveSkills` from index 0 for the first matching
    `SkillInstigator == Controller` and case-insensitive `Definition.ObjectName` from `AssociatedSkill` (or the leaf
    `FName` of `AssociatedSkillPathName` when `AssociatedSkill == None`) regardless of `SkillState`. `Reference` stays
    `NotRead`.
  - **`WillowGame.WillowMindAttributeContextResolver` (section 3.2, Off):** `WillowGame.WillowMind` returns itself; any
    `Engine.Pawn` casts `Pawn.Controller` to `WillowGame.WillowMind` (never falling through to `Actor.Owner`); any
    other `Engine.Actor` recurses on `Actor.Owner` with cycle and depth (64) guards; else `None`. `Reference` keeps the
    C++ oracle (`WillowAIPawn.MyWillowMind`).
  - **`WillowGame.StatusEffectChanceModifierResolver` (section 3.3, Off):** `None` returns `None`;
    `WillowGame.StatusEffectsComponent` returns itself; else checks `WillowGame.IStatusEffectTarget` via strictly
    read-only, load-free resolved `CodeIndex` tables (`implements_resolved_chain`, no structural fallback, cold
    interface or unresolved entries refuse `NotRead` with zero loads) and dispatches
    `EngineQuery::StatusEffectsComponent`; non-implementers return `None`. `Reference` stays `NotRead`.
  - **`WillowGame.CurrentProficiencySkillAttributeContextResolver` (section 3.4, Off; moved out of `UNREAD`):** `None`
    returns `None`; non-`WillowPlayerController`, `WorldInfo == None`, or `PlayerSkillTree == None` returns `Source`
    unchanged; else resolves `GlobalSkillManager`, queries `EngineQuery::CurrentProficiencySkillDefinition` on
    `PlayerSkillTree`, and matches the returned proficiency `SkillDefinition` in `ActiveSkills` by `ObjectName`
    regardless of `SkillState`. `Reference` preserves the prior `Unread` `NotRead` answer (including on `None`).
  - All Off context-resolver reads check object residency (unloaded/failed handle or short slots -> `NotRead` with zero
    loads) and `array_dim == 1` scalar declarations (`BadData` otherwise).
- **What was decided**, in `crates/ow-skills/` (`action_skill/evaluators.rs`, `action_skill.rs`, `tree.rs`):
  - **`WeaponActionAvailableExpressionEvaluator.Evaluate` (section 4.1, Off):** `None` or non-`WillowPlayerController`
    returns `false` (lifting prior `NotRead`); `WillowPlayerController` invokes `CanPerformWeaponAction(0)`. `Reference`
    unchanged.
  - **`HealthStateExpressionEvaluator.Evaluate` (section 4.2, Off):** casts `Context` to `WillowPlayerController`
    (`None` or `Pawn == None` returns `false`), then evaluates `bHealthy` (`IsAliveAndWell`), `bInjured` (`IsInjured`),
    and `bDead` (`IsDead`) as a short-circuiting OR in that exact order; zero flags returns `false` with zero method
    calls (lifting prior `NotRead`). `Reference` unchanged.
  - **`VehiclePassengerExpressionEvaluator.Evaluate` (section 4.3, Off):** casts `Context` to `WillowPlayerController`
    (`None` or `Pawn == None` returns `false`), checks `WPC.IsInVehicle(bCheckBase = true, out vehicle)` via
    `Pawn.GetVehicle()` then `Pawn.DrivenVehicle.GetVehicle()`; not in a vehicle returns `bNotInVehicle`; in a vehicle
    calls `vehicle.IsAttachedRiderSeat()` (with `false` for `WillowVehicle` / exact `WillowVehicleBase` when unbound
    and `NotRead` for other unbound seat classes), returning `true` for `bDriver && vehicle is WillowVehicle`, else
    `(bAttachedRider && is_attached) || (bPassenger && !is_attached)`, else `false`. `Reference` unchanged.
  - **`PostureStateExpressionEvaluator.Evaluate` (section 4.4, Off only):** resolves `WillowPawn` from `WillowPawn`,
    `Controller.Pawn`, or `WillowWeapon.Instigator`, then returns `(bStanding && !bIsCrouched && !bIsInjured) ||
    (bCrouched && bIsCrouched) || (bInjured && bIsInjured) || (bSprinting && bIsSprinting != 0)`. Unbound in `Reference`.
  - **`SkillExpressionEvaluator.Evaluate` (section 4.5, Off only):** resolves `Controller` from `Controller` or
    `Pawn.Controller`, resolves `WorldInfo.Game` (`WillowGameInfo`) and `SkillEffectManager` via `GetSkillManager()`,
    checks `IsSkillActive(ctrl, Skill)` (`Active` and `Paused` count as running; `Deactivated` does not), and returns
    `is_running` for `ESS_Running (0)` or `!is_running` for `ESS_NotRunning (1)` (or any non-zero byte). Unbound in
    `Reference`.
  - Added `SkillTree::current_proficiency_skill` in `crates/ow-skills/src/tree.rs` returning the first
    `SKILL_TYPE_Proficiency` entry with `grade > 0` (or `NotRead` when built without proficiencies).
- **Tests:** synthetic unit tests in `crates/ow-attr/src/context_resolvers/maya_tests.rs`,
  `crates/ow-skills/src/action_skill/evaluators_tests.rs`, and `crates/ow-skills/src/tree/tests.rs` covering every
  branch, short-circuiting order, residency and `array_dim != 1` validation, and `ParityMode::Reference` preservation.
- **Verified:** synthetic unit tests, `cargo build --workspace`, `cargo test --workspace`, `tests/crate_edges_test.py`,
  and `tools/leak_gate.py`. **Not verified:** everything in the running game (bl-sdk confirmation checks are listed in
  `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 6).
- **Sensitive files:** none.
