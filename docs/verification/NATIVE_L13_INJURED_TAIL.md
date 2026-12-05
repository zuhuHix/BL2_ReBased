# Link 13 (`go_down`) injured-entry and injured-tick tail natives (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-L13-INJURED-TAIL-NATIVES`, analyst only (decision
`2026-12-05-06`).

- **Scope.** Link 13 (`go_down`) enters `WillowPawn.PlayInjured` -> `WillowPlayerPawn.injured.BeginState`, where
  `GD_PlayerShared.injured.PlayerInjuredDefinition.InjuredBehaviors` runs `Behavior_PostProcessOverlay_0`, calling
  `WillowPlayerController.AddPostProcessOverlay` (script) and then unbound native
  `WillowPlayerController.SetupPostProcessOverlay(int, bool)`. This note traces the full L13 `go_down` ->
  `injured.BeginState` -> `SwitchToSidearm` -> `GoToInjuredAndTargeted` -> `PlayerTick` chain, inventories every
  native reached (separating already-bound, already-documented-elsewhere, and newly read), and documents the 13
  newly read natives needed to clear link 13 cleanly in `ParityMode::Off`.
- **Method.** Script bytecode was inspected with `research/script_disasm.py` against the local Borderlands 2 cooked
  packages (`WillowGame.upk`, `Engine.upk`, `GearboxFramework.upk`, `Startup.upk`), property and enum declarations
  were read with `tools/ghidra/class_layout.py` and cooked package metadata, and native implementations were read
  locally from `Borderlands2.exe` using read-only headless Ghidra 12.1.4 under `tools/ue_lock.ps1`. All raw
  analysis files stay under ignored `local/analysis/l13_tail/`.
- **Clean room.** Docs only; zero production code edits. Own-words behavioral descriptions only: no decompiler
  output, pseudocode, addresses, offsets, storage widths, alignment, padding, or listing structure appear here.
- **Verification status.** No real-game session was run. **Every rule in this note is UNVERIFIED in the running
  game.** Anything inferred from field or dispatch fit rather than direct named resolution is additionally marked
  `identified by layout fit, UNVERIFIED (fitted)`.

---

## 1. End-to-end L13 injured-entry and tick inventory

### 1.1 Exact trigger of the current L13 stop

Inside `WillowPawn.injured.BeginState`, when `bCausePlayerDeath` is false and `GetInjuredDefinition()` returns
`GD_PlayerShared.injured.PlayerInjuredDefinition`, the script applies `InjuredAttributeModifiers` and calls
`BehaviorBase.RunBehaviors(InjuredBehaviors, Self, Controller)`.

In `Startup.upk`, `PlayerInjuredDefinition.InjuredBehaviors` holds one behavior:
`GD_PlayerShared.injured.PlayerInjuredDefinition.Behavior_PostProcessOverlay_0` (`Behavior_PostProcessOverlay`),
whose `OverlayParameters` has `MinTransitionInDuration = MaxTransitionInDuration = 1.0` and
`MinTransitionHoldDuration = MaxTransitionHoldDuration = -1.0`. Its script `ApplyBehaviorToContext`:

1. queries `IUpdatePostProcessOverride` on the context object (resolving to `WillowPlayerController`),
2. calls script `WillowPlayerController.AddPostProcessOverlay(OverlayParameters)`, which appends a
   `WillowPlayerController.PostProcessOverlayInfo` entry with `SceneInterpolationPhaseTime = 0.0` to
   `WillowPlayerController.PostProcessOverlayList` and returns its index, and
3. calls native `WillowPlayerController.SetupPostProcessOverlay(Index, true)`.

### 1.2 Full L13 call-chain native inventory (execution order)

Every native reached by `WillowPawn.PlayInjured` -> `WillowPlayerPawn.injured.BeginState` -> `SwitchToSidearm` ->
`GoToInjuredAndTargeted` and the paired `WillowPlayerController.PlayerTick` overlay/chain ticks:

| Stage / Script Caller | Native | Status on `origin/main` (`51358c50`) | Record / Off action |
|---|---|---|---|
| `WillowPawn.injured.BeginState` | `SkillEffectManager.NotifySkillEvent(37)` (`OnDownStateStart`) | Bound (`ow-combat/src/links5_13_14.rs`) | As bound |
| `WillowPawn.injured.BeginState` | `WillowPlayerPawn.SetDefaultStance()` | Bound (`ow-combat/src/stance.rs`) | As bound |
| `WillowPawn.injured.BeginState` | `AttributeDefinitionBase.AddAttributeModifier` | Bound (`ow-combat/src/protection_timer.rs`) | As bound |
| `WillowPawn.injured.BeginState` | `BehaviorBase.RunBehaviors` | Bound (`ow-behavior`) | As bound |
| `Behavior_PostProcessOverlay_0` | `WillowPlayerController.SetupPostProcessOverlay(int, bool)` | **Unbound (current L13 blocker)** | **Read here, §2.1** |
| `WillowPawn.injured.BeginState` / `WillowWeapon.ForceUnzoom` | `WillowWeapon.bZoomed() -> bool` | **Unbound** | **Read here, §3.1** |
| `WillowPawn.injured.BeginState` | `SpecialMoveComponent.Play(..., 'SwitchToSidearm')` | Bound (`ow-skills` / `ow-combat`) | As bound |
| `WillowPawn.injured.BeginState` | `Pawn.IsLocallyControlled()` | Bound (`ow-combat/src/go_down.rs`) | As bound |
| `ClearEnemyTargetQueues` | `Actor.DynamicActors` | Bound (`ow-vm/src/natives_core.rs`) | As bound |
| `ClearEnemyTargetQueues` | `AIComponent.ForceRemoveTarget(Actor)` | **Unbound in `ow-combat`** | Already read in `NATIVE_AI_MELEE.md`; bind in `ow-combat` (gated by `WillowGameInfo.bEnemiesForgetDownedPlayers`) |
| `SetupPlayerInjuredState` | `AnimNode.FindAllAnimNodes` | Bound (`ow-world/src/world/blend_setters.rs`) | As bound |
| `SetupPlayerInjuredState` | `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()` | **Unbound** | **Read here, §3.3** |
| `WillowPlayerController.SetupInjuredState` | `Engine.IsSplitScreen()` | Bound (`ow-combat/src/go_down.rs`) | As bound |
| `WillowPlayerController.SetupInjuredState` | `WillowPlayerController.PlayUIAkEvent(AkEvent)` | **Unbound in `ow-combat`** (bound in `ow-mission/src/bridge.rs` only) | Already read in `NATIVE_CONTROLLER_HELPERS.md`; wire into `ow-combat` |
| `SetBehindView(true)` -> `SetOwnerVisibility(true)` | `WillowPawn.SetInstanceDataOwnerVisibility(bool)` | **Unbound** | **Read here, §3.2** |
| `SetOwnerVisibility(true)` -> `Arms` & `WillowWeapon.ChangeOwnerVisibility` | `PrimitiveComponent.SetOwnerNoSee(bool)` | Bound (`ow-inventory/src/attach_mesh.rs`, `ow-world/src/world/component_setters.rs`) | Already read in `NATIVE_ATTACH_MESH_TO_PICKUP.md`; verify `ow-combat` binds it on `Arms`/weapon components |
| `WillowPlayerPawn.injured.BeginState` | `WillowPlayerController.UpdateInputContext()` | Bound (`ow-world/src/world/after_login.rs`) | As bound |
| `ForceKillSkillsOff` -> `UpdateKillSkills(false)` | `PlayerSkillTree.AllSkillsOfType` (iterator) | **Unbound in `ow-combat`** | Already read in `NATIVE_SKILLS.md`; bind iterator in `ow-combat` |
| `ForceKillSkillsOff` -> `ToggleKillSkillsDisplay(false)` | `WillowPlayerController.GetHUDMovie()` | **Unbound in `ow-combat`** (bound in `ow-mission/src/bridge.rs` only) | Already read in `NATIVE_CONTROLLER_HELPERS.md`; wire into `ow-combat` |
| `WillowPlayerPawn.injured.BeginState` | `StatusEffectsComponent.ClearAllStatusEffects(true)` | Bound (`ow-combat/src/bleed_natives.rs`) | As bound |
| `WillowPlayerPawn.injured.BeginState` | `GearboxDialogComponent.TriggerEvent(DET_PlayerDown)` | **Unbound in `ow-combat`** (bound in `ow-mission/src/bridge.rs` only) | Already read in `NATIVE_DIALOG.md`; wire into `ow-combat` |
| `WillowPlayerPawn.injured.BeginState` | `WillowDialogGlobalsDefinition.TriggerTemplateEvent` | Bound (`ow-combat/src/dialog_templates.rs`) | As bound |
| `WillowPawn.PostPlayerEvent(19)` | `PlayerEventProviderDefinition.OnPlayerEvent(...)` | **Unbound** | **Read here, §4.2** |
| `ServerNotifyIWentDown` | `WorldInfo.AllControllers` | Bound (`ow-world/src/world/all_controllers.rs`) | As bound |
| `ServerNotifyIWentDown` (other controllers) | `WillowPlayerController.NotifyInstinctSkillAction(10)` | Bound as blanket no-op in `ow-combat/src/hit.rs` (`PRESENTATION_NO_OPS`) | **Real rule read here, §4.1** (true no-op for `ISA_FriendWentDown = 10`, real kill-skill logic for `ISA_KilledEnemy = 2`) |
| `ServerNotifyIWentDown` (self controller) | `WillowBaseStats.IncrementIntStat('STAT_PLAYER_TIMES_INJURED')` | **Unbound** (skipped via `Accessed None` when `PlayerStats == None`) | **Read here, §4.3** (virtual `WillowPlayerStats` body) |
| `SwitchToSidearm` -> `WillowClientPlayCameraAnim` | `WillowPlayerController.PlayCameraAnim(...)` | Bound (`ow-combat/src/bleed_natives.rs`) | As bound |
| `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `Controller.IsUsingVehicleEx` / `Actor.AttachComponent` / `MaterialInstance.SetParent` | Bound (`ow-combat`, `ow-inventory`) | As bound |
| `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `ParticleSystemComponent.SetTemplate` & `ActivateSystem` | Bound in `ow-inventory`, **not wired in `ow-combat`** | Already read in `NATIVE_PARTICLE_ACTIVATION.md`; wire or guard |
| `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `ActorComponent.SetTickGroup(ETickingGroup)` | **Unbound** | **Read here, §5.1** |
| `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `PrimitiveComponent.SetAbsolute(optional bool, optional bool, optional bool)` | **Unbound** | **Read here, §5.2** |
| `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `PrimitiveComponent.SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, `SetDepthPriorityGroup`, `SetInWorldForeground` | **Unbound** | **Read here, §5.3** |
| `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `ParticleSystemComponent.SetMaterialParameter(name, MaterialInterface)` | **Unbound** | **Read here, §5.4** |
| `GoToInjuredAndTargeted` | `ParticleSystemComponent.SetFloatParameter('Lifetime', TotalBleedoutTime)` | **Unbound** | **Read here, §5.5** |
| `WillowPlayerController.PlayerTick` | `WillowPlayerController.UpdatePlayerPostProcessOverlay(float)` | **Unbound** | **Read here, §2.2** |
| `WillowPlayerController.PlayerTick` | `WillowPlayerController.TickPostProcessChainModifiers(float)` | **Unbound** | **Read here, §2.3** |

Note on `WillowPlayerController.PushPostProcessChain` and `PopPostProcessChain`: both are pure UnrealScript.
Each checks `LocalPlayer(Player) != None` at entry and returns immediately when `Player` is `None` or not a
`LocalPlayer` (the headless combat world case).

---

## 2. Post-process overlay and chain-modifier natives (`WillowPlayerController`)

### 2.1 `WillowPlayerController.SetupPostProcessOverlay(int Index, bool bReset)` (UNVERIFIED)

**Finding.** `SetupPostProcessOverlay` performs zero rendering, GPU, or `LocalPlayer` calls. It is a pure state
machine over `WillowPlayerController.PostProcessOverlayList` (an array of
`WillowPlayerController.PostProcessOverlayInfo` structs), advancing one entry through the four
`WillowGame.IUpdatePostProcessOverride.EPostProcessOverrideUpdatePhase` phases (`0 = PPUPDATEPHASE_None`,
`1 = PPUPDATEPHASE_TransitionIn`, `2 = PPUPDATEPHASE_TransitionHold`, `3 = PPUPDATEPHASE_TransitionOut`).

**Read behavior (in order):**

1. **Bounds guard:** if `Index < 0` or `Index >= PostProcessOverlayList.len()`, return immediately with no writes.
2. **Reset step:** if `bReset` is true, set the element's `PostProcessOverlayPhase = PPUPDATEPHASE_None (0)` and
   `SceneInterpolationDuration = 0.0`.
3. **Hold-forever guard:** check `0.0 <= SceneInterpolationDuration`. If `SceneInterpolationDuration < 0.0` (or
   NaN), return immediately with no further writes.
   - *Cooked-package consequence for L13:* `Behavior_PostProcessOverlay_0` sets
     `MinTransitionHoldDuration = MaxTransitionHoldDuration = -1.0`. After `TransitionIn` (`1.0` s) finishes and
     transitions into `TransitionHold`, `SceneInterpolationDuration` becomes `-1.0`. Subsequent ticks that re-enter
     `SetupPostProcessOverlay(i, false)` fail `0.0 <= SceneInterpolationDuration` and leave the overlay pinned in
     `TransitionHold` until `ClearPostProcessOverlayQueue(-1)` clears it on recovery or death.
4. **Phase transition** (let `phase = entry.PostProcessOverlayPhase`, and read the `PostProcessOverlay` sub-struct's
   transition bounds):
   - **TransitionIn:** if `phase == PPUPDATEPHASE_None (0)` and `MaxTransitionInDuration != 0.0`:
     - set `PostProcessOverlayPhase = PPUPDATEPHASE_TransitionIn (1)`,
     - set `SceneInterpolationDuration = sample(MinTransitionInDuration, MaxTransitionInDuration)`,
     - set `SceneInterpolationPhaseTime = 0.0`, and return.
   - **TransitionHold:** else if `phase <= PPUPDATEPHASE_TransitionIn (1)` and `MaxTransitionHoldDuration != 0.0`:
     - set `PostProcessOverlayPhase = PPUPDATEPHASE_TransitionHold (2)`,
     - set `SceneInterpolationDuration = sample(MinTransitionHoldDuration, MaxTransitionHoldDuration)`,
     - set `SceneInterpolationPhaseTime = 0.0`, and return.
   - **TransitionOut:** else if `phase < PPUPDATEPHASE_TransitionOut (3)` and `MaxTransitionOutDuration != 0.0`:
     - set `PostProcessOverlayPhase = PPUPDATEPHASE_TransitionOut (3)`,
     - set `SceneInterpolationDuration = sample(MinTransitionOutDuration, MaxTransitionOutDuration)`,
     - set `SceneInterpolationPhaseTime = 0.0`,
     - if `PostProcessOverlay.ClearOverlayQueueAfterTransition` is true, run the same queue-pruning step as
       `WillowPlayerController.ClearPostProcessOverlayQueue(Index)` (`NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`
       §5.3: if `0 < Index < len`, remove elements `0..Index`; then if `len > 1`, remove elements `1..len`, leaving
       the target element at index `0`), and return.
   - **Removal:** otherwise (all remaining phases have `MaxTransition*Duration == 0.0`, or `phase >= 3`), remove
     element `Index` from `PostProcessOverlayList` (shifting trailing elements down by one).

5. **Duration sampling:** the executable computes `rand() * (1.0 / 32767.0) * (Max - Min) + Min` using the C
   runtime's `rand()`. When `Min == Max` (true for every non-zero phase on `Behavior_PostProcessOverlay_0`),
   `(Max - Min)` is `0.0`, so the sampled duration is deterministically `Min` regardless of the RNG output.

**Off contract (load-free, atomic preflight before any write):**

- Receiver must be resident (`NotRead` if unloaded) and a `WillowPlayerController` (`VmError::Script` otherwise).
- Validate argument 0 (`int Index`) and argument 1 (`bool bReset`), and inspect `PostProcessOverlayList` (struct
  array of `WillowPlayerController.PostProcessOverlayInfo` containing `PostProcessOverlay`,
  `SceneInterpolationPhaseTime`, `SceneInterpolationDuration`, `PostProcessOverlayPhase`; `PostProcessOverlay`
  containing the six `Min/MaxTransition*Duration` floats and `ClearOverlayQueueAfterTransition` bool).
- Out-of-bounds `Index` returns `None` with no write.
- For an in-bounds entry: verify `SceneInterpolationDuration` (when `!bReset`) and the selected transition's
  `Min`/`Max` floats are finite (`NotRead` on NaN/infinite).
- If the selected transition has `Min != Max`, return typed `NotRead` (`"WillowPlayerController.SetupPostProcessOverlay: C runtime rand() draw when Min != Max"`, matching `NATIVE_PARTICLE_ACTIVATION.md`'s `DELAY_RANGE` policy) unless a hub ruling authorizes a seeded/VM RNG draw.
- Dry-run the `PostProcessOverlayList` write (`check_write`) before committing the updated array.

### 2.2 `WillowPlayerController.UpdatePlayerPostProcessOverlay(float DeltaTime)` (UNVERIFIED)

**Finding.** Pure array-tick loop over `WillowPlayerController.PostProcessOverlayList`, with zero rendering or
`LocalPlayer` access.

**Read behavior:**

1. Read `mult = WillowPlayerController.PostProcessDurationMultiplier`.
2. Iterate `i` starting at `0` while `i < PostProcessOverlayList.len()` (re-checking the live array length each
   iteration, and unconditionally incrementing `i` by `1` at the end of each iteration even if element `i` was
   removed or the queue was pruned during step 3):
   - If `PostProcessOverlayList[i].PostProcessOverlayPhase != PPUPDATEPHASE_None (0)`:
     - Compute `next = mult * DeltaTime + PostProcessOverlayList[i].SceneInterpolationPhaseTime`.
     - Write `PostProcessOverlayList[i].SceneInterpolationPhaseTime = next`.
     - If `next > PostProcessOverlayList[i].SceneInterpolationDuration` (strictly greater; equality or NaN does not
       trigger): run `SetupPostProcessOverlay(i, false)` (§2.1).

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and a `WillowPlayerController`.
- Validate `DeltaTime` (finite float) and `PostProcessDurationMultiplier` (finite float), and validate the
  `PostProcessOverlayList` struct-array schema.
- Simulate the loop on a cloned `PostProcessOverlayList` buffer first (including any `SetupPostProcessOverlay(i,
  false)` transitions, so a `Min != Max` refusal or non-finite value aborts cleanly with zero writes), dry-run
  `check_write`, then commit the updated `PostProcessOverlayList` once.

### 2.3 `WillowPlayerController.TickPostProcessChainModifiers(float DeltaTime)` (UNVERIFIED)

**Finding.** Drives depth-of-field ray traces and material-effect scalar/vector parameter interpolation on
`WillowPlayerController.PostProcessChainRecords`.

**Read behavior:**

1. If `Actor.WorldInfo == None`, return immediately with no writes.
2. Iterate `PostProcessChainRecords` in reverse (`i = len - 1` down to `0`):
   - **DOF update:** if `record.DOFEffectModifier.bEnabled` and `WorldInfo.TimeSeconds >= record.NextDOFUpdateTime`,
     iterate `record.Instance`'s effects, run a world trace along the controller's view direction from `200.0` to
     `100200.0` units to interpolate each DOF effect's focus distance, and advance `record.NextDOFUpdateTime` by the
     DOF update interval (`identified by layout fit, UNVERIFIED (fitted)`).
   - **Material effect modifiers:** iterate `record.AppliedModifiers` in reverse, and each modifier's `ScalarParams`
     in reverse:
     - Evaluate `MinInput`, `MaxInput`, `MinOutput`, `MaxOutput` (attribute-or-default structs) against the
       controller;
     - Depending on `ScalarParamOperand`: `0` evaluates `Input`; `1` adds `DeltaTime` to `CurrentValue` (target
       `MaxInput`); `2` subtracts `DeltaTime` from `CurrentValue` (target `MinInput`);
     - Normalize `t = (raw - MinInput) / (MaxInput - MinInput)`, clamp `t` to `[0.0, 1.0]` when `bClampInput` is
       set, and compute `out = (MaxOutput - MinOutput) * t + MinOutput`;
     - When `|modifier.CachedValue - out| > 1e-8` and `modifier.MaterialInstance != None`, store
       `param.CurrentValue = out` and push `out` as either a scalar parameter (`!bVectorParam`) or a four-channel
       vector `(out, out, out, out)` (`bVectorParam`) onto `MaterialInstance`; if `!bVectorParam`,
       `record.PopWhenScalarParamIsMaxedOut` is set, and `|out - target| <= 0.001`, remove `param` from
       `ScalarParams`;
     - Remove any `AppliedModifiers` entry whose `ScalarParams` becomes empty.
   - **Auto-pop:** if `record.AppliedModifiers` is empty and `record.PopWhenScalarParamIsMaxedOut` is true, invoke
     the script event `PopPostProcessChain` (`identified by layout fit, UNVERIFIED (fitted)`).

**Off contract:**

- Receiver resident (`NotRead` if unloaded) and a `WillowPlayerController`; validate finite `DeltaTime`.
- When `WorldInfo == None` or `PostProcessChainRecords` is empty (always true in headless worlds with no
  `LocalPlayer` chain pushed): exact no-op, zero writes!
- When `PostProcessChainRecords` is non-empty: emit a headless presentation diagnostic log and return `Ok(())` under **Approved Hub Ruling R1** (§6, `HeadlessPresentation` enabled), or refuse write-free with typed `NotRead`/`NotPorted` (`"WillowPlayerController.TickPostProcessChainModifiers: non-empty PostProcessChainRecords"`) when disabled.

---

## 3. Weapon zoom, instance-data visibility, and injured anim-node override

### 3.1 `WillowWeapon.bZoomed() -> bool` (UNVERIFIED)

**Finding.** Pure single-field read on `WillowWeapon`.

**Read behavior:**

- Reads `WillowWeapon.ZoomState` (`WillowWeapon.EZoomState`: `0 = ZST_NotZoomed`, `1 = ZST_ZoomingIn`,
  `2 = ZST_Zoomed`, `3 = ZST_ZoomingOut`).
- Returns `true` when `ZoomState != ZST_NotZoomed (0)`, and `false` when `ZoomState == ZST_NotZoomed (0)`.
- Zero writes, zero side effects.

**Off contract:**

- Receiver resident (`NotRead` if unloaded) and a `WillowWeapon` (`VmError::Script` otherwise).
- Read `ZoomState` (byte/enum property); return `Value::Bool(raw != 0)`. Load-free and write-free.

### 3.2 `WillowPawn.SetInstanceDataOwnerVisibility(bool bVisible)` (UNVERIFIED)

**Caller on L13.** `WillowPlayerController.SetBehindView(true)` -> `WillowPlayerPawn.SetOwnerVisibility(true)` ->
`WillowPawn.SetOwnerVisibility(true)` -> `WillowPawn.SetInstanceDataOwnerVisibility(true)`.

**Read behavior:**

1. Iterate `WillowPawn.InstanceDataState.Data` (an array of `Engine.IInstanceData.InstanceDataUnion` structs).
2. For each element:
   - Check `entry.Type == IDT_ActorComponent (5)` (`Engine.IInstanceData.EInstanceDataType`) and
     `entry.ComponentData.Component != None` (`Engine.IInstanceData.ComponentData`).
   - If the component is an `Engine.PrimitiveComponent` and its `bIgnoreOwnerHidden` flag is false:
     - Invoke `PrimitiveComponent.SetOwnerNoSee(!bVisible)` on that component.
     - *Polarity check:* `bVisible = true` (entering behind-view / third-person) sets `bOwnerNoSee = false` so the
       owner can see third-person attached components; `bVisible = false` (first-person) sets `bOwnerNoSee = true`
       to hide them. Meanwhile `WillowPlayerPawn.SetOwnerVisibility(bVisible)` separately calls
       `Arms.SetOwnerNoSee(bVisible)` so first-person arms are hidden in behind-view.

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and a `WillowPawn`; validate `bool bVisible`.
- Read `InstanceDataState.Data`; for every entry with `Type == IDT_ActorComponent (5)` and non-None
  `ComponentData.Component`, require the referenced component to be resident (`NotRead` if unloaded).
- Filter to `PrimitiveComponent` instances with `bIgnoreOwnerHidden == false`.
- If no matching `PrimitiveComponent` exists (or every matching component already has `bOwnerNoSee == !bVisible`):
  exact no-op, zero writes.
- Otherwise, plan and execute the exact `PrimitiveComponent.SetOwnerNoSee(!bVisible)` Off rule from
  `NATIVE_ATTACH_MESH_TO_PICKUP.md` (`ow-world/src/world/component_setters.rs`) across all matching components in
  index order, preflighting every component before writing any. (Note: if a matching component has an active `Owner`
  that triggers the unread deferred-reattach owner-component refresh, `SetOwnerNoSee` returns its existing typed
  `NotRead`/`NotPorted` when `HeadlessPresentation` is disabled, or commit `bOwnerNoSee` + `bNeedsReattach` and skip the unread refresh under **Approved Hub Ruling R3** in §6.)

### 3.3 `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()` (UNVERIFIED)

**Finding.** Updates every `WillowAnimNodeBlendSwitch` named `'InjuredOverride'` inside `Pawn.Mesh.Animations`.

**Read behavior:**

1. If `Pawn.Mesh == None`, return immediately with no writes.
2. Query `Pawn.Mesh.Animations` (`AnimTree`) for all nodes named `'InjuredOverride'` whose class is
   `WillowGame.WillowAnimNodeBlendSwitch`.
3. For each matching `WillowAnimNodeBlendSwitch` node:
   - If `WillowPlayerPawn.UseInjuredDefinitionOverride >= 1`: set `node.DesiredSwitch = node.ChildSwitches[0]`.
   - Else (`UseInjuredDefinitionOverride < 1`): set `node.DesiredSwitch = node.ChildSwitches[1]`.
   - (The native asserts `ChildSwitches` has at least 1 or 2 entries respectively.)

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and a `WillowPlayerPawn`.
- If `Pawn.Mesh == None`, return `None` with no writes.
- Require `Pawn.Mesh` resident (`NotRead` if unloaded); if `Mesh.Animations == None`, return `None` with no writes.
- Walk `Mesh.Animations` using the same live anim-node traversal as `AnimNode.FindAllAnimNodes`
  (`NATIVE_LINK1_TAIL_SETTERS.md` / `ow-world/src/world/blend_setters.rs`), requiring every visited node to be
  resident (`NotRead` if unloaded), and collect all `WillowAnimNodeBlendSwitch` nodes whose `NodeName` equals
  `'InjuredOverride'` (case-insensitive `FName` equality).
- If no matching nodes exist: exact no-op, zero writes.
- For every matching node: preflight `UseInjuredDefinitionOverride`, verify `ChildSwitches` contains the required
  index (`0` when `>= 1`, `1` when `< 1`; `VmError::Script` if out of bounds), dry-run `check_write` for
  `DesiredSwitch` on every node, then commit all `DesiredSwitch` writes in order.

---

## 4. Instinct skills, player events, and player stats (`ServerNotifyIWentDown` / `PostPlayerEvent`)

### 4.1 `WillowPlayerController.NotifyInstinctSkillAction(EInstinctSkillActions SkillAction)` (UNVERIFIED)

**Correction to `crates/ow-combat/src/hit.rs`.** `hit.rs` currently registers
`WillowGame.WillowPlayerController.NotifyInstinctSkillAction` inside `PRESENTATION_NO_OPS` as an unconditional
no-op in both `Reference` and `Off`. Reading the native body shows that it is **only** a no-op for actions other
than `ISA_KilledEnemy (2)`; on `ISA_KilledEnemy (2)` it drives kill-skill timer activation and refresh.

**Enum (`WillowGame.WillowPlayerController.EInstinctSkillActions`):** `0 = ISA_Targeting`, `1 = ISA_Targeted`,
`2 = ISA_KilledEnemy`, `3 = ISA_AppliedStatusEffect`, `4 = ISA_CriticalHit`, `5 = ISA_TookPhysicalDamage`,
`6 = ISA_GaveDamage`, `7 = ISA_TookStatusEffectDamage`, `8 = ISA_ScoredHit`, `9 = ISA_DealtExplosiveDamage`,
`10 = ISA_FriendWentDown`, `11 = ISA_DealtStatusEffectDamage`, `12 = ISA_TookShieldDamage`.

**Read behavior:**

1. **Fast exit:** if `SkillAction != ISA_KilledEnemy (2)`, return immediately with zero reads and zero writes.
   - *L13 impact:* `WillowPlayerPawn.ServerNotifyIWentDown` calls
     `NotifyInstinctSkillAction(ISA_FriendWentDown = 10)` on every other `WillowPlayerController`. That call is a
     genuine native no-op.
2. **Kill-skill branch (`SkillAction == ISA_KilledEnemy (2)`):**
   - Save `prev = WillowPlayerController.KillSkillTimeRemaining`.
   - Resolve player count from the world's `GameInfo` (identified by layout fit, `UNVERIFIED (fitted)`; defaults to
     `1` when the engine or game info is absent), and fetch `WillowGlobals.GetGlobalsDefinition()`'s kill-skill
     duration table entry at `player_count - 1` (identified by layout fit, `UNVERIFIED (fitted)`; `0.0` if missing
     or out of range).
   - Check `PlayerSkillTree != None` and call `PlayerSkillTree`'s overridable check for any skill of type
     `ST_KillSkill (3)` (identified by layout fit, `UNVERIFIED (fitted)`).
   - If absent or false:
     - Write `KillSkillTimeRemaining = 0.0`.
     - If `prev > 0.0`, dispatch the controller's kill-skill update event (`UpdateKillSkills(false)`, identified by
       layout fit, `UNVERIFIED (fitted)`).
   - If true:
     - Compute `dur = KillSkillDurationMultiplier * table_duration`.
     - Write `KillSkillTimeRemaining = dur`.
     - If `prev <= 0.0`:
       - Write `DurationOfLastKillSkillActivation = dur`.
       - Dispatch the controller's kill-skill update event (`UpdateKillSkills(true, out bActivated)`, identified by
         layout fit, `UNVERIFIED (fitted)`).
       - If `!bActivated`: mark `bNetDirty = true`, clear `KillSkillTimeRemaining = 0.0`, and return.
   - Mark `bNetDirty = true`.

**Off contract:**

- Keep `Reference` unchanged (blanket no-op in `hit.rs`).
- In `Off`: validate receiver (`WillowPlayerController`, resident) and byte argument `SkillAction`.
  - When `SkillAction != ISA_KilledEnemy (2)` (including L13's `ISA_FriendWentDown = 10`): exact no-op, zero writes.
  - When `SkillAction == ISA_KilledEnemy (2)`: return typed `NotRead`
    (`"WillowPlayerController.NotifyInstinctSkillAction: ISA_KilledEnemy kill-skill timer activation"`) until the
    fitted globals duration-table field and `PlayerSkillTree` kill-skill query are settled in a dedicated skill-tree
    pass (or keep an explicit `NotRead` guard so `Off` never silently drops real kill-skill activations).

### 4.2 `PlayerEventProviderDefinition.OnPlayerEvent(out BehaviorConsumerHandle TheConsumerHandle, EPlayerEventMessage EventOutput, optional Object Instigator, optional Object Other)` (UNVERIFIED)

**Caller on L13.** `WillowPlayerPawn.injured.BeginState` -> `WillowPawn.PostPlayerEvent(PEM_PlayerDown = 19)`.
`PostPlayerEvent` checks `WorldInfo.TimeSeconds > NextPlayerEventTime`, updates `NextPlayerEventTime`, and on an
authoritative pawn (`Role >= ROLE_Authority`) checks `BodyClass != None && BodyClass.PlayerEventDef != None` before
calling `BodyClass.PlayerEventDef.OnPlayerEvent(ConsumerHandle, PEM_PlayerDown, TheInstigator, Other)`.

**Read behavior:**

1. Receiver is a `WillowGame.PlayerEventProviderDefinition` (extends `GBXDefinition`, implements
   `IBehaviorProvider`, owns `ObjectProperty BehaviorProviderDefinition`).
2. Packs `Instigator` and `Other` into two object-typed behavior-event arguments (`BVAR_Object = 5`, with `None`
   when omitted).
3. Resolves the `'OnPlayerEvent'` event on `this` via `IBehaviorProvider` for output index `EventOutput`
   (`EPlayerEventMessage`, `0..=33`, where `19 = PEM_PlayerDown`) with the two arguments.
4. Calls the shared `BehaviorKernel` event-dispatch routine:
   - If the global `BehaviorKernel` is absent, or the provider returned no event for `(OnPlayerEvent, EventOutput)`,
     or `TheConsumerHandle` is not an active registered consumer handle: return immediately with no writes.
   - Otherwise, dispatch the matched behavior sequence in `BehaviorKernel` against `TheConsumerHandle` with the two
     object arguments `(Instigator, Other)`.

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and a `PlayerEventProviderDefinition`; validate `out`
  `BehaviorConsumerHandle`, byte `EventOutput`, and optional object arguments `Instigator` / `Other`.
- If `BehaviorProviderDefinition == None`, or `TheConsumerHandle` is invalid/unregistered in the behavior kernel,
  or the resident decoded `BehaviorProviderDefinition` has no `'OnPlayerEvent'` event matching `EventOutput`: exact
  no-op, zero writes.
- If `BehaviorProviderDefinition` is non-None and not resident: return typed `NotRead` (a load is a write).
- If an active consumer has a matching `'OnPlayerEvent'` sequence for `EventOutput`: dispatch via `ow-behavior`'s
  `BehaviorKernel` with the two `BVAR_Object` arguments `(Instigator, Other)` (or return typed `NotRead` if
  `PlayerEventProviderDefinition`'s `IBehaviorProvider` event lookup is not yet wired into `ow-behavior`).

### 4.3 `WillowBaseStats.IncrementIntStat(name StatId, optional int IncAmount)` (UNVERIFIED)

**Caller on L13.** `WillowPlayerPawn.ServerNotifyIWentDown` loops `WorldInfo.AllControllers(WillowPlayerController)`
and for the downed pawn's own controller executes
`WPC.PlayerStats.IncrementIntStat('STAT_PLAYER_TIMES_INJURED')`. When `WPC.PlayerStats == None` (the headless
combat harness default), UnrealScript's `Context` skips the call as `Accessed None` before the native runs.

**Read behavior:**

1. **Argument default:** omitted `IncAmount` defaults to `1`.
2. **Virtual dispatch:** `WillowBaseStats.IncrementIntStat` unpacks `(StatId, IncAmount)` and dispatches to the
   receiver's class override. The `WillowPlayerStats` override was resolved directly; base `WillowBaseStats` was
   not resolved by constructor-pattern lookup.
3. **`WillowPlayerStats` override (in order):**
   - Reads the current integer value via `GetIntStat(StatId, false)`.
   - **Signed integer overflow rollover:** if `IncAmount > 0` and `current + IncAmount` wraps below `current`,
     reads the challenge-relative delta via `GetIntStat(StatId, true)`, resets the stat to `0`, updates the stat
     entry's base value (and notifies the internal tracker if present), restores the challenge-relative delta,
     re-reads `current`, and clamps `IncAmount` to the signed integer maximum minus `current` if adding it would
     still overflow.
   - **Internal increment:** looks up `StatId` in `StatIDToStatArrayMapping` (an engine `MapProperty` mapping
     `FName` -> array index):
     - If `StatId` is absent: skips the stat write (no-op on the stat table).
     - If the stat has a positive maximum cap: returns early if `current >= cap`, or clamps `IncAmount` to
       `cap - current`.
     - If the entry's kind is integer (`1`), adds `IncAmount` to its integer field and marks the entry dirty.
   - **Challenge and stats-notifier callbacks:** if the engine global is present and `WorldInfo.Game` is a
     `WillowGameInfo`, lazily fetches `WillowGameInfo.GetChallengeManager()` and
     `WillowGameInfo.GetPlayerStatsNotifier()` and invokes their notification virtuals (bodies not read).

**Off contract:**

- On a receiver that is not a `WillowPlayerStats` (e.g. base `WillowBaseStats`): return typed `NotRead`
  (`"WillowBaseStats.IncrementIntStat: base WillowBaseStats implementation not resolved"`).
- On a `WillowPlayerStats` receiver: because `StatIDToStatArrayMapping` is an engine `MapProperty` not yet
  represented in the reflected property store, and `ChallengeManager` / `PlayerStatsNotifier` notifications are
  unread, return typed `NotRead` (`"WillowPlayerStats.IncrementIntStat: StatIDToStatArrayMapping and challenge/stats notifications"`) by default.
- Under **Approved Hub Ruling R2** (§6, strict option), `WillowPlayerStats.IncrementIntStat` keeps typed `NotRead` on a non-None `PlayerStats` until `MapProperty` and challenge managers are ported (`PlayerStats == None` continues to skip via script `Accessed None`).

---

## 5. Screen-particle and component presentation natives (`ShowScreenParticle` / `GoToInjuredAndTargeted`)

When `SpecialMoveComponent.Play(..., 'SwitchToSidearm')` finishes (or its callback runs), `WillowPawn.injured.SwitchToSidearm` calls `WillowPawn.GoToInjuredAndTargeted`, which on a locally controlled `WillowPlayerController` (when `!bInjuredNoTimeout`) calls `WillowPlayerController.ShowScreenParticle` with `InjuredScreenFadePartSys = FX_INT_Screen.Particles.Part_DownState_Screen` and then `ParticleSystemComponent.SetFloatParameter('Lifetime', TotalBleedoutTime)`.

### 5.1 `ActorComponent.SetTickGroup(ETickingGroup NewTickGroup)` (UNVERIFIED)

**Read behavior:** writes `ActorComponent.TickGroup = NewTickGroup` (a single enum property write, zero side
effects, zero scene/owner calls).

**Off contract:**

- Receiver resident (`NotRead` if unloaded) and an `Engine.ActorComponent`; validate byte/enum argument
  `NewTickGroup`.
- Dry-run `check_write` for `TickGroup`, then commit `TickGroup = NewTickGroup`. Full native parity; no stand-in
  needed.

### 5.2 `PrimitiveComponent.SetAbsolute(optional bool bNewAbsoluteTranslation, optional bool bNewAbsoluteRotation, optional bool bNewAbsoluteScale)` (UNVERIFIED)

**Read behavior:**

1. Omitted arguments default to the component's current `AbsoluteTranslation`, `AbsoluteRotation`, and
   `AbsoluteScale` bool properties respectively.
2. Writes all three flags (`AbsoluteTranslation`, `AbsoluteRotation`, `AbsoluteScale`).
3. Calls the shared component transform-dirty helper (also shared with `SetTranslation`, `SetRotation`, `SetScale`,
   `SetScale3D`, `ForceUpdate`):
   - Sets `ActorComponent.bNeedsUpdateTransform = true`.
   - If `ActorComponent.Owner == None`: when `ActorComponent.bAttached` is true, invokes the component's
     overridable transform update (body not read).
   - If `ActorComponent.Owner != None`: when the owner's actor state flags indicate an active live actor (same
     deferred-reattach owner gate noted in `NATIVE_ATTACH_MESH_TO_PICKUP.md` §2.1, `identified by layout fit,
     UNVERIFIED (fitted)`), invokes the owner's component-update virtual (body not read).

**Off contract:**

- Receiver resident (`NotRead` if unloaded) and an `Engine.PrimitiveComponent`; resolve omitted optional bool
  arguments from the component's current `AbsoluteTranslation`, `AbsoluteRotation`, `AbsoluteScale`.
- When `Owner == None && !bAttached` (unattached standalone component): dry-run and write `AbsoluteTranslation`,
  `AbsoluteRotation`, `AbsoluteScale`, and `bNeedsUpdateTransform = true` (full native parity, no unread call
  reached!).
- When `Owner != None` or `bAttached` is true (such as `ShowScreenParticle`, which calls `AttachComponent` right
  before `SetAbsolute(true, true, true)`): return typed `NotRead`
  (`"PrimitiveComponent.SetAbsolute: attached/owned transform update"`) by default, or apply **Proposed Hub
  Ruling R3** (§6, approved) to commit the four reflected flags and skip the headless transform-update refresh.

### 5.3 `PrimitiveComponent.SetOnlyOwnerSee(bool)`, `SetIgnoreOwnerHidden(bool)`, `SetDepthPriorityGroup(ESceneDepthPriorityGroup)`, `SetInWorldForeground(bool)` (UNVERIFIED)

**Read behavior:**

- Each native unpacks its single argument (`bool` for `SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`,
  `SetInWorldForeground`; `ESceneDepthPriorityGroup` byte enum for `SetDepthPriorityGroup`) and dispatches straight
  to `PrimitiveComponent`'s corresponding overridable setter.
- `PrimitiveComponent`'s overridable implementations were not resolved by constructor-pattern scan (same limit
  noted in `NATIVE_ATTACH_MESH_TO_PICKUP.md` for `SetOwnerNoSee`), so the internal reattach/proxy-dirty body of
  these four setters was not directly read. Each corresponds directly to its reflected `PrimitiveComponent`
  property (`bOnlyOwnerSee`, `bIgnoreOwnerHidden`, `DepthPriorityGroup`, `bInWorldForeground`).

**Off contract:**

- By default: return typed `NotRead` (`"PrimitiveComponent.<Name>: overridable setter implementation not resolved"`).
- Under **Approved Hub Ruling R3** (§6, Off only, gated by `HeadlessPresentation` extending
  `2026-12-04-05`): write the corresponding reflected property (`bOnlyOwnerSee`, `bIgnoreOwnerHidden`,
  `DepthPriorityGroup`, `bInWorldForeground`) and skip the unread rendering/scene proxy reattach.

### 5.4 `ParticleSystemComponent.SetMaterialParameter(name ParameterName, MaterialInterface Param)` (UNVERIFIED)

**Read behavior:**

1. If `ParameterName == 'None'`: return immediately with no writes.
2. Scan `ParticleSystemComponent.InstanceParameters` (`ArrayProperty` of `Engine.ParticleSystemComponent.ParticleSysParam`) from index `0`:
   - If an element has `Name == ParameterName` and `ParamType == PSPT_Material (7)`:
     - Set `bIsViewRelevanceDirty` (`identified by layout fit, UNVERIFIED (fitted)`) to `entry.Material != Param`.
     - Write `entry.Material = Param`, and return.
3. If no matching entry was found:
   - Append a zero-initialized `ParticleSysParam` to `InstanceParameters`,
   - Write `Name = ParameterName`, `ParamType = PSPT_Material (7)`,
   - Set `bIsViewRelevanceDirty = (entry.Material != Param)` (i.e., `Param != None` on the fresh zero entry),
   - Write `Material = Param`.

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and an `Engine.ParticleSystemComponent`; validate `ParameterName` and
  `Param` (`None` or a `MaterialInterface` object).
- If `ParameterName == 'None'`: exact no-op, zero writes.
- Validate `InstanceParameters` struct-array schema (`Name`, `ParamType`, `Material`) and `bIsViewRelevanceDirty`
  bool property; compute the updated array and `bIsViewRelevanceDirty` value, dry-run `check_write` for both, then
  commit both. (Parallels `NATIVE_PSC_SET_COLOR_PARAMETER.md`.)

### 5.5 `ParticleSystemComponent.SetFloatParameter(name ParameterName, float Param)` (UNVERIFIED)

**Read behavior:**

1. **Gearbox `Part_DownState_Screen` visual override hook:**
   - If `Template != None` and `Template`'s object name is `'Part_DownState_Screen'`, traverse `Template`'s first
     emitter -> first LOD -> first module -> distribution (`identified by layout fit, UNVERIFIED (fitted)`) and
     write `max(30.0, Param)` into its two float fields (ensuring the FFYL screen-fade particle emitter lifetime
     never drops below 30 seconds).
2. **`InstanceParameters` update:**
   - If `ParameterName == 'None'`: return (after step 1).
   - Scan `InstanceParameters` from index `0`:
     - If an element has `Name == ParameterName` and `ParamType == PSPT_Scalar (1)`:
       - Write `entry.Scalar = Param`, and return.
   - If no matching entry was found:
     - Append a zero-initialized `ParticleSysParam` to `InstanceParameters`,
     - Write `Name = ParameterName`, `ParamType = PSPT_Scalar (1)`, `Scalar = Param`.

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and an `Engine.ParticleSystemComponent`; validate `ParameterName` and
  finite float `Param`.
- When `Template == None` or `Template.Name != 'Part_DownState_Screen'`: full native parity! Update or append the
  `(ParameterName, PSPT_Scalar, Param)` entry in `InstanceParameters` (no-op when `ParameterName == 'None'`),
  dry-running `check_write` before commit.
- When `Template != None && Template.Name == 'Part_DownState_Screen'` (the exact L13 `GoToInjuredAndTargeted`
  call!): apply **Approved Hub Ruling R3** (§6) to log and skip the visual emitter-distribution clamp while performing the exact `InstanceParameters` update when `HeadlessPresentation` is enabled, or refuse write-free with typed `NotRead`/`NotPorted` (`"ParticleSystemComponent.SetFloatParameter: Part_DownState_Screen emitter-distribution lifetime clamp"`) when disabled.

---

## 6. Approved Hub Rulings (`2026-12-05-06`, extending `2026-12-04-05`)

Notice that **`SetupPostProcessOverlay` (when `Min == Max`), `UpdatePlayerPostProcessOverlay` (when `Min == Max`),
`TickPostProcessChainModifiers` (when `PostProcessChainRecords` is empty), `WillowWeapon.bZoomed`,
`WillowPlayerPawn.UpdateInjuredOverrideAnimNode`, `WillowPlayerController.NotifyInstinctSkillAction` (for
`SkillAction != ISA_KilledEnemy`), `ActorComponent.SetTickGroup`, and `ParticleSystemComponent.SetMaterialParameter`**
require **zero** stand-ins — their read native behavior runs directly in `ParityMode::Off`!

The following three headless presentation/stats rulings are settled in decision `2026-12-05-06` (all **Off only**, gated
by `HeadlessPresentation`, logged as harness inputs, `Reference` unchanged, **UNVERIFIED**):

- **Approved Ruling R1 (`TickPostProcessChainModifiers` non-empty chains):** Keep exact no-op when
  `WorldInfo == None` or `PostProcessChainRecords` is empty. When `PostProcessChainRecords` is non-empty under
  `HeadlessPresentation` (extending `2026-12-04-05`), `TickPostProcessChainModifiers` emits a headless presentation
  diagnostic log and returns `Ok(())` instead of refusing on DOF traces and material-effect shader updates. (Without
  `HeadlessPresentation`, refuse write-free with typed `NotRead`/`NotPorted`.)
- **Approved Ruling R2 (`WillowPlayerStats.IncrementIntStat` — strict option):** Keep `Accessed None` skip when
  `PlayerStats == None` (the current combat harness state). On a non-None `WillowPlayerStats`, keep typed `NotRead`
  until `MapProperty` and challenge managers are ported (no silent stats drop).
- **Approved Ruling R3 (Headless `ShowScreenParticle` / `SetBehindView` rendering-component setters):** Under
  `HeadlessPresentation` extending `2026-12-04-05` (logged as harness inputs, `Reference` unchanged, `UNVERIFIED`;
  refuse write-free with typed `NotRead`/`NotPorted` when disabled):
  1. `PrimitiveComponent.SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, `SetDepthPriorityGroup`, and
     `SetInWorldForeground` validate and write their reflected properties (`bOnlyOwnerSee`, `bIgnoreOwnerHidden`,
     `DepthPriorityGroup`, `bInWorldForeground`) and skip the unresolved scene-proxy reattach;
  2. `PrimitiveComponent.SetAbsolute` writes `AbsoluteTranslation`, `AbsoluteRotation`, `AbsoluteScale`,
     and `bNeedsUpdateTransform = true`, skipping the unread attached/owned transform refresh;
  3. `ParticleSystemComponent.SetFloatParameter` on `Part_DownState_Screen` logs and skips the visual
     emitter-distribution `max(30.0, Param)` clamp while still performing the exact `InstanceParameters` update;
  4. `WillowPawn.SetInstanceDataOwnerVisibility` (and `PrimitiveComponent.SetOwnerNoSee` on owned
     components) commits `bOwnerNoSee` + `bNeedsReattach` while skipping the unread owner-component refresh
     (consistent with `Actor.SetHidden`'s approved component-refresh skip in `2026-12-04-05`).

---

## 7. Synthetic test plan for the implementer (AGENTS.md rule 9)

All tests use invented packages/classes built with the existing synthetic test helpers (`package()` / `tag()` /
`TestVm`), zero game payloads:

1. **`SetupPostProcessOverlay` + `UpdatePlayerPostProcessOverlay`:**
   - Out-of-bounds `Index` (`-1`, `len`) is a clean no-op with zero writes.
   - `bReset = true` resets phase to `PPUPDATEPHASE_None` and duration to `0.0` before transitioning into
     `PPUPDATEPHASE_TransitionIn` (`1`) with deterministic `Min == Max == 1.0`.
   - `UpdatePlayerPostProcessOverlay(0.5)` advances `SceneInterpolationPhaseTime` by `0.5 * PostProcessDurationMultiplier`
     without transitioning; a second tick of `0.6` crosses `1.0` strictly (`1.1 > 1.0`) and transitions into
     `PPUPDATEPHASE_TransitionHold` (`2`) with `SceneInterpolationDuration = -1.0`.
   - Subsequent `UpdatePlayerPostProcessOverlay(1.0)` increments `SceneInterpolationPhaseTime`, enters
     `SetupPostProcessOverlay(i, false)`, hits the `SceneInterpolationDuration < 0.0` guard, and stays pinned in
     `TransitionHold` (not removed!).
   - Positive `TransitionHold` -> `TransitionOut` with `ClearOverlayQueueAfterTransition = true` prunes every other
     queue entry, leaving the active entry at slot `0`; finishing `TransitionOut` removes the entry.
   - `Min != Max` returns typed `NotRead` with zero partial writes on `PostProcessOverlayList`.
2. **`TickPostProcessChainModifiers`:**
   - `WorldInfo == None` or empty `PostProcessChainRecords` is an exact no-op.
   - Non-empty `PostProcessChainRecords` returns typed `NotRead`/`NotPorted` when `HeadlessPresentation` is disabled, and logs a presentation no-op under Approved Ruling R1 when enabled.
3. **`WillowWeapon.bZoomed`:**
   - Returns `false` for `ZST_NotZoomed (0)` and `true` for `ZST_ZoomingIn (1)`, `ZST_Zoomed (2)`,
     `ZST_ZoomingOut (3)`, with zero writes.
4. **`WillowPawn.SetInstanceDataOwnerVisibility`:**
   - Empty `InstanceDataState.Data` or non-`IDT_ActorComponent` / non-`PrimitiveComponent` / `bIgnoreOwnerHidden ==
     true` entries produce zero writes.
   - Unowned `PrimitiveComponent` entry with `bIgnoreOwnerHidden == false` sets `bOwnerNoSee = !bVisible` (verifying
     inverted polarity: `bVisible = true` -> `bOwnerNoSee = false`, `bVisible = false` -> `bOwnerNoSee = true`).
   - Unloaded component refuses with `NotRead` before any component is mutated.
5. **`WillowPlayerPawn.UpdateInjuredOverrideAnimNode`:**
   - `Mesh == None`, `Animations == None`, or no `'InjuredOverride'` `WillowAnimNodeBlendSwitch`: no-op.
   - Matching switch node gets `ChildSwitches[0]` when `UseInjuredDefinitionOverride >= 1` and `ChildSwitches[1]`
     when `< 1`.
6. **`WillowPlayerController.NotifyInstinctSkillAction`:**
   - `ISA_FriendWentDown (10)` and all values `!= 2`: exact no-op in Off, zero writes.
   - `ISA_KilledEnemy (2)`: typed `NotRead` in Off (no silent drop), while `Reference` keeps its no-op.
7. **`PlayerEventProviderDefinition.OnPlayerEvent`:**
   - `BehaviorProviderDefinition == None`, inactive consumer handle, or missing `'OnPlayerEvent'` output for
     `PEM_PlayerDown (19)`: exact no-op, zero writes.
   - Unloaded `BehaviorProviderDefinition` refuses with `NotRead`.
8. **`WillowBaseStats.IncrementIntStat`:**
   - Non-`WillowPlayerStats` receiver refuses with `NotRead`; `WillowPlayerStats` refuses with `NotRead` (Approved Ruling R2, strict option).
9. **`SetTickGroup`, `SetAbsolute`, `SetOnlyOwnerSee` / `SetIgnoreOwnerHidden` / `SetDepthPriorityGroup` /
   `SetInWorldForeground`, `SetMaterialParameter`, `SetFloatParameter`:**
   - `SetTickGroup` writes `TickGroup` cleanly.
   - `SetAbsolute` defaults omitted args to current flags, writes all three + `bNeedsUpdateTransform = true` when
     unattached/unowned, and refuses when `HeadlessPresentation` is disabled or skips refresh under Approved Ruling R3 when attached/owned.
   - `SetMaterialParameter` updates existing `(Name, PSPT_Material)` entry in place or appends one, updating
     `bIsViewRelevanceDirty`; `'None'` name is a no-op.
   - `SetFloatParameter` updates existing `(Name, PSPT_Scalar)` entry in place or appends one on normal templates,
     and refuses when `HeadlessPresentation` is disabled or skips visual clamp under Approved Ruling R3 when `Template.Name == 'Part_DownState_Screen'`.

---

## 8. Real-game bl-sdk live-check plan (not run yet)

Follow `docs/verification/REALGAME_GROUND_TRUTH.md` (back up saves first, restore byte-identical saves/config/SDK
settings afterwards, run only in an explicit maintainer-approved real-game session):

1. **Down Maya in combat (FFYL entry) and capture `PostProcessOverlayList` snapshots:**
   - Record `WillowPlayerController.PostProcessOverlayList` immediately after `injured.BeginState` (check
     `PostProcessOverlayPhase == PPUPDATEPHASE_TransitionIn (1)`, `SceneInterpolationDuration == 1.0`,
     `SceneInterpolationPhaseTime` near `0.0`), again at `t > 1.0` s (check phase becomes
     `PPUPDATEPHASE_TransitionHold (2)` and `SceneInterpolationDuration == -1.0`), and again at `t > 3.0` s (check
     entry remains pinned in `TransitionHold` while `SceneInterpolationPhaseTime` keeps rising).
   - Recover or bleed out and check that `ClearPostProcessOverlayQueue(-1)` empties `PostProcessOverlayList`.
2. **Check `WillowWeapon.bZoomed` and `SetInstanceDataOwnerVisibility`:**
   - ADS a weapon (`ZoomState == ZST_Zoomed`), go down, check that `bZoomed()` returns `true` and `StopZoom()`
     returns `ZoomState` to `ZST_NotZoomed` where `bZoomed()` returns `false`.
   - Inspect `Arms.bOwnerNoSee` (`true` in FFYL behind-view) and `InstanceDataState.Data` `PrimitiveComponent`
     entries (`bOwnerNoSee == false` unless `bIgnoreOwnerHidden == true`).
3. **Check `UpdateInjuredOverrideAnimNode`:**
   - Inspect `WillowAnimNodeBlendSwitch` named `'InjuredOverride'` on Maya's `Mesh.Animations` and check whether
     `DesiredSwitch` equals `ChildSwitches[1]` when `UseInjuredDefinitionOverride == 0` and `ChildSwitches[0]` when
     `>= 1`.
4. **Check `NotifyInstinctSkillAction` and `IncrementIntStat`:**
   - On a solo FFYL entry, check that `PlayerStats.GetIntStat('STAT_PLAYER_TIMES_INJURED')` increments by `1`.
   - Kill an enemy with a kill skill spec'd and check that `KillSkillTimeRemaining` and
     `DurationOfLastKillSkillActivation` update on `ISA_KilledEnemy (2)`, while `ISA_FriendWentDown (10)` leaves
     both untouched.
5. **Check `ShowScreenParticle` setters (`GoToInjuredAndTargeted`):**
   - Inspect the spawned `ScreenParticleRecords` entry for `Part_DownState_Screen`: check `TickGroup == 3`,
     `DepthPriorityGroup == 1`, `bInWorldForeground == true`, `bIgnoreOwnerHidden == true`,
     `AbsoluteTranslation == AbsoluteRotation == AbsoluteScale == true`, and `InstanceParameters` contains both the
     `PSPT_Material` entry and `('Lifetime', PSPT_Scalar, TotalBleedoutTime)`.
