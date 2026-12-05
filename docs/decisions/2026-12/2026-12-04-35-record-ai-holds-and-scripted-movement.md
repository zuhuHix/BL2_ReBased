## 2026-12-04: Record AI holds, action lifecycle, scripted movement, and pool/perch analysis

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-AI-HOLDS-AND-SCRIPTED-MOVEMENT, analyst only. Docs only: no
code, no dependency, and no bounds check changed.

- **Why:** Close the remaining `NotRead` native gaps in `crates/ow-ai/src/awareness/actions.rs`,
  `crates/ow-ai/src/awareness/movement.rs`, and `crates/ow-combat/src/hit/pools.rs` for Sanctuary AI enemies fighting
  Maya, so future implementation lanes can replace `NotRead` refusals in `ParityMode::Off` from an own-words note
  alone (clean room).
- **What:**
  - new note `docs/verification/NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md`;
  - updated entries in `docs/verification/NATIVE_INDEX.md`;
  - brief "Read since (2026-12-04)" pointers in `NATIVE_AI_HOLDS.md`, `NATIVE_AI_ACTION_SEQUENCE.md`,
    `NATIVE_AI_MOVEMENT.md`, `NATIVE_SLICE_OFF_STOPS.md`, `NATIVE_CLASS_STARTING_VALUES.md`,
    `NATIVE_DROP_COMBAT_PERCH.md`, and `NATIVE_IS_STAGGERED.md`;
  - a docs-only `docs/verification/GATES.md` row.
- **Evidence:** local read-only Ghidra 12.1.4 analysis of `Borderlands2.exe` under `tools/ue_lock.ps1`
  (`WillowAIComponent.Hold`/`Release`/`OnHold`, `WillowAIPawn.GetParent`/`WillowPawn.GetParent`,
  `AIComponent`/`WillowAIComponent`/`WillowAIDenComponent` `InitAI`, `GearboxMind`/`WillowMind` `InitSequence`,
  `AIComponent` `Tick`/`StopState`/periodic update/`ActivateEvent`, `ActionSequence.IsActionReadyToFinish` across all
  13 native subclasses, `WillowPawn`/`WillowPlayerPawn.GetAimDirection` and `WillowAnimNodeAimOffset` world aim,
  tree-action vs rule-engine state steps and `ParentSequence` child-finished callback,
  `WillowMind.IsInScriptedMovement`/`GetPopOpDen`/`ShouldLookAtPlayer`/`CheckForPerch`,
  `Controller`/`WillowPlayerController.ApplyCharacterClassStartingValues` and `ResourcePoolManager.CreatePool`, and
  `WillowAIPawn.DropCombatPerch` / `IsStaggered` across `WillowPlayerPawn`, `WillowAICranePawn`, and
  `DeployableTurretActor`); installed scripts via `research/script_disasm.py` (`WillowActionSequencePawn.Init`,
  `WillowPawn.SetLookAtTarget`, `WillowAIPawn.OnNewPrimaryUser`); and package layouts via
  `tools/ghidra/class_layout.py`. Raw output stays under ignored `local/analysis/ai_holds/`.
- **Findings** (every rule and fitted field is UNVERIFIED in the running game):
  - `WillowAIComponent.OnHold` checks hard-attached parent AI pawns (`Actor.bHardAttach`, `WillowAIPawn.GetParent()`,
    parent `MyWillowMind.AIComponent.OnHold()` recursively) before base `Holds.Num() > 0`; `Hold` and `Release`
    mutate `Holds`, re-check `OnHold()`, and invoke pure-script `WillowPawn.SetLookAtTarget`;
  - `AIComponent.InitAI` (wrapped by `WillowAIComponent.InitAI` requiring `WillowGameInfo`) clones `AIDefinition` into
    `AIComponent.AIDef`, populates per-AI `ActionSequence` copies in `AIDef.NodeList[i].Action`, sets
    `bInitialized = true`, runs `InitExecution()`, binds `AI`, calls `AI.InitSequence(action)` (setting
    `MyGearboxMind`, `MyGearboxPawn`, `MyWillowMind`, `MyWillowPawn`, `WillowAI`), raises `Init()` (setting
    `MyNavHandle`), resets tree child indices, and runs a forced state update;
  - `AIComponent.StopState` clears `CurrentState` before `Stop()`, clears `bInAtomicSection` when `bInitialized`, and
    calls `GotoState('Auto', false, false)`; `AIComponent.Tick` while on hold calls `StopState(bFailed = true)`;
  - the periodic state update's locked check requires both `bInitialized` and `bInAtomicSection` (no separate "running" flag);
  - all 13 native `ActionSequence` subclasses (including `WillowActionSequencePawn`) share `ActionSequence`'s
    `IsActionReadyToFinish`, which checks `StateFrame.Code == None` (not pending latent action) up `ParentSequence`;
  - `AIComponent.ActivateEvent` runs directly over the per-AI `AIDef.NodeList` copies and its running-action first
    delivery only raises `ActivateEvent(EventName)`;
  - `WaitForPawnToTurn` queries `WillowPawn.GetAimDirection()` (`AimOffset` world aim rotator when set, else
    `Actor.Rotation` forward vector); `WaitForPawnToStop` reads `MyGearboxPawn` unchecked;
  - `AIComponent.Tick` calls `Update()` before the tree-action state step (raw `DeltaTime`, gated on `bInitialized` true
    and `bDoWorkFinished` false, no `ParentSequence` notice); only the rule-engine step calls the
    `ParentSequence` child-finished callback (detaching `ChildSequence`, raising `StopSequence`, and ending poll 1001);
  - `WillowMind.IsInScriptedMovement` clears `FollowActor` only when `FollowActor` is a `Pawn` with `bDeleteMe` or
    `bIsDead` set; `GetPopOpDen` reads `GearboxGlobals.ThePopulationMaster.OpportunityList`; `ShouldLookAtPlayer` checks
    `LookAtPlayer` (`Object.Flag`) and `WillowAIPawn.GetPrimaryUser()` (`PawnsUsingMe`); `CheckForPerch` uses
    `bFoundPerches` radius scan, `IsOnCooldown`, `AnimMap` `Key` (`BodyClass.BodyTag`) match, `TargetVolumes`
    `Touching` match, and `CanUseExpression`;
  - all six `CreatePool` calls in `Controller` and `WillowPlayerController.ApplyCharacterClassStartingValues` pass
    `bReinitializeExistingPool = false`; duplicates and non-authoritative/unspawned managers leave existing pools
    untouched and return the invalid `ResourcePoolReference` (discarded for `ResourcePools[i]`, written to stored
    reference fields when their definition is set);
  - `WillowAICranePawn` and `DeployableTurretActor` inherit `WillowAIPawn.DropCombatPerch` and `IsStaggered` unchanged
    (closing D2 and S2), and `WillowPlayerPawn` inherits `WillowPawn.IsStaggered` (false); `DropCombatPerch` D3
    spawns `PerchProjectile.ProjectileClass` at pawn `Location`/`Rotation`, clears `PerchState.AttachmentName`, calls
    `UpdatePerchState(false)` (detaching `"CombatPerch"` and clearing `bPerchAttached` only when `Mesh != None`),
    initializes with `ExpLevel`, launches at 100 uu/s along facing, calls `MatchCombatPerch`, and clears
    `PerchProjectile`.
- **Hub rulings (approved 2026-12-04, extending `2026-12-04-05`, Off only, gated by an explicit headless setting, logged as harness
  inputs, `Reference` unchanged, UNVERIFIED):**
  - **R1:** headless presentation no-ops for `WillowAIPawn.DropCombatPerch` D3's `UpdatePerchState(false)`
    `"CombatPerch"` mesh-attachment detach (keeping `Mesh != None` and clearing `bPerchAttached`), `MatchCombatPerch`
    when no visual attachment is resident, and `WillowProjectile.InitializeProjectile`'s visual/audio/FX hooks;
  - **R2:** headless no-op for `ResourcePoolManager.CreatePool`'s 5-second on-screen debug warning when all 16 slots
    are full (returning the invalid reference unchanged).
- **Pre-review hygiene (#857):** rebased onto `origin/main` (`ef0b55b3e3`) and aligned cooked UPK property names
  against `GearboxFramework.upk` and `WillowGame.upk` (`Rule.MyActionSequence`, `WillowAIDenComponent.ParentDenAI`,
  `PerchDefinition.PerchAnimData.Key`, and `WillowProjectile.ExpLevel` — `WillowProjectile` has no `GameStage`
  UProperty). Every rule remains explicitly `UNVERIFIED` in game.
