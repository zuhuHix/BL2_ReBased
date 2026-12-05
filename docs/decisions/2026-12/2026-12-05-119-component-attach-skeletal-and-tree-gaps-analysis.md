## 2026-12-05: Component attach, skeletal, particle, and tree lookup native gaps analysis

AI-assisted (Antigravity). Clean-room native analysis (decision `2026-12-05-119`, lane
`ANALYST-COMPONENT-ATTACH-SKELETAL-AND-TREE-GAPS`, Batch 2 of 2) documenting the 44 listed literal `NotYet::not_read`
sites across 10 simulation-engine files (`ow-inventory` attach/particle/pickup/effect modules and `ow-world`
bone-transform, collision-setters, component-setters, and tree-lookup modules) on `origin/main` (`46d458852`) (analysis
complete; runtime refusals remain on `main` awaiting Off implementer lanes), documented in
[NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md](../../verification/NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md).

### Summary of findings (all UNVERIFIED in the running game)

1. **`SkeletalMeshComponent.HideBoneByName` and `Actor.AttachComponent` (`attach_mesh.rs:140, 176`):**
   - `HideBoneByName(BoneName, PhysBodyOption)` resolves `MatchRefBone(BoneName)` (no-op on `None`/miss), resizes
     reflected `BoneVisibilityStates` to `RefSkeleton.len()` filled with `1` (`BVS_Visible`), zeroes `SpaceBases[idx]`
     scale if present, marks `BoneVisibilityStates[idx] = 2` (`BVS_ExplicitlyHidden`), rebuilds child visibility
     (`0` `BVS_HiddenByParent` when `parentIndex != 0 && BoneVisibilityStates[parentIndex] != 1`, else `1`), and only
     when `PhysBodyOption != 0 && PhysicsAssetInstance != None` calls `TermBodiesBelow` (`1`) or disables bodies (`2`)
     (`LayerAbsent("physics layer (rigid bodies)")`).
   - `Actor.AttachComponent` on an already-attached component (`bAttached`) runs `ConditionalDetach()` first (detaching
     from prior `Owner.Components` / nested `SkeletalMeshComponent.Attachments` or detaching ownerless `Scene` and
     clearing `Scene`/`Owner`), then proceeds with the attach.
2. **Deferred reattach and deferred transform updates (`component_setters.rs:163, 176, 271`, `particle_activation.rs:362, 365, 509, 513, 523, 525, 621`, `pickup_rb.rs:245, 252`):**
   - Both `BeginDeferredReattach` (`REATTACH_OWNER`) and `BeginDeferredUpdateTransform` (`C2`) call
     `Owner.ForceUpdateComponents(false)` when `(Owner.bStatic || Owner.bTickIsDisabled) && !Owner.bDeleteMe && !Owner.IsPendingKill() && !Owner.IsTemplate()`,
     running `ConditionalUpdateComponent` across `Owner.Components` (clearing `bNeedsReattach` / `bNeedsUpdateTransform`
     and refreshing render/physics proxies).
   - Ownerless `BeginDeferredReattach` (`REATTACH_SCENE`, `Scene != 0`) performs a scoped render/scene proxy detach and
     immediate reattach with zero reflected gameplay writes; ownerless `BeginDeferredUpdateTransform` (`D`, `bAttached`)
     calls `ConditionalUpdateTransform()` (pure bounds/render-proxy transform refresh clearing `bNeedsUpdateTransform`).
     Both are pure scene/render layer boundaries (`LayerAbsent` or `HeadlessPresentation`).
3. **`ParticleSystemComponent` branches (`particle_activation.rs:423, 450, 703, 756`):**
   - `LOOPING_UNREAD`: `StopAudio` checks `SourceComponent != None && AkPlayingId != 0 && SourceComponent.IsPlaying(AkPlayingId)`,
     so `AkPlayingId == 0` with non-null `SourceComponent` is immediately `false` (not playing).
   - `PHYSX`: `GetPhysxParticleSystem()` hardware-tier template swap is already read (`NATIVE_PARTICLE_ACTIVATION.md`);
     reclassify to `LayerAbsent("PhysX / rendering config")` or a `ParticleEngineFlags` tier field.
   - `SetTemplate(None)` runs reset/stop-audio (when not a template object), writes `Template = None`, clears
     `bAcceptsLights = false`, zeroes `WarmupTime = 0.0`, and returns without activate/initialize/reattach.
   - `ActivateSystem` with `Template == None` skips `EmitterDelay`/`AudioEventDelay`/`StopAudio`, clears deactivation
     flags, sets `bIsActive = true` and `bHasBeenActivated = true`, runs `InitializeSystem` (no-op) and owner/LOD/warmup
     steps, clears `AccumTickTime = 0.0`, and updates `LastRenderTime`.
4. **`WillowPickup` particles and RB physics (`pickup_particles.rs:252, 315`, `pickup_rb.rs:258`):**
   - `SpawnPickupParticles` with `PickupParticles == None` (`PARTICLES_REMOVAL`) calls `DestroyPickupParticles()`
     (`DetachComponent(PickupParticleComponent)` + clears `PickupParticleComponent = None`) and returns.
   - `RARITY_Rainbow` (`A`) lazy-loads `GD_AnemonePackageDef.ItemSetDef_Anemone` (`DownloadableItemSetDefinition`) and
     uses its `RainbowRarityLocatorStickOverride` (`ParticleSystem`) when non-null, falling back to `PickupParticles`.
   - `InitializePickupForRBPhysics` on `NO_ASSET` calls `InitializeRBPhysics()` (`Actor.InitRBPhys()`, pure PhysX
     at-rest no-op under `#574` / decision `2026-12-04-32` R3) and continues the remaining non-physics pickup writes.
5. **`ForceSkelUpdate`, `SetActorCollision`, and `FindAnimNode` / `FindSkelControl` (`bone_transform.rs:67`, `collision_setters.rs:152`, `tree_lookup.rs:153, 158, 180, 190`):**
   - `ForceSkelUpdate` (when `bAttached`) temporarily stamps `LastRenderTime = WorldInfo.TimeSeconds`, runs
     `TickAnimNodes(0.0)` and `TickMorphTargets(0.0)` when visible/animated, calls `UpdateLOD()`, `UpdateSkelPose(0.0, true)`,
     and `ConditionalUpdateTransform()`, clears any deferred-skel-update queue entry, and restores `LastRenderTime`.
   - `PrimitiveComponent.SetActorCollision` (`OWNER_STEP`) calls `Owner.FindTouchingActors()` (`LayerAbsent("spatial collision")`).
   - `FindAnimNode` (`GATHER`) falls back to `Animations.GetNodes(Nodes)` (depth-first pre-order, cycle-guarded walk over
     `Children[*].Anim`); neither `FindAnimNode` nor `FindSkelControl` (`FOREIGN`) checks `Outer` or copy membership.
6. **17 load-free residency / harness guards (including `FlagExpressionEvaluator` at `particle_effect.rs:222`):**
   - Observed zero `LoadObject` calls in native across `SetOwnerNoSee`, `BeginDeferredReattach`, `SetTemplate`,
     `ActivateSystem`, `SetColorParameter`, `SpawnPickupParticles` (outside `RARITY_Rainbow`), `InitializePickupForRBPhysics`,
     `ForceSkelUpdate`, `UpdateAnimations`, `EffectCollectionDefinition.GetParticleEffect`, and
     `FlagExpressionEvaluator.Evaluate`; reclassify these 17 listed guards from `NotRead` to `LayerAbsent("ow-defs")` /
     harness setup.

### Verification

- Docs-only change; no Rust or C++ code changed, no `ROADMAP.md`, `THIRD_PARTY.md`, or `LICENSE` edits.
- All findings are `UNVERIFIED` in the running game (no live bl-sdk session granted); confirmation plan is recorded in
  `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` section 8.
- Clean-room gates (`decisions_index.py --check`, `leak_gate.py`, `git diff --check`, LF/BOM/prose hygiene, and
  `NATIVE_INDEX.md` 7-pipe check) checked on `HEAD`. Visual and real-game parity: not run.
