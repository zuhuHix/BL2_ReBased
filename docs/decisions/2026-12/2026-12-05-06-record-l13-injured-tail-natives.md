## 2026-12-05: Record link 13 (`go_down`) injured-entry and tick tail natives

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-L13-INJURED-TAIL-NATIVES`, analyst only. Docs only: no
code, no dependency, and no bounds check changed.

- **Why:** After clearing `HealthRegenerationDisabled` and `BehaviorContext` on link 13 (`go_down`), the combat
  driver reached unbound native `WillowPlayerController.SetupPostProcessOverlay(int, bool)` inside
  `GD_PlayerShared.injured.PlayerInjuredDefinition.Behavior_PostProcessOverlay_0`. Reading the full
  `PlayInjured` -> `injured.BeginState` -> `SwitchToSidearm` -> `GoToInjuredAndTargeted` -> `PlayerTick` tail in one
  analyst pass lets the follow-up implementation lane clear link 13 end to end without hitting further unread stops.
- **What:**
  - the new note `docs/verification/NATIVE_L13_INJURED_TAIL.md`;
  - four concise rows in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings under `tools/ue_lock.ps1` against `Borderlands2.exe`
  (`SetupPostProcessOverlay`, `UpdatePlayerPostProcessOverlay`, `TickPostProcessChainModifiers`,
  `NotifyInstinctSkillAction`, `WillowWeapon.bZoomed`, `WillowPawn.SetInstanceDataOwnerVisibility`,
  `WillowPlayerPawn.UpdateInjuredOverrideAnimNode`, `PlayerEventProviderDefinition.OnPlayerEvent`,
  `WillowBaseStats.IncrementIntStat` and the resolved `WillowPlayerStats` override, `ActorComponent.SetTickGroup`,
  `PrimitiveComponent.SetAbsolute` / `SetOnlyOwnerSee` / `SetIgnoreOwnerHidden` / `SetDepthPriorityGroup` /
  `SetInWorldForeground`, and `ParticleSystemComponent.SetMaterialParameter` / `SetFloatParameter`),
  `research/script_disasm.py`, `tools/ghidra/class_layout.py`, and cooked `Startup.upk` / `WillowGame.upk` /
  `Engine.upk` / `GearboxFramework.upk` metadata. Raw output stays under ignored `local/analysis/l13_tail/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - `SetupPostProcessOverlay(int, bool)` and `UpdatePlayerPostProcessOverlay(float)` perform zero rendering or
    `LocalPlayer` calls: they are a pure state machine and tick loop over `WillowPlayerController.PostProcessOverlayList`
    (`PPUPDATEPHASE_None -> TransitionIn -> TransitionHold -> TransitionOut -> Remove`), where a negative
    `SceneInterpolationDuration` (`-1.0` on `Behavior_PostProcessOverlay_0`'s hold phase) holds indefinitely until
    `ClearPostProcessOverlayQueue` removes the entry, and `Min == Max` is deterministic with no `rand()` draw;
  - `TickPostProcessChainModifiers(float)` is an exact no-op when `WorldInfo == None` or `PostProcessChainRecords`
    is empty (the headless L13 state), and drives DOF traces and material-effect parameter updates otherwise;
  - `WillowWeapon.bZoomed()` is a pure read-only check of `ZoomState != ZST_NotZoomed (0)`;
  - `WillowPawn.SetInstanceDataOwnerVisibility(bool)` iterates `InstanceDataState.Data` for `IDT_ActorComponent`
    `PrimitiveComponent` entries with `!bIgnoreOwnerHidden` and calls `SetOwnerNoSee(!bVisible)`;
  - `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()` updates `DesiredSwitch` to `ChildSwitches[0]` (when
    `UseInjuredDefinitionOverride >= 1`) or `ChildSwitches[1]` (otherwise) on every `'InjuredOverride'`
    `WillowAnimNodeBlendSwitch` inside `Mesh.Animations`;
  - `WillowPlayerController.NotifyInstinctSkillAction(EInstinctSkillActions)` is a true native no-op for every
    action except `ISA_KilledEnemy (2)` (so L13's `ISA_FriendWentDown (10)` is a genuine no-op, whereas `hit.rs`'s
    blanket `PRESENTATION_NO_OPS` entry hides real kill-skill timer activation on `ISA_KilledEnemy`);
  - `PlayerEventProviderDefinition.OnPlayerEvent` packs `Instigator` and `Other` as two `BVAR_Object` arguments and
    dispatches `'OnPlayerEvent'` for `EventOutput` (`19 = PEM_PlayerDown`) through `BehaviorKernel`;
  - `WillowBaseStats.IncrementIntStat` defaults omitted `IncAmount` to `1` and dispatches virtually; the
    `WillowPlayerStats` override updates `StatIDToStatArrayMapping` (an engine `MapProperty`) with signed-overflow
    rollover and notifies `ChallengeManager` and `PlayerStatsNotifier` (skipped via `Accessed None` in L13 when
    `PlayerStats == None`);
  - `ActorComponent.SetTickGroup` writes `TickGroup` alone; `PrimitiveComponent.SetAbsolute` writes
    `AbsoluteTranslation`/`AbsoluteRotation`/`AbsoluteScale` and `bNeedsUpdateTransform` plus an attached/owned
    refresh; `SetOnlyOwnerSee`/`SetIgnoreOwnerHidden`/`SetDepthPriorityGroup`/`SetInWorldForeground` dispatch to
    unresolved `PrimitiveComponent` setters; `ParticleSystemComponent.SetMaterialParameter` updates
    `InstanceParameters` and `bIsViewRelevanceDirty`; `SetFloatParameter` updates `InstanceParameters` after a
    special-case `Part_DownState_Screen` emitter-distribution `max(30.0, Param)` clamp;
  - inventory also identifies five already-documented natives (`AIComponent.ForceRemoveTarget`,
    `WillowPlayerController.PlayUIAkEvent`, `WillowPlayerController.GetHUDMovie`, `PlayerSkillTree.AllSkillsOfType`,
    `GearboxDialogComponent.TriggerEvent`) plus `ParticleSystemComponent.SetTemplate`/`ActivateSystem` that are
    documented elsewhere or bound in other crates (`ow-mission`, `ow-inventory`) but not yet wired into `ow-combat`.
- **Approved Hub Rulings (`2026-12-05-06`, extending `2026-12-04-05`, `ParityMode::Off` only, gated by explicit
  `HeadlessPresentation` setting, logged as harness inputs, `ParityMode::Reference` unchanged, UNVERIFIED):**
  - **R1 (approved):** `TickPostProcessChainModifiers` keeps its exact no-op when `WorldInfo == None` or
    `PostProcessChainRecords` is empty; when `PostProcessChainRecords` is non-empty, it emits a headless presentation
    diagnostic log and returns `Ok(())` when `HeadlessPresentation` is enabled, or refuses write-free with typed
    `NotRead`/`NotPorted` when disabled.
  - **R2 (approved — strict option (a)):** `WillowBaseStats.IncrementIntStat` / `WillowPlayerStats.IncrementIntStat`
    keeps `Accessed None` script skip when `PlayerStats == None`, and returns typed `NotRead` on a non-None
    `PlayerStats` until `MapProperty` and challenge managers are ported (no silent stats drop).
  - **R3 (approved):** under `HeadlessPresentation`, allow `SetOnlyOwnerSee`/`SetIgnoreOwnerHidden`/
    `SetDepthPriorityGroup`/`SetInWorldForeground` to validate and write their reflected properties while skipping the
    unread scene-proxy reattach, `SetAbsolute` to write its three flags + `bNeedsUpdateTransform` while skipping the
    unread attached/owned transform refresh, `SetFloatParameter` on `Part_DownState_Screen` to skip the visual
    emitter-distribution lifetime clamp while updating `InstanceParameters`, and
    `SetInstanceDataOwnerVisibility`/`SetOwnerNoSee` on owned components to commit `bOwnerNoSee` + `bNeedsReattach`
    while skipping the unread owner-component refresh (consistent with `Actor.SetHidden` in `2026-12-04-05`); each
    refuses write-free with typed `NotRead`/`NotPorted` when `HeadlessPresentation` is disabled.
