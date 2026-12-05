## 2026-12-05: Record Maya action-skill tail gaps (FlagExpressionEvaluator and SpecialMoveComponent)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-MAYA-ACTION-SKILL-FLAGS-AND-SPECIAL-MOVE`,
analyst only. Docs only: no code, no dependency, and no bounds check changed.

- **Why:** Following `ANALYST-MAYA-SKILL-TREE-GAPS` (PR `#888`), the last remaining unread native
  behaviors in `crates/ow-skills/` were the `NotRead` stops in
  `crates/ow-skills/src/action_skill/flag_expression.rs` and
  `crates/ow-skills/src/action_skill/special_move.rs`. Recording all of them in one clean-room
  analyst pass finishes 100% of `ow-skills` native specs for Maya's Phaselock and skill trees.
- **What:**
  - the new note `docs/verification/NATIVE_MAYA_ACTION_SKILL_TAIL.md`;
  - two new rows in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings under `tools/ue_lock.ps1` against
  `Borderlands2.exe` (`FlagExpressionEvaluator::Evaluate`, `FlagDefinition` `IsTrue`/`IsFalse`/
  `HasBeenTrueForXSeconds`/`HasBeenFalseForXSeconds`/`SetValue`/computed hand-off, `Object.Flag`
  set/expiry/held-true/held-false routines, `RuleEngine`/`GearboxRuleEngine` and
  `WillowPlayerController` `IFlagProvider` implementations and `GetContextSource`, all six
  `FlagValueResolver` subclasses, `SpecialMoveDefinition::IsLocalAuthority`,
  `SpecialMoveComponent::Play`/`Queue`/`Stop`/`StopAny`/`Start`/queue-drain/callback-dispatch/
  `NextSpecialMove`-enqueue, and `SetReplicatedSMData` on `WillowInteractiveObject`,
  `WillowPopulationPoint`, and `WillowVehicle`), plus full 9-package UPK verification via
  `research/script_disasm.py` and `tools/ghidra/class_layout.py`. Raw output stays under ignored
  `local/analysis/maya_action_skill_tail/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **`FlagExpressionEvaluator` (`flag_expression.rs`):**
    - Timed tests (`FLAG_HasBeenTrueForXSeconds`, `FLAG_HasBeenFalseForXSeconds`) evaluate
      `FlagEvalConditional.TimeSeconds` (`AttributeInitializationData`) and test
      `threshold <= elapsed_true` / `threshold <= elapsed_false` after expiry; `Flag` transitions
      zero the opposite timestamp (`LoweredTime = 0.0` on raise, `RaisedTime = 0.0` on lower,
      correcting `flag_expression.rs:833`).
    - Across all 9 code packages, `GearboxMind` is the only `IRuleEngineOwner`, and only
      `GearboxMind`, `RuleEngine`/`GearboxRuleEngine`, and `WillowPlayerController` implement
      `IFlagProvider`. Unlike `GearboxMind` and `WillowPlayerController`, `RuleEngine` **does not
      auto-create** missing flag entries (returning `None` -> `false` with zero writes) and
      refreshes `EvaluationExpression` with `GetContextSource()` (`None` on base `RuleEngine`,
      `MyGearboxMind` on `GearboxRuleEngine`).
    - All six `FlagValueResolver` subclasses are documented: `RuleEngineFlagValueResolver`,
      `ObjectFunctionFlagValueResolver` (non-throwing `FindFunction` returning `0.0` on miss,
      converting only `FloatProperty`/`IntProperty`/`BoolProperty`, rounding via
      round-to-nearest-even), `ObjectPropertyFlagValueResolver` (copy-on-read `Object.Flag`
      property), `MultipleFlagValueResolver` (queries `IFlagProviderGroup`, which 0 classes in
      the 9 code packages implement), `FromContextFlagValueResolver` (delegates to `MyFlagDef`),
      and `TransformedFlagValueResolver` (compares `WillowAIPawn.TransformType == Transform`,
      timed tests ignore duration).
    - Computed flag with a `ValueResolver` calls `FlagDefinition.SetValue` (re-running
      `ContextResolverChain` from the resolved context); `IsFalse` with neither
      `EvaluationExpression` nor `ValueResolver` dereferences a null `ValueResolver` in the
      executable (`VmError::Script` in `Off`).
  - **`SpecialMoveComponent` (`special_move.rs`):**
    - `SpecialMoveDefinition.IsLocalAuthority(None)` returns `false`.
    - Across all 9 code packages, `SpecialMoveInterface` is implemented by `GearboxPawn` (and
      subclasses), `WillowInteractiveObject`, `WillowVehicle` (all three perform the identical
      `ReplicatedSMData` + `DirtyCounter` + `bNetDirty` write), and `WillowPopulationPoint`
      (exact no-op).
    - `NextSpecialMove` chains are prepended at index `0` of `SMDQueue` (reverse order, carrying
      parent `Data`, `PlayRateScale = 1.0`, `Duration = 0.0`, no callback) and wiped if
      `ClientStarted` returns `<= 0.0`; `Stop` with `bClearQueue = false` pops `SMDQueue[0]` once
      and starts it if gates pass.
    - Completion callbacks use non-throwing `FindFunction` (silent no-op on miss) with a
      zero-filled parameter frame writing `bInterrupted` into every non-return `bInterrupted`
      bool parameter; missing definition script events use `FindFunctionChecked` (`VmError::Script`
      in `Off`); `ClientStarted` copies `out SMData` back into `CurrentSMData`.
    - `Owner == None` in `Play` clears `SMDQueue` after gates pass and returns `0.0` without
      writing `CurrentSMData`; `Owner != SMI` actor separation is explicit across both `Play` and
      `Queue`; `Owner == None` in `Queue` dereferences `Owner` unchecked (`VmError::Script` in
      `Off`), and `Owner.Role < ROLE_Authority` in `Queue` forwards unconditionally to
      `ServerSpecialMove_Queue` (`NotYet { NotPorted }`).
- **Hub rulings:** Zero new Hub rulings are needed.
- **Mode split:** `ParityMode::Reference` remains unchanged; all follow-up changes are scoped to
  `ParityMode::Off` with synthetic-only tests (`AGENTS.md` rule 9).
