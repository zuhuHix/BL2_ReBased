## 2026-12-05: Clean-room analysis of remaining `holds` and `Object.GetFuncName` `NotRead` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-HOLDS-AND-FUNC-NAME-GAPS`, branch
`docs/native-holds-and-func-name-gaps`); no runtime code is edited here, and a separate clean-room implementer lane
codes these contracts from [NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md](../../verification/NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md)
alone. Every behavioral rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room behavioral contracts analyzing all 15 listed `NotRead` stops across `crates/ow-vm/src/func_name.rs` (3) and
`crates/ow-combat/src/holds.rs` (12) (docs-only; runtime refusals remain on `main` awaiting an implementer PR):

1. **`Core.Object.GetFuncName()` (`crates/ow-vm/src/func_name.rs`, 3 of 3 `NotRead`s analyzed):**
   - Reads the active frame's node directly: returns the `'None'` name (`NameId::NONE`, zero writes and zero name-table
     mutations) when no script frame is active (`NO_FRAME`).
   - Inside state code (`STATE_CODE`), reads the running state node's own name — returning the state's leaf name
     (extracted from `<state_path>.<state code>`, while ordinary functions spelled `<state code>` keep returning their
     own leaf name).
   - An undeclared `FuncId` on `vm.code.stack` (`UNKNOWN`) cannot occur in the native VM and becomes a script error
     (`VmError::Script`).
2. **Hold release order (`holds.rs:479` and `772`) and `HoldMovement` side effect (`holds.rs:455`):**
   - Every native hold release (`ReleaseMovement`, `ReleaseDemigod`, `ReleaseGod`, `ReleaseDialog`, `ReleasePhaseLock`,
     plus `ReleaseHeadLook` and `ReleaseTarget`) uses order-preserving array removal that removes
     every entry matching `(HoldName, Tag)` while preserving the exact relative order of all remaining entries.
   - `AIComponent.HoldMovement`, only when appending a new `(HoldName, Tag)` pair, checks whether `ActorComponent.Owner`
     is an `Engine.Controller` (or subclass, verified via the `GetAController` hook across all 329 resolved native
     `Actor` classes) and whether its base `Controller.Pawn` (not `MyWillowPawn`) is set; when set, writes the zero
     vector `(0.0, 0.0, 0.0)` to `Pawn.Velocity` and `Pawn.Acceleration`. In Off, all `Owner`, `Controller.Pawn`,
     `Velocity`, and `Acceleration` checks preflight write-free before mutating `MovementHolds`.
3. **Complete `AIComponent` subtree census (`holds.rs:360`, `511`, `596`) and `WillowGame.ActionSkill.QueryInterface`
   (`holds.rs:326`):**
   - Across all nine cooked script packages, `GearboxFramework.AIComponent` has exactly five classes (`AIComponent`,
     `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`, `WillowAIEncounterComponent`), sharing
     identical hold virtuals for the base kinds and (across all four Willow classes) for `PhaseLock` and `HeadLook`.
     Replace the hardcoded allowlists with class-hierarchy checks (`is_child_of`, wrong class fails with a script
     error).
   - Across all nine cooked script packages, `Controller` exists only on `Engine.Pawn`, and non-`Pawn` `MyWillowMind`
     exists only on four subtrees (56 classes): `WillowAIComponent` (uses `ActorComponent`'s rule),
     `WillowActionSequencePawn` + 42 `Action_*` subclasses (plain `Object` answer), `WillowNavigationHandle` + subclass
     (plain `Object` answer), and `WillowGame.ActionSkill` + 6 subclasses (`ActionSkill`'s override: per-object repeat
     guard, `Actor` plain answer, and delegation to `MyWillowPawn` whenever the asked interface derives from
     `Engine.IWorldBody` or `Actor`'s answer is none). Register `ActionSkill`'s rule (ordinary + read-only) in
     `pawn_interface` and retire `judge_context`'s non-`Pawn` `NotRead` loop in Off.
4. **Residency, template-component, and `Reference` reclassifications (`holds.rs:181`, `201`, `305`, `519`, `624`):**
   - Reclassify unloaded definition-handle refusals (`mind_ai_component`, `typed_hold_query_off`,
     `willow_hold_list_prop`), the class-default template-component port guard (`mind_ai_component`), and direct
     non-`Off` calls to `apply_hold_behavior` (`judge_context`) from `NotRead` to `NotPorted`. Once implemented, zero
     `NotRead` stops remain in either file; `ParityMode::Reference` remains unchanged.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- Every behavioral rule remains **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
