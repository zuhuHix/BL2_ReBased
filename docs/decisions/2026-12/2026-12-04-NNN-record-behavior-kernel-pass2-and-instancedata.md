## 2026-12-04: Record behavior kernel pass 2, `IInstanceData`, `RunBehaviors`, and pawn providers analysis

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-BEHAVIOR-KERNEL-PASS2-AND-INSTANCEDATA, analyst only. Docs
only: no code, no dependency, and no bounds check changed.

- **Why:** Three modules in `crates/ow-behavior/src/kernel/` still contained `NotYet::NotRead` refusals for unread
  native rules left open by earlier records (`NATIVE_BEHAVIOR_KERNEL_PASS2.md`, `NATIVE_RUN_BEHAVIORS.md`,
  `NATIVE_BEHAVIOR_CONTEXT.md`, and `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md`): `pass2.rs` (14 `not_read` sites),
  `run.rs` (`NextExecutionDelayTime`, `Engine.IInstanceData`, `StaticGetAllBehaviorContexts` non-empty `Contexts`,
  `GearboxAnimDefinition.OnStart` / `OnServerStart`, and `SpecialMoveComponent.CanPlayBehaviorData` `PlayLocal`), and
  `pawn_providers.rs` (`WillowAIPawn.InitializeBehaviorProviders`, `ReplicatedBehaviorConsumerState`, duplicate
  provider registration, and confirmation of two previously fitted checks).
- **What:**
  - new clean-room behavior note `docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md`;
  - "Read since (2026-12-04)" pointers in `docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2.md`,
    `docs/verification/NATIVE_RUN_BEHAVIORS.md`, `docs/verification/NATIVE_BEHAVIOR_CONTEXT.md`, and
    `docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md`;
  - concise entries in `docs/verification/NATIVE_INDEX.md` and a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** cooked-package census across all nine script packages, local `research/script_disasm.py` disassembly
  of `BehaviorBase.ApplyBehavior`, `IMissionObjective.GetObjectiveBit`, and `IInstanceData.GetInstanceData` overrides,
  `tools/ghidra/class_layout.py` field layouts, and headless read-only Ghidra 12.1.4 readings under
  `tools/ue_lock.ps1`. Raw output stays under ignored `local/analysis/behpass2/`. No real-game session was run.
- **Findings** (all UNVERIFIED in game):
  - **Pass 2 (`pass2.rs`):** exhaustive subclass census shows only three classes in the
    `BehaviorSequenceCustomEnableCondition` hierarchy (base, `BehaviorSequenceEnableByMission`, and
    `BehaviorSequenceEnableByMultipleConditions`). Recorded `MultipleConditions` link/after-link/unlink/evaluate and
    `EMCL_AND`/`EMCL_OR` veto hooks; per-instance objective checks (`WillowGame.IMissionObjective.GetObjectiveBit()`
    on `WillowInteractiveObject` and `WillowUsableItem` + `MissionTracker.IsObjectiveBitSet`); `bCreateWaypoint`
    `MissionObjectiveWaypointComponent` hooks (never veto); `WorldInfo == None` and re-entrant running-provider state.
  - **Runner, `IInstanceData`, anim events, and `CanPlayBehaviorData` (`run.rs`):**
    - `BehaviorBase.RunBehaviors` discards `BehaviorKernelInfo` after the loop (`NextExecutionDelayTime` is never
      scheduled);
    - `Engine.IInstanceData` and `Engine.InstanceDataHelper` live in `Engine` (not `GearboxFramework`), invoke script
      `GetInstanceData` via event dispatch, and extract `IDT_Object` / `IDT_Actor` (`Object`) and `IDT_ActorComponent`
      (`ComponentData.Component`) with distinct semantics across `StaticGetAllBehaviorContexts`,
      `GetFirstInstanceDataObject` (entry 0 only), and `GetAllInstanceDataObjects` (skips `None`);
    - **Correction 1:** `StaticGetAllBehaviorContexts` appends to `Contexts` without clearing it, and `Contexts` is
      **parameter index 1** (right after `DebugCaller`), not index 6;
    - **Correction 2:** `SpecialMoveComponent.CanPlayBehaviorData` `PlayLocal` uses `Actor`'s pawn getter (`this` on
      `Engine.Pawn` subclasses including `WillowVehicle`, `None` otherwise) and calls direct C++
      `Controller.IsLocalPlayerController()` (false on `WillowMind` / AI controllers; `Player is Engine.LocalPlayer`
      on `PlayerController`), **not** `IsLocalController()`;
    - **Correction 3:** `GearboxFramework.GearboxAnimDefinition.OnStart` / `OnServerStart` (in `GearboxFramework`, not
      `Engine`) activates the behavior event on `BehaviorProviderDefinition` and then notifies `Actor.GeneratedEvents`
      (base `SequenceEvent` no-op, `WillowSeqEvent_CustomEvent` activates on matching `EventName`), rather than
      advancing due kernel threads.
  - **Pawn providers (`pawn_providers.rs`):** recorded `WillowAIPawn.InitializeBehaviorProviders` (`Role ==
    ROLE_Authority && Controller == None` early return, `WillowPawn` part, then `AIClass` and `AIClass.AIDef`
    providers even when `ConsumerHandle.PID != -1`; both native subclasses inherit unchanged); duplicate provider
    registration on one consumer is idempotent (consumes a deferred registration if pending, else no-op); recorded
    `ProcessReplicatedBehaviorConsumerState` deterministic bit-index (`0..31` / `32`) apply step and suspension toggle;
    confirmed `DefaultHitRegion` list membership and `StanceTypeDefinition.GetBehaviorProviderDefinition` directly.
- **Proposed Hub ruling (pending approval; Off only, `Reference` unchanged, UNVERIFIED):**
  - **R1 (extending `2026-12-04-05`):** allow skipping `MissionObjectiveWaypointComponent` creation, registration, and
    destruction in `BehaviorSequenceEnableByMission`'s `bCreateWaypoint` hooks under headless `ParityMode::Off`
    (logged as a presentation stand-in; `LayerAbsent` when presentation stand-ins are disabled), since waypoints are
    HUD markers and never veto sequence activation.
- **Verification:** `git diff --check origin/main..HEAD`, `python -I -S tools/leak_gate.py --range origin/main..HEAD`,
  and `python tools/decisions_index.py --check --baseline origin/main` (tested with temporary number `99`, restored to
  `NNN` placeholder for hub numbering).
