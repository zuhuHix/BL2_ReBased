## 2026-12-05: Record Link 14 bleed-out and respawn natives

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-L14-BLEED-OUT-RESPAWN, analyst only. Docs only: no code, no
dependency, and no bounds check changed.

- **Why:** Slice link 14 (`bleed_out_respawn`, `bleed:50`) is the final link of the 14-link vertical slice. After
  `#827` (`NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`) and sibling analyst PRs `#851` and `#879`, the full UnrealScript
  bleed-out -> death animation -> ragdoll -> death camera -> New-U respawn -> respawn dialog call chain still reached
  19 unread, partial, or unported native functions (`Skill.GetSkillState`, `Skill.IsSkillForInstigator`,
  `Object.NotEqual_InterfaceInterface`, `WillowPlayerController.GetInjuredDefinition`, `WillowHUD.GetHUDMovie`,
  `WillowHUD.StartFade`, `Pawn.SetAnchor`, `WillowGlobals.GetVehicleLifetimeManager`,
  `VehicleLifetimeManager.NotifySetCinematicMode`, `WorldInfo.GetStreamingPersistentMapName`,
  `SkeletalMeshComponent.GetBoneLocation`, `PrimitiveComponent.SetRBCollidesWithChannel`,
  `MaterialInterface.GetMaterial`, `ParticleSystemComponent.DeactivateSystem`, `Emitter.SetTemplate`,
  `EmitterPool.SpawnEmitter`, `WorldSoundManager.StaticPlayWorldAkEvent`, `WillowEffectCoordinator.PushEffect` /
  `PopEffect`), plus `Actor.Trace`'s `T3` refusal on `WillowPlayerPawn` and `Actor.SetLocation`'s collision refusal in
  `ResurrectAtLocation`.
- **What:**
  - new clean-room behavior note `docs/verification/NATIVE_L14_BLEED_OUT_RESPAWN.md`;
  - concise entries in `docs/verification/NATIVE_INDEX.md` and a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local `research/script_disasm.py` traces of `Core.upk`, `Engine.upk`, `GearboxFramework.upk`, and
  `WillowGame.upk`, `tools/ghidra/class_layout.py` reflected property layouts, and read-only Ghidra 12.1.4 readings
  under `tools/ue_lock.ps1`. Raw output stays under ignored `local/analysis/l14_respawn/`.
- **Findings (all UNVERIFIED in the running game):**
  - **Pure bookkeeping (no stand-in required for 9 of 10; `NotifySetCinematicMode` needs `HeadlessPresentation` only on
    changing vehicles with non-empty `Components`):** `Skill.GetSkillState` returns `SkillState`;
    `Skill.IsSkillForInstigator` compares `SkillInstigator` by reference; `Object.NotEqual_InterfaceInterface` compares
    object and null-normalized interface pointers (in `Off`, `None`-vs-`None`, `None`-vs-object, and distinct-object
    comparisons are representable on `Value::Interface(Option<ObjRef>)`, while same-object non-`None` pairs refuse
    write-free with `NotPorted` until `Value::Interface` carries interface identity);
    `WillowPlayerController.GetInjuredDefinition` resolves `PlayerClass.CharacterInjuredDefinition` (or
    `CharacterInjuredDefinitionOverride` / lazy `InjuredDefOverridePath` load when `UseInjuredDefinitionOverride > 0`,
    `UNVERIFIED (fitted)`); `WillowHUD.GetHUDMovie` returns `HUDMovie`; `WillowHUD.StartFade` is pure reflected state
    bookkeeping (`ScreenFadeStartOpacity`, `ScreenFadeOpacity`, `ScreenFadeDuration`, `ScreenFadeStartTime`,
    `ScreenFadeColor`); `Pawn.SetAnchor` is completed with exact reflected fields (`Anchor`, `LastAnchor`,
    `LastValidAnchorTime`, `Controller` / `DrivenVehicle.Controller`, `bIsHumanPlayer`, `NavigationPoint.AnchoredPawn`
    / `LastAnchoredPawnTime`); `WillowGlobals.GetVehicleLifetimeManager` lazily spawns and initializes
    `VehicleLifetimeManager` (`Initialized`, `bNetDirty`) when `NetMode != NM_Client`;
    `VehicleLifetimeManager.NotifySetCinematicMode` updates `bHidden` and `bNetDirty` via `SetHidden` for entries in
    `AllVehicles` (no-op when empty; requires `HeadlessPresentation` only when a changing vehicle has non-empty
    `Components`, matching `NATIVE_L14_BLEED_OUT_RESPAWN.md` section 2.9); `WorldInfo.GetStreamingPersistentMapName`
    resolves `CommittedPersistentLevel`, else the first `Engine.LevelStreamingPersistent` entry's `LoadedLevel`, else
    the world's `PersistentLevel`, returning its outermost package name.
  - **Physics, skeleton, and trace:** `WillowPlayerPawn`'s `Actor.Trace` source virtual is the same shared return-null
    stub as `WillowAIPawn` (with no native subclasses), so `WillowPlayerPawn` traces as itself (`T3` analysis closed;
    runtime refusal remains on `origin/main` awaiting implementation); `SkeletalMeshComponent.GetBoneLocation` returns
    `(0, 0, 0)` on `None` bone/mesh or unknown bone, falls back to the identity component-space matrix on empty
    `SpaceBases` (which still passes through `LocalToWorld` for `Space == 0`), and transforms component- or world-space
    bone translations otherwise; `PrimitiveComponent.SetRBCollidesWithChannel` toggles the channel flag in
    `RBCollideWithChannels` and calls the rigid-body filter sync virtual (no-op without a live physics body; in
    `ParityMode::Off`, refuses write-free with host `LayerAbsent` when a live rigid body is present).
  - **Presentation, audio, particles, and coordinated effects:** `MaterialInterface.GetMaterial` walks
    `MaterialInstance.Parent` with `ReentrantFlag` cycle protection to `Engine.Material` or `Engine.DefaultMaterial`;
    `ParticleSystemComponent.DeactivateSystem` sets `bSuppressSpawning`, `bWasDeactivated`, clears
    `bCheckForKillWhileIdle`, updates `LastRenderTime` (`UNVERIFIED (fitted)`), and tears down live emitter instances
    and particle audio; `Emitter.SetTemplate` delegates to `ParticleSystemComponent.SetTemplate` (and post-update tick
    group when `bPostUpdateTickGroup` is set) and writes `bDestroyOnSystemFinish`; `EmitterPool.SpawnEmitter` returns
    `None` on `None` template and otherwise activates a pooled component; `WorldSoundManager.StaticPlayWorldAkEvent`
    returns zeroed `AkPlayingInfo` on `None` cue and otherwise forwards to `Actor.PlayAkEvent`'s Wwise path;
    `WillowEffectCoordinator.PushEffect` / `PopEffect` manage the `Processes` coordinated VFX/material/audio stack
    (`PushEffect` returning remaining `EffectDuration * (1 - StartingPercent)`; `PopEffect` marking the matching slot
    for teardown and returning `true` if found).
  - **Already-bound runtime stop identified:** `ResurrectAtLocation` calls `Actor.SetLocation(SpawnLoc)` before falling
    back to `NoFailSetPawnLocation`, and `bleed_natives.rs` currently refuses `Actor.SetLocation` on colliding actors
    even when `HeadlessNoGeometryTeleport` is enabled and no collision geometry is held.
- **Hub rulings (approved 2026-12-05, extending `2026-12-04-05`; Off only, `Reference` unchanged, UNVERIFIED):**
  - **L14-R1 (approved):** under `HeadlessPresentation`, allow `SkeletalMeshComponent.GetBoneLocation` with non-`None`
    `SkeletalMesh` and an unpopulated pose (`SpaceBases` empty and no populated parent pose) to return `(0, 0, 0)` as a
    headless host result with a `harness input:` log line (`LayerAbsent` when off or on a populated pose until the
    bone-transform layer is wired).
  - **L14-R2 (approved):** extend `HeadlessPresentation` (`2026-12-04-05`) to `ParticleSystemComponent.DeactivateSystem`,
    `Emitter.SetTemplate` (non-`None` component, including its conditional `TickGroup = TG_PostUpdateWork` write when
    `bPostUpdateTickGroup` is true; the `None`-component path still writes `bDestroyOnSystemFinish` cleanly without a
    stand-in), `EmitterPool.SpawnEmitter` (non-`None` template), `WorldSoundManager.StaticPlayWorldAkEvent` (non-`None`
    cue), and `WillowEffectCoordinator.PushEffect` / `PopEffect` (non-`None`, non-proxy target and non-`None`
    definition; `PushEffect` clamps non-finite inputs, `EffectDuration <= 0.0`, or `StartingPercent >= 1.0` to `0.0`
    and otherwise returns `EffectDuration * (1.0 - StartingPercent)` without requiring `Target` residency; `PopEffect`
    keeps its unconditional `false` return when `Processes` has no matching entry for `Target` even with
    `HeadlessPresentation` off), preserving all reflected property writes and returning `NotPorted` before any write on
    active presentation branches when off.
  - **L14-R3 (approved, Option A, aligned with `2026-12-04-09` / `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section
    3.2):** allow `Actor.SetLocation` under `HeadlessNoGeometryTeleport` (`2026-12-04-05`) only when no collision
    geometry is held (`collision_model` is `None` or `Some(NoLevel)` with `holds_no_geometry() == true`) and
    `Base == None`, `Attached` is empty, **and `Touching` is empty**, preflighting both `bJustTeleported` and
    `Location` via `Heap::check_write_in` before committing and logging one `harness input:` line (noting no level
    geometry and skipped collision / `FindTouchingActors` / `SetZone`). Preserve the static/immovable actor guard, the
    write-free `Base`/`Attached`/`Touching` `NotRead` refusals, and (outside the headless no-geometry teleport
    exception — when the setting is off or collision geometry is held) the exact `2026-12-04-09` write-free refusals
    including `NotRead` for unread `SetZone` on non-colliding moves.
