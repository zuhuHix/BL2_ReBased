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
- **What was decided**, in `ow-cli` (`crates/ow-cli/src/cmd/combat/injured_attr_preload.rs`, wired by the module
  declaration, `class_inputs` call, and `apply_class_inputs` bullet 5b in `crates/ow-cli/src/cmd/combat.rs`):
  - Added Off-only `preload_injured_attributes(vm, class_def)` called during `class_inputs` for the loaded player
    class definition, modeled on `body_class_preload.rs` and `preload_globals_definition`.
  - Preloads `CharacterInjuredDefinition` and the attribute/behavior handles reached from `InjuredAttributeModifiers`
    (`AttributeToModify`, `BaseModifierValue.{BaseValueAttribute, InitializationDefinition}`, `PerGradeUpgrade`) and
    `InjuredBehaviors` (the only injured-definition behavior list `injured.BeginState` runs, including behavior
    `AttributeEffects`, `AttributeEffect` skill definitions' `SkillEffectDefinitions`, `Percentage`, and `Resource`),
    along with each attribute definition's `ContextResolverChain`, `ValueResolverChain`, `Resource`, `BaseValue` (for
    `DesignerAttributeDefinition`), `ResourceContextResolver`, and initialization definition sub-references. The walked
    field list is hand-picked and **UNVERIFIED**-complete.
  - Behavior objects in `InjuredBehaviors` are loaded regardless of class; only their attribute-related fields are
    followed. Unrelated non-behavior references on the injured definition and the other injured-definition behavior
    lists not reached by `injured.BeginState` are not loaded. Every load is logged as an UNVERIFIED harness input
    (`harness input: set-up preload: <path> (UNVERIFIED: injured definition attribute handle)`). Already-resident
    handles are not re-loaded or logged. Walks are cycle-safe and bounded by `MAX_DEPTH = 8` (tracking the shallowest
    visited depth per `ObjRef` in `seen: DetMap<ObjRef, usize>` so visit order cannot cut off shallower paths) and
    `MAX_OBJECTS = 256`. Missing or `None` `CharacterInjuredDefinition` is a silent no-op.
  - `ParityMode::Reference` returns `Ok(0)` immediately with zero loads, writes, or log lines.
- **Tests** (`crates/ow-cli/src/cmd/combat/injured_attr_preload_tests.rs`): synthetic `ScriptToy` package tests
  covering full preloading (including `DesignerAttributeDefinition.BaseValue`), unrelated-asset and unreached
  behavior-list exclusion, idempotency, already-loaded handles with unloaded children, cyclic graphs, depth and object
  caps, shallower-revisit order independence, stand-in skips, missing property no-op, and `ParityMode::Reference` no-op.
- **Review r1 (#849, 2026-12-04):**
  - MED-2: narrowed `INJURED_BEHAVIOR_LISTS` from 8 lists to `["InjuredBehaviors"]` only (matching what
    `injured.BeginState` actually runs) and clarified that behavior objects in that list are loaded regardless of class
    while only their attribute-related fields are followed.
  - LOW-1: added `DesignerAttributeDefinition.BaseValue` to `visit_attribute` and noted in both the module doc and this
    decision that the walked field list is hand-picked and UNVERIFIED-complete.
  - LOW-2: changed `Walk::seen` from `Vec<ObjRef>` to `DetMap<ObjRef, usize>` tracking shallowest visited depth and
    re-walking on strictly smaller depth, with a synthetic regression test.
  - LOW-3: aligned module doc, added bullet `5b` in `combat.rs::apply_class_inputs`, and aligned this decision's hook
    description.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
