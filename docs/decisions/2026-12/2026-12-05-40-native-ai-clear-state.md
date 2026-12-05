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
   - Step 1 (`ClearCurrentState(bForce = true)`) is a complete no-op unless all four of `AI`, `CurrentState`,
     `CurrentState.Action`, and `AIDef` are non-null.
   - Step 2 (only when `AIDef != None`) releases any non-null `AIDef.NodeList[i].Resource` entries (no-op when none are
     set or `AI` is unbound), returns `AIDef` to `TheAIFactory` (resetting `NodeList[i].AI = None`, `Action = None`,
     `NextTimedRun = 0.0`, `NextTimedFail = 0.0`), and clears `AIComponent.AIDef = None`.
2. **`WillowGame.WillowAIComponent.ClearState()` (closing `l3_death_tail.rs:703`):**
   - Shared across all 4 Willow subclasses (`WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`,
     `WillowAIEncounterComponent`).
   - Runs base `AIComponent.ClearState()`, then checks a shutdown-state gate: low-word `UObject` destroy flag
     (`RF_BeginDestroyed`, by fit) clear **and** the engine's garbage-collection / serialization re-entrancy guard
     clear. Both are always clear during normal script execution, so live script calls always run the leader check.
   - Compares root `GetTargetLeader()` and root `GetFormationLeader()` against `this.AI` (`IAIInterface`, not `this`).
     Reproduces the verified native quirk where both matching branches call `SetTargetLeader(None, false)` (while
     `GetFormationLeader()` itself still prunes a `FormationLeader` whose actor no longer exists).
3. **`WillowGame.WillowPawn.IsSplitScreen()` (last L14 native):**
   - Shared across all 5 `WillowPawn` subclasses (`WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`,
     `WillowAICranePawn`, `DeployableTurretActor`).
   - Exact same single check as `Engine.IsSplitScreen()` (`GEngine.GamePlayers.len() > 1`, ignoring `this`); returns
     `false` in `ParityMode::Off` (single local player, zero writes, zero loads).

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python -I -S tools/leak_gate.py --range origin/main..HEAD` and `git diff --check origin/main..HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
