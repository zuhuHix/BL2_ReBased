# Link 14 (`bleed_out_respawn` / `bleed:50`) Bleed-Out and Respawn Natives (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane `ANALYST-L14-BLEED-OUT-RESPAWN` (decision
`docs/decisions/2026-12/2026-12-05-11-native-l14-bleed-out-respawn.md`). Analyst only: zero code edits,
zero Rust builds, and no real-game session. A separate clean-room lane implements any `ParityMode::Off` bindings from
this note alone.

**Sources:**
- `Borderlands2.exe`, inspected locally via read-only Ghidra 12.1.4 queries under the machine run lock (`tools/ue_lock.ps1`);
  raw output remains under ignored `local/analysis/l14_respawn/`.
- Cooked UnrealScript packages (`Core.upk`, `Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk`) via
  `research/script_disasm.py` and reflected property layouts via `tools/ghidra/class_layout.py`.
- Existing repository verification records and `origin/main` bindings (`crates/ow-combat/src/run.rs`,
  `crates/ow-combat/src/go_down.rs`, `crates/ow-combat/src/bleed_natives.rs`, `crates/ow-combat/src/l5_pickup_spawn.rs`,
  `crates/ow-world/src/world/actor_trace.rs`, `NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`, `NATIVE_RESPAWN_STATIONS.md`,
  `NATIVE_DOWN_TIMERS.md`, `NATIVE_GO_DOWN_PATH.md`, `NATIVE_ACTOR_TRACE.md`, `NATIVE_L13_INJURED_TAIL.md`,
  `NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`, `NATIVE_PARTICLE_ACTIVATION.md`, `NATIVE_LINK1_TAIL_SETTERS.md`).

**Verification status:** **Every rule in this document is UNVERIFIED in the running game.** No `bl-sdk` session was run
for this note. Every field whose in-memory placement required matching a native class shift against reflected property
metadata is additionally tagged `UNVERIFIED (fitted)`.

---

## 1. End-to-End Link 14 (`bleed:50`) Call-Graph Inventory

Link 14 (`crates/ow-combat/src/run.rs`, `bleed_step` -> `bleed` -> `bleed_frame` / `update_bridge_timers` /
`respawn_dialog_timer`) drives a downed `WillowPlayerPawn` through five UnrealScript phases:

1. **Injured entry / sidearm switch (`SwitchToSidearm`):** `GoToInjuredAndTargeted` -> `SetupInjuredInteraction`,
   `ShowScreenParticle` (`MaterialInterface.GetMaterial`, `ParticleSystemComponent.SetTemplate`, `ActivateSystem`).
2. **Bleed-out expiration (`WillowPlayerPawn.injured.Tick`):** when bleed-out time expires, triggers `ClientStartFade`
   (`WillowHUD.StartFade`), `SkillEffectManager.DeactivateSkill` (`Skill.IsSkillForInstigator`, `Skill.GetSkillState`),
   `SetInjuredDeadState`, `SMComponent.Play` (`InjuredDeathAnimDone`), `RecordCharacterKilledEventForPlayer`, and
   `StartInjuredDeathSequence` (`NotifySkillEvent`, `GetInjuredDeadCameraView` -> `SkeletalMeshComponent.GetBoneLocation`
   + `TraceCameraLocation` -> `Actor.Trace`, `SetCanTarget(false)`, `StopTalking`, `StopSounds`, `PlayAkEvent`,
   `HideHUD`, `WillowClientStopCameraAnim`, `SetBehindView(true)`, `UpdateInputContext`,
   `ClearPostProcessOverlayQueue`, `ClearInjuredState(true)` -> `HideScreenParticle` ->
   `ParticleSystemComponent.DeactivateSystem` and `DetachFromAny`, `StaticTriggerTemplateEvent`).
3. **Death animation end and ragdoll (`InjuredDeathAnimDone` -> `InjuredDeadInitRagdoll`):** `SetInjuredDeadState`,
   `SetRBChannel`, `SetRBCollidesWithChannel`, `InitRagdoll`, `SetCollision`, `SetBlockRigidBody(true)`.
4. **Death camera, de-rez, and respawn (`CalcInjuredDeadCamera` -> `EndInjuredDeadCamera` -> `InjuredRespawn` ->
   `HandlePlayerDeathResurrection` -> `ResurrectPlayer` -> `ResurrectAtLocation` -> `NotifyTeleported`):**
   - `GetInjuredDeadCameraValues` (`GetBoneLocation`), `TraceCameraLocation` (`Actor.Trace`),
     `WillowEffectCoordinator.PushEffect`, `DeRezGear` (`PushEffect`), `SetShadowCasting(false)`, `SetCanTarget(true)`.
   - `WillowGameInfo.ResetAI`, `ClearInjuredScreenFadeParticle`, `WorldInfo.AllControllers`, `IsUsingVehicleEx`,
     `GetBestPlayerPlacementPoint` / `GetBestPlayerStartPoint`, `SetCinematicMode(true)`,
     `WillowEffectCoordinator.HasEffect` / `PopEffect`, `RecordCharacterRevivedEventForPlayer`, `GoFromInjuredToHealthy`
     -> `injured.EndState` -> `InjuredDeadTermRagdoll` (`TermRagdoll`, `SetPhysics`, `SetRBCollidesWithChannel`,
     `SetCollision`, `SetBlockRigidBody(false)`, `PlayAkEvent`).
   - `WillowPlayerController.GetInjuredDefinition`, `SpawnTeleportEffectAtCurrentLocation` (`Actor.SpawnForMap` on
     `WillowReplicatedEmitter`, `Emitter.SetTemplate`, or `EmitterPool.SpawnEmitter` on fallback paths),
     `Actor.SetLocation` with fallback to `WillowPlayerController.NoFailSetPawnLocation`, `SetPhysics`, `SetRotation`,
     `ForceNetRelevant` (UnrealScript), `Pawn.SetAnchor` (when respawn point is a `NavigationPoint`), and
     `NotifyTeleported`.
   - `NotifyTeleported`: `RezGear`, `AwaitingRespawnSetFirstPerson`, `SetCinematicMode(false)` ->
     `WillowGlobals.GetVehicleLifetimeManager` -> `VehicleLifetimeManager.NotifySetCinematicMode(false)`, `SetHidden`,
     `DisplayHUD`, `WorldSoundManager.StaticPlayWorldAkEvent`, `UpdateInputContext`, `ResetFocusCam`
     (`Core.Object.NotEqual_InterfaceInterface`), `SetGFxMoviesNeedMatrixUpdate`, `SetNonCheatGodMode(false)`,
     `SetCanTarget(true)`, `PushEffect` / `PopEffect`, `WillowGameReplicationInfo.InColiseumGameplayMap` ->
     `WorldInfo.GetStreamingPersistentMapName`, `SetTimer` for `ShowRespawnDialog`, `MarkDLEsForUpdate`,
     `RefreshPawnGearLikenessComponents`, `RunBehaviors(ResurrectedBehaviors)`, `NotifySkillEvent`.
5. **Respawn fee and dialog (`ShowRespawnDialog` -> `ClientShowRespawnDialog` -> `WillowHUD.ShowRespawnDialog`):**
   `GetCurrencyOnHand`, `EvaluateInitializationData`, `AddCurrencyOnHand`, `WillowHUD.GetHUDMovie`, and
   `WillowHUDGFxMovie.AddTrainingText` (only when both `myHUD` and `HUDMovie` are non-`None`).

### Status Matrix of Natives Reached by Link 14

| Native | Status on `origin/main` | Documentation Source |
|---|---|---|
| `StatusEffectsComponent.ClearAllStatusEffects`, `ClearPostProcessOverlayQueue`, `PlayCameraAnim`/`StopCameraAnim`, `IsLocalController`, `StopSounds`, `SetCollision`, `IsUsingVehicleEx`, `TermRagdoll`, `SetLocation`, `NoFailSetPawnLocation`, `SetRotation`, `MarkDLEsForUpdate`, `RefreshPawnGearLikenessComponents`, `SetHidden` | Bound in `crates/ow-combat/src/bleed_natives.rs` (on `origin/main`, `far_move` stops on collision checks with no `SetZone` guard and commits non-colliding moves; approved `2026-12-04-09` contract adds write-free `SetZone` `NotRead` outside the headless exception — see Section 5) | `NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`, `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` (`2026-12-04-09`) |
| `WillowGameInfo.ResetAI` | Bound in `crates/ow-combat/src/reset_ai.rs` (`reset_ai::register`, line 195) | `NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` (decision `2026-12-04-07`) |
| `InitRagdoll`, `SetShadowCasting`, `GetCurrentWorldInfo`, `IsSplitScreen`, `GetEffectCoordinator`, `GetCustomizationManager`, `RecordCharacterKilledEventForPlayer`, `RecordCharacterRevivedEventForPlayer`, `StopTalking` | Bound in `ow-combat/src/go_down.rs` | `NATIVE_GO_DOWN_PATH.md`, `NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` |
| `Actor.SpawnForMap`, `ActorComponent.DetachFromAny` | Bound in `ow-combat/src/l5_pickup_spawn.rs` | `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` |
| `StaticTriggerTemplateEvent`, `NotifySkillEvent` | Bound in `ow-combat` (`dialog_templates.rs`, `links5_13_14.rs`) | `NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md`, `NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` |
| `WorldInfo.AllControllers`, `Actor.SetPhysics` | Bound in `ow-world` (`all_controllers.rs`, `set_physics.rs`) | `NATIVE_LINK6_AFTER_TAKE.md`, `NATIVE_ACTOR_SET_PHYSICS.md`, `NATIVE_FLOOR_TRACE_FLAGS.md` |
| `SetInjuredDeadState`, `SetupInjuredInteraction`, `ShowScreenParticle`/`HideScreenParticle` (UnrealScript helpers — not native bindings themselves) | Natives reached by these UnrealScript helpers are bound in `crates/ow-combat/src/l13_injured_tail.rs` (implementation: decision `2026-12-05-08`) | `NATIVE_L13_INJURED_TAIL.md` (`#879`, analysis: decision `2026-12-05-06`) |
| `Actor.SetCanTarget` | Documented in sibling analyst PR (`#851`) | `NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` |
| `ParticleSystemComponent.SetTemplate`, `ActivateSystem` | Bound in `crates/ow-combat/src/l13_injured_tail.rs` (`l13_injured_tail::register`, lines 2009–2011); Link 13–14 slice engine flags (`ParticleEngineFlags::SLICE`) supplied in `crates/ow-cli/src/cmd/slice_gate.rs` (lines 738–754) | `NATIVE_PARTICLE_ACTIVATION.md` |
| `PrimitiveComponent.SetRBChannel`, `SetBlockRigidBody`; `SetRBCollidesWithChannel` | `SetRBChannel` / `SetBlockRigidBody` have Off rules in `crates/ow-world/src/world/collision_setters.rs` (verify Link 14 harness registration); `SetRBCollidesWithChannel` has a presentation no-op in `crates/ow-combat/src/death.rs` | `NATIVE_LINK1_TAIL_SETTERS.md` §§2.D–2.E + Section 3.3 below |
| `WillowEffectCoordinator.HasEffect` | Documented (`PopEffect` was partial) | `NATIVE_RESPAWN_STATIONS.md` + Section 4.6 below |
| **19 newly read / completed native functions + `Actor.Trace` `WillowPlayerPawn` source virtual** | **Unread / partial / `NotPorted` on `origin/main`** | **Sections 2–4 below** |

---

## 2. Group A — Pure Gameplay and State Bookkeeping Natives

Nine of the ten natives in Group A require no headless presentation stand-in; `VehicleLifetimeManager.NotifySetCinematicMode`
delegates to `Actor.SetHidden`, which requires `HeadlessPresentation` only when a vehicle whose `bHidden` changes has
non-empty `Components` (section 2.9). Every `ParityMode::Off` contract below checks residency only for objects whose
fields are actually read on the path taken (any unloaded dereferenced object returns typed `NotRead` before any write),
validates reflected property declarations and argument kinds (`VmError::Script` on mismatch), dry-runs all heap/output
writes before committing, and marks any error raised after a committed mutation with `after_partial_writes`.
`ParityMode::Reference` remains unchanged.

### 2.1 `WillowGame.Skill.GetSkillState()`
- **Signature:** `ESkillState GetSkillState()` (returns `ByteProperty` with enum `SkillDefinition.ESkillState`).
- **Native behavior (`UNVERIFIED`):** Reads and returns the skill object's reflected `SkillState` byte property. No side
  effects.
- **Off contract:** Require resident `Skill` receiver; validate `SkillState` as a scalar byte property; return its value.

### 2.2 `WillowGame.Skill.IsSkillForInstigator(Controller Instigator)`
- **Signature:** `bool IsSkillForInstigator(Controller Instigator)`.
- **Native behavior (`UNVERIFIED`):** Compares the skill object's reflected `SkillInstigator` object reference against
  the supplied `Instigator` argument by pointer equality (including `None == None` returning `true`). No side effects.
- **Off contract:** Require resident `Skill` receiver; validate `SkillInstigator` as a scalar object property and
  argument 0 as an object (`None` permitted; does not require loading `Instigator` or `SkillInstigator` just to compare
  references); return whether they match.

### 2.3 `Core.Object.NotEqual_InterfaceInterface(interface A, interface B)`
- **Signature:** `static final operator bool != (interface A, interface B)`.
- **Native behavior (`UNVERIFIED`):** Compares two UnrealScript interface values (each consisting of an implementing
  object reference and an interface descriptor/pointer). When an interface value's object reference is `None`, its
  interface pointer component is treated as null during comparison. Returns `false` when both the object reference and
  the null-normalized interface pointer match; returns `true` otherwise. No side effects.
- **Off contract (representation boundary for `Value::Interface`):** On `origin/main`, `Value::Interface(Option<ObjRef>)`
  (`crates/ow-object/src/value.rs:56`) stores only the implementing object reference and does not carry interface
  identity (the interface descriptor/pointer component). Therefore, with zero object loads and zero writes:
  - Both `None` (`Interface(None)` vs `Interface(None)`): returns `false` (null-normalized interface pointers are both
    null).
  - One `None` and one non-`None`: returns `true` (covers Link 14's comparison against `None`).
  - Both non-`None` referencing **distinct** objects (`a != b`): returns `true` (distinct object identities cannot be
    equal regardless of interface descriptor).
  - Both non-`None` referencing the **same** object (`a == b`): object identity alone cannot determine whether the two
    interface values hold the same or distinct interface descriptors/pointers, so refuse write-free with typed
    `NotPorted` until `Value::Interface` carries interface identity.
- **Link 14 caller:** `WillowPlayerController.ResetFocusCam` (called from `NotifyTeleported`) compares a focus-camera
  interface reference against `None` (fully representable without interface identity).

### 2.4 `WillowGame.WillowPlayerController.GetInjuredDefinition()`
- **Signature:** `InjuredDefinition GetInjuredDefinition()`.
- **Native behavior (`UNVERIFIED`):** Returns `None` when `WillowPlayerController.PlayerClass` is absent. Otherwise
  inspects the controller's active pawn (unwrapping `Vehicle.Driver` when `Controller.Pawn` is a vehicle, whereas
  `WillowPlayerPawn` uses itself directly). When that resolved pawn is a `WillowPlayerPawn` whose
  `UseInjuredDefinitionOverride` counter (`UNVERIFIED (fitted)` across a small native subclass shift) is strictly
  positive, native selects `PlayerClass.CharacterInjuredDefinitionOverride` if already populated, or otherwise formats
  `PlayerClass.InjuredDefOverridePath` (`NameBasedObjectPath`) and—when non-empty—synchronously loads, caches into
  `CharacterInjuredDefinitionOverride`, and returns that `InjuredDefinition`. Whenever the override counter is
  non-positive, the resolved pawn is not a `WillowPlayerPawn`, or override resolution yields `None`, native returns
  `PlayerClass.CharacterInjuredDefinition`.
- **Off contract:**
  - Require a resident `WillowPlayerController` receiver and read `PlayerClass`. When `PlayerClass` is `None`, return
    `None` immediately without inspecting `Controller.Pawn`.
  - Require `PlayerClass` to be resident. When `Controller.Pawn` is non-`None`, require it to be resident; if it is a
    `Vehicle` subclass, read `Vehicle.Driver` and require a non-`None` driver to be resident.
  - When the resolved pawn is a `WillowPlayerPawn` with positive `UseInjuredDefinitionOverride`: return
    `PlayerClass.CharacterInjuredDefinitionOverride` directly if non-`None` (merely returning the reference does not
    dereference it, so residency is not required on the returned definition); if it is `None`, inspect
    `PlayerClass.InjuredDefOverridePath`—fall through to `PlayerClass.CharacterInjuredDefinition` when empty, or refuse
    write-free with typed `NotRead` (synchronous asset loading is a write) when non-empty.
  - Otherwise return `PlayerClass.CharacterInjuredDefinition` (reference return only; zero writes).

### 2.5 `WillowGame.WillowHUD.GetHUDMovie()`
- **Signature:** `WillowHUDGFxMovie GetHUDMovie()`.
- **Native behavior (`UNVERIFIED`):** Reads and returns `WillowHUD.HUDMovie`. No side effects.
- **Off contract:** Require resident `WillowHUD` receiver; validate `HUDMovie` as a scalar object property; return its
  value (`None` when no GFx HUD movie is active, which `WillowHUD.ShowRespawnDialog` handles cleanly by skipping
  `AddTrainingText`).

### 2.6 `WillowGame.WillowHUD.StartFade(float InOpacity, float InFadeDuration, optional Color InColor)`
- **Signature:** `void StartFade(float InOpacity, float InFadeDuration, optional Color InColor)`.
- **Native behavior (`UNVERIFIED`):** Pure reflected HUD fade state update with no render or GFx calls: snapshots the
  prior `ScreenFadeOpacity` into `ScreenFadeStartOpacity`, sets `ScreenFadeOpacity` to `InOpacity`,
  `ScreenFadeDuration` to `InFadeDuration`, `ScreenFadeStartTime` to `WorldInfo.TimeSeconds`, and `ScreenFadeColor` to
  `InColor` (defaulting to a zeroed `Core.Object.Color` when omitted).
- **Off contract:**
  - Require resident `WillowHUD` receiver and resident `WorldInfo` (resolved from `Actor.WorldInfo` or the world
    service; typed `LayerAbsent` if no world is present).
  - Validate `InOpacity` and `InFadeDuration` as finite floats (`VmError::Script` on type mismatch) and optional
    `InColor` as `Core.Object.Color` (default zeroed `Color` when omitted).
  - Preflight all five property writes (`ScreenFadeStartOpacity`, `ScreenFadeOpacity`, `ScreenFadeDuration`,
    `ScreenFadeStartTime`, `ScreenFadeColor`) via `check_write_in` before committing all five atomically.

### 2.7 `Engine.Pawn.SetAnchor(NavigationPoint NewAnchor)` (Completes `NATIVE_DOWN_TIMERS.md`)
- **Signature:** `final native function SetAnchor(NavigationPoint NewAnchor)`.
- **Native behavior (`UNVERIFIED`):** Completes the prose description in `NATIVE_DOWN_TIMERS.md` with exact reflected
  property names for replacing the `NotPorted` placeholder in `crates/ow-combat/src/go_down.rs`:
  - **Old-anchor release:** When the pawn's previous `Anchor` is non-`None` and its `AnchoredPawn` points back to this
    pawn, clears `OldAnchor.AnchoredPawn` to `None` and records `WorldInfo.TimeSeconds` in
    `OldAnchor.LastAnchoredPawnTime`.
  - **New-anchor assignment:** Always writes `Pawn.Anchor = NewAnchor`. When `NewAnchor` is non-`None`, also records
    `WorldInfo.TimeSeconds` in `Pawn.LastValidAnchorTime` and `NewAnchor` in `Pawn.LastAnchor`, and writes
    `NewAnchor.AnchoredPawn = Pawn` unless the pawn's effective controller (`Pawn.Controller`, or `DrivenVehicle.Controller`
    when `Pawn.Controller` is absent and `Pawn.DrivenVehicle` is present) exists with `Controller.bIsHumanPlayer` true.
- **Off contract:**
  - Require resident `Pawn` receiver, resident `WorldInfo` (when `OldAnchor` or `NewAnchor` requires `TimeSeconds`),
    resident previous `Anchor` if non-`None` (because `OldAnchor.AnchoredPawn` is always read), and resident
    `DrivenVehicle` / effective controller whenever inspected for `bIsHumanPlayer` before any write.
  - Validate `NewAnchor` as either `None` or an `Engine.NavigationPoint` handle (checking its class from the handle
    without loading). Require `NewAnchor` to be resident **only** when `NewAnchor.AnchoredPawn` will be written (i.e.
    non-`None` `NewAnchor` on a non-human-controlled pawn where `bIsHumanPlayer` is false or no effective controller
    exists). On the human-controlled pawn path (`bIsHumanPlayer` true), `NewAnchor` is written only as a reference into
    `Pawn.Anchor` and `Pawn.LastAnchor`, so residency on `NewAnchor` is **not** required.
  - Preflight every affected property write (`OldAnchor.AnchoredPawn`, `OldAnchor.LastAnchoredPawnTime`, `Pawn.Anchor`,
    `Pawn.LastValidAnchorTime`, `Pawn.LastAnchor`, and `NewAnchor.AnchoredPawn` when applicable) via `check_write_in`,
    then commit in order (marking any post-write failure `after_partial_writes`).

### 2.8 `WillowGame.WillowGlobals.GetVehicleLifetimeManager()` (Completes `NATIVE_GO_DOWN_PATH.md`)
- **Signature:** `VehicleLifetimeManager GetVehicleLifetimeManager()`.
- **Native behavior (`UNVERIFIED`):** Resolves the unread lazy creation noted in `crates/ow-combat/src/go_down.rs`:
  returns `WillowGlobals.TheVehicleLifetimeManager` directly when already populated. When it is `None`, a live world
  exists, and `WorldInfo.NetMode` is not `NM_Client`, native spawns a `WillowGame.VehicleLifetimeManager` actor at the
  origin with zero rotation and default collision, stores it in `WillowGlobals.TheVehicleLifetimeManager`, marks
  `Initialized` and `Actor.bNetDirty` true, and returns it; on `NM_Client` (or without a world), it remains `None`.
- **Off contract:**
  - Require resident `WillowGlobals` receiver; read `TheVehicleLifetimeManager`. If already non-`None`, return it
    immediately without inspecting `WorldInfo`.
  - **World / role check first, then creation-path preflight (before calling `ow_world::actors::spawn`):**
    1. Resolve `WorldInfo` first: when no world is present, return `None` cleanly with zero writes (do not require the
       actor spawning service). Otherwise require `WorldInfo` resident and check `WorldInfo.NetMode` by enum name
       `NM_Client` (never a hardcoded integer); on `NM_Client`, return `None` cleanly with zero writes (again without
       requiring the actor spawning service).
    2. **Creation path only** (live world with `NetMode != NM_Client`): verify the actor spawning service
       (`ow-world::actors`) is installed (typed `LayerAbsent` if absent), confirm `WillowGame.VehicleLifetimeManager` is
       registered in the class table as an `Engine.Actor` subclass (`NotRead` if absent) and declares `Initialized` and
       `Actor.bNetDirty` as bool properties, and preflight the writeability of `WillowGlobals.TheVehicleLifetimeManager`
       (`check_write_in`).
  - **Write-counter capture and handling of every `ow_world::actors::spawn` result:** snapshot the VM write counters
    before calling `ow_world::actors::spawn` (because `spawn` itself may publish a cold class default object or perform
    pre-creation/post-creation mutations before failing, per `crates/ow-world/src/actors.rs`):
    - **Error return from `spawn`:** propagate the error while preserving partial-write marking (`after_counted_writes`
      against the pre-spawn counter snapshot, keeping `after_partial_writes` set whenever `spawn` published a cold class
      default or performed any mutation).
    - **No-actor (`None`) return from `spawn`** (e.g., `bStatic`/`bNoDelete` after `BegunPlay` or spawn suppression):
      return `None` without modifying `WillowGlobals.TheVehicleLifetimeManager` (leaving it `None`).
    - **Spawned actor handle returned:** preflight writes to `mgr.Initialized` (`true`), `mgr.bNetDirty` (`true`), and
      `WillowGlobals.TheVehicleLifetimeManager` (`mgr`), then commit all three and return `mgr`. Any failure or refusal
      after `spawn` has created the actor (or after any cold class-default publication) must preserve
      `after_partial_writes` via `after_counted_writes`.
  - Note: in Link 14 (`WillowPlayerController.SetCinematicMode(false)` -> `NotifySetCinematicMode(false)`), the newly
    created manager has an empty `AllVehicles` array, so `NotifySetCinematicMode` immediately completes as a pure no-op.

### 2.9 `WillowGame.VehicleLifetimeManager.NotifySetCinematicMode(bool bInCinematicMode)`
- **Signature:** `void NotifySetCinematicMode(bool bInCinematicMode)`.
- **Native behavior (`UNVERIFIED`):** For each non-`None` entry in `VehicleLifetimeManager.AllVehicles` (in index order)
  whose `Actor.bHidden` differs from `bInCinematicMode`, invokes `SetHidden(bInCinematicMode)`. Does nothing when
  `AllVehicles` has no non-`None` entries or all entries already match.
- **Off contract (aligned with `Actor.SetHidden` in `crates/ow-combat/src/bleed_natives.rs`):**
  - Require resident `VehicleLifetimeManager` receiver and validate `bInCinematicMode` as a bool and `AllVehicles` as an
    array of object references.
  - If `AllVehicles` has no non-`None` entries, return cleanly with zero writes.
  - **Whole-list write-free preflight before the first write:** inspect every non-`None` vehicle in `AllVehicles` in
    index order before mutating any vehicle:
    - Require each non-`None` vehicle to be resident and validate its `bHidden` (bool), `bNetDirty` (bool), and
      `Components` (object array) declarations.
    - For every vehicle whose `bHidden` differs from `bInCinematicMode`:
      - `HeadlessPresentation` is required **only** when that vehicle's `Components` array is non-empty (requiring
        `ForceUpdateComponents` refresh). If `Components` is non-empty and `HeadlessPresentation` is off, refuse
        write-free with typed `NotPorted` (leaving all earlier vehicles untouched). If `Components` is empty, the change
        proceeds without requiring `HeadlessPresentation` and without emitting a `harness input:` log line.
      - Preflight writes to **both** `bHidden` (`bInCinematicMode`) and `bNetDirty` (`true`) via `check_write_in`.
  - **Commit phase:** once preflight succeeds across all entries, commit `bHidden = bInCinematicMode` and `bNetDirty =
    true` in index order for each changing vehicle (emitting the `Actor.SetHidden` `harness input:` log line for each
    changing vehicle with non-empty `Components` under `HeadlessPresentation`), marking any unexpected post-write error
    `after_partial_writes`.

### 2.10 `Engine.WorldInfo.GetStreamingPersistentMapName()`
- **Signature:** `name GetStreamingPersistentMapName()`.
- **Native behavior (`UNVERIFIED`):** Resolves the persistent level in priority order: `WorldInfo.CommittedPersistentLevel`
  when non-`None`; otherwise the `LoadedLevel` of the first non-`None` `Engine.LevelStreamingPersistent` entry in
  `WorldInfo.StreamingLevels`; otherwise the world's `PersistentLevel`. Walks that level's outer chain to its outermost
  package object and returns that object's `FName` (or `'<uninitialized>'` if uninitialized).
- **Link 14 caller:** `WillowPlayerPawn.NotifyTeleported` calls `WillowGameReplicationInfo.InColiseumGameplayMap`, which
  compares `WorldInfo.GetStreamingPersistentMapName()` against Coliseum map names.
- **Off contract:**
  - Require resident `WorldInfo` receiver.
  - If `CommittedPersistentLevel` is non-`None`, require it resident and return its outermost object name.
  - Otherwise scan `StreamingLevels` (requiring each non-`None` entry to be resident): on the first
    `Engine.LevelStreamingPersistent` entry, require its `LoadedLevel` to be non-`None` and resident and return its
    outermost name (refusing write-free with typed `NotRead` if `LoadedLevel` is `None` or unloaded).
  - Otherwise return the world's persistent level / map package outermost name (from the world service or `WorldInfo`'s
    outermost object; typed `LayerAbsent` if no persistent map name is configured).

---

## 3. Group B — Physics, Skeleton, and Trace Geometry Natives

### 3.1 `Engine.Actor.Trace` — `WillowPlayerPawn` Trace-Source Virtual (Extends `NATIVE_ACTOR_TRACE.md`)
- **What was unread (`crates/ow-world/src/world/actor_trace.rs`, refusal `T3`):** `Actor.Trace` invokes a virtual on the
  receiver actor (`GetAController`); if that virtual returns a non-`None` controller whose `Pawn` is non-`None`, the
  trace uses that `Pawn` as the trace source instead of the receiver. Previously only `WillowAIPawn`'s vtable slot had
  been checked (returning `None`, so `WillowAIPawn` traces as itself).
- **Native finding (`UNVERIFIED`):** `WillowPlayerPawn`'s vtable slot at the same position points to the exact same
  shared return-null stub as `WillowAIPawn`. Cooked package inspection also confirms `WillowPlayerPawn` has no native
  subclasses in the code packages. Therefore `WillowPlayerPawn` (and any script-only child) always traces as itself.
- **Off contract update:** Extend `ow_world::world::actor_trace` `T3` to accept `WillowGame.WillowPlayerPawn` (and
  script-only children) as tracing as themselves, alongside `WillowGame.WillowAIPawn`.
- **Remaining Link 14 trace note:** `WillowPlayerPawn.TraceCameraLocation` calls `Trace(HitLocation, HitNormal,
  TraceEnd, TraceStart, false, CameraExtent)` with `bTraceActors = false` and a non-zero `CameraExtent`. After `T3` is
  lifted, `Actor.Trace` still checks `T4` (collision model present -> `LayerAbsent` if absent; if an empty no-geometry
  collision model is installed, level `box_sweep` returns `Clear`, and the actor walk skips primitives with
  `CollideActors`/`bCollideActors` clear or returns `Clear` when no colliding actors overlap, returning `None` with zero
  outputs).

### 3.2 `Engine.SkeletalMeshComponent.GetBoneLocation(name BoneName, optional int Space)`
- **Signature:** `vector GetBoneLocation(name BoneName, optional int Space)` (`Space` defaults to `0` = world space;
  `1` = component space).
- **Native behavior (`UNVERIFIED`):** Returns `(0, 0, 0)` whenever `BoneName` is `None`, `SkeletalMesh`
  (`UNVERIFIED (fitted)` across `PrimitiveComponent` native shift) is `None`, or `BoneName` is absent from
  `SkeletalMesh`'s reference-skeleton bone map. Otherwise resolves the bone transform from `SpaceBases` (or via
  `ParentAnimComponent` and `ParentBoneMap` when `ParentAnimComponent` is set, returning `(0, 0, 0)` if the mapped index
  is out of range or `-1`; returning the identity transform / `(0, 0, 0)` translation when `SpaceBases` is empty or the
  index is out of bounds). For `Space == 1`, returns that component-space translation directly; for any other `Space`
  (including default `0`), transforms the bone matrix by `LocalToWorld` and returns its world-space translation.
- **Link 14 callers:** `WillowPlayerPawn.GetInjuredDeadCameraView` and `GetInjuredDeadCameraValues` call
  `Mesh.GetBoneLocation('Hips')` (with default `Space = 0`).
- **Off contract:**
  - Require resident `SkeletalMeshComponent` receiver; validate `BoneName` as a name and optional `Space` as an int
    (default `0`).
  - When `BoneName` is `None` or `SkeletalMesh` is `None`, return the zero `Core.Object.Vector` `(0, 0, 0)` cleanly
    without loading `SkeletalMesh`.
  - When `SkeletalMesh` is non-`None`: require `SkeletalMesh` residency **only** on paths that read mesh data (such as
    looking up `BoneName` in `RefSkeleton`); do not load `SkeletalMesh` solely to refuse or return a headless stand-in.
  - Inspect `ParentAnimComponent` and `SpaceBases`:
    - When `ParentAnimComponent` is non-`None` and unloaded/failed, refuse write-free with typed `NotRead`.
    - **Populated pose** (either the component's own `SpaceBases` is non-empty, or `ParentAnimComponent` is non-`None`
      with non-empty `SpaceBases`): refuse write-free with typed `LayerAbsent` (layer: skeletal bone-pose lookup and
      `LocalToWorld` transform evaluation) until the skeletal bone-transform layer is wired.
    - **Unpopulated pose** (no skeletal pose evaluated: `SpaceBases` is empty and either `ParentAnimComponent` is
      `None` or its `SpaceBases` is empty):
      - **With `HeadlessPresentation` off:** refuse write-free with typed `LayerAbsent` (layer: skeletal animation /
        bone pose evaluation) so the headless world never silently pretends a skeletal mesh is posed at the world
        origin.
      - **Under approved Hub ruling L14-R1 (Section 5, `2026-12-05-11`, `HeadlessPresentation` enabled):** return
        `(0, 0, 0)` as an explicit **headless host result** (noting that in the native executable, an empty-`SpaceBases`
        identity fallback for `Space == 0` can still pass through `LocalToWorld` rather than yielding the world origin)
        and log one `harness input:` line.

### 3.3 `Engine.PrimitiveComponent.SetRBCollidesWithChannel(ERBCollisionChannel Channel, bool bNewCollides)`
- **Signature:** `final native function SetRBCollidesWithChannel(ERBCollisionChannel Channel, bool bNewCollides)`.
- **Native behavior (`UNVERIFIED`):** Updates the channel flag corresponding to `Channel` inside `RBCollideWithChannels`
  (`PrimitiveComponent.RBCollisionChannelContainer`) to `bNewCollides`, then invokes the component's rigid-body
  collision-channel sync virtual (pushing updated flags to any live PhysX body, and doing nothing when no physics body
  exists — the same post-write sync pattern as `SetRBChannel` and `SetBlockRigidBody` in
  `NATIVE_LINK1_TAIL_SETTERS.md` §§2.D–2.E).
- **Link 14 callers:** `InjuredDeadInitRagdoll` (`SetRBCollidesWithChannel(RBCC_Default, true)` and
  `SetRBCollidesWithChannel(RBCC_Pawn, true)`) and `InjuredDeadTermRagdoll` (clears channels `0`, `2`, `3`).
- **Off contract:**
  - Replaces the blanket presentation no-op in `crates/ow-combat/src/death.rs` in `ParityMode::Off` (leaving
    `ParityMode::Reference` unchanged).
  - Require resident `PrimitiveComponent` receiver; validate `Channel` as a byte within the declared
    `ERBCollisionChannel` range (mapped to the declared bool field in `RBCollisionChannelContainer`) and `bNewCollides`
    as a bool.
  - Check for live rigid bodies using the exact same handle-only check as `crates/ow-world/src/world/collision_setters.rs`
    (`PhysicsAssetInstance` non-`None` on `Engine.SkeletalMeshComponent` or subclasses; `BodyInstance` non-`None` on any
    other `PrimitiveComponent`, validating the field as an object reference without loading its target).
  - Preflight the write to the corresponding bool field in `RBCollideWithChannels` via `check_write_in`.
  - When a live rigid body is present (`PhysicsAssetInstance` / `BodyInstance` non-`None`), refuse write-free with typed
    **`LayerAbsent`** (layer: `"a physics layer (rigid bodies)"`, matching `SetRBChannel` and `SetBlockRigidBody` in
    `collision_setters.rs`). When no live rigid body is present, commit the channel flag write and return cleanly.

---

## 4. Group C — Presentation, Audio, Particles, and Coordinated Effects Natives

These seven native functions (in six subsections) drive visual/audio presentation during bleed-out, ragdoll de-rez,
teleport VFX, and respawn re-rez. Each has exact early-return no-op conditions read from the executable, and an active
presentation tail that is a direct candidate for extending Hub ruling `2026-12-04-05` (`HeadlessPresentation`, see
Section 5).

### 4.1 `Engine.MaterialInterface.GetMaterial()`
- **Signature:** `Material GetMaterial()`.
- **Native behavior (`UNVERIFIED`):** Dispatches through `MaterialInterface`'s virtual `GetMaterial` method. On
  `Engine.MaterialInstance` and `Engine.MaterialInstanceConstant` (shared implementation), resolves the base `Material`
  by walking `Parent` while guarding against cycles via `ReentrantFlag` (restoring `ReentrantFlag` to `false` before
  returning): when `Parent` is `None` or a cycle is encountered, returns `GEngine.DefaultMaterial` (or `None` when no
  `Engine` exists). On `Engine.Material`, returns `Self` (standard UE3 behavior; base `UMaterial` virtual was not
  separately decompiled and remains `UNVERIFIED`).
- **Link 14 caller:** `WillowPlayerPawn.ShowScreenParticle` (via `SwitchToSidearm` when entering injured state).
- **Off contract:**
  - Require resident receiver.
  - On `Engine.Material`: return the receiver with zero writes.
  - On `Engine.MaterialInstance` (and subclasses inheriting it, including `MaterialInstanceConstant`): walk `Parent`
    iteratively with a visited-set cycle check (never mutating `ReentrantFlag` on the heap, since native restores it
    before return), requiring each visited `MaterialInstance` to be resident and returning the reached `Engine.Material`.
    When `Parent` is `None` or a cycle is detected, return `Engine.DefaultMaterial` if an `Engine` with a resident
    `DefaultMaterial` (or explicit `None`) is available, else refuse with typed `NotRead`. On any other
    `MaterialInterface` subclass whose virtual was not read, refuse with typed `NotRead`.

### 4.2 `Engine.ParticleSystemComponent.DeactivateSystem()`
- **Signature:** `native function DeactivateSystem()`.
- **Native behavior (`UNVERIFIED`):** Does nothing on a class-default or archetype template object. On a live instance,
  sets `bSuppressSpawning` and `bWasDeactivated` to `true`, clears `bCheckForKillWhileIdle` to `false`
  (`UNVERIFIED (fitted)` across `PrimitiveComponent` native shift), stops or tears down live native `EmitterInstances`,
  runs the template stop-audio helper (posting `StopAudioEvent` / `StopLoopingAudioEvent` when `AudioEnabled` is set,
  clearing `bStartEventPlayed` and `LoopingAkPlayingInfo`, as in `NATIVE_PARTICLE_ACTIVATION.md` §3), and updates
  `PrimitiveComponent.LastRenderTime` (`UNVERIFIED (fitted)`) to `WorldInfo.TimeSeconds`.
- **Link 14 caller:** `WillowPlayerPawn.HideScreenParticle` (called from `ClearInjuredState` during
  `StartInjuredDeathSequence` and `ResurrectPlayer`).
- **Off contract:**
  - Require resident `ParticleSystemComponent` receiver and validate `bSuppressSpawning`, `bWasDeactivated`,
    `bCheckForKillWhileIdle`, `LastRenderTime`, and `EmitterInstances`. When the component is a template/default object,
    return cleanly with zero writes.
  - Otherwise require resident `WorldInfo` (for `TimeSeconds`), preflight writes to `bSuppressSpawning` (`true`),
    `bWasDeactivated` (`true`), `bCheckForKillWhileIdle` (`false`), and `LastRenderTime` (`WorldInfo.TimeSeconds`), and
    refuse with typed `NotPorted` write-free when `HeadlessPresentation` is off.
  - Under approved Hub ruling **L14-R2** (`2026-12-05-11`, `HeadlessPresentation` enabled), commit those four reflected
    writes atomically, skip native emitter-instance teardown and Wwise particle stop-audio, and log one `harness input:`
    line.

### 4.3 `Engine.Emitter.SetTemplate(ParticleSystem NewTemplate, optional bool bDestroyOnFinish)`
- **Signature:** `final native function SetTemplate(ParticleSystem NewTemplate, optional bool bDestroyOnFinish)`.
- **Native behavior (`UNVERIFIED`):** When `Emitter.ParticleSystemComponent` is non-`None`, invokes
  `ParticleSystemComponent.SetTemplate(NewTemplate)` inside a component reattach context and, when
  `Emitter.bPostUpdateTickGroup` is true, sets the component's `TickGroup` to `TG_PostUpdateWork`. Always updates
  `Emitter.bDestroyOnSystemFinish` to `bDestroyOnFinish` (default `false`).
- **Link 14 caller:** `WillowPlayerPawn.SpawnTeleportEffectAtCurrentLocation` -> `SpawnTeleportEffect` spawns a
  `WillowReplicatedEmitter` via `Actor.SpawnForMap` and calls `WillowReplicatedEmitter.SetTemplate`, which updates
  `EmitterTemplate` fields in UnrealScript and calls `Super.SetTemplate` (`Engine.Emitter.SetTemplate`).
- **Off contract:**
  - Require resident `Emitter` receiver; validate `NewTemplate` (object or `None`), optional `bDestroyOnFinish` (bool,
    default `false`), `ParticleSystemComponent`, `bPostUpdateTickGroup`, and `bDestroyOnSystemFinish`.
  - Preflight the write to `bDestroyOnSystemFinish`. When `ParticleSystemComponent` is `None`, commit
    `bDestroyOnSystemFinish` and return cleanly with no stand-in needed.
  - When `ParticleSystemComponent` is non-`None`, require it resident. With `HeadlessPresentation` off, refuse with
    typed `NotPorted` before any write. Under approved Hub ruling **L14-R2** (`2026-12-05-11`, `HeadlessPresentation`
    enabled), preflight and commit `ParticleSystemComponent.Template = NewTemplate`, `ParticleSystemComponent.TickGroup
    = TG_PostUpdateWork` (when `bPostUpdateTickGroup` is true), and `Emitter.bDestroyOnSystemFinish`, skip particle
    activation and render reattach, and log one `harness input:` line.

### 4.4 `Engine.EmitterPool.SpawnEmitter(...)`
- **Signature:** `ParticleSystemComponent SpawnEmitter(ParticleSystem EmitterTemplate, vector SpawnLocation, optional
  rotator SpawnRotation, optional Actor AttachToActor, optional Actor InInstigator, optional int MaxDLEPooledReuses,
  optional bool bInheritScaleFromBase, optional bool bCanBeReclaimed)` (`bCanBeReclaimed` defaults to `true`;
  `bInheritScaleFromBase` defaults to `false`; `SpawnRotation` defaults to zero).
- **Native behavior (`UNVERIFIED`):** Returns `None` with no side effects when `EmitterTemplate` is `None`. Otherwise
  acquires or creates a pooled `ParticleSystemComponent` from `PSCTemplate`, ignores `AttachToActor` if it is `bStatic`
  or lacks `bMovable` (otherwise recording a `RelativePSCs` entry with relative offset and `bInheritScaleFromBase`),
  configures `LightEnvironmentSharedInstigator` and `MaxLightEnvironmentPooledReuses` (falling back to the class default
  when non-positive), attaches and activates the component, updates `bCheckForKillWhileIdle` / `OnSystemFinished`, and
  returns the component.
- **Off contract:**
  - Require resident `EmitterPool` receiver; validate argument types and defaults.
  - When `EmitterTemplate` is `None`, return `None` cleanly with zero writes (no stand-in needed).
  - When `EmitterTemplate` is non-`None`, refuse with typed `NotPorted` write-free if `HeadlessPresentation` is off;
    under approved Hub ruling **L14-R2** (`2026-12-05-11`, `HeadlessPresentation` enabled), return `None` with zero heap
    writes and log one `harness input:` line (callers guard the return value against `None`).

### 4.5 `Engine.WorldSoundManager.StaticPlayWorldAkEvent(...)`
- **Signature:** `static final native function AkPlayingInfo StaticPlayWorldAkEvent(AkEvent InSoundCue, vector
  SoundLocation, optional bool bNotReplicated, optional bool bNoRepToOwner, optional bool bNoRepToRelevant, optional
  AkSwitch InSwitch)`.
- **Native behavior (`UNVERIFIED`):** Returns a zeroed `AkPlayingInfo` with no side effects when `InSoundCue` is `None`
  or when the world's `WorldSoundManager` singleton is unavailable or pending kill (spawning from
  `WorldSoundManagerClassName` if absent and audio is active). Otherwise delegates to the same Wwise playback and
  replication path as `Actor.PlayAkEvent` at `SoundLocation` and returns its `AkPlayingInfo`.
- **Link 14 caller:** `WillowPlayerPawn.NotifyTeleported` -> `SetCinematicMode` / teleport audio cue.
- **Off contract:**
  - Validate argument types and `AkPlayingInfo` return struct layout.
  - When `InSoundCue` is `None`, return a zeroed `AkPlayingInfo` with zero writes (no stand-in needed).
  - When `InSoundCue` is non-`None`, refuse with typed `NotPorted` write-free if `HeadlessPresentation` is off; under
    approved Hub ruling **L14-R2** (`2026-12-05-11`, `HeadlessPresentation` enabled), return a zeroed `AkPlayingInfo`
    and log one `harness input:` line (mirroring `WillowPawn.StopSounds` and `Actor.PlayAkEvent`).

### 4.6 `WillowGame.WillowEffectCoordinator.PushEffect` and `PopEffect` (Completes `NATIVE_RESPAWN_STATIONS.md` §3.4)
- **Signatures:**
  - `float PushEffect(Object Target, CoordinatedEffectDefinition TheDefinition, Object EffectOwner, optional float
    StartingPercent, optional name IgnoreInstanceData, optional bool bViaReplication, optional delegate
    EffectCompleteDelegate)`
  - `bool PopEffect(Object Target, CoordinatedEffectDefinition TheDefinition, Object EffectOwner, optional bool
    IncludeChainedEffects)` (`IncludeChainedEffects` defaults to `true`).
- **Native behavior of `PopEffect` (`UNVERIFIED`):** Unwraps `Target` when it implements the coordinator target-proxy
  interface, looks up `Target` in `WillowEffectCoordinator.Processes` without creating an entry, and—when
  `TheDefinition` is non-`None` and a process entry exists—searches for an active effect slot matching
  `TheDefinition`'s index in `SupportedEffects` and `EffectOwner`. When found, sets the slot's popping/ending flag
  (`UNVERIFIED (fitted)`) and returns `true`; otherwise returns `false` with zero writes. `IncludeChainedEffects` is
  parsed and forwarded without branching on this path (chained cleanup occurs on tick).
- **Native behavior of `PushEffect` (`UNVERIFIED`):** Unwraps `Target` through the target-proxy interface if
  applicable. Returns `0.0` with zero side effects when `Target` or `TheDefinition` is `None`, `Target` is pending kill,
  an active non-popping entry for `(Target, TheDefinition, EffectOwner)` already exists, `TheDefinition.bCensored` is
  set while censoring is active, or role/replication filtering suppresses a non-replicated call on a simulated proxy.
  Otherwise ensures a `Processes` entry for `Target`, pops any mutually exclusive effect matching
  `TheDefinition.MutexName`, inserts or replaces the sorted effect slot (copying `EffectDuration`, flags,
  `IgnoreInstanceData`, and `EffectCompleteDelegate`), attaches/activates managed particles, external components, audio,
  and override material, advances the effect to `EffectDuration * StartingPercent`, and returns the remaining duration
  `EffectDuration * (1.0 - StartingPercent)`.
- **Link 14 callers:**
  - `CalcInjuredDeadCamera` (`PushEffect(Self, DigistructCoordinatedEffect, Self)`)
  - `PlayDeRezEffect` / `PlayRezEffect` (`PushEffect` on weapon/gear)
  - `ResurrectPlayer` (`HasEffect` / `PopEffect` for `DigistructCoordinatedEffect` and `DeRez` effects)
  - `NotifyTeleported` (`PushEffect` / `PopEffect` for `PlayerReRezCoordinatedEffect`).
- **Off contract:**
  - Validate receiver residency (`WillowEffectCoordinator`), argument types, and `Processes` / `SupportedEffects`
    declarations. Do **not** require residency on reference-only inputs (`Target` and `EffectOwner`) when their fields
    are not read.
  - **Target-proxy check and precedence (for both `PushEffect` and `PopEffect`):** evaluate this check on any non-`None`
    `Target` **before** checking `TheDefinition == None`, matching native's target-unwrapping order. Inspect `Target`'s
    class on the handle (without loading `Target`) to check whether it implements the coordinator target-proxy
    interface. If `Target` implements that proxy interface, refuse write-free with typed `NotRead` (even when
    `TheDefinition` is `None`, because native invokes the proxy unwrapping virtual before checking `TheDefinition`);
    otherwise match/use `Target` directly by reference.
  - **Exact no-op paths (after the proxy check above; always allowed without a stand-in, whether `HeadlessPresentation`
    is on or off):**
    - `PushEffect`: when `Target` is `None`, or `Target` is a non-proxy object and `TheDefinition` is `None`, return
      `0.0` with zero writes.
    - `PopEffect`: when `Target` is `None`, `Target` is a non-proxy object and `TheDefinition` is `None`, or `Processes`
      has no entry matching non-proxy `Target`, return `false` with zero writes.
  - **Active presentation paths (non-`None`, non-proxy `Target` and non-`None` `TheDefinition`):**
    - **With `HeadlessPresentation` off:** `PushEffect` refuses write-free with typed `NotPorted`; `PopEffect` returns
      `false` when `Processes` has no entry matching `Target`, and refuses write-free with typed `NotPorted` when a
      matching entry exists in `Processes`.
    - **Under approved Hub ruling L14-R2 (`2026-12-05-11`, `HeadlessPresentation` enabled):**
      - `PushEffect` requires residency on `TheDefinition` (to read `TheDefinition.EffectDuration`), does **not**
        require residency on `Target` or `EffectOwner`, skips spawning managed particles, audio, or override materials,
        logs one `harness input:` line, and returns the remaining duration under one consistent clamp rule: **`0.0`
        whenever `EffectDuration` or `StartingPercent` is non-finite, `EffectDuration <= 0.0`, or `StartingPercent >=
        1.0`; otherwise `EffectDuration * (1.0 - StartingPercent)`** (equivalently `max(0.0, EffectDuration) * max(0.0,
        1.0 - StartingPercent)` for finite inputs, ensuring negative `EffectDuration` with `StartingPercent > 1.0`
        still clamps to `0.0`).
      - `PopEffect` returns `false` with zero writes when `Processes` has no entry matching `Target` (consistent with
        `HasEffect`). When `Processes` **does** contain a matching entry for `Target`: if per-slot active-effect
        metadata (the native slot array and popping flag) is not tracked by the port, refuse write-free with typed
        `NotRead`; if tracked slot metadata is modelled on the entry, locate the active slot matching `TheDefinition`'s
        index in `SupportedEffects` and `EffectOwner` — returning `false` with zero writes when no slot matches, or
        marking that slot's popping flag, logging one `harness input:` line for skipped teardown presentation, and
        returning `true` when a slot matches.

---

## 5. Remaining Link 14 Blockers and Approved Hub Rulings (`2026-12-05-11`)

Beyond the newly read natives above, tracing the full `bleed:50` call chain exposed **one already-bound runtime stop**
in `crates/ow-combat/src/bleed_natives.rs` and **three headless-policy rulings** approved in decision `2026-12-05-11`:

### Blocker in `crates/ow-combat/src/bleed_natives.rs`: `Actor.SetLocation` in `ResurrectAtLocation`
When `WillowPlayerPawn.ResurrectAtLocation` attempts to relocate the resurrected pawn to `SpawnLoc`,
`GoFromInjuredToHealthy` and `InjuredDeadTermRagdoll` have already restored the pawn's active collision state via
`SetCollision(true, true)` (leaving `bCollideActors` and `bBlockActors` true while `WillowPlayerPawn` retains
`bCollideWorld` true and `bNoEncroachCheck` false). `ResurrectAtLocation` invokes `Actor.SetLocation(SpawnLoc)` first
and falls back to `WillowPlayerController.NoFailSetPawnLocation(Self, SpawnLoc)` only when `SetLocation` returns
`false`. On `origin/main`, `crates/ow-combat/src/bleed_natives.rs` (`far_move`) currently has no `SetZone` guard (so it
commits non-colliding moves directly) while refusing `Actor.SetLocation` with `LayerAbsent` (when no collision model is
installed) or `NotRead` (even when a no-geometry collision model is installed) whenever world collision, non-client
placement collision, or encroachment checking is active, because Hub ruling `2026-12-04-05` restricted
`HeadlessNoGeometryTeleport` strictly to `NoFailSetPawnLocation` and `Actor.SetRotation`. By contrast, the approved
contract in `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section 3.2 (decision `2026-12-04-09`) requires a write-free
`NotRead` for the unread `SetZone` update on non-colliding moves whenever the headless no-geometry teleport exception
does not apply. On the current `origin/main` implementation, a host refusal aborts script execution inside `SetLocation`
rather than returning `false`, so `ResurrectAtLocation` can never reach its `NoFailSetPawnLocation` fallback or proceed
to `NotifyTeleported`. Decision `2026-12-05-11` settles this in alignment with `2026-12-04-09`:

- **Approved Hub Ruling L14-R3 (`Actor.SetLocation` under `HeadlessNoGeometryTeleport`, Option A selected in `2026-12-05-11`, aligned with `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section 3.2 / decision `2026-12-04-09`):**
  - **Option A (Approved — headless no-geometry teleport exception aligned with decision `2026-12-04-09`):** Cover
    geometry-free `Actor.SetLocation` moves strictly under `HeadlessNoGeometryTeleport` without contradicting
    `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section 3.2 (`origin/main` `221bff2`):
    - Preserve the static/immovable actor guard (`bStatic` or `!bMovable` after `BegunPlay` continues to return `false`
      with zero writes and no `harness input:` log line in all modes).
    - Keep the write-free `NotRead` refusals unchanged whenever `Base` is non-`None`, `Attached` is non-empty, **or
      `Touching` is non-empty** (matching `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md:209`).
    - Outside the headless no-geometry teleport exception (whenever `HeadlessNoGeometryTeleport` is off **or** any level
      geometry is held, i.e., `collision_model` is `Some(m)` with `m.holds_no_geometry() == false`), preserve the exact
      `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section 3.2 contract: colliding moves refuse write-free (or return
      `false` when geometry-bearing `FindSpot` reports a blocked spot), and **non-colliding moves also refuse write-free
      with typed `NotRead` for the unread `SetZone` physics-zone update** rather than committing silently.
    - When `HeadlessNoGeometryTeleport` is enabled, no level geometry is held (`collision_model` is `None` or
      `Some(NoLevel)` with `holds_no_geometry() == true`), and **`Base` is `None`, `Attached` is empty, and `Touching`
      is empty**: preflight both writes (`bJustTeleported` and `Location`) via `Heap::check_write_in` **before**
      logging or mutating either field, commit `bJustTeleported = true` and `Location = NewLocation`, log one
      `harness input:` line noting no level geometry and skipped collision / `FindTouchingActors` / `SetZone`, and
      return `true`.
  - **Option B (Rejected):** Returning `false` from `Actor.SetLocation` under `HeadlessNoGeometryTeleport` to force
    `NoFailSetPawnLocation` would always route clear relocations through the fallback path rather than letting
    `SetLocation` succeed directly (`UNVERIFIED` in game), and was rejected in favor of Option A.

### Approved Hub Rulings for Link 14 Headless Presentation (Extending `2026-12-04-05`)

- **Approved Hub Ruling L14-R1 (`SkeletalMeshComponent.GetBoneLocation` with unpopulated pose):**
  When `HeadlessPresentation` is enabled, `SkeletalMesh` is non-`None`, and no skeletal pose is populated (`SpaceBases`
  is empty and `ParentAnimComponent` is `None` or also has empty `SpaceBases`), allow `GetBoneLocation` to return the
  zero vector `(0, 0, 0)` as a **headless host result** (noting that native's empty-`SpaceBases` identity fallback can
  still pass through `LocalToWorld` for `Space == 0`) and log one `harness input:` line instead of returning
  `LayerAbsent`. When `HeadlessPresentation` is off (or whenever a populated pose is present until the bone-transform
  layer is wired), refuse write-free with typed `LayerAbsent` (layer: skeletal pose evaluation). When `BoneName == None`
  or `SkeletalMesh == None`, always return `(0, 0, 0)` with no stand-in and no mesh load.

- **Approved Hub Ruling L14-R2 (Extend `HeadlessPresentation` from `2026-12-04-05` to Link 14 VFX/Audio hooks):**
  Extend the existing Off-only `HeadlessPresentation` setting (default off; `ParityMode::Reference` unchanged) to cover
  six pure presentation/audio functions (five entries) in Link 14, logging one `harness input:` line per active
  presentation skip while keeping all reflected gameplay state strict:
  1. `ParticleSystemComponent.DeactivateSystem` (commits `bSuppressSpawning`, `bWasDeactivated`, clears
     `bCheckForKillWhileIdle`, and updates `LastRenderTime` to `WorldInfo.TimeSeconds`; skips emitter-instance teardown
     and Wwise stop-audio).
  2. `Emitter.SetTemplate` with non-`None` `ParticleSystemComponent` (commits `Emitter.bDestroyOnSystemFinish`,
     `ParticleSystemComponent.Template`, and conditionally `ParticleSystemComponent.TickGroup = TG_PostUpdateWork` when
     `Emitter.bPostUpdateTickGroup` is true; skips particle activation and render reattach). When
     `ParticleSystemComponent` is `None`, `Emitter.SetTemplate` still commits `Emitter.bDestroyOnSystemFinish` cleanly
     with no `HeadlessPresentation` stand-in required.
  3. `EmitterPool.SpawnEmitter` with non-`None` `EmitterTemplate` (returns `None` with zero writes; `EmitterTemplate ==
     None` stays an unconditional no-op).
  4. `WorldSoundManager.StaticPlayWorldAkEvent` with non-`None` `InSoundCue` (returns zeroed `AkPlayingInfo`;
     `InSoundCue == None` stays an unconditional no-op).
  5. `WillowEffectCoordinator.PushEffect` / `PopEffect` with non-`None`, non-proxy `Target` and non-`None`
     `TheDefinition`: `PushEffect` returns `0.0` when `EffectDuration` or `StartingPercent` is non-finite,
     `EffectDuration <= 0.0`, or `StartingPercent >= 1.0`, else `EffectDuration * (1.0 - StartingPercent)` without
     spawning managed VFX/audio/materials (and without requiring `Target` residency); `PopEffect` returns `false` with
     zero writes whenever `Processes` has no matching entry for `Target` (even with `HeadlessPresentation` off), refuses
     with `NotRead` when a matching entry lacks tracked slot metadata, or—when tracked slot metadata is present—returns
     `false` with zero writes if no active slot matches `TheDefinition` and `EffectOwner`, and sets the matching active
     slot's popping flag, logs one `harness input:` line, and returns `true` when an active slot matches. `None` target
     (or non-proxy target with `None` definition) stay unconditional no-ops.

  Without `HeadlessPresentation`, every active presentation branch above refuses write-free with typed `NotPorted`
  (preserving `Emitter.SetTemplate`'s `bDestroyOnSystemFinish` write when `ParticleSystemComponent` is `None`, the
  unconditional `None`-input no-ops, and `PopEffect`'s `false` return when `Processes` has no matching entry for
  `Target`).

---

## 6. Synthetic Test Plan (Clean-Room Implementation Lane)

All tests must use synthetic fixtures only (`AGENTS.md` rule 9), test `ParityMode::Reference` remains unbound, and
verify load-free/write-free preflight on every refusal:

1. **`Skill.GetSkillState` / `Skill.IsSkillForInstigator`:**
   - Returns stored `SkillState` byte; returns `true` when `SkillInstigator` matches argument (including both `None`),
     `false` when different; unloaded receiver -> `NotRead` with zero writes.
2. **`Object.NotEqual_InterfaceInterface`:**
   - Both `None` -> `false`; one `None` and one non-`None` -> `true` (Link 14 `ResetFocusCam` shape); two non-`None`
     interface values referencing distinct objects -> `true`; two non-`None` interface values referencing the **same**
     object -> write-free `NotPorted` (since `Value::Interface` does not yet carry interface identity).
3. **`WillowPlayerController.GetInjuredDefinition`:**
   - `PlayerClass == None` -> `None`.
   - `PlayerClass` set, `UseInjuredDefinitionOverride == 0` -> returns `PlayerClass.CharacterInjuredDefinition`.
   - `UseInjuredDefinitionOverride > 0` with `CharacterInjuredDefinitionOverride` populated -> returns override.
   - `UseInjuredDefinitionOverride > 0` with `CharacterInjuredDefinitionOverride == None` and empty
     `InjuredDefOverridePath` -> falls back to `CharacterInjuredDefinition`.
   - `UseInjuredDefinitionOverride > 0` with `CharacterInjuredDefinitionOverride == None` and non-empty
     `InjuredDefOverridePath` -> refuses with `NotRead` (no load, no writes).
   - Driven vehicle pawn unwraps `Vehicle.Driver` before checking `UseInjuredDefinitionOverride`.
4. **`WillowHUD.GetHUDMovie` / `WillowHUD.StartFade`:**
   - `GetHUDMovie` returns `None` or resident movie object.
   - `StartFade(1.0, 0.5)` with previous `ScreenFadeOpacity = 0.25` and `WorldInfo.TimeSeconds = 42.0` writes
     `ScreenFadeStartOpacity = 0.25`, `ScreenFadeOpacity = 1.0`, `ScreenFadeDuration = 0.5`,
     `ScreenFadeStartTime = 42.0`, and zeroed `ScreenFadeColor`; explicit `InColor` writes exact color; missing
     `WorldInfo` -> `LayerAbsent` leaving all five fields untouched; late destination-write preflight failure on
     `ScreenFadeColor` (e.g., malformed/mismatched `ScreenFadeColor` declaration) fails write-free leaving
     `ScreenFadeStartOpacity`, `ScreenFadeOpacity`, `ScreenFadeDuration`, and `ScreenFadeStartTime` unchanged.
5. **`Pawn.SetAnchor`:**
   - Setting `NewAnchor` on an AI pawn (`bIsHumanPlayer = false`) updates `Anchor`, `LastAnchor`, `LastValidAnchorTime`,
     and writes `NewAnchor.AnchoredPawn = Pawn`.
   - Setting `NewAnchor` on a human player pawn (`bIsHumanPlayer = true`, directly on `Controller` or via
     `DrivenVehicle.Controller`) updates `Anchor`, `LastAnchor`, `LastValidAnchorTime`, and leaves
     `NewAnchor.AnchoredPawn` untouched — and **succeeds with an unloaded `NavigationPoint` handle** as `NewAnchor`
     without loading it (validating only its class on the handle).
   - Changing away from an old anchor whose `AnchoredPawn == Pawn` clears `OldAnchor.AnchoredPawn` and writes
     `OldAnchor.LastAnchoredPawnTime = TimeSeconds`; passing `None` detaches cleanly without touching `LastAnchor`.
   - Unloaded old anchor -> `NotRead` before any write; unloaded `NewAnchor` on an AI / non-human pawn -> `NotRead`
     before any write; late destination-write preflight failure on `NewAnchor.AnchoredPawn` -> error before any write
     (verifying `OldAnchor` and `Pawn` fields remain completely untouched).
6. **`WillowGlobals.GetVehicleLifetimeManager` / `VehicleLifetimeManager.NotifySetCinematicMode`:**
   - Returns existing `TheVehicleLifetimeManager` without spawning.
   - When `None` in `NM_Standalone`, spawns `VehicleLifetimeManager`, writes `Initialized = true`, `bNetDirty = true`,
     and caches it in `TheVehicleLifetimeManager`.
   - When `None` in `NM_Client` (including when the actor spawning service is **absent**), returns `None` without
     spawning or returning `LayerAbsent`; when `spawn` returns no actor (`None`), returns `None` leaving
     `TheVehicleLifetimeManager` unset; when `spawn` fails after publishing a cold class default or mutating state,
     preserves `after_partial_writes`.
   - `NotifySetCinematicMode` on empty `AllVehicles` is a clean no-op; on a vehicle whose `bHidden` already matches,
     no-op; on a vehicle with **empty `Components`** whose `bHidden` differs, succeeds even with `HeadlessPresentation`
     off, writing **both** `bHidden` and `bNetDirty = true` with zero `harness input:` log lines; on a vehicle with
     non-empty `Components` whose `bHidden` differs, refuses write-free with `NotPorted` without `HeadlessPresentation`
     and commits `bHidden` and `bNetDirty = true` + logs under `HeadlessPresentation`.
   - **Multi-vehicle refusal atomicity:** with two vehicles in `AllVehicles` where vehicle 0 has empty `Components` and
     needs a change, and vehicle 1 refuses (non-empty `Components` with `HeadlessPresentation` off, or unloaded vehicle
     1), asserts the exact refusal (`NotPorted` / `NotRead`) and verifies vehicle 0's `bHidden` and `bNetDirty` remain
     unchanged.
7. **`WorldInfo.GetStreamingPersistentMapName`:**
   - Returns outermost name of `CommittedPersistentLevel` when set; scans `StreamingLevels` for
     `Engine.LevelStreamingPersistent` and returns its `LoadedLevel`'s outermost name (or refuses with `NotRead` if
     `LoadedLevel` is `None`/unloaded); falls back to world persistent map name when neither is set.
8. **`Actor.Trace` on `WillowPlayerPawn`:**
   - Synthetic `WillowPlayerPawn` with empty collision model and `bTraceActors = false` passes `T3` and returns a clean
     miss (`None`, zero `HitLocation`, zero `HitNormal`); unloaded receiver still refuses with `T1` (`NotRead`).
9. **`SkeletalMeshComponent.GetBoneLocation`:**
   - `BoneName == None` or `SkeletalMesh == None` -> `(0, 0, 0)` without loading `SkeletalMesh`.
   - Non-`None` `SkeletalMesh` (including unloaded handle) with empty `SpaceBases` and no parent pose -> `LayerAbsent`
     with `HeadlessPresentation` off; `(0, 0, 0)` + `harness input:` log line under approved ruling L14-R1.
   - Populated pose (non-empty `SpaceBases`, or `ParentAnimComponent` with non-empty `SpaceBases`) -> `LayerAbsent`
     write-free; unloaded `ParentAnimComponent` -> `NotRead` write-free.
10. **`PrimitiveComponent.SetRBCollidesWithChannel`:**
    - Sets and clears individual channel flags in `RBCollideWithChannels` without disturbing neighboring channel bits;
      out-of-range channel or missing declaration -> `VmError::Script`.
    - Live rigid body present (`PhysicsAssetInstance` non-`None` on `SkeletalMeshComponent`, or `BodyInstance`
      non-`None` on another `PrimitiveComponent`) -> refuses with exact `LayerAbsent` (`"a physics layer (rigid
      bodies)"`) and asserts zero writes to `RBCollideWithChannels`.
11. **`MaterialInterface.GetMaterial`:**
    - `Material` returns self; `MaterialInstanceConstant` chain follows `Parent` to base `Material`; missing `Parent`
      or cycle returns `Engine.DefaultMaterial` without mutating `ReentrantFlag` on the heap.
12. **Presentation natives (`DeactivateSystem`, `Emitter.SetTemplate`, `EmitterPool.SpawnEmitter`,
    `StaticPlayWorldAkEvent`, `PushEffect`, `PopEffect`):**
    - Exact no-op paths (`None` template/sound/target/definition, empty `Processes` for `PopEffect` even with
      `HeadlessPresentation` off) succeed with zero stand-ins; `Emitter.SetTemplate` with `ParticleSystemComponent ==
      None` commits `bDestroyOnSystemFinish` cleanly even with `HeadlessPresentation` off.
    - Active paths refuse with `NotPorted` and zero writes when `HeadlessPresentation` is off; succeed with expected
      state updates (including `Emitter.SetTemplate`'s conditional `TickGroup = TG_PostUpdateWork` when
      `bPostUpdateTickGroup` is true), return values (`PushEffect` with unloaded non-proxy `Target` succeeds and clamps
      negative `EffectDuration` + `StartingPercent > 1.0` to `0.0`, and otherwise returns `EffectDuration * (1.0 -
      StartingPercent)`), and `harness input:` log lines when `HeadlessPresentation` is enabled.
    - Proxy `Target` on `PushEffect`/`PopEffect` (both with non-`None` `TheDefinition` and with `TheDefinition == None`)
      -> `NotRead` write-free; `PopEffect` on a matching `Processes` entry with untracked slot metadata -> `NotRead`
      write-free; `PopEffect` with tracked slot metadata -> sets the matching active slot's popping flag, logs one
      `harness input:` line, and returns `true` on a match, or returns `false` with zero writes and zero `harness input:`
      logs when no slot matches `TheDefinition` and `EffectOwner`; late destination-write preflight failure on
      `DeactivateSystem` (`LastRenderTime`) or `Emitter.SetTemplate` (`TickGroup`) -> fails write-free leaving earlier
      fields untouched.
13. **`Actor.SetLocation` (approved L14-R3 Option A, aligned with `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section 3.2 / decision `2026-12-04-09`):**
    - Static or immovable actor after `BegunPlay` returns `false` with zero writes and zero `harness input:` logs both
      with `HeadlessNoGeometryTeleport` off and with `HeadlessNoGeometryTeleport` enabled.
    - Outside the headless no-geometry teleport exception (when `HeadlessNoGeometryTeleport` is off, or when level
      geometry is held with `holds_no_geometry() == false`), matching the approved `2026-12-04-09` contract:
      - non-colliding moves refuse write-free with typed `NotRead` for unread `SetZone` (zero writes to `Location` and
        `bJustTeleported`, zero `harness input:` logs);
      - world-only actors (`!bCollideActors`) that pass `FindSpot` under level geometry refuse write-free with
        `SetZone`-only `NotRead` (zero writes to `Location` and `bJustTeleported`);
      - colliding moves refuse write-free across all geometry/collision boundaries: `false` with zero writes when
        geometry-bearing `FindSpot` reports a blocked spot, write-free `CheckEncroachment` `NotRead` when
        `bCollideActors && !bNoEncroachCheck` hits an encroaching attach/overlap boundary, and write-free `NotRead` for
        `FindTouchingActors`/`SetZone` otherwise.
    - When `HeadlessNoGeometryTeleport` is enabled and no level geometry is held (`collision_model` is `None` or
      `Some(NoLevel)` with `holds_no_geometry() == true`), with `Base == None`, `Attached` empty, and `Touching` empty:
      preflights both writes via `Heap::check_write_in` before logging or mutating either field, commits
      `bJustTeleported = true` and `Location = NewLocation`, logs one `harness input:` line (noting no level geometry
      and skipped collision / `FindTouchingActors` / `SetZone`), and returns `true`.
    - **Write-free boundary refusals under `HeadlessNoGeometryTeleport`:** non-`None` `Base`, non-empty `Attached`, **or
      non-empty `Touching`** each refuse with exact `NotRead`, zero writes to `Location` and `bJustTeleported`, and zero
      `harness input:` logs.

---

## 7. Real-Game `bl-sdk` Verification Plan (Not Yet Run)

Because no real-game session was run for this note, every rule above remains `UNVERIFIED`. In a future authorized
Sanctuary session (with save backup and restore per `AGENTS.md`):

1. Down Maya in Sanctuary (or Southern Shelf) and let the FFYL bleed-out timer expire completely without getting a kill,
   observing the full `bleed_out_respawn` sequence through New-U respawn and respawn-fee deduction.
2. Hook `WillowPlayerPawn.StartInjuredDeathSequence`, `InjuredDeadInitRagdoll`, `ResurrectAtLocation`,
   `NotifyTeleported`, and `ShowRespawnDialog`:
   - Confirm `WillowPlayerController.GetInjuredDefinition()` returns `PlayerClass.CharacterInjuredDefinition` for Maya
     when `UseInjuredDefinitionOverride == 0`.
   - Confirm `WillowHUD.StartFade` updates `ScreenFadeStartOpacity`, `ScreenFadeOpacity`, `ScreenFadeDuration`,
     `ScreenFadeStartTime`, and `ScreenFadeColor`.
   - Confirm `Pawn.SetAnchor` updates `Anchor`, `LastAnchor`, and `LastValidAnchorTime` on Maya while leaving the New-U
     `NavigationPoint.AnchoredPawn` unset because `Controller.bIsHumanPlayer == true`.
   - Confirm `WillowGlobals.GetVehicleLifetimeManager()` returns a live `VehicleLifetimeManager` with `Initialized ==
     true` and empty `AllVehicles` in Sanctuary.
   - Confirm `WorldInfo.GetStreamingPersistentMapName()` returns the persistent Sanctuary map name so
     `InColiseumGameplayMap()` evaluates to `false`.
   - Confirm `Skill.GetSkillState()` and `Skill.IsSkillForInstigator(WPC)` match `Skill.SkillState` and
     `Skill.SkillInstigator` while Phaselock is active during bleed-out.
   - Confirm `WillowEffectCoordinator.PushEffect` returns remaining effect duration and `PopEffect` returns `true` for
     active coordinated effects (`DigistructCoordinatedEffect`) and `false` once absent.
