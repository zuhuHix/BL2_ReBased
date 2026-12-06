## 2026-12-05: Component attach, skeletal, particle, and tree lookup native gaps analysis

AI-assisted (Antigravity). Clean-room native analysis (decision `2026-12-05-119`, lane
`ANALYST-COMPONENT-ATTACH-SKELETAL-AND-TREE-GAPS`, Batch 2 of 2) documenting the 44 listed literal `NotYet::not_read`
sites across 10 simulation-engine files (`ow-inventory` attach/particle/pickup/effect modules and `ow-world`
bone-transform, collision-setters, component-setters, and tree-lookup modules) on `origin/main` (`46d458852`) (analysis
complete; runtime refusals remain on `main` awaiting Off implementer lanes), documented in
[NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md](../../verification/NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md).

### Summary of findings (all UNVERIFIED in the running game)

1. **`SkeletalMeshComponent.HideBoneByName` and `Actor.AttachComponent` (`attach_mesh.rs:140, 176`):**
   - `HideBoneByName` resolves `BoneName` via `MatchRefBone` (no-op on `None` or miss), resizes reflected
     `BoneVisibilityStates` to `RefSkeleton`'s length filled with `1` (`BVS_Visible`), zeroes the matching `SpaceBases`
     scale vector if present, marks the bone `2` (`BVS_ExplicitlyHidden`), rebuilds descendant visibility (`0`
     `BVS_HiddenByParent` whenever a bone's parent index is non-zero and that parent's state is not `1`, else `1`), and
     touches PhysX only when `PhysBodyOption` is non-zero and `PhysicsAssetInstance` is present (`1` terminates bodies
     below; `2` disables rigid-body collision below; `LayerAbsent("physics layer (rigid bodies)")`).
   - `Actor.AttachComponent` on an already-attached component (`bAttached` set) detaches first: removes all occurrences
     from the prior owner's `Components`, handles nested `SkeletalMeshComponent.Attachments` detach and
     `ParentAnimComponent` cleanup per `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.5 (or refuses nested skeletal
     detach write-free with `LayerAbsent("scene detach")`), clears `bAttached`, prior `Owner`, and `Scene`, then
     proceeds with the attach.
2. **Immediate component/activation updates vs deferred reattach and deferred transform updates (`component_setters.rs:163, 176, 271`, `particle_activation.rs:362, 365, 509, 513, 523, 525, 621`, `pickup_rb.rs:245, 252`):**
   - Immediate `conditional_update` reattach stops (`particle_activation.rs:362, 365`) run whenever an attached
     component has `bNeedsReattach` set, regardless of owner tick flags (both current callers pass an existing `Owner`,
     so `L365` is unreachable through them); separately, `particle_activation.rs:621` is `ActivateSystem`'s later
     ownerless transform update (reached only when attached and previously deactivated, distinct from
     `BeginDeferredUpdateTransform` at `L525`).
   - Strictly on the deferred paths (`component_setters.rs:163`, `particle_activation.rs:509, 523`, `pickup_rb.rs:245`),
     both `BeginDeferredReattach` (`REATTACH_OWNER`) and `BeginDeferredUpdateTransform` (`C2`) invoke
     `Owner.ForceUpdateComponents(false)` whenever `Owner` is static (`bStatic`) or has ticking disabled
     (`bTickIsDisabled`) while remaining live and non-template (neither marked `bDeleteMe`, pending kill, nor a template
     object), walking `Owner.Components` to clear `bNeedsReattach` and `bNeedsUpdateTransform` and refresh proxies.
   - Ownerless deferred reattach (`REATTACH_SCENE` with non-zero `Scene`, `component_setters.rs:176`,
     `particle_activation.rs:513`, `pickup_rb.rs:252`) performs a scoped proxy detach and immediate reattach with zero
     gameplay writes; ownerless attached `BeginDeferredUpdateTransform` (`D`, `component_setters.rs:271`,
     `particle_activation.rs:525`) refreshes bounds/transforms and clears `bNeedsUpdateTransform`. Both are pure
     scene/render layer boundaries (`LayerAbsent` or `HeadlessPresentation`).
3. **`ParticleSystemComponent` branches (`particle_activation.rs:423, 450, 703, 756`):**
   - `LOOPING_UNREAD`: `StopAudio` requires a non-null `SourceComponent`, a non-zero `AkPlayingId`, and an active
     playback confirmation from `SourceComponent.IsPlaying`, so a zero `AkPlayingId` is immediately treated as not
     playing.
   - `PHYSX`: `GetPhysxParticleSystem` hardware-tier template swap is already read (`NATIVE_PARTICLE_ACTIVATION.md`);
     reclassify to `LayerAbsent("PhysX / rendering config")` or an optional `ParticleEngineFlags` tier setting.
   - `SetTemplate(None)` runs reset and stop-audio when the receiver is not a template object, clears `Template` to
     `None`, clears `bAcceptsLights`, zeroes `WarmupTime` to `0.0`, and returns without activating, initializing, or
     reattaching.
   - `ActivateSystem` with null `Template` skips template-dependent delay and stop-audio work (`EmitterDelay`,
     `AudioEventDelay`, `StopAudio`), clears deactivation/completion/suppression flags, sets `bIsActive` and
     `bHasBeenActivated`, runs null-template initialization plus owner/LOD/warmup steps, zeroes `AccumTickTime` to
     `0.0`, and stamps `LastRenderTime` with `WorldInfo.TimeSeconds`.
4. **`WillowPickup` particles and RB physics (`pickup_particles.rs:252, 315`, `pickup_rb.rs:258`):**
   - `SpawnPickupParticles` with null `PickupParticles` (`PARTICLES_REMOVAL`) calls `DestroyPickupParticles` (detaching
     `PickupParticleComponent` and clearing it to `None`) and returns.
   - `RARITY_Rainbow` (`A`) lazily loads `GD_AnemonePackageDef.ItemSetDef_Anemone` (`DownloadableItemSetDefinition`) and
     uses its `RainbowRarityLocatorStickOverride` (`ParticleSystem`) when non-null, falling back to `PickupParticles`.
   - `InitializePickupForRBPhysics` on `NO_ASSET` calls `InitializeRBPhysics` (`Actor.InitRBPhys`, native analysis in
     `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.8 and decision `2026-12-04-32`, UNVERIFIED in game) and then
     runs the remaining non-physics pickup writes; default Off behavior stays `LayerAbsent("a physics layer (rigid bodies)")`,
     with the logged at-rest no-op exception strictly scoped to decision `2026-12-04-32` R3 (non-skeletal or
     no-`PhysicsAsset` `WillowItem` pickups on L5 when `#574`'s at-rest setting is enabled).
5. **`ForceSkelUpdate`, `SetActorCollision`, and `FindAnimNode` / `FindSkelControl` (`bone_transform.rs:67`, `collision_setters.rs:152`, `tree_lookup.rs:153, 158, 180, 190`):**
   - `ForceSkelUpdate` (when `bAttached` is set) temporarily stamps `LastRenderTime` with `WorldInfo.TimeSeconds`, runs
     zero-dt `TickAnimNodes` and `TickMorphTargets` when visible and animated, calls `UpdateLOD`, zero-dt
     `UpdateSkelPose` (ignoring child bones), and `ConditionalUpdateTransform`, clears any deferred-skel-update queue
     entry, and restores `LastRenderTime`.
   - `PrimitiveComponent.SetActorCollision` (`OWNER_STEP`) invokes `Owner.FindTouchingActors` (`LayerAbsent("spatial collision")`,
     matching `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section 3 and `NATIVE_LINK1_TAIL_SETTERS.md`).
   - `FindAnimNode` (`GATHER`) falls back to a depth-first pre-order, cycle-guarded walk (`GetNodes`) over `Children`'s
     `Anim` references; neither `FindAnimNode` nor `FindSkelControl` (`FOREIGN`) checks `Outer` or copy membership.
6. **17 load-free residency / harness guards (including `FlagExpressionEvaluator` at `particle_effect.rs:222`):**
   - Observed zero direct `LoadObject` calls in native across `SetOwnerNoSee`, `BeginDeferredReattach`, `SetTemplate`,
     `ActivateSystem`, `SetColorParameter`, `SpawnPickupParticles` (outside `RARITY_Rainbow`), `InitializePickupForRBPhysics`,
     `ForceSkelUpdate`, `UpdateAnimations`, `EffectCollectionDefinition.GetParticleEffect`, and
     `FlagExpressionEvaluator.Evaluate` (`FlagChain` / `FlagDefinition` / `TimeSeconds`, `NATIVE_FLAG_EXPRESSION_EVALUATE.md`).
   - Reclassify the 16 pure residency/harness guards from `NotRead` to `LayerAbsent("ow-defs")` / harness setup; for
     `particle_effect.rs:222`, require transitive residency and loaded-code preflight over reachable `FlagChain`
     definitions, nested `EvaluationExpression` evaluators, resolvers (including objects returned by context resolvers),
     `ObjectFunctionFlagValueResolver`'s `FunctionCall` class code, `TimeSeconds` operands, and context flag-provider
     objects, retaining the write-free refusal wherever load-freedom cannot be established.

### Verification

- Docs-only change; no Rust or C++ code changed, no `ROADMAP.md`, `THIRD_PARTY.md`, or `LICENSE` edits.
- All findings are `UNVERIFIED` in the running game (no live bl-sdk session granted); confirmation plan is recorded in
  `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` section 8.
- Clean-room gates (`decisions_index.py --check`, `leak_gate.py`, `git diff --check`, LF/BOM/prose hygiene, and
  `NATIVE_INDEX.md` 7-pipe check) checked on `HEAD`. Visual and real-game parity: not run.
