# Link 13 (`go_down`) injured-entry, link 14 bleed-frame, and controller tick tail natives (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-L13-INJURED-TAIL-NATIVES`, analyst only (decision
`2026-12-05-06`).

- **Scope.** Link 13 (`go_down`) enters `WillowPawn.PlayInjured` -> `WillowPlayerPawn.injured.BeginState`, where
  `GD_PlayerShared.injured.PlayerInjuredDefinition.InjuredBehaviors` runs `Behavior_PostProcessOverlay_0`, calling
  `WillowPlayerController.AddPostProcessOverlay` (script) and then unbound native
  `WillowPlayerController.SetupPostProcessOverlay(int, bool)`. This note traces three distinct execution scopes:
  1. **Link 13 injured entry:** `WillowPawn.PlayInjured` -> `WillowPawn.injured.BeginState` and
     `WillowPlayerPawn.injured.BeginState`;
  2. **Link 14 injured-transition and screen-particle calls (inside `bleed_frame`, `crates/ow-combat/src/run.rs`):**
     `SwitchToSidearm` -> `GoToInjuredAndTargeted`, `SetupInjuredInteraction`, and `ShowScreenParticle` (narrowed to
     those transition and screen-particle calls; see
     [NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md](NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md) for the full Link 14
     bleed-frame, death-camera, and respawn inventory including `ClearPostProcessOverlayQueue`, `StopCameraAnim`,
     `TermRagdoll`, and `NoFailSetPawnLocation`);
  3. **Controller `PlayerTick`:** `WillowPlayerController.UpdatePlayerPostProcessOverlay` and
     `WillowPlayerController.TickPostProcessChainModifiers`.

  It inventories the natives reached across those three bounded call chains (separating already-bound,
  already-documented-elsewhere, and newly read), and documents the 13 newly read native groups needed in
  `ParityMode::Off`.
- **Method.** Script bytecode was inspected with `research/script_disasm.py` against the local Borderlands 2 cooked
  packages (`WillowGame.upk`, `Engine.upk`, `GearboxFramework.upk`, `Startup.upk`), property and enum declarations
  were read with `tools/ghidra/class_layout.py` and cooked package metadata, and native implementations were read
  locally from `Borderlands2.exe` using read-only headless Ghidra 12.1.4 under `tools/ue_lock.ps1`. All raw
  analysis files stay under ignored `local/analysis/l13_tail/`.
- **Clean room.** Docs only; zero production code edits. Own-words behavioral descriptions only: no decompiler
  output, pseudocode, addresses, offsets, storage widths, alignment, or listing structure appear here.
- **Verification status.** No real-game session was run. **Every rule in this note is UNVERIFIED in the running
  game.** Anything inferred from field or dispatch fit rather than direct named resolution is additionally marked
  `identified by layout fit, UNVERIFIED (fitted)`.

---

## 1. End-to-end injured-entry, bleed-frame, and controller-tick inventory

### 1.1 Exact trigger of the current L13 stop

Inside `WillowPawn.injured.BeginState`, when `bCausePlayerDeath` is false and `GetInjuredDefinition()` returns
`GD_PlayerShared.injured.PlayerInjuredDefinition`, the script applies `InjuredAttributeModifiers` and calls
`BehaviorBase.RunBehaviors(InjuredBehaviors, Self, Controller)`.

In `Startup.upk`, `PlayerInjuredDefinition.InjuredBehaviors` holds one behavior:
`GD_PlayerShared.injured.PlayerInjuredDefinition.Behavior_PostProcessOverlay_0` (`Behavior_PostProcessOverlay`),
whose `OverlayParameters` has `MinTransitionInDuration` and `MaxTransitionInDuration` both equal to `1.0`, and
`MinTransitionHoldDuration` and `MaxTransitionHoldDuration` both equal to `-1.0`. Its script
`ApplyBehaviorToContext`:

1. queries `IUpdatePostProcessOverride` on the context object (resolving to `WillowPlayerController`),
2. calls script `WillowPlayerController.AddPostProcessOverlay(OverlayParameters)`, which appends a
   `WillowPlayerController.PostProcessOverlayInfo` entry with `SceneInterpolationPhaseTime` set to `0.0` to
   `WillowPlayerController.PostProcessOverlayList` and returns its index, and
3. calls native `WillowPlayerController.SetupPostProcessOverlay(Index, true)`.

### 1.2 Call-chain native inventory by execution scope (execution order)

Natives reached across (a) **link 13 injured entry** (`WillowPawn.PlayInjured` -> `WillowPawn.injured.BeginState` /
`WillowPlayerPawn.injured.BeginState`), (b) **link 14 injured-transition and screen-particle calls** (`SwitchToSidearm`
-> `GoToInjuredAndTargeted` / `SetupInjuredInteraction` / `ShowScreenParticle`, run inside `bleed_frame` in
`crates/ow-combat/src/run.rs`; for the broader Link 14 bleed-frame, death-camera, and respawn inventory including later
calls such as `ClearPostProcessOverlayQueue` and `StopCameraAnim`, see
[NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md](NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md)), and (c) **controller
`PlayerTick`** (`UpdatePlayerPostProcessOverlay` and `TickPostProcessChainModifiers`):

| Scope | Script Caller | Native | Status on `origin/main` (`51358c50`) | Record / Off action |
|---|---|---|---|---|
| Link 13 entry | `WillowPawn.injured.BeginState` | `SkillEffectManager.NotifySkillEvent(37)` (`OnDownStateStart`) | Bound (`ow-combat/src/links5_13_14.rs`) | As bound |
| Link 13 entry | `WillowPawn.injured.BeginState` | `WillowPlayerPawn.SetDefaultStance()` | Bound (`ow-combat/src/stance.rs`) | As bound |
| Link 13 entry | `WillowPawn.injured.BeginState` | `AttributeDefinitionBase.AddAttributeModifier` | Bound (`ow-combat/src/protection_timer.rs`) | As bound |
| Link 13 entry | `WillowPawn.injured.BeginState` | `BehaviorBase.RunBehaviors` | Bound (`ow-behavior`) | As bound |
| Link 13 entry | `Behavior_PostProcessOverlay_0` | `WillowPlayerController.SetupPostProcessOverlay(int, bool)` | **Unbound (current L13 blocker)** | **Read here, §2.1** |
| Link 13 entry | `WillowPawn.injured.BeginState` / `WillowWeapon.ForceUnzoom` | `WillowWeapon.bZoomed() -> bool` | **Unbound** | **Read here, §3.1** |
| Link 13 entry | `WillowPawn.injured.BeginState` | `SpecialMoveComponent.Play(..., 'SwitchToSidearm')` | Bound (`ow-skills` / `ow-combat`) | As bound |
| Link 13 entry | `WillowPawn.injured.BeginState` | `Pawn.IsLocallyControlled()` | Bound (`ow-combat/src/go_down.rs`) | As bound |
| Link 13 entry | `ClearEnemyTargetQueues` | `Actor.DynamicActors` | Bound (`ow-vm/src/natives_core.rs`) | As bound |
| Link 13 entry | `ClearEnemyTargetQueues` | `AIComponent.ForceRemoveTarget(Actor)` | **Unbound in `ow-combat`** | Already read in `NATIVE_AI_MELEE.md`; bind in `ow-combat` (gated by `WillowGameInfo.bEnemiesForgetDownedPlayers`) |
| Link 13 entry | `SetupPlayerInjuredState` | `AnimNode.FindAllAnimNodes` | Bound (`ow-world/src/world/blend_setters.rs`) | As bound |
| Link 13 entry | `SetupPlayerInjuredState` | `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()` | **Unbound** | **Read here, §3.3** |
| Link 13 entry | `WillowPlayerController.SetupInjuredState` | `Engine.IsSplitScreen()` | Bound (`ow-combat/src/go_down.rs`) | As bound |
| Link 13 entry | `WillowPlayerController.SetupInjuredState` | `WillowPlayerController.PlayUIAkEvent(AkEvent)` | **Unbound in `ow-combat`** (bound in `ow-mission/src/bridge.rs` only) | Already read in `NATIVE_CONTROLLER_HELPERS.md`; wire into `ow-combat` |
| Link 13 entry | `SetBehindView(true)` -> `SetOwnerVisibility(true)` | `WillowPawn.SetInstanceDataOwnerVisibility(bool)` | **Unbound** | **Read here, §3.2** |
| Link 13 entry | `SetOwnerVisibility(true)` -> `Arms` & `WillowWeapon.ChangeOwnerVisibility` | `PrimitiveComponent.SetOwnerNoSee(bool)` | Bound (`ow-inventory/src/attach_mesh.rs`, `ow-world/src/world/component_setters.rs`) | Already read in `NATIVE_ATTACH_MESH_TO_PICKUP.md`; ensure `ow-combat` binds it on `Arms`/weapon components |
| Link 13 entry | `WillowPlayerPawn.injured.BeginState` | `WillowPlayerController.UpdateInputContext()` | Bound (`ow-world/src/world/after_login.rs`) | As bound |
| Link 13 entry | `WillowPlayerPawn.injured.BeginState` | `Actor.SetTimer(..., 'CheckShouldBeAutoRevived')` | Bound (`ow-world/src/timers.rs`) | As bound |
| Link 13 entry | `ForceKillSkillsOff` -> `UpdateKillSkills(false)` | `PlayerSkillTree.AllSkillsOfType` (iterator) | **Unbound in `ow-combat`** | Already read in `NATIVE_SKILLS.md`; bind iterator in `ow-combat` |
| Link 13 entry | `ForceKillSkillsOff` -> `ToggleKillSkillsDisplay(false)` | `WillowPlayerController.GetHUDMovie()` | **Unbound in `ow-combat`** (bound in `ow-mission/src/bridge.rs` only) | Already read in `NATIVE_CONTROLLER_HELPERS.md`; wire into `ow-combat` |
| Link 13 entry | `WillowPlayerPawn.injured.BeginState` | `StatusEffectsComponent.ClearAllStatusEffects(true)` | Bound (`ow-combat/src/bleed_natives.rs`) | As bound |
| Link 13 entry | `WillowPlayerPawn.injured.BeginState` | `GearboxDialogComponent.TriggerEvent(DET_PlayerDown)` | **Unbound in `ow-combat`** (bound in `ow-mission/src/bridge.rs` only) | Already read in `NATIVE_DIALOG.md`; wire into `ow-combat` |
| Link 13 entry | `WillowPlayerPawn.injured.BeginState` | `WillowDialogGlobalsDefinition.TriggerTemplateEvent` | Bound (`ow-combat/src/dialog_templates.rs`) | As bound |
| Link 13 entry | `WillowPawn.PostPlayerEvent(19)` | `PlayerEventProviderDefinition.OnPlayerEvent(...)` | **Unbound** | **Read here, §4.2** |
| Link 13 entry | `WillowPlayerPawn.injured.BeginState` | `WillowPlayerPawn.HasActiveDuel(out Other)` | Bound (`ow-combat/src/down.rs`) | As bound (returns false; no versus duel in VM) |
| Link 13 entry | `ServerNotifyIWentDown` | `WorldInfo.AllControllers` | Bound (`ow-world/src/world/all_controllers.rs`) | As bound |
| Link 13 entry | `ServerNotifyIWentDown` (other controllers) | `WillowPlayerController.NotifyInstinctSkillAction(10)` | Bound as blanket no-op in `ow-combat/src/hit.rs` (`PRESENTATION_NO_OPS`) | **Real rule read here, §4.1** (true no-op for `ISA_FriendWentDown = 10`, real kill-skill logic for `ISA_KilledEnemy = 2`) |
| Link 13 entry | `ServerNotifyIWentDown` (self controller) | `WillowBaseStats.IncrementIntStat('STAT_PLAYER_TIMES_INJURED')` | **Unbound** (skipped via `Accessed None` when `PlayerStats == None`) | **Read here, §4.3** (virtual `WillowPlayerStats` body) |
| Link 14 bleed (`bleed_frame`) | `SwitchToSidearm` -> `SetupInjuredInteraction` | `Actor.Spawn(PawnInteractionProxy, ...)` | Bound (`ow-world/src/actors.rs`) | As bound |
| Link 14 bleed (`bleed_frame`) | `SwitchToSidearm` -> `WillowClientPlayCameraAnim` | `WillowPlayerController.PlayCameraAnim(...)` | Bound (`ow-combat/src/bleed_natives.rs`) | As bound |
| Link 14 bleed (`bleed_frame`) | `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `Controller.IsUsingVehicleEx` / `Actor.AttachComponent` / `MaterialInstance.SetParent` | Bound (`ow-combat`, `ow-inventory`) | As bound |
| Link 14 bleed (`bleed_frame`) | `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `ParticleSystemComponent.SetTemplate` & `ActivateSystem` | Bound in `ow-inventory`, **not wired in `ow-combat`** | Already read in `NATIVE_PARTICLE_ACTIVATION.md`; wire or guard |
| Link 14 bleed (`bleed_frame`) | `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `ActorComponent.SetTickGroup(ETickingGroup)` | **Unbound** | **Read here, §5.1** |
| Link 14 bleed (`bleed_frame`) | `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `PrimitiveComponent.SetAbsolute(optional bool, optional bool, optional bool)` | **Unbound** | **Read here, §5.2** |
| Link 14 bleed (`bleed_frame`) | `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `PrimitiveComponent.SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, `SetDepthPriorityGroup`, `SetInWorldForeground` | **Unbound** | **Read here, §5.3** |
| Link 14 bleed (`bleed_frame`) | `GoToInjuredAndTargeted` -> `ShowScreenParticle` | `ParticleSystemComponent.SetMaterialParameter(name, MaterialInterface)` | **Unbound** | **Read here, §5.4** |
| Link 14 bleed (`bleed_frame`) | `GoToInjuredAndTargeted` | `ParticleSystemComponent.SetFloatParameter('Lifetime', TotalBleedoutTime)` | **Unbound** | **Read here, §5.5** |
| Controller `PlayerTick` | `WillowPlayerController.PlayerTick` | `WillowPlayerController.UpdatePlayerPostProcessOverlay(float)` | **Unbound** | **Read here, §2.2** |
| Controller `PlayerTick` | `WillowPlayerController.PlayerTick` | `WillowPlayerController.TickPostProcessChainModifiers(float)` | **Unbound** | **Read here, §2.3** |

Note on `WillowPlayerController.PushPostProcessChain` and `PopPostProcessChain`: both are pure UnrealScript.
Each checks `LocalPlayer(Player) != None` at entry and returns immediately when `Player` is `None` or not a
`LocalPlayer` (the headless combat world case).

---

## 2. Post-process overlay and chain-modifier natives (`WillowPlayerController`)

### 2.1 `WillowPlayerController.SetupPostProcessOverlay(int Index, bool bReset)` (UNVERIFIED)

**Finding.** `SetupPostProcessOverlay` makes no rendering, GPU, or `LocalPlayer` calls; it advances a state machine
over `WillowPlayerController.PostProcessOverlayList` (an array of
`WillowPlayerController.PostProcessOverlayInfo` structs) through the four
`WillowGame.IUpdatePostProcessOverride.EPostProcessOverrideUpdatePhase` phases (`0 = PPUPDATEPHASE_None`,
`1 = PPUPDATEPHASE_TransitionIn`, `2 = PPUPDATEPHASE_TransitionHold`, `3 = PPUPDATEPHASE_TransitionOut`).

**Read behavior (in order):**

1. **Bounds guard:** if `Index` is negative or at or past the length of `PostProcessOverlayList`, the call returns
   immediately with no writes.
2. **Reset step:** if `bReset` is true, the element's `PostProcessOverlayPhase` is set to `PPUPDATEPHASE_None` (`0`)
   and its `SceneInterpolationDuration` is set to `0.0`.
3. **Hold-forever guard:** if the element's `SceneInterpolationDuration` is negative or NaN (the native requires
   `0.0 <= SceneInterpolationDuration`), the call returns immediately with no further writes.
   - *Cooked-package consequence for L13:* `Behavior_PostProcessOverlay_0` has `MinTransitionHoldDuration` and
     `MaxTransitionHoldDuration` both equal to `-1.0`. After `TransitionIn` (`1.0` s) finishes and advances into
     `TransitionHold`, `SceneInterpolationDuration` becomes `-1.0`. Subsequent ticks that re-enter
     `SetupPostProcessOverlay(Index, false)` fail the non-negative guard and leave the overlay pinned in
     `TransitionHold` until `ClearPostProcessOverlayQueue(-1)` clears it on recovery or death.
4. **Phase transition:** inspecting the element's current `PostProcessOverlayPhase` and the transition duration bounds
   in its nested `PostProcessOverlay` struct, the native selects the first matching branch below:
   - **TransitionIn:** when the current phase is `PPUPDATEPHASE_None` (`0`) and `MaxTransitionInDuration` is
     non-zero, it draws a duration from the `[MinTransitionInDuration, MaxTransitionInDuration]` range (step 5),
     writes `PostProcessOverlayPhase` to `PPUPDATEPHASE_TransitionIn` (`1`), writes `SceneInterpolationDuration` to
     that drawn duration, resets `SceneInterpolationPhaseTime` to `0.0`, and returns.
   - **TransitionHold:** otherwise, when the current phase is at most `PPUPDATEPHASE_TransitionIn` (`1`) and
     `MaxTransitionHoldDuration` is non-zero, it draws a duration from the
     `[MinTransitionHoldDuration, MaxTransitionHoldDuration]` range (step 5), writes `PostProcessOverlayPhase` to
     `PPUPDATEPHASE_TransitionHold` (`2`), writes `SceneInterpolationDuration` to that drawn duration, resets
     `SceneInterpolationPhaseTime` to `0.0`, and returns.
   - **TransitionOut:** otherwise, when the current phase is below `PPUPDATEPHASE_TransitionOut` (`3`) and
     `MaxTransitionOutDuration` is non-zero, it draws a duration from the
     `[MinTransitionOutDuration, MaxTransitionOutDuration]` range (step 5), writes `SceneInterpolationDuration` to
     that drawn duration, writes `PostProcessOverlayPhase` to `PPUPDATEPHASE_TransitionOut` (`3`), resets
     `SceneInterpolationPhaseTime` to `0.0`, and — when `ClearOverlayQueueAfterTransition` is true on the nested
     `PostProcessOverlay` — runs the same queue-pruning step as
     `WillowPlayerController.ClearPostProcessOverlayQueue(Index)` (`NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` §5.3:
     when `Index` is strictly between `0` and the list length, removes elements before `Index`, shifting the target
     element to index `0`; then when more than one element remains, removes every element after index `0`), and
     returns.
   - **Removal:** otherwise (all remaining phases have a zero maximum duration, or the phase is already at or past
     `PPUPDATEPHASE_TransitionOut`), it removes the element at `Index` from `PostProcessOverlayList`, shifting all
     trailing elements down by one.
5. **Duration sampling and C-runtime `rand()` behavior:** on every `TransitionIn`, `TransitionHold`, and
   `TransitionOut` transition, the executable unconditionally invokes the C runtime's `rand()` and computes
   `Min + (float(rand()) / 32767.0) * (Max - Min)`.
   - When `Min == Max` (true for both non-zero phases of `Behavior_PostProcessOverlay_0`: `1.0`/`1.0` for
     `TransitionIn` and `-1.0`/`-1.0` for `TransitionHold`), the product with `(Max - Min)` is `0.0`, so the written
     `SceneInterpolationDuration` is deterministically `Min` regardless of the draw, although the executable still
     consumes one draw from its process-wide C-runtime `rand()` state.
   - Because the port splits RNG streams and does not maintain a single shared C-runtime `rand()` state
     (`NATIVE_PARTICLE_ACTIVATION.md` §7, hub ruling 2), omitting that consumed `rand()` draw when `Min == Max` is
     an explicit **UNVERIFIED Off divergence** (authorized here for the deterministic `Min == Max` path so the
     computed duration matches without mutating any unrelated RNG stream). When `Min != Max`, Off refuses with
     **`NotYet` of kind `NotPorted`**, matching `NATIVE_PARTICLE_ACTIVATION.md`'s `bUseDelayRange` policy.

**Off contract (load-free, atomic preflight before any write):**

- Receiver must be resident (`NotRead` if unloaded) and a `WillowPlayerController` (`VmError::Script` otherwise).
- Validate argument 0 (`int Index`) and argument 1 (`bool bReset`), and inspect `PostProcessOverlayList` (struct
  array of `WillowPlayerController.PostProcessOverlayInfo` containing `PostProcessOverlay`,
  `SceneInterpolationPhaseTime`, `SceneInterpolationDuration`, `PostProcessOverlayPhase`; `PostProcessOverlay`
  containing the six `Min/MaxTransition*Duration` floats and `ClearOverlayQueueAfterTransition` bool).
- Out-of-bounds `Index` returns `None` with no write.
- For an in-bounds entry: verify `SceneInterpolationDuration` (when `!bReset`) and the selected transition's
  `Min`/`Max` floats are finite (`NotRead` on NaN/infinite).
- If the selected transition has `Min != Max`, return typed **`NotPorted`**
  (`"WillowPlayerController.SetupPostProcessOverlay: C runtime rand() draw when Min != Max"`, matching
  `NATIVE_PARTICLE_ACTIVATION.md` §7 ruling 2).
- If `Min == Max`, use `Min` directly (UNVERIFIED Off divergence: does not advance a shared C-runtime `rand()`
  state).
- Dry-run the `PostProcessOverlayList` write (`check_write`) before committing the updated array.

### 2.2 `WillowPlayerController.UpdatePlayerPostProcessOverlay(float DeltaTime)` (UNVERIFIED)

**Finding.** Array-tick routine over `WillowPlayerController.PostProcessOverlayList`, with no rendering or
`LocalPlayer` calls.

**Read behavior:**

1. Reads `WillowPlayerController.PostProcessDurationMultiplier`.
2. Walks `PostProcessOverlayList` from index `0` upward while the current index is below the live length of
   `PostProcessOverlayList` (re-checking the live length on every step and always advancing the index by `1` after
   each step, even if the current element was removed or earlier elements were pruned during a transition):
   - When the current element's `PostProcessOverlayPhase` is not `PPUPDATEPHASE_None` (`0`), it adds the product of
     `PostProcessDurationMultiplier` and `DeltaTime` to the element's `SceneInterpolationPhaseTime` and writes that
     updated sum back to `SceneInterpolationPhaseTime`.
   - If the updated `SceneInterpolationPhaseTime` is strictly greater than the element's `SceneInterpolationDuration`
     (equality or NaN does not trigger), it invokes `SetupPostProcessOverlay` for the current index with `bReset` set
     to `false` (§2.1).

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and a `WillowPlayerController`.
- Validate `DeltaTime` (finite float) and `PostProcessDurationMultiplier` (finite float), and validate the
  `PostProcessOverlayList` struct-array schema.
- Simulate the loop on a cloned `PostProcessOverlayList` buffer first (including any `SetupPostProcessOverlay(index,
  false)` transitions, so a `Min != Max` `NotPorted` refusal or non-finite value aborts cleanly with zero writes),
  dry-run `check_write`, then commit the updated `PostProcessOverlayList` once.

### 2.3 `WillowPlayerController.TickPostProcessChainModifiers(float DeltaTime)` (UNVERIFIED)

**Finding.** Drives depth-of-field ray traces and material-effect scalar/vector parameter interpolation on
`WillowPlayerController.PostProcessChainRecords`.

**Read behavior (observable effects):**

- **Absent world guard:** when `Actor.WorldInfo` is `None`, returns immediately with no writes.
- **Chain-record updates:** processes the entries of `PostProcessChainRecords` in reverse order (so removing or popping
  a chain record does not skip earlier entries). For each chain record:
  - **Depth-of-field focus update:** when `DOFEffectModifier.bEnabled` is true and `WorldInfo.TimeSeconds` is at or
    past `NextDOFUpdateTime`, traces along the controller's view direction from `200.0` to `100200.0` units to
    interpolate the focus distance on each depth-of-field effect belonging to the chain instance, and advances
    `NextDOFUpdateTime` to `WorldInfo.TimeSeconds` plus the DOF update interval (`identified by layout fit,
    UNVERIFIED (fitted)`).
  - **Material-effect parameter interpolation and pruning:** updates each applied modifier's `ScalarParams` entries
    (pruning completed entries in reverse order so removals preserve remaining elements):
    - evaluates `MinInput`, `MaxInput`, `MinOutput`, and `MaxOutput` attribute-or-default structs against the
      controller;
    - obtains the input value according to `ScalarParamOperand`: operand `0` evaluates the `Input` attribute-or-default
      struct; operand `1` adds `DeltaTime` to `CurrentValue` (targeting `MaxInput` for completion); operand `2`
      subtracts `DeltaTime` from `CurrentValue` (targeting `MinInput` for completion);
    - normalizes that input linearly across `[MinInput, MaxInput]`, clamps the normalized fraction to `[0.0, 1.0]` when
      `bClampInput` is set, and remaps it linearly across `[MinOutput, MaxOutput]`;
    - whenever the remapped value differs from `CachedValue` by more than `1e-8` and the modifier's `MaterialInstance`
      is non-`None`, writes the remapped value into `CurrentValue` and pushes it to `MaterialInstance` (as a scalar
      parameter when `bVectorParam` is false, or as a four-component equal vector when `bVectorParam` is true);
    - for scalar parameters when `PopWhenScalarParamIsMaxedOut` is set and the remapped value is within `0.001` of its
      completion target, removes that entry from `ScalarParams`, and removes any `AppliedModifiers` entry whose
      `ScalarParams` becomes empty.
  - **Chain auto-pop:** when a record's `AppliedModifiers` is empty and `PopWhenScalarParamIsMaxedOut` is true,
    dispatches the script event `PopPostProcessChain` (`identified by layout fit, UNVERIFIED (fitted)`).

**Off contract:**

- Receiver resident (`NotRead` if unloaded) and a `WillowPlayerController`; validate finite `DeltaTime` and the
  `WorldInfo` / `PostProcessChainRecords` declarations (`VmError::Script` if missing or wrongly typed).
- Guard precedence: check `WorldInfo == None` first, then `PostProcessChainRecords` empty — either case returns
  `None` as an exact no-op with zero writes regardless of whether `HeadlessPresentation` is enabled or disabled.
- When `WorldInfo != None` and `PostProcessChainRecords` is non-empty: under **Approved Hub Ruling R1** (§6), emit a
  headless presentation diagnostic log and return `None` when `HeadlessPresentation` is enabled, or refuse write-free
  with typed **`NotPorted`**
  (`"WillowPlayerController.TickPostProcessChainModifiers: non-empty PostProcessChainRecords"`) when
  `HeadlessPresentation` is disabled.

---

## 3. Weapon zoom, instance-data visibility, and injured anim-node override

### 3.1 `WillowWeapon.bZoomed() -> bool` (UNVERIFIED)

**Finding.** Pure single-field read on `WillowWeapon`.

**Read behavior:**

- Reads `WillowWeapon.ZoomState` (`WillowWeapon.EZoomState`: `0 = ZST_NotZoomed`, `1 = ZST_ZoomingIn`,
  `2 = ZST_Zoomed`, `3 = ZST_ZoomingOut`).
- Returns `true` when `ZoomState` is not `ZST_NotZoomed` (`0`), and `false` when `ZoomState` equals
  `ZST_NotZoomed` (`0`).
- Zero writes, zero side effects.

**Off contract:**

- Receiver resident (`NotRead` if unloaded) and a `WillowWeapon` (`VmError::Script` otherwise).
- Read `ZoomState` (enum property); return `true` when `ZoomState` is non-zero (not `ZST_NotZoomed`) and `false` when
  zero. Load-free and write-free.

### 3.2 `WillowPawn.SetInstanceDataOwnerVisibility(bool bVisible)` (UNVERIFIED)

**Caller on L13.** `WillowPlayerController.SetBehindView(true)` -> `WillowPlayerPawn.SetOwnerVisibility(true)` ->
`WillowPawn.SetOwnerVisibility(true)` -> `WillowPawn.SetInstanceDataOwnerVisibility(true)`.

**Read behavior:**

1. Iterates `WillowPawn.InstanceDataState.Data` (an array of `Engine.IInstanceData.InstanceDataUnion` structs).
2. For each element whose `Type` equals `IDT_ActorComponent` (`5`, `Engine.IInstanceData.EInstanceDataType`) and
   whose `ComponentData.Component` (`Engine.IInstanceData.ComponentData`) is non-None:
   - if that component is an `Engine.PrimitiveComponent` and its `bIgnoreOwnerHidden` flag is false, it invokes
     `PrimitiveComponent.SetOwnerNoSee(!bVisible)` on that component.
   - *Polarity note:* `bVisible = true` (entering behind-view / third-person) requests `bOwnerNoSee = false` so the
     owner can see third-person attached components; `bVisible = false` (first-person) requests `bOwnerNoSee = true`
     to hide them. Meanwhile `WillowPlayerPawn.SetOwnerVisibility(bVisible)` separately calls
     `Arms.SetOwnerNoSee(bVisible)` so first-person arms are hidden in behind-view.
   - *Fitted-field qualifier:* as recorded in `NATIVE_ATTACH_MESH_TO_PICKUP.md` §3.2, `PrimitiveComponent.bOwnerNoSee`
     is **`UNVERIFIED (fitted)`** (its identity rests on bit-position fit and name).

**Off contract (load-free, atomic multi-component preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and a `WillowPawn`; validate `bool bVisible`, `InstanceDataState.Data`,
  and each union entry's `Type` and `ComponentData.Component` declarations (`VmError::Script` if malformed).
- Preflight **every** entry with `Type == IDT_ActorComponent (5)` and non-None `ComponentData.Component` **before
  mutating any component** (so a failure on a later component leaves earlier components completely untouched):
  1. Require the component to be resident (`NotRead` if unloaded).
  2. Skip components that are not `Engine.PrimitiveComponent` or whose `bIgnoreOwnerHidden` bool property is true
     (`VmError::Script` if `bIgnoreOwnerHidden` is missing or non-bool on a `PrimitiveComponent`).
  3. Reuse `ow_world::world::component_setters::plan_flag` and the `PrimitiveComponent.SetOwnerNoSee(!bVisible)`
     preflight from `NATIVE_ATTACH_MESH_TO_PICKUP.md` §2.1.1 & §3.2 unchanged:
     - **Declaration checks and equality short-circuit (`plan_flag`):** `plan_flag` validates the component's
       declarations for `Owner`, `Scene`, `bNeedsReattach` (`REATTACH_FIELDS`), and `bOwnerNoSee` (`UNVERIFIED
       (fitted)`) **first** (`VmError::Script` if any of those four declarations is missing or wrongly typed), then
       checks whether `bOwnerNoSee` already equals `!bVisible`. If already equal, this component needs no write and
       skips reading `Owner` and `Scene` values.
     - **Ownerless branch (`Owner == None`, reached only when `bOwnerNoSee` changes):** preserve
       `NATIVE_ATTACH_MESH_TO_PICKUP.md` §2.1.1's ownerless-scene rule verbatim (a non-zero `Scene` returns typed
       **`NotRead`** `REATTACH_SCENE` regardless of `HeadlessPresentation`; a zero `Scene` plans
       `bOwnerNoSee = !bVisible` and `bNeedsReattach = true`).
     - **Owned branch (`Owner != None`, reached only when `bOwnerNoSee` changes):** preserve
       `NATIVE_ATTACH_MESH_TO_PICKUP.md` §2.1.1's owner-residency and flag-declaration checks verbatim (an unloaded
       `Owner` returns typed **`NotRead`** regardless of `HeadlessPresentation`; missing or wrongly typed `bStatic`,
       `bTickIsDisabled`, or `bDeleteMe` on `Owner` returns `VmError::Script` regardless of `HeadlessPresentation`).
       - For an ordinary owner (`!bStatic && !bTickIsDisabled`, or `bDeleteMe` set): plans `bOwnerNoSee = !bVisible`
         and `bNeedsReattach = true` directly with no R3 bypass needed.
       - **Only** when `Owner` has (`bStatic || bTickIsDisabled`) and `!bDeleteMe` (the immediate owner-component
         refresh branch): under **Approved Hub Ruling R3** (§6), when `HeadlessPresentation` is enabled, plan
         `bOwnerNoSee = !bVisible` and `bNeedsReattach = true` plus a harness-input log bypassing only that
         owner-component refresh; when `HeadlessPresentation` is disabled, refuse write-free with typed
         **`NotPorted`** (`"PrimitiveComponent.SetOwnerNoSee: static/tick-disabled owner refresh requires HeadlessPresentation"`).
     - Dry-run `check_write` for both `bOwnerNoSee` and `bNeedsReattach` on every component that will be written.
- Only after every component's preflight and dry-run write checks succeed, commit the planned `bOwnerNoSee` and
  `bNeedsReattach` writes in index order (and emit the harness-input log for any component that used the R3 bypass).

### 3.3 `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()` (UNVERIFIED)

**Finding.** Updates every `WillowAnimNodeBlendSwitch` named `'InjuredOverride'` inside `Pawn.Mesh.Animations`.

**Read behavior:**

1. If `Pawn.Mesh` is `None`, the call returns immediately with no writes.
2. Queries `Pawn.Mesh.Animations` (`AnimTree`) for all nodes named `'InjuredOverride'` whose class is
   `WillowGame.WillowAnimNodeBlendSwitch`.
3. For each matching `WillowAnimNodeBlendSwitch` node, when `WillowPlayerPawn.UseInjuredDefinitionOverride` is at
   least `1` it writes `ChildSwitches[0]` to `DesiredSwitch`, and otherwise writes `ChildSwitches[1]` to
   `DesiredSwitch`. (The native asserts `ChildSwitches` has at least `1` or `2` entries respectively.)

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and a `WillowPlayerPawn`.
- If `Pawn.Mesh == None`, return `None` with no writes.
- Require `Pawn.Mesh` resident (`NotRead` if unloaded); if `Mesh.Animations == None`, return `None` with no writes.
- Walk `Mesh.Animations` using the same live anim-node traversal as `AnimNode.FindAllAnimNodes`
  (`NATIVE_LINK1_TAIL_SETTERS.md` / `ow-world/src/world/blend_setters.rs`), requiring every visited node to be
  resident (`NotRead` if unloaded), and collect all `WillowAnimNodeBlendSwitch` nodes whose `NodeName` equals
  `'InjuredOverride'` (case-insensitive `FName` equality).
- If no matching nodes exist: exact no-op, zero writes.
- For every matching node: preflight `UseInjuredDefinitionOverride`, check that `ChildSwitches` contains the required
  index (`0` when `>= 1`, `1` when `< 1`; `VmError::Script` if out of bounds), dry-run `check_write` for
  `DesiredSwitch` on every node, then commit all `DesiredSwitch` writes in order.

---

## 4. Instinct skills, player events, and player stats (`ServerNotifyIWentDown` / `PostPlayerEvent`)

### 4.1 `WillowPlayerController.NotifyInstinctSkillAction(EInstinctSkillActions SkillAction)` (UNVERIFIED)

**Correction to `crates/ow-combat/src/hit.rs`.** `hit.rs` currently registers
`WillowGame.WillowPlayerController.NotifyInstinctSkillAction` inside `PRESENTATION_NO_OPS` as an unconditional
no-op in both `Reference` and `Off`. Reading the native body shows that it is **only** a no-op for actions other
than `ISA_KilledEnemy` (`2`); on `ISA_KilledEnemy` (`2`) it drives kill-skill timer activation and refresh.

**Enum (`WillowGame.WillowPlayerController.EInstinctSkillActions`):** `0 = ISA_Targeting`, `1 = ISA_Targeted`,
`2 = ISA_KilledEnemy`, `3 = ISA_AppliedStatusEffect`, `4 = ISA_CriticalHit`, `5 = ISA_TookPhysicalDamage`,
`6 = ISA_GaveDamage`, `7 = ISA_TookStatusEffectDamage`, `8 = ISA_ScoredHit`, `9 = ISA_DealtExplosiveDamage`,
`10 = ISA_FriendWentDown`, `11 = ISA_DealtStatusEffectDamage`, `12 = ISA_TookShieldDamage`.

**Read behavior:**

1. **Fast exit:** when `SkillAction` is not `ISA_KilledEnemy` (`2`), the call returns immediately with zero reads and
   zero writes.
   - *L13 impact:* `WillowPlayerPawn.ServerNotifyIWentDown` calls
     `NotifyInstinctSkillAction(ISA_FriendWentDown = 10)` on every other `WillowPlayerController`. That call is a
     genuine native no-op.
2. **Kill-skill branch (when `SkillAction` equals `ISA_KilledEnemy`, `2`):**
   - Records the prior value of `WillowPlayerController.KillSkillTimeRemaining` before overwriting it.
   - Resolves the active player count from the world's `GameInfo` (identified by layout fit, `UNVERIFIED (fitted)`;
     defaults to `1` when the engine or game info is absent), and fetches the entry at the zero-based index one below
     that count from `WillowGlobals.GetGlobalsDefinition()`'s kill-skill duration table (identified by layout fit,
     `UNVERIFIED (fitted)`; uses `0.0` when the definition is absent or the index is out of range).
   - Tests whether `WillowPlayerController.PlayerSkillTree` is non-None and its overridable query for any skill of
     type `ST_KillSkill` (`3`) returns true (identified by layout fit, `UNVERIFIED (fitted)`).
   - When `PlayerSkillTree` is `None` or has no kill skill: zeroes `KillSkillTimeRemaining` to `0.0`, and — if the
     prior `KillSkillTimeRemaining` was strictly positive — dispatches the controller's kill-skill update event with
     activation false (`UpdateKillSkills(false)`, identified by layout fit, `UNVERIFIED (fitted)`), then marks
     `bNetDirty` true.
   - When `PlayerSkillTree` has a kill skill: computes the scaled duration as the product of
     `KillSkillDurationMultiplier` and the table entry and writes it to `KillSkillTimeRemaining`. If the prior
     `KillSkillTimeRemaining` was zero or negative, it also writes that scaled duration to
     `DurationOfLastKillSkillActivation` and dispatches the controller's kill-skill update event with activation true
     and an output activation flag (`UpdateKillSkills(true, out bActivated)`, identified by layout fit,
     `UNVERIFIED (fitted)`); if that output flag comes back false, it marks `bNetDirty` true, resets
     `KillSkillTimeRemaining` back to `0.0`, and returns immediately. Otherwise it marks `bNetDirty` true.

**Off contract:**

- Keep `Reference` unchanged (blanket no-op in `hit.rs`).
- In `Off`: validate receiver (`WillowPlayerController`, resident) and enum argument `SkillAction`.
  - When `SkillAction != ISA_KilledEnemy (2)` (including L13's `ISA_FriendWentDown = 10`): exact no-op, zero writes.
  - When `SkillAction == ISA_KilledEnemy (2)`: return typed **`NotRead`**
    (`"WillowPlayerController.NotifyInstinctSkillAction: ISA_KilledEnemy kill-skill timer activation"`) until the
    fitted globals duration-table field and `PlayerSkillTree` kill-skill query are settled in a dedicated skill-tree
    pass, so `Off` never silently drops real kill-skill activations.

### 4.2 `PlayerEventProviderDefinition.OnPlayerEvent(out BehaviorConsumerHandle TheConsumerHandle, EPlayerEventMessage EventOutput, optional Object Instigator, optional Object Other)` (UNVERIFIED)

**Caller on L13.** `WillowPlayerPawn.injured.BeginState` -> `WillowPawn.PostPlayerEvent(PEM_PlayerDown = 19)`.
`PostPlayerEvent` checks `WorldInfo.TimeSeconds > NextPlayerEventTime`, updates `NextPlayerEventTime`, and on an
authoritative pawn (`Role >= ROLE_Authority`) checks `BodyClass != None && BodyClass.PlayerEventDef != None` before
calling `BodyClass.PlayerEventDef.OnPlayerEvent(ConsumerHandle, PEM_PlayerDown, TheInstigator, Other)`.

**Read behavior:**

1. Receiver is a `WillowGame.PlayerEventProviderDefinition` (extends `GBXDefinition`, implements
   `IBehaviorProvider`, owns `ObjectProperty BehaviorProviderDefinition`).
2. Packs `Instigator` (connection index `0`) and `Other` (connection index `1`) into two object-typed behavior-event
   arguments (`BVAR_Object = 5`, with `None` when omitted).
3. Resolves the `'OnPlayerEvent'` event on the receiver via `IBehaviorProvider` for output index `EventOutput`
   (`EPlayerEventMessage`, `0..=33`, where `19 = PEM_PlayerDown`) with those two arguments.
4. Calls the shared `BehaviorKernel` event-dispatch routine:
   - if the global `BehaviorKernel` is absent, or the provider returned no event for `(OnPlayerEvent, EventOutput)`,
     or `TheConsumerHandle` is not an active registered consumer handle, it returns immediately with no writes;
   - otherwise, it dispatches the matched behavior sequence in `BehaviorKernel` against `TheConsumerHandle` with the
     two object arguments `(Instigator, Other)`.

**Off contract (load-free, strict guard precedence and payload preflight before any kernel or heap write):**

1. **Argument and receiver checks:** receiver must be resident (`NotRead` if unloaded) and a
   `PlayerEventProviderDefinition` (`VmError::Script` otherwise); validate `out BehaviorConsumerHandle`, enum
   `EventOutput`, and optional object arguments `Instigator` / `Other`.
2. **Provider check before handle check (matches native lookup order so an unloaded provider is never masked):**
   - Read `BehaviorProviderDefinition` on the receiver (`VmError::Script` if missing or non-object).
   - If `BehaviorProviderDefinition == None`: return `None` as a write-free no-op.
   - If `BehaviorProviderDefinition` is non-None and not resident: return typed **`NotRead`**
     (`"PlayerEventProviderDefinition.OnPlayerEvent: unloaded BehaviorProviderDefinition"`).
3. **Missing-kernel and inactive-handle checks:**
   - If the world has no `BehaviorKernel` service installed (matching the native's null `GBehaviorKernel` check):
     return `None` as a write-free no-op.
   - If `TheConsumerHandle` is invalid or not registered/active in `BehaviorKernel`: return `None` as a write-free
     no-op.
4. **Kernel input mapping, matching event, and write-free payload preflight (reusing
   `NATIVE_ACTIVATE_BEHAVIOR_EVENT_PARAMETERS.md` §4 and `ow-behavior`'s `fire_event_with`):**
   - **Exact kernel parameter mapping (`UNVERIFIED` in game):** maps directly onto `ow-behavior`'s existing
     `BehaviorKernel` event dispatch (`crates/ow-behavior/src/kernel.rs:1097`, matching
     `ActivateBehaviorEventFromScript` in `crates/ow-behavior/src/kernel/natives.rs:577-603`):
     - kernel event name (`event`): `"OnPlayerEvent"`;
     - outgoing-link filter (`link_id`): `i32::from(EventOutput)` (the `EPlayerEventMessage` enum value, e.g., `19` for
       `PEM_PlayerDown`, selecting only that single outgoing link id instead of `-1` broadcast);
     - typed payload (`payload`): two-element `BVAR_Object` slice `[Instigator, Other]` (connection index `0` for
       `Instigator`, connection index `1` for `Other`, each `None` when omitted).
   - Decode the resident `BehaviorProviderDefinition` without loading any additional object. If no sequence on the
     provider declares an `'OnPlayerEvent'` event matching the outgoing-link filter `i32::from(EventOutput)`, return
     `None` as a write-free no-op.
   - Before any `BehaviorKernel` trigger count, variable binding, or heap property changes (because kernel state lives
     outside the heap), run `NATIVE_ACTIVATE_BEHAVIOR_EVENT_PARAMETERS.md` §4's write-free payload preflight
     (`check_payload("OnPlayerEvent", payload)`) over the two-element `BVAR_Object` payload `[Instigator, Other]`
     across **every sequence of the provider that has a matching `'OnPlayerEvent'` event entry (enabled or not, open or
     not)**:
     - for every `BVARLINK_Output` link at connection index `0` or `1` targeting a `BVAR_Object` variable: plain object
       binding (supported);
     - for mismatched variable types: no binding (supported);
     - for a named Kismet variable target: refuse write-free with typed **`NotRead`**
       (`"PlayerEventProviderDefinition.OnPlayerEvent: payload entry into a Kismet variable"`).
5. **Dispatch:** after preflight passes, invoke `fire_event_with(vm, "OnPlayerEvent", &DetMap::new(),
   i32::from(EventOutput), Some(&payload))` on `TheConsumerHandle`'s registered provider slot in `ow-behavior`'s
   `BehaviorKernel`, firing only outgoing link `i32::from(EventOutput)` with the two `BVAR_Object` arguments
   `(Instigator, Other)`.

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
   - **Signed integer overflow rollover:** when `IncAmount` is positive and adding it to the current value would wrap
     below the current value, reads the challenge-relative delta via `GetIntStat(StatId, true)`, resets the stat to
     `0`, updates the stat entry's base value (and notifies the internal tracker if present), restores the
     challenge-relative delta, re-reads the current value, and clamps `IncAmount` to the signed integer maximum minus
     the current value if adding it would still overflow.
   - **Internal increment:** looks up `StatId` in `StatIDToStatArrayMapping` (an engine `MapProperty` mapping
     `FName` -> array index):
     - if `StatId` is absent, skips the stat write (no-op on the stat table);
     - if the stat has a positive maximum cap, returns early when the current value is at or above the cap, or clamps
       `IncAmount` so the sum does not exceed the cap;
     - if the entry's kind is integer (`1`), adds `IncAmount` to its integer field and marks the entry dirty.
   - **Challenge and stats-notifier callbacks:** if the engine global is present and `WorldInfo.Game` is a
     `WillowGameInfo`, lazily fetches `WillowGameInfo.GetChallengeManager()` and
     `WillowGameInfo.GetPlayerStatsNotifier()` and invokes their notification virtuals (bodies not read).

**Off contract:**

- On a receiver that is not a `WillowPlayerStats` (e.g. base `WillowBaseStats`): return typed **`NotRead`**
  (`"WillowBaseStats.IncrementIntStat: base WillowBaseStats implementation not resolved"`).
- On a `WillowPlayerStats` receiver: under **Approved Hub Ruling R2** (§6, strict option, unconditional regardless
  of `HeadlessPresentation`), keep typed **`NotRead`**
  (`"WillowPlayerStats.IncrementIntStat: StatIDToStatArrayMapping and challenge/stats notifications"`) on any
  non-None `PlayerStats` until `MapProperty` and challenge managers are ported (`PlayerStats == None` continues to
  skip via script `Accessed None`).

---

## 5. Screen-particle and component presentation natives (Link 14 `bleed_frame`: `ShowScreenParticle` / `GoToInjuredAndTargeted`)

Inside link 14's `bleed_frame` (`crates/ow-combat/src/run.rs`), once `SpecialMoveComponent.Play(...,
'SwitchToSidearm')` finishes, `WillowPawn.injured.SwitchToSidearm` calls `WillowPawn.GoToInjuredAndTargeted` (and
`SetupInjuredInteraction`, which calls `Actor.Spawn(PawnInteractionProxy)`). On a locally controlled
`WillowPlayerController` (when `!bInjuredNoTimeout`), `GoToInjuredAndTargeted` calls
`WillowPlayerController.ShowScreenParticle` with
`InjuredScreenFadePartSys = FX_INT_Screen.Particles.Part_DownState_Screen` and then
`ParticleSystemComponent.SetFloatParameter('Lifetime', TotalBleedoutTime)`.

### 5.1 `ActorComponent.SetTickGroup(ETickingGroup NewTickGroup)` (UNVERIFIED)

**Read behavior:** writes `NewTickGroup` to `ActorComponent.TickGroup` (a single enum property write, zero side
effects, zero scene or owner calls).

**Off contract:**

- Receiver resident (`NotRead` if unloaded) and an `Engine.ActorComponent` (`VmError::Script` otherwise); validate
  enum argument `NewTickGroup` and the `TickGroup` declaration.
- Dry-run `check_write` for `TickGroup`, then commit `TickGroup`. Implements the documented `UNVERIFIED` branch
  directly; no stand-in needed.

### 5.2 `PrimitiveComponent.SetAbsolute(optional bool bNewAbsoluteTranslation, optional bool bNewAbsoluteRotation, optional bool bNewAbsoluteScale)` (UNVERIFIED)

**Read behavior:**

1. Any omitted optional argument defaults to the component's current `AbsoluteTranslation`, `AbsoluteRotation`, or
   `AbsoluteScale` bool property respectively.
2. Writes all three flags (`AbsoluteTranslation`, `AbsoluteRotation`, `AbsoluteScale`).
3. Calls the shared component transform-dirty helper (shared with `SetTranslation`, `SetRotation`, `SetScale`,
   `SetScale3D`, and `ForceUpdate`):
   - sets `ActorComponent.bNeedsUpdateTransform` to `true`;
   - when `ActorComponent.Owner` is `None` and `ActorComponent.bAttached` is true, invokes the component's
     overridable transform update (body not read);
   - when `ActorComponent.Owner` is non-None and the owner's actor state flags indicate an active live actor (same
     deferred-reattach owner gate noted in `NATIVE_ATTACH_MESH_TO_PICKUP.md` §2.1, `identified by layout fit,
     UNVERIFIED (fitted)`), invokes the owner's component-update virtual (body not read).

**Off contract (load-free, atomic preflight reusing `primitive_scale.rs`'s deferred-transform owner checks):**

- Receiver resident (`NotRead` if unloaded) and an `Engine.PrimitiveComponent` (`VmError::Script` otherwise); verify
  declarations for `AbsoluteTranslation`, `AbsoluteRotation`, `AbsoluteScale`, `bNeedsUpdateTransform`, `bAttached`
  (bools) and `Owner` (object) (`VmError::Script` if missing or wrongly typed).
- Resolve omitted optional bool arguments from the component's current `AbsoluteTranslation`, `AbsoluteRotation`,
  and `AbsoluteScale`.
- Apply the exact deferred-transform update checks shared with `PrimitiveComponent.SetScale`
  (`crates/ow-world/src/world/primitive_scale.rs`, `NATIVE_PRIMITIVE_SETSCALE.md`):
  - **Unloaded `Owner`:** when `Owner` is non-`None` and unloaded, refuse write-free with typed **`NotRead`**
    (`UNLOADED_OWNER`) under **either** `HeadlessPresentation` setting (never routed through R3).
  - **Resident `Owner`:** validate `bStatic`, `bTickIsDisabled`, and `bDeleteMe` bool declarations on `Owner`
    (`VmError::Script` if missing or wrongly typed):
    - **Ordinary owner (`!bStatic && !bTickIsDisabled`, or `bDeleteMe` set):** no unread owner refresh is reached.
      Dry-run `check_write` and commit all four bools (`AbsoluteTranslation`, `AbsoluteRotation`, `AbsoluteScale`,
      `bNeedsUpdateTransform = true`) directly under **either** `HeadlessPresentation` setting, with no R3 bypass and
      no harness log.
    - **Static or tick-disabled live owner (`(bStatic || bTickIsDisabled) && !bDeleteMe`, the `OWNER_UPDATE` branch
      that may call the unread owner component-update virtual):** gated by **Approved Hub Ruling R3** (§6) — refuses
      write-free with typed **`NotPorted`**
      (`"PrimitiveComponent.SetAbsolute: static/tick-disabled owner transform update requires HeadlessPresentation"`)
      when `HeadlessPresentation` is disabled, and dry-run/commits all four bools plus an R3 harness log when
      `HeadlessPresentation` is enabled.
  - **Ownerless (`Owner == None`):**
    - When `!bAttached` (standalone unattached): dry-run `check_write` and commit all four bools directly under either
      setting with no R3 bypass.
    - When `bAttached` is true (the `OWN_UPDATE` branch that may call the unread component transform-update virtual):
      gated by **Approved Hub Ruling R3** (§6) — refuses write-free with typed **`NotPorted`**
      (`"PrimitiveComponent.SetAbsolute: ownerless attached transform update requires HeadlessPresentation"`) when
      `HeadlessPresentation` is disabled, and dry-run/commits all four bools plus an R3 harness log when
      `HeadlessPresentation` is enabled.

### 5.3 `PrimitiveComponent.SetOnlyOwnerSee(bool)`, `SetIgnoreOwnerHidden(bool)`, `SetDepthPriorityGroup(ESceneDepthPriorityGroup)`, `SetInWorldForeground(bool)` (UNVERIFIED)

**Read behavior:**

- Each native unpacks its single argument (`bool` for `SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, and
  `SetInWorldForeground`; `ESceneDepthPriorityGroup` enum for `SetDepthPriorityGroup`) and dispatches straight to
  `PrimitiveComponent`'s corresponding overridable setter.
- `PrimitiveComponent`'s overridable implementations were not resolved by constructor-pattern scan (same limit
  noted in `NATIVE_ATTACH_MESH_TO_PICKUP.md` for `SetOwnerNoSee`), so the internal reattach/proxy-dirty body of
  these four setters was not directly read. Each corresponds directly to its reflected `PrimitiveComponent`
  property (`bOnlyOwnerSee`, `bIgnoreOwnerHidden`, `DepthPriorityGroup`, `bInWorldForeground`).

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and an `Engine.PrimitiveComponent` (`VmError::Script` otherwise); verify
  the argument type and verify the target reflected property (`bOnlyOwnerSee`, `bIgnoreOwnerHidden`,
  `DepthPriorityGroup`, or `bInWorldForeground`) is declared with the matching kind (`VmError::Script` otherwise).
- Under **Approved Hub Ruling R3** (§6):
  - when `HeadlessPresentation` is disabled, refuse write-free with typed **`NotPorted`**
    (`"PrimitiveComponent.<Name>: scene-proxy reattach requires HeadlessPresentation"`);
  - when `HeadlessPresentation` is enabled, dry-run `check_write` on the target reflected property, commit that
    property write, and log a harness input skipping the unresolved scene-proxy reattach.

### 5.4 `ParticleSystemComponent.SetMaterialParameter(name ParameterName, MaterialInterface Param)` (UNVERIFIED)

**Read behavior:**

1. If `ParameterName` equals `'None'`, returns immediately with no writes.
2. Scans `ParticleSystemComponent.InstanceParameters` (`ArrayProperty` of
   `Engine.ParticleSystemComponent.ParticleSysParam`) from index `0`:
   - if an element has `Name == ParameterName` and `ParamType == PSPT_Material (7)`, sets `bIsViewRelevanceDirty`
     (`identified by layout fit, UNVERIFIED (fitted)`) to whether the element's prior `Material` differs from `Param`,
     writes `Param` to the element's `Material`, and returns.
3. If no matching entry was found, appends a zero-initialized `ParticleSysParam` to `InstanceParameters`, sets its
   `Name` to `ParameterName` and `ParamType` to `PSPT_Material (7)`, sets `bIsViewRelevanceDirty` to whether `Param`
   is non-None, and writes `Param` to its `Material`.

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and an `Engine.ParticleSystemComponent` (`VmError::Script` otherwise);
  validate `ParameterName` and `Param` (`None` or a `MaterialInterface` object).
- If `ParameterName == 'None'`: exact no-op, zero writes.
- Validate `InstanceParameters` struct-array schema (`Name`, `ParamType`, `Material`) and `bIsViewRelevanceDirty`
  bool property; compute the updated array and `bIsViewRelevanceDirty` value, dry-run `check_write` for both, then
  commit both. (Parallels `NATIVE_PSC_SET_COLOR_PARAMETER.md`.)

### 5.5 `ParticleSystemComponent.SetFloatParameter(name ParameterName, float Param)` (UNVERIFIED)

**Read behavior:**

1. **Gearbox `Part_DownState_Screen` visual override hook:** if `Template` is non-None and `Template`'s object name
   is `'Part_DownState_Screen'`, traverses `Template`'s first emitter -> first LOD -> first module -> distribution
   (`identified by layout fit, UNVERIFIED (fitted)`) and writes `max(30.0, Param)` into its two float fields
   (ensuring the FFYL screen-fade particle emitter lifetime never drops below `30.0` seconds).
2. **`InstanceParameters` update:** if `ParameterName` equals `'None'`, returns after step 1. Otherwise scans
   `InstanceParameters` from index `0` for the first element with `Name == ParameterName` and
   `ParamType == PSPT_Scalar (1)` and writes `Param` to its `Scalar` field; if none is found, appends a
   zero-initialized `ParticleSysParam` with `Name = ParameterName`, `ParamType = PSPT_Scalar (1)`, and
   `Scalar = Param`.

**Off contract (load-free, atomic preflight before any write):**

- Receiver resident (`NotRead` if unloaded) and an `Engine.ParticleSystemComponent` (`VmError::Script` otherwise);
  validate `ParameterName`, finite float `Param`, `Template` (object property), and `InstanceParameters` struct-array
  schema (`Name`, `ParamType`, `Scalar`; `VmError::Script` if missing or wrongly typed).
- **Load-free template classification:** read `Template` without loading it:
  - if `Template` is `None`: not `Part_DownState_Screen`;
  - if `Template` is non-None and its object name can be inspected load-free from the resident object or store
    reference metadata, compare that object name case-insensitively against `'Part_DownState_Screen'`; if the
    object's name cannot be determined without loading an unloaded package/object, return typed **`NotRead`**
    (`"ParticleSystemComponent.SetFloatParameter: unloaded Template"`).
- When `Template` is not `'Part_DownState_Screen'`: implements the documented `UNVERIFIED` branch directly — dry-run
  `check_write` on `InstanceParameters` and update or append `(ParameterName, PSPT_Scalar, Param)` (no-op when
  `ParameterName == 'None'`).
- When `Template` is `'Part_DownState_Screen'` (the link 14 `GoToInjuredAndTargeted` call): under **Approved Hub
  Ruling R3** (§6), when `HeadlessPresentation` is disabled, refuse write-free with typed **`NotPorted`**
  (`"ParticleSystemComponent.SetFloatParameter: Part_DownState_Screen visual clamp requires HeadlessPresentation"`);
  when `HeadlessPresentation` is enabled, dry-run `check_write` on `InstanceParameters`, log a harness input skipping
  the emitter-distribution clamp, and commit the `InstanceParameters` update (or no-op write when
  `ParameterName == 'None'`).

---

## 6. Approved Hub Rulings (`2026-12-05-06`, extending `2026-12-04-05`)

Notice that **`SetupPostProcessOverlay` (when `Min == Max`, with the UNVERIFIED omitted-`rand()` divergence noted in
§2.1), `UpdatePlayerPostProcessOverlay` (when `Min == Max`), `TickPostProcessChainModifiers` (when `WorldInfo ==
None` or `PostProcessChainRecords` is empty), `WillowWeapon.bZoomed`,
`WillowPlayerPawn.UpdateInjuredOverrideAnimNode`, `WillowPlayerController.NotifyInstinctSkillAction` (for
`SkillAction != ISA_KilledEnemy`), `ActorComponent.SetTickGroup`, and `ParticleSystemComponent.SetMaterialParameter`**
require **zero** presentation stand-ins in `ParityMode::Off`.

The three rulings settled in decision `2026-12-05-06` (`ParityMode::Off` only, `ParityMode::Reference` unchanged,
**UNVERIFIED**; **`HeadlessPresentation` gates R1 and R3 only — R2 applies unconditionally under either setting**):

- **Approved Ruling R1 (`TickPostProcessChainModifiers` non-empty chains — gated by `HeadlessPresentation`):** Keep
  exact no-op when `WorldInfo == None` or `PostProcessChainRecords` is empty (regardless of `HeadlessPresentation`).
  When `WorldInfo != None` and `PostProcessChainRecords` is non-empty, `TickPostProcessChainModifiers` emits a
  headless presentation diagnostic log and returns `None` when `HeadlessPresentation` is enabled, or refuses
  write-free with typed **`NotPorted`** when `HeadlessPresentation` is disabled.
- **Approved Ruling R2 (`WillowPlayerStats.IncrementIntStat` — strict option, unconditional under either setting):**
  Keep `Accessed None` skip when `PlayerStats == None` (the current combat harness state). On any non-None
  `WillowPlayerStats` (or base `WillowBaseStats`), always return typed **`NotRead`** regardless of
  `HeadlessPresentation` until `MapProperty` and challenge managers are ported (no silent stats drop).
- **Approved Ruling R3 (Headless `ShowScreenParticle` / `SetBehindView` rendering-component setters — gated by
  `HeadlessPresentation`, logged as harness inputs):** When `HeadlessPresentation` is enabled, each setter below
  runs its full declaration checks and dry-run writes, commits its reflected state, and logs a harness input
  bypassing only the named presentation refresh; when `HeadlessPresentation` is disabled, each bypass branch refuses
  write-free with typed **`NotPorted`** (while unread non-R3 guards — unloaded objects, ownerless non-zero `Scene` —
  always remain typed **`NotRead`** under either setting):
  1. `PrimitiveComponent.SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, `SetDepthPriorityGroup`, and
     `SetInWorldForeground` validate and write their reflected properties (`bOnlyOwnerSee`, `bIgnoreOwnerHidden`,
     `DepthPriorityGroup`, `bInWorldForeground`) and skip the unresolved scene-proxy reattach;
  2. `PrimitiveComponent.SetAbsolute` reuses `primitive_scale.rs`'s deferred-transform owner checks (committing
     `AbsoluteTranslation`, `AbsoluteRotation`, `AbsoluteScale`, and `bNeedsUpdateTransform = true` directly with no
     R3 bypass for unattached ownerless components and for ordinary owners, and keeping typed `NotRead` for unloaded
     owners under either setting), bypassing **only** the unread `OWN_UPDATE` (ownerless `bAttached`) and
     `OWNER_UPDATE` (static or tick-disabled non-`bDeleteMe` owner) refresh branches under R3;
  3. `ParticleSystemComponent.SetFloatParameter` on `Part_DownState_Screen` (classified load-free) logs and skips
     the visual emitter-distribution `max(30.0, Param)` clamp while performing the `InstanceParameters` update;
  4. `WillowPawn.SetInstanceDataOwnerVisibility` (and `PrimitiveComponent.SetOwnerNoSee` on owned components)
     preserves `NATIVE_ATTACH_MESH_TO_PICKUP.md` §2.1.1's equality short-circuit, owner-residency, owner
     flag-declaration, and ownerless-scene checks, and bypasses **only** the immediate owner-component refresh on a
     `bStatic` or `bTickIsDisabled` (non-`bDeleteMe`) owner, committing `bOwnerNoSee` (`UNVERIFIED (fitted)`) and
     `bNeedsReattach = true`.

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
     `TransitionHold` (not removed).
   - Positive `TransitionHold` -> `TransitionOut` with `ClearOverlayQueueAfterTransition = true` prunes every other
     queue entry, leaving the active entry at index `0`; finishing `TransitionOut` removes the entry.
   - `Min != Max` returns typed **`NotPorted`** with zero partial writes on `PostProcessOverlayList` (both directly
     in `SetupPostProcessOverlay` and when reached mid-tick in `UpdatePlayerPostProcessOverlay`).
2. **`TickPostProcessChainModifiers` (R1 guard precedence and both setting values):**
   - `WorldInfo == None` with non-empty `PostProcessChainRecords` and `HeadlessPresentation` **disabled**: exact
     no-op (`WorldInfo == None` checked before `PostProcessChainRecords`).
   - `WorldInfo != None` with empty `PostProcessChainRecords` and `HeadlessPresentation` **disabled**: exact no-op.
   - `WorldInfo != None` with non-empty `PostProcessChainRecords`: returns typed **`NotPorted`** with zero writes
     when `HeadlessPresentation` is disabled, and emits the harness log + returns `None` when `HeadlessPresentation`
     is enabled.
3. **`WillowWeapon.bZoomed`:**
   - Returns `false` for `ZST_NotZoomed (0)` and `true` for `ZST_ZoomingIn (1)`, `ZST_Zoomed (2)`,
     `ZST_ZoomingOut (3)`, with zero writes.
4. **`WillowPawn.SetInstanceDataOwnerVisibility` (R3, preserved `SetOwnerNoSee` invariants, and late failure):**
   - Empty `InstanceDataState.Data` or non-`IDT_ActorComponent` / non-`PrimitiveComponent` / `bIgnoreOwnerHidden ==
     true` entries produce zero writes.
   - Unowned `PrimitiveComponent` entry (zero `Scene`) with `bIgnoreOwnerHidden == false` sets
     `bOwnerNoSee = !bVisible` and `bNeedsReattach = true` (checking inverted polarity: `bVisible = true` ->
     `bOwnerNoSee = false`, `bVisible = false` -> `bOwnerNoSee = true`); an already-equal `bOwnerNoSee` with valid
     `Owner`, `Scene`, `bNeedsReattach`, and `bOwnerNoSee` declarations performs zero writes and skips reading `Owner`
     and `Scene` values.
   - **Equal-value with malformed declaration (`plan_flag`):** `bOwnerNoSee` already equals `!bVisible`, while one of
     `Owner`, `Scene`, or `bNeedsReattach` is missing or wrongly typed -> refuses with `VmError::Script` from
     `plan_flag` before short-circuiting.
   - Preserved `SetOwnerNoSee` invariants even when `HeadlessPresentation` is enabled: unloaded `Owner` returns
     **`NotRead`**, ownerless non-zero `Scene` returns **`NotRead`** (`REATTACH_SCENE`), missing owner bool
     declaration returns `VmError::Script`, ordinary owner succeeds without logging R3.
   - Static or tick-disabled (non-`bDeleteMe`) `Owner`: returns typed **`NotPorted`** with zero writes when
     `HeadlessPresentation` is disabled, and commits `bOwnerNoSee` + `bNeedsReattach` + harness log when enabled.
   - **Late failure in a multi-component update:** `InstanceDataState.Data` has two matching `PrimitiveComponent`
     entries where entry `0` is valid and dirty and entry `1` fails preflight (unloaded component, unloaded `Owner`,
     or static `Owner` with `HeadlessPresentation` disabled) -> refuses with **zero writes on entry `0`**.
5. **`WillowPlayerPawn.UpdateInjuredOverrideAnimNode`:**
   - `Mesh == None`, `Animations == None`, or no `'InjuredOverride'` `WillowAnimNodeBlendSwitch`: no-op.
   - Matching switch node gets `ChildSwitches[0]` when `UseInjuredDefinitionOverride >= 1` and `ChildSwitches[1]`
     when `< 1`.
6. **`WillowPlayerController.NotifyInstinctSkillAction`:**
   - `ISA_FriendWentDown (10)` and all values `!= 2`: exact no-op in Off, zero writes.
   - `ISA_KilledEnemy (2)`: typed **`NotRead`** in Off (no silent drop), while `Reference` keeps its no-op.
7. **`PlayerEventProviderDefinition.OnPlayerEvent`:**
   - **Successful two-object dispatch and two-output filtering:** resident `BehaviorProviderDefinition` with an
     `'OnPlayerEvent'` event declaring two distinct outgoing links (e.g., output link `19` for `PEM_PlayerDown` and
     another output link such as `2`) and `BVARLINK_Output` links at indices `0` and `1` bound to `BVAR_Object`
     variables -> calling `OnPlayerEvent(..., PEM_PlayerDown (19), Instigator, Other)` dispatches through
     `BehaviorKernel` (`fire_event_with` with `link_id = 19`), binding `Instigator` to index `0` and `Other` to index
     `1` and firing **only** output link `19` without triggering output link `2`.
   - **Missing-kernel path:** resident `BehaviorProviderDefinition` with no `BehaviorKernel` service installed ->
     write-free no-op.
   - **Guard precedence (`unloaded provider` vs `inactive handle`):** `BehaviorProviderDefinition == None` -> no-op;
     non-None unloaded `BehaviorProviderDefinition` with an inactive handle -> typed **`NotRead`** (provider
     residency checked before handle state, never masking an unloaded provider); resident provider with inactive
     handle or missing `'OnPlayerEvent'` output -> write-free no-op.
   - **Write-free payload refusal:** matching `'OnPlayerEvent'` sequence (even initially disabled) with a named
     Kismet variable output target -> typed **`NotRead`** with zero change to kernel trigger counts, variable
     bindings, or heap state.
8. **`WillowBaseStats.IncrementIntStat` (R2 strict under both `HeadlessPresentation` values):**
   - Non-`WillowPlayerStats` receiver refuses with **`NotRead`**; `WillowPlayerStats` refuses with **`NotRead`** both
     when `HeadlessPresentation` is disabled and when it is enabled.
9. **R3 screen-particle and component setters (both `HeadlessPresentation` values for every bypass):**
   - `SetTickGroup` writes `TickGroup` cleanly regardless of `HeadlessPresentation`.
   - `SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, `SetDepthPriorityGroup`, and `SetInWorldForeground`: each checks
     property declaration (`VmError::Script` if missing/wrong kind), refuses write-free with **`NotPorted`** when
     `HeadlessPresentation` is disabled, and writes its reflected property + harness log when enabled.
   - `SetAbsolute` defaults omitted args to current flags and writes all three + `bNeedsUpdateTransform = true`
     directly (zero R3 log) for both an unattached ownerless component and an **ordinary resident owner**
     (`!bStatic && !bTickIsDisabled`, or `bDeleteMe` set) under **both** `HeadlessPresentation` disabled and enabled;
     for an **unloaded owner**, refuses write-free with typed **`NotRead`** (`UNLOADED_OWNER`) under **both**
     `HeadlessPresentation` disabled and enabled; for an **ownerless `bAttached` component** (`OWN_UPDATE`) or a
     **static/tick-disabled non-`bDeleteMe` owner** (`OWNER_UPDATE`), refuses write-free with typed **`NotPorted`**
     when `HeadlessPresentation` is disabled and writes all four bools + R3 harness log when enabled.
   - `SetMaterialParameter` updates existing `(Name, PSPT_Material)` entry in place or appends one, updating
     `bIsViewRelevanceDirty`; `'None'` name is a no-op.
   - `SetFloatParameter` updates existing `(Name, PSPT_Scalar)` entry in place or appends one on normal templates
     regardless of setting; refuses with **`NotRead`** if an unloaded `Template`'s name cannot be read load-free; on
     `Part_DownState_Screen`, refuses write-free with **`NotPorted`** when `HeadlessPresentation` is disabled and
     updates `InstanceParameters` + harness log when enabled.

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
5. **Check `ShowScreenParticle` setters (link 14 `GoToInjuredAndTargeted`):**
   - Inspect the spawned `ScreenParticleRecords` entry for `Part_DownState_Screen`: check `TickGroup == 3`,
     `DepthPriorityGroup == 1`, `bInWorldForeground == true`, `bIgnoreOwnerHidden == true`,
     `AbsoluteTranslation == AbsoluteRotation == AbsoluteScale == true`, and `InstanceParameters` contains both the
     `PSPT_Material` entry and `('Lifetime', PSPT_Scalar, TotalBleedoutTime)`.
