## 2026-12-04: Maya context resolvers and expression evaluators in Off

AI-assisted (Antigravity). Lane IMPL-MAYA-RESOLVERS-AND-EVALUATORS, branched from `origin/main` (`418bc9673`). Clean
room: implemented from `docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` (PR #848, sections 3, 4, 5.2, and 5.3)
alone; this lane did not read the executable, `local/analysis/`, Ghidra, or REA output. No real-game session was run.
**Every rule is UNVERIFIED in the running game.** `ParityMode::Off` only; `ParityMode::Reference` is unchanged. Only
`crates/ow-attr/`, `crates/ow-skills/`, `crates/ow-world/src/query.rs`, and `crates/ow-world/src/pools.rs` (plus this
decision file) were modified; `crates/ow-combat/` and `crates/ow-cli/` are untouched.

- **What was decided**, in `crates/ow-attr/` (`api.rs`, `context_resolvers/maya.rs`, `actors.rs`, `pending.rs`,
  `mod.rs`):
  - Added two `#[non_exhaustive]` `EngineQuery` variants: `EngineQuery::StatusEffectsComponent` (section 3.3) and
    `EngineQuery::CurrentProficiencySkillDefinition` (section 3.4).
  - **`WillowGame.SkillAttributeContextResolver` (section 3.1, Off):** `None` returns `None`; non-`Engine.Controller`
    or `WorldInfo == None` returns `Source` unchanged; `Controller` resolves `WorldInfo.Game` (`WillowGameInfo`) and
    `GlobalSkillManager` (refusing `NotPorted` when `GlobalSkillManager == None` on `ROLE_Authority`, returning `None`
    when non-authority), then scans `SkillEffectManager.ActiveSkills` from index 0 for the first matching
    `SkillInstigator == Controller` and case-insensitive `Definition.ObjectName` from `AssociatedSkill` (or
    `AssociatedSkillPathName.PathComponentNames[5]`, the leaf name slot of `Core.Object.NameBasedObjectPath`, when
    `AssociatedSkill == None`; reconciled PR #848 @ `081f626` section 3.1) regardless of `SkillState`. `Reference`
    stays `NotRead`.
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
  `tools/decisions_index.py --check --baseline origin/main`, and `tools/leak_gate.py`. **Not verified:** everything in
  the running game (bl-sdk confirmation checks are listed in `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 6).
- **Sensitive files:** none.
- **Review r1 (#853, 2026-12-04; rebased onto `origin/main` `0c70b77e0`):**
  - **MED-1 (clean room, `crates/ow-skills/src/action_skill/evaluators.rs`):** removed the undocumented unbound
    `GetVehicle` fallback and stock UE3 C++ symbol names from `pawn_get_vehicle`; `pawn_get_vehicle` calls `GetVehicle`
    when it is script or a bound native and returns `NotYet { NotRead }` when unbound or undeclared. Updated vehicle
    unit tests in `evaluators_tests.rs` and `action_skill/tests.rs` to bind synthetic `GetVehicle` handlers and test
    the unbound `NotRead` refusal.
  - **MED-2 (`crates/ow-world/src/query.rs`, `crates/ow-skills/src/tree.rs`):** added `QueryKind::StatusEffectsComponent`
    and `QueryKind::CurrentProficiencySkillDefinition` (`QueryKind::of` + `layer()`) so `WorldQuery::engine_query`
    recognizes both kinds and returns `NotYet { LayerAbsent }` when unregistered rather than `NotPorted`. Added
    `ow_skills::tree::register_current_proficiency_skill_query` (wired from `ow_skills::tree::Pack::register`, which
    `ow-cli`'s `slice_gate.rs` and `after_login_census.rs` register) backed by `Trees` /
    `SkillTree::current_proficiency_skill` (still returning `NotRead` until the `PlayerSkillTree` is initialized with
    proficiencies; worlds without `ow_skills::tree::Pack` receive `LayerAbsent`). `StatusEffectsComponent` remains open
    (`LayerAbsent`) because no status-effects component layer is registered yet.
  - **LOW-3 (`crates/ow-attr/src/context_resolvers/maya.rs`):** originally labeled string splitting as `UNVERIFIED (fitted)`;
    replaced below in sync with reconciled `#848` (`081f626`).
  - **LOW-4 (`crates/ow-skills/src/action_skill/evaluators.rs`):** removed the `Skill == None` early return in
    `SkillExpressionEvaluator` so `ActiveSkills` is scanned literally per `#848` section 4.5, with unit test coverage.
  - **LOW-5 (`crates/ow-skills/src/action_skill/evaluators.rs`):** changed `controller_world_info` to return
    `NotYet { NotRead }` (instead of silent `false`) when the controller declares no `WorldInfo` and no `Actors`
    service is installed, matching `ow-attr`, with unit test coverage.
- **Sync with reconciled #848 (`081f626`, 2026-12-04):**
  - Replaced string splitting / `Class'...'` unwrapping in `crates/ow-attr/src/context_resolvers/maya.rs` with reading
    `AssociatedSkillPathName` as a scalar `Core.Object.NameBasedObjectPath` struct and indexing
    `PathComponentNames[5]` (the leaf name slot, strict `array_dim == 1` on the struct property and `array_dim > 5`
    bounds check on `PathComponentNames`). Updated `crates/ow-attr/src/context_resolvers/maya_tests.rs` to declare
    `Core.Object.NameBasedObjectPath` (`PathComponentNames[6]` + `IsSubobjectMask`) and test slot-5 lookup, empty/None
    slot-5 handling, and short-array `BadData` rejection.
- **Review r2 (Sol high r1 fixes, 2026-12-06):**
  - **Skipped-decode guards (`maya.rs`, `evaluators.rs`):** every scalar/array/struct property read now checks
    `DefStore::is_skipped_or_inherited` (covering direct, inherited, and nested struct decode skips such as
    `AssociatedSkillPathName`) and refuses with `NotYet { NotRead }` instead of reading default slot values.
  - **Read-only pool adapter & proficiency query (`pools.rs`, `query.rs`, `tree.rs`):** `pools.rs`'s
    `ReadOnlyAttrWorld::engine_query` now dispatches `CurrentProficiencySkillDefinition` and `StatusEffectsComponent`
    through `WorldQuery`'s read-only handler table (returning `LayerAbsent` when unregistered), and
    `register_current_proficiency_skill_query` registers both ordinary and strictly read-only handlers via
    `register_with_read_only`.
  - **`PlayerSkillTree.Initialize` proficiencies (`tree.rs`, Off only):** in `ParityMode::Off`, `Initialize` reads
    `GlobalsDefinition.WeaponProficiencySkills` (when the world has globals resolving to a `GlobalsDefinition` that
    declares it) and passes it to `SkillTree::initialize` so normally initialized trees answer
    `CurrentProficiencySkillDefinition` without hand-inserting into `Trees`; `ParityMode::Reference` stays untouched.
  - **Clean-room `GetVehicle` & load-free method preflight (`evaluators.rs`):** removed the unsupported undeclared
    `GetVehicle` fallback and C++ symbol comments so undeclared or unbound `GetVehicle` returns `NotYet { NotRead }`;
    switched `callable_method` (and Off `call_bool_loaded`) to `Vm::find_loaded_method` + `Vm::is_bound_unaudited` so
    preflight refusals never load cold class code (`vm.class_code_loads()` unchanged).
