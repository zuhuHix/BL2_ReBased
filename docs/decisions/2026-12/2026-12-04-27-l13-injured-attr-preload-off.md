## 2026-12-04: Preload injured-definition attribute and behavior handles in Off combat set-up

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-L13-INJURED-ATTR-PRELOAD, branched from `origin/main`
(`4995de804`). Clean room: inspected only the installed script bytecode (`WillowPawn.injured.BeginState`,
`AttributeEffect.ApplyAttributeEffects`) and class/property structure locally; this lane did not read the executable,
`local/analysis/`, Ghidra, or REA output. No real-game session was run. Every rule is UNVERIFIED in the running game.
Off only; `ParityMode::Reference` is completely unchanged.

- **Context.** On slice link 13 (`go_down`), after `SkillEffectManager.NotifySkillEvent` cleared, entering
  `WillowPawn.injured.BeginState` calls `AttributeEffect.ApplyAttributeEffects` on the player class's
  `CharacterInjuredDefinition.InjuredAttributeModifiers`, where `AttributeDefinitionBase.ResolveContext`'s load-free
  preflight refused an unloaded `ResourcePoolAttributeDefinition` handle.
- **What was decided**, in `ow-cli` (`crates/ow-cli/src/cmd/combat/injured_attr_preload.rs`, wired by a 2-line hook
  in `crates/ow-cli/src/cmd/combat.rs`):
  - Added Off-only `preload_injured_attributes(vm, class_def)` called during `class_inputs` for the loaded player
    class definition, modeled on `body_class_preload.rs` and `preload_globals_definition`.
  - Preloads `CharacterInjuredDefinition` and the attribute/behavior handles reached from `InjuredAttributeModifiers`
    (`AttributeToModify`, `BaseModifierValue.{BaseValueAttribute, InitializationDefinition}`) and the injured
    definition's behavior lists (`InjuredBehaviors`, `TargetedBehaviors`, `NoEnemyBehaviors`, `DamageEnemyBehaviors`,
    `KilledEnemyBehaviors`, `RecoveredBehaviors`, `ResurrectedBehaviors`, `RevivedBehaviors`, including behavior
    `AttributeEffects`, `AttributeEffect` skill definitions' `SkillEffectDefinitions`, `Percentage`, and `Resource`),
    along with each attribute definition's `ContextResolverChain`, `ValueResolverChain`, `Resource`,
    `ResourceContextResolver`, and initialization definition sub-references.
  - Unrelated visual/camera/audio/interaction assets on the injured definition are not loaded. Every load is logged as
    an UNVERIFIED harness input (`harness input: set-up preload: <path> (UNVERIFIED: injured definition attribute
    handle)`). Already-resident handles are not re-loaded or logged. Walks are cycle-safe (`seen`) and bounded by
    `MAX_DEPTH = 8` and `MAX_OBJECTS = 256`. Missing or `None` `CharacterInjuredDefinition` is a silent no-op.
  - `ParityMode::Reference` returns `Ok(0)` immediately with zero loads, writes, or log lines.
- **Tests** (`crates/ow-cli/src/cmd/combat/injured_attr_preload_tests.rs`): synthetic `ScriptToy` package tests
  covering full preloading, unrelated-asset exclusion, idempotency, already-loaded handles with unloaded children,
  cyclic graphs, depth and object caps, stand-in skips, missing property no-op, and `ParityMode::Reference` no-op.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
