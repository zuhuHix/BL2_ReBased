## 2026-12-05: Record WillowPawn.TryFullBodyGib gib test and GearboxEngineGlobals.GetGearboxEngineGlobals

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-TRY-FULL-BODY-GIB`, analyst only. Docs only:
no code, no dependency, and no bounds check changed.

- **Why:** Runner R's `probe-14-of-14` proved link 13 (`go_down`, Maya taking a fatal melee swing into
  FFYL / `Injured`) cleared `AllSkillsOfType` cleanly and stopped on one last `NotRead`:
  `WillowPawn.TryFullBodyGib`'s `GIB_TEST` (`crates/ow-combat/src/bcyl_tail.rs:222`). Reading the
  gib test, `DeathTime` check, `WillowPlayerPawn` override, and `GetGearboxEngineGlobals` lets the
  follow-up implementation lane clear link 13 cleanly.
- **What:**
  - the new note `docs/verification/NATIVE_TRY_FULL_BODY_GIB.md`;
  - one new row in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings under `tools/ue_lock.ps1` against
  `Borderlands2.exe` (`AWillowPawn::execTryFullBodyGib`, `AWillowPawn::TryFullBodyGib`,
  `BodyClassDeathDefinition` `GibTriggers` scan, `AWillowPawn::FullBodyGib`,
  `AWillowPlayerPawn::FullBodyGib`, `UGearboxEngineGlobals::execGetGearboxEngineGlobals`,
  `UGearboxGlobals::execGetGearboxGlobals`, and `UWillowGlobals::execGetWillowGlobals`), plus
  `research/script_disasm.py` (`WillowPawn.PlayHit`, `WillowPawn.CheckGoToDyingState`) and
  `tools/ghidra/class_layout.py` (`BodyClassDeathDefinition`, `BodyHitRegionDefinition.GoreTriggerData`,
  `WillowPawn`) against installed `WillowGame.upk`. Raw output stays under ignored
  `local/analysis/try_full_body_gib/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **`WillowPawn.TryFullBodyGib`:** After the existing `bGibbed || MyDeathDef == None` and
    `GetHealth() > 0.0` early outs (when `bDidServerGibPawn` is clear), computes
    `damage_ratio = MaxHealth <= 0.0 ? 1.0 : Damage / MaxHealth`, scans
    `MyDeathDef.GibTriggers` (`Array<BodyHitRegionDefinition.GoreTriggerData>`) requiring
    `HealthPctDamageThreshold <= damage_ratio`, `DamageTypeTrigger == None || == DamageTypeDefinition`,
    and `DamageSourceTrigger == None || (DamageType != None && DamageType.IsChildOf(DamageSourceTrigger))`,
    and then requires `|WorldInfo.TimeSeconds - Pawn.DeathTime| < 0.0001`. If either check fails,
    returns `bGibbed` (`false`) with zero writes — clearing Maya's L13 FFYL hit and L3 non-gibbing
    kills cleanly.
  - **Gib execution when triggered (addendum `ANALYST-FULL-BODY-GIB-EXECUTION`, §1.5, retiring
    `THE_GIB` / `GIB_RUN` for L3/L5 overkill gibs):** `WillowPlayerPawn` overrides the virtual gib
    routine to never gib player pawns (only calling script `CheckGoToDyingState()`, leaving
    `bGibbed == false`). `WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`, and
    `DeployableTurretActor` share the exact same base `WillowPawn::FullBodyGib` body (no
    `WillowAIPawn` override): unless `ShouldCensorContent()` (`Default__GameInfo.GoreLevel > 0` /
    local profile `WPS_ShouldCensorContent`; off by default in headless) and `MyDeathDef.bCensorGibs`
    are both `true`, it sets `bGibbed = true`, dispatches `BodyClassDeathDefinition.OnDeathGib`
    (`BehaviorKernel` `'OnDeathGib'` on `MyDeathDef.BehaviorProviderDefinition` with
    `ConsumerHandle` and `InstigatedBy`), calls `Actor.SetHidden(true)`, calls
    `TheTargetableList.UnRegisterTargetable(this)` when `TheTargetableList != None`, and stops
    `GearboxPawn.DyingScream` (`Engine.AkEvent.AkPlayingInfo` audio stop — **no** component/actor
    attachment teardown exists in `FullBodyGib`, and empty `DyingScream` is a native no-op). Even
    when censored, off-client (`WorldInfo.NetMode != NM_Client (3)`) it sets
    `bDidServerGibPawn = true`, `bNetDirty = true`, and `bSkipHiddenReplication = true` (correcting
    the earlier summary's `bForceNetUpdate`), and when `InstigatedBy` is a `WillowPlayerController`
    with non-`None` `PlayerStats` it calls `IncrementIntStat('STAT_PLAYER_NUM_GIB_KILLS', 1)`
    (no-op when `PlayerStats == None`). Finally `TryFullBodyGib` calls `CheckGoToDyingState()`.
  - **`GearboxEngineGlobals.GetGearboxEngineGlobals()`:** Returns the exact same globals singleton
    object as `GearboxGlobals.GetGearboxGlobals()` and `WillowGlobals.GetWillowGlobals()` (`None`
    when the engine singleton is absent).
- **Hub rulings:** Zero new Hub rulings are needed. `Actor.SetHidden(true)`'s `ForceUpdateComponents`
  skip (and clearing active `DyingScream` if populated; empty is a native no-op) uses existing
  approved `HeadlessPresentation` (`2026-12-04-05`); `TheTargetableList` follows `2026-12-05-07`
  (no-op when `None`/empty, typed `NotRead` when populated); `PlayerStats.IncrementIntStat` follows
  Approved Hub Ruling R2 in `2026-12-05-06` (no-op when `None`, strict typed `NotRead` when non-`None`).
- **Mode split:** `ParityMode::Reference` remains unchanged; all follow-up changes are scoped to
  `ParityMode::Off` with synthetic-only tests (`AGENTS.md` rule 9).
