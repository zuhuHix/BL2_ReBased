## 2026-12-05: Native rules for AIComponent.ClearState, WillowAIComponent.ClearState, and WillowPawn.IsSplitScreen

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-AI-CLEAR-STATE`, branch
`docs/native-ai-clear-state`); no runtime code is edited here, and separate clean-room lanes implement these contracts
from [NATIVE_AI_CLEAR_STATE.md](../../verification/NATIVE_AI_CLEAR_STATE.md). Every rule is **UNVERIFIED** in the
running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules closing the remaining L3/L5 (`AIComponent.ClearState` / `WillowAIComponent.ClearState`)
and L14 (`WillowPawn.IsSplitScreen`) vertical-slice stops:

1. **`GearboxFramework.AIComponent.ClearState()` (closing `l3_death_tail.rs:681`):**
   - Does **not** read or touch `CurrentTarget`, `Targets`, `ScriptedTarget`, `TargetingDef`, or any `Holds` list.
   - Active-state teardown is a complete no-op unless all four of `AI`, `CurrentState`, `CurrentState.Action`, and
     `AIDef` are non-null.
   - When `AIDef` is non-null, releases any non-null `Resource` entries across `AIDef.NodeList` (no-op when none are
     set or `AI` is unbound), returns `AIDef` to `TheAIFactory` (resetting each node's `AI`, `Action`, `NextTimedRun`,
     and `NextTimedFail`), and clears `AIComponent.AIDef` to `None`.
   - The `ParityMode::Off` contract is total and write-free before refusal: all refusal checks across Steps 1–3
     (including load-free, non-pruning leader and actor-liveness reads) finish before any write, private `AIDef` resets
     require positive ownership evidence, resident shared definitions with non-default node fields and non-null `Action`
     pool returns are explicitly refused (`NotPorted`), and unloaded definitions with non-null `CurrentState`,
     non-empty `ResourceData`, `bInitialized == true`, or a parent AI component are explicitly refused (`NotRead`).
2. **`WillowGame.WillowAIComponent.ClearState()` (closing `l3_death_tail.rs:703`):**
   - Shared across all 4 Willow subclasses (`WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`,
     `WillowAIEncounterComponent`).
   - Runs base `AIComponent.ClearState()`, then checks a shutdown-state gate inferred as `RF_BeginDestroyed` (by fit,
     **UNVERIFIED**) and the engine's garbage-collection / serialization re-entrancy guard (**UNVERIFIED** inference).
     The `ParityMode::Off` assumption that both flags are clear applies only to the supported live UnrealScript call
     path.
   - Compares root `TargetLeader` and root `FormationLeader` against `this.AI` (`IAIInterface`, not `this`). Matches the
     behaviour from executable inspection (**UNVERIFIED** in the running game) where both matching branches clear the
     root `TargetLeader` (while reading `FormationLeader` still prunes a `FormationLeader` whose actor no longer
     exists).
3. **`WillowGame.WillowPawn.IsSplitScreen()` (last L14 native):**
   - Shared across all 5 `WillowPawn` subclasses (`WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`,
     `WillowAICranePawn`, `DeployableTurretActor`).
   - Exact same single check as `Engine.IsSplitScreen()` (`GEngine.GamePlayers.len() > 1`, ignoring `this`); returns
     `false` in `ParityMode::Off` (single local player, zero writes, zero loads).

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python -I -S tools/leak_gate.py --range origin/main..HEAD` and `git diff --check origin/main..HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
