## 2026-12-05: Record link 13 (`go_down`) injured-entry, link 14 bleed-frame, and controller tick tail natives

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-L13-INJURED-TAIL-NATIVES`, analyst only. Docs only: no
code, no dependency, and no bounds check changed.

- **Why:** After clearing `HealthRegenerationDisabled` and `BehaviorContext` on link 13 (`go_down`), the combat
  driver reached unbound native `WillowPlayerController.SetupPostProcessOverlay(int, bool)` inside
  `GD_PlayerShared.injured.PlayerInjuredDefinition.Behavior_PostProcessOverlay_0`. Reading three adjacent scopes in
  one analyst pass — link 13 injured entry (`PlayInjured` -> `injured.BeginState`), link 14 bleed progression
  (`SwitchToSidearm` -> `GoToInjuredAndTargeted` / `ShowScreenParticle` inside `bleed_frame`), and controller
  `PlayerTick` (`UpdatePlayerPostProcessOverlay`, `TickPostProcessChainModifiers`) — lets follow-up implementation
  lanes clear link 13 and its adjacent link 14 / tick hand-offs cleanly.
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
  - `SetupPostProcessOverlay(int, bool)` and `UpdatePlayerPostProcessOverlay(float)` make no rendering or
    `LocalPlayer` calls: they run a state machine and tick loop over `WillowPlayerController.PostProcessOverlayList`
    (`PPUPDATEPHASE_None -> TransitionIn -> TransitionHold -> TransitionOut -> Remove`), where a negative
    `SceneInterpolationDuration` (`-1.0` on `Behavior_PostProcessOverlay_0`'s hold phase) holds indefinitely until
    `ClearPostProcessOverlayQueue` removes the entry. The executable calls C-runtime `rand()` unconditionally on
    every transition even when `Min == Max`; Off computes `Min` deterministically without consuming a shared C-runtime
    `rand()` draw (an explicit UNVERIFIED Off divergence, authorized for `Min == Max`) and refuses `Min != Max` with
    typed `NotPorted` (matching `NATIVE_PARTICLE_ACTIVATION.md`);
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
- **Approved Hub Rulings (`2026-12-05-06`, extending `2026-12-04-05`, `ParityMode::Off` only, `ParityMode::Reference`
  unchanged, UNVERIFIED; `HeadlessPresentation` gates R1 and R3 only — R2 applies unconditionally under either
  setting):**
  - **R1 (approved, gated by `HeadlessPresentation`):** `TickPostProcessChainModifiers` keeps its exact no-op when
    `WorldInfo == None` or `PostProcessChainRecords` is empty regardless of setting; when `WorldInfo != None` and
    `PostProcessChainRecords` is non-empty, it emits a headless presentation diagnostic log and returns `None` when
    `HeadlessPresentation` is enabled, or refuses write-free with typed `NotPorted` when disabled.
  - **R2 (approved — strict option (a), unconditional under either setting):** `WillowBaseStats.IncrementIntStat` /
    `WillowPlayerStats.IncrementIntStat` keeps `Accessed None` script skip when `PlayerStats == None`, and always
    returns typed `NotRead` on a non-None `PlayerStats` regardless of `HeadlessPresentation` until `MapProperty` and
    challenge managers are ported (no silent stats drop).
  - **R3 (approved, gated by `HeadlessPresentation`, logged as harness inputs):** under `HeadlessPresentation`, allow
    `SetOnlyOwnerSee`/`SetIgnoreOwnerHidden`/`SetDepthPriorityGroup`/`SetInWorldForeground` to validate declarations,
    dry-run, and write their reflected properties while skipping the unread scene-proxy reattach; `SetAbsolute` to
    reuse `primitive_scale.rs`'s deferred-transform owner checks (committing directly for unattached ownerless
    components and ordinary owners, keeping typed `NotRead` for unloaded owners under either setting) while bypassing
    only the unread ownerless-attached (`OWN_UPDATE`) and static/tick-disabled owner (`OWNER_UPDATE`) transform
    refreshes; `SetFloatParameter` on `Part_DownState_Screen` (classified load-free) to skip the visual
    emitter-distribution lifetime clamp while updating `InstanceParameters`; and
    `SetInstanceDataOwnerVisibility`/`SetOwnerNoSee` on owned components to reuse `plan_flag` (validating `Owner`,
    `Scene`, `bNeedsReattach`, and `bOwnerNoSee` declarations before the equal-value shortcut) and preserve
    `NATIVE_ATTACH_MESH_TO_PICKUP.md` §2.1.1's owner-residency, owner flag-declaration, and ownerless-scene checks
    while bypassing only the immediate static/tick-disabled owner refresh and committing `bOwnerNoSee` (`UNVERIFIED
    (fitted)`) + `bNeedsReattach`. Each R3 bypass refuses write-free with typed `NotPorted` when `HeadlessPresentation`
    is disabled, while unread non-R3 paths (unloaded objects, ownerless non-zero `Scene`) keep typed `NotRead`.
- **Review of #879, r1:** rewrote assignment-style pseudocode and local aliases in §§2–4 as plain behavioral prose;
  settled the `SetupPostProcessOverlay` `Min == Max` unconditional `rand()` draw as an explicit UNVERIFIED Off
  divergence and switched `Min != Max` to `NotPorted` (`NATIVE_PARTICLE_ACTIVATION.md`); replaced stale placeholder
  numbering and draft ruling wording across `NATIVE_INDEX.md`, `GATES.md`, and `SetAbsolute`, and scoped
  `HeadlessPresentation` strictly to R1 & R3; added `Actor.SetTimer`, `WillowPlayerPawn.HasActiveDuel`, and
  `Actor.Spawn` to the inventory and separated link 13 entry, link 14 `bleed_frame`, and controller `PlayerTick`
  scopes; tightened `OnPlayerEvent` guard precedence, missing-kernel no-op, and `NATIVE_ACTIVATE_BEHAVIOR_EVENT_PARAMETERS.md`
  payload preflight; tightened R3 write-free preflight, preserved `SetOwnerNoSee` invariants, load-free `Template`
  classification, consistent `NotPorted` vs `NotRead` refusal kinds, and added the missing §7 fixtures; replaced
  parity-claim wording with "implements the documented `UNVERIFIED` branch" and carried `bOwnerNoSee`'s
  `UNVERIFIED (fitted)` qualifier forward.
- **Review of #879, r2:** rewrote §2.3 (`TickPostProcessChainModifiers`) around observable effects (removing nested
  loop mirroring and `record.Instance`/`param.CurrentValue` aliases) and removed `raw`/`player_count` aliases in §§3.1
  and 4.1; explicitly mapped `OnPlayerEvent` onto `ow-behavior`'s `fire_event_with` (`"OnPlayerEvent"`,
  `link_id = i32::from(EventOutput)`, `[Instigator, Other]`) and added a §7 two-output fixture; reused `plan_flag` in
  `SetOwnerNoSee` so declarations are checked before equal-value short-circuiting and added an equal-value malformed
  declaration fixture; aligned `SetAbsolute` with `primitive_scale.rs`'s deferred-transform owner checks (direct commit
  for ordinary owners, `NotRead` for unloaded owners, R3 only for `OWN_UPDATE`/`OWNER_UPDATE`) with fixtures under both
  `HeadlessPresentation` settings; narrowed the Link 14 scope claim to transition and screen-particle calls with a link
  to `NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`; replaced "pure" for the overlay routines with "no rendering or
  `LocalPlayer` calls" across `NATIVE_INDEX.md`, `NATIVE_L13_INJURED_TAIL.md`, and this decision.
