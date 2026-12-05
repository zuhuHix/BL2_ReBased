# Native component attach, deferred updates, particle activation, skeletal updates, and tree lookup gaps (`ow-inventory`, `ow-world`) (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-COMPONENT-ATTACH-SKELETAL-AND-TREE-GAPS` (decision `2026-12-05-119`).
Read from `Borderlands2.exe` with headless Ghidra 12.1.4 (read-only), cross-checked against the installed cooked
packages with `tools/ghidra/class_layout.py`, and written in our own words; no decompiler or disassembler output,
pseudo-code, addresses, offsets, or listing structure is reproduced here. Raw analysis notes stay under ignored
`local/analysis/component_attach_skeletal_tree/`. **Every binary-derived rule below is UNVERIFIED in the running game**
until confirmed with a live bl-sdk session.

This record documents **the 44 listed literal `NotYet::not_read` sites** across 10 simulation-engine production files
on `origin/main` (`46d458852`) (analysis complete; runtime refusals remain on `main` awaiting Off implementer lanes):

1. `crates/ow-inventory/src/attach_mesh.rs` (3 sites: `L140`, `L176`, `L296`)
2. `crates/ow-inventory/src/attach_mesh/particle_activation.rs` (14 sites: `L362`, `L365`, `L404`, `L423`, `L450`, `L509`, `L513`, `L523`, `L525`, `L621`, `L677`, `L689`, `L703`, `L756`)
3. `crates/ow-inventory/src/attach_mesh/pickup_particles.rs` (5 sites: `L140`, `L252`, `L271`, `L315`, `L322`)
4. `crates/ow-inventory/src/attach_mesh/pickup_rb.rs` (4 sites: `L245`, `L252`, `L258`, `L269`)
5. `crates/ow-inventory/src/attach_mesh/psc_color.rs` (1 site: `L85`)
6. `crates/ow-inventory/src/equip/particle_effect.rs` (6 sites: `L106`, `L144`, `L218`, `L222`, `L225`, `L245`)
7. `crates/ow-world/src/world/bone_transform.rs` (2 sites: `L53`, `L67`)
8. `crates/ow-world/src/world/collision_setters.rs` (1 site: `L152`)
9. `crates/ow-world/src/world/component_setters.rs` (4 sites: `L158`, `L163`, `L176`, `L271`)
10. `crates/ow-world/src/world/tree_lookup.rs` (4 sites: `L153`, `L158`, `L180`, `L190`)

All recommendations below apply to `ParityMode::Off` only; `ParityMode::Reference` remains unchanged across every file listed.

---

## Summary matrix (`origin/main` `46d458852`)

| File & lines | Stop constant / site | Category | Native finding (own words) | Recommended `ParityMode::Off` change | Confidence | Status |
|---|---|---|---|---|---|---|
| `attach_mesh.rs:140` | `HIDE_BONE` (`SkeletalMeshComponent.HideBoneByName`) | State + optional PhysX | Calls `MatchRefBone(BoneName)` (no-op on `None` name, `None` `SkeletalMesh`, or miss). On hit: resizes reflected `BoneVisibilityStates` to `RefSkeleton.len()` filled with `1` (`BVS_Visible`) if lengths differ, zeroes scale of `SpaceBases[idx]` if in range, sets `BoneVisibilityStates[idx] = 2` (`BVS_ExplicitlyHidden`), rebuilds child visibility (`0` `BVS_HiddenByParent` when `parentIndex != 0 && BoneVisibilityStates[parentIndex] != 1`, else `1` — literally testing `parentIndex != 0`, not bone index `i != 0`), clears native update frame stamp, and only when `PhysBodyOption != 0` (`PBO_None`) and `PhysicsAssetInstance != None` calls `TermBodiesBelow` (`1`) or disables bodies (`2`). | Implement `MatchRefBone` + reflected `BoneVisibilityStates` update/rebuild (and `SpaceBases` scale zeroing if present); refuse only `PhysBodyOption != 0 && PhysicsAssetInstance != None` as `LayerAbsent("physics layer (rigid bodies)")`. | high | UNVERIFIED |
| `attach_mesh.rs:176` | `ATTACH_DETACH` (`Actor.AttachComponent` when `bAttached` is set) | State + scene detach | Inside `ConditionalAttach`, if `bAttached` is already set, calls `ConditionalDetach()` first: without `Owner`, calls `Detach(false)` and clears `Scene`/`Owner`; with `Owner`, calls `Owner.DetachComponent(this)` (removes all copies from `Owner.Components`, notifies scene manager, detaches, clears `Scene`/`Owner`) and if still attached walks `Owner.Components` / nested `SkeletalMeshComponent.Attachments` to detach; then proceeds with attach (`bNeedsReattach`/`bNeedsUpdateTransform` cleared, `Scene` & `Owner` set, component appended to `Actor.Components`). | Replace `NotRead` by running the detach cleanup (removing from prior `Owner.Components` if `Owner` is set, clearing `bAttached` / prior `Owner`) before attaching to the new actor under the empty-scene rule. | high | UNVERIFIED |
| `component_setters.rs:163`, `particle_activation.rs:362, 509, 523`, `pickup_rb.rs:245` | `REATTACH_OWNER` & `C2` (deferred reattach / deferred transform update on a static or tick-disabled live non-template owner) | Scene/render refresh | Both `BeginDeferredReattach` and `BeginDeferredUpdateTransform` check whether `Owner` is static or has ticking disabled while remaining live and non-template (`bStatic` or `bTickIsDisabled` set, with `bDeleteMe`, pending-kill, and template flags clear), and when true call `Owner.ForceUpdateComponents(false)`. `ForceUpdateComponents(false)` walks `Owner.Components` and updates each non-null component (clearing `bNeedsReattach` and `bNeedsUpdateTransform`, setting `Owner` and `Scene`, and re-registering render/physics proxies). | Under the headless empty-scene layer (`HeadlessPresentation`, matching hub ruling R3 `2026-12-05-06`), walk `Owner.Components` to clear `bNeedsReattach` and `bNeedsUpdateTransform` on each non-null component without render/physics proxy calls; or classify the immediate proxy refresh as `LayerAbsent("scene/render layer")`. | high | UNVERIFIED |
| `component_setters.rs:176, 271`, `particle_activation.rs:365, 513, 525, 621`, `pickup_rb.rs:252` | `REATTACH_SCENE` & `D` (ownerless deferred reattach with non-zero `Scene`, or ownerless deferred transform update with `bAttached`) | Pure scene/render proxy | `BeginDeferredReattach` with `Owner == None` builds a scoped reattach context: if `Scene != 0`, detaches with `bWillReattach = true`, clears and immediately restores `Scene` & `Owner`, reattaches to `Scene`, and notifies the scene manager — zero reflected gameplay state change (`bNeedsReattach` stays set). `BeginDeferredUpdateTransform` with `Owner == None && bAttached` calls `ConditionalUpdateTransform()` (pure bounds/render-proxy transform update, clears `bNeedsUpdateTransform`). | Reclassify from `NotRead` to `LayerAbsent("scene/render layer")` (or `HeadlessPresentation` no-op clearing `bNeedsUpdateTransform` for `D` and keeping `bNeedsReattach = true` for `REATTACH_SCENE`). | high | UNVERIFIED |
| `particle_activation.rs:423` | `LOOPING_UNREAD` (`LoopingAkPlayingInfo` with `AkPlayingId == 0 && SourceComponent != None`) | Exact native gate | `StopAudio`'s looping-sound predicate tests `SourceComponent != None && AkPlayingId != 0 && SourceComponent.IsPlaying(AkPlayingId)`. When `AkPlayingId == 0` (even if `SourceComponent != None`), the predicate returns `false` immediately — it is **not** an active looping sound. | Remove `NotRead` at `particle_activation.rs:423`: treat `AkPlayingId == 0` as not playing (`holds = id != 0 && source.is_some()`), zeroing `LoopingAkPlayingInfo` and clearing `bStartEventPlayed` cleanly. | high | UNVERIFIED |
| `particle_activation.rs:450` | `PHYSX` (`PhysxParticleSystemRef` template swap) | PhysX / render config | Already read in `NATIVE_PARTICLE_ACTIVATION.md` section 2 step 1: `SetTemplate` calls `Template.GetPhysxParticleSystem()`, swapping to `PhysxParticleSystemRef` when `bLoadIfPhysXLevelN` matches the machine's PhysX level (0, 1, or 2). Pure rendering/PhysX hardware tier selection. | Reclassify from `NotRead` to `LayerAbsent("PhysX / rendering config")` or supply `physx_level: u8` on `ParticleEngineFlags` (with `0` / disabled leaving `Template` unchanged). | high | UNVERIFIED |
| `particle_activation.rs:703` | `SetTemplate(None)` (clearing particle template) | Reflected state | In `SetTemplate(None)`: skips PhysX swap and `ConditionalPostLoad`; if `!particles_allowed && !is_editor`, writes `Template = None` and returns; otherwise sets `bIsViewRelevanceDirty = true`, skips owner conditional update, clears `bWasCompleted`, calls `ResetParticles(changed)` when not a template object (clears `SMComponents`/`SMMaterialInterfaces` on change, clears `bIsActive`, runs `StopAudio` on old template), writes `Template = None`, clears `bAcceptsLights = false`, sets `WarmupTime = 0.0`, and returns (no activate/initialize/reattach). | Replace `NotRead` at `particle_activation.rs:703` with the exact `SetTemplate(None)` path above. | high | UNVERIFIED |
| `particle_activation.rs:756` | `ActivateSystem` with `Template == None` | Reflected state | In `ActivateSystem` when `Template == None`: step 0 (template object no-op) and step 1 (`!particles_allowed \|\| DetailMode > system_detail_mode` -> `LastRenderTime`) run as before; sets `bJustAttached` if requested; **skips** `EmitterDelay`, `AudioEventDelay`, and `StopAudio`; clears `bWasCompleted`, `bSuppressSpawning`, `bWasDeactivated` and sets `bIsActive = true`; runs deferred transform update if no render proxy; calls `InitializeSystem` (no-op on `Template == None`); sets `bHasBeenActivated = true`; sets `automatic = false` when `!bOverrideLODMethod`; runs owner conditional update / transform update; if `force_lowest`, sets `bOverrideLODMethod = true`, `LODMethod = 1`, `LODLevel = 0`; checks `WarmupTime != 0.0`; clears `AccumTickTime = 0.0`; updates `LastRenderTime`. | Replace `NotRead` at `particle_activation.rs:756` with the exact `Template == None` branch above. | high | UNVERIFIED |
| `pickup_particles.rs:252` | `PARTICLES_REMOVAL` (`SpawnPickupParticles` with `PickupParticles == None`) | Reflected state | When `PickupParticles == None`, calls `this.DestroyPickupParticles()` directly and returns: if `PickupParticleComponent != None`, calls `this.DetachComponent(PickupParticleComponent)` and sets `PickupParticleComponent = None`. | Replace `NotRead` at `pickup_particles.rs:252` by invoking the existing `DestroyPickupParticles` / `DetachComponent` logic and clearing `PickupParticleComponent = None`. | high | UNVERIFIED |
| `pickup_particles.rs:315` | `A` (`SpawnPickupParticles` when rarity is `RARITY_Rainbow`) | DLC asset load | When `GlobalsDefinition.GetRarityRating(InventoryRarityLevel) == RARITY_Rainbow` (`7`), lazy-loads (and caches statically) `GD_AnemonePackageDef.ItemSetDef_Anemone` (`DownloadableItemSetDefinition`) via `StaticLoadObject`. If loaded and its `RainbowRarityLocatorStickOverride` (`ParticleSystem`) is non-null, passes that template to `SetTemplate`; otherwise falls back to `this.PickupParticles`. | Replace `NotRead` at `pickup_particles.rs:315`: if `GD_AnemonePackageDef.ItemSetDef_Anemone` is preloaded/resident, use `RainbowRarityLocatorStickOverride` when non-null else `PickupParticles`; if the DLC package is absent/unloaded, refuse as `LayerAbsent("ow-defs / Fight for Sanctuary DLC")` (or fall back to `PickupParticles` when DLC is not installed). | high | UNVERIFIED |
| `pickup_rb.rs:258` | `NO_ASSET` (`InitializePickupForRBPhysics` without `SkeletalMeshComponent` or without `PhysicsAsset`) | PhysX / rigid body | On the else branch (when `CollisionComponent` is not a `SkeletalMeshComponent`, or `Inventory`, `InventoryDefinition`, or `InventoryDefinition.PhysicsAsset` is `None`), calls `this.InitializeRBPhysics()` — which dispatches directly to `Actor.InitRBPhys()` (already confirmed in `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.8, decision `2026-12-04-32`, pure PhysX rigid-body creation with zero reflected script writes), and then continues the remaining pickup writes (impact settings, channels, `PHYS_RigidBody`, spin/torque, timer). | Replace `NotRead` at `pickup_rb.rs:258`: under the hub's at-rest physics ruling (decisions `#574` and `2026-12-04-32` R3), treat `InitializeRBPhysics` as a logged physics-layer no-op (or `LayerAbsent("a physics layer (rigid bodies)")` when strict physics is requested) and run the remaining non-physics writes. | high | UNVERIFIED |
| `bone_transform.rs:67` | `FORCE_ATTACHED` (`SkeletalMeshComponent.ForceSkelUpdate` when `bAttached` is set) | Anim tick + pose + render | When `bAttached` is true: saves `LastRenderTime` and temporarily sets it to `WorldInfo.TimeSeconds`; when the owner's level is visible, `Animations` is non-null, and `ParentAnimComponent` is `None`, runs zero-dt `TickAnimNodes(0.0)` and `TickMorphTargets(0.0)`; runs `UpdateLOD`, `UpdateSkelPose(0.0, true)`, and `ConditionalUpdateTransform`; clears any deferred skeletal-update queue entry; and restores `LastRenderTime`. | Replace `NotRead` at `bone_transform.rs:67`: preserve `LastRenderTime` (stamping `WorldInfo.TimeSeconds` during the update and restoring afterward), route anim-tree ticking through `tree_ticks` (zero-dt) when `Animations` is present, route pose refresh through `world::skeletal` when installed, and classify render LOD, skinning, and deferred render-queue cleanup as `LayerAbsent("bone-transform / render layer")` or `HeadlessPresentation`. | high | UNVERIFIED |
| `collision_setters.rs:152` | `OWNER_STEP` (`PrimitiveComponent.SetActorCollision` when `CollideActors` changes to `true`, `AlwaysCheckCollision` is `true`, and `Owner != None`) | Spatial collision | Calls `Owner.FindTouchingActors()` — the exact same spatial collision-hash overlap query called by `Actor.SetCollision` when enabling `bCollideActors` (decision `2026-12-05-118`), adding overlapping actors to `Touching` and firing `Touch`/`EndTouch`. | Reclassify `collision_setters.rs:152` from `NotRead` to `NotYet::layer_absent("spatial collision", ...)` (or invoke the spatial overlap query when the collision hash service is installed). | high | UNVERIFIED |
| `tree_lookup.rs:153, 158` | `GATHER` (`SkeletalMeshComponent.FindAnimNode` when `AnimTickArray` is empty, `AnimTickArray[0] != Animations`, or a node has another outer) | Reflected graph walk | `SkeletalMeshComponent.FindAnimNode(name)` forwards to `Animations.FindAnimNode(name)` (`None` if `Animations == None`). Fast path scans `SkelComponent.AnimTickArray` when `SkelComponent != None && SkelComponent.Animations == this && AnimTickArray.Num() > 0`. Otherwise (the `GATHER` path), calls `this.GetNodes(Nodes)` (incrementing a cycle-guard tag; `AnimNode` appends `this`; `AnimNodeBlendBase` / `AnimTree` appends `this` then recurses `Children[i].Anim` in array order) and returns the first node in `Nodes` whose `NodeName == name` (whole `FName`), else `None`. **Zero `Outer` or copy-membership checks in native.** | Replace `GATHER` `NotRead` at `tree_lookup.rs:153, 158` with the depth-first pre-order cycle-guarded `GetNodes` walk over `Animations` (`Children[*].Anim`), removing the artificial outer/copy restriction. | high | UNVERIFIED |
| `tree_lookup.rs:180, 190` | `FOREIGN` (`SkeletalMeshComponent.FindSkelControl` on a tree/control outside the component's own copy) | Reflected list walk | `SkeletalMeshComponent.FindSkelControl(name)` casts `Animations` to `AnimTree` and calls `AnimTree.FindSkelControl(name)`: returns `None` on `NAME_None`; otherwise walks `SkelControlLists` in array order and each `ControlHead` -> `NextControl` chain, returning the first control with `ControlName == name` (whole `FName`), else `None`. **Zero `Outer` or copy-membership checks in native.** | Remove the `FOREIGN` `NotRead` at `tree_lookup.rs:180, 190` so any resident `AnimTree` (shared template or component-owned copy) walks `SkelControlLists` identically. | high | UNVERIFIED |
| `attach_mesh.rs:296`, `component_setters.rs:158`, `particle_activation.rs:404, 677, 689`, `pickup_particles.rs:140, 271, 322`, `pickup_rb.rs:269`, `psc_color.rs:85`, `equip/particle_effect.rs:106, 144, 218, 222, 225, 245`, `bone_transform.rs:53` | 17 residency / harness-input / loader-discipline guards (including `FlagExpressionEvaluator` `EVALUATOR_CHILDREN_NOT_PROVEN` at `particle_effect.rs:222`) | Residency / harness | Observed **load-free** in native: `SetOwnerNoSee`, `BeginDeferredReattach`, `SetTemplate`, `ActivateSystem`, `SetColorParameter`, `SpawnPickupParticles` (outside `RARITY_Rainbow`), `InitializePickupForRBPhysics`, `ForceSkelUpdate`, `UpdateAnimations`, `EffectCollectionDefinition.GetParticleEffect`, and `FlagExpressionEvaluator.Evaluate` perform zero `LoadObject` calls — every referenced object and class is assumed resident. `FlagExpressionEvaluator.Evaluate` walks `Expressions` (`FlagExpressionData` entries holding `EvaluationType`, `Flag`, and `TimeThreshold`) with OR/AND short-circuiting, resolves `IFlagManager`, and evaluates `TimeThreshold`, with zero dynamic loads. | Reclassify these 17 listed guards from `NotYet::not_read` to `NotYet::layer_absent("ow-defs", ...)` / `NotYet::layer_absent("harness / world setup", ...)` (and for `particle_effect.rs:222`, preflight-check `FlagExpressionEvaluator.Expressions[*].Flag` and `TimeThreshold` operands resident or classify as `LayerAbsent("ow-defs")`). | high | UNVERIFIED |

---

## 1. `SkeletalMeshComponent.HideBoneByName` and `Actor.AttachComponent` (`crates/ow-inventory/src/attach_mesh.rs`)

### 1.1 `SkeletalMeshComponent.HideBoneByName(BoneName, PhysBodyOption)` (`attach_mesh.rs:140`)

- **Native flow** (UNVERIFIED in game):
  1. Calls `MatchRefBone(BoneName)`: returns `-1` if `BoneName` is `NAME_None`, `SkeletalMesh` is `None`, or `BoneName` does
     not match any bone in `SkeletalMesh.RefSkeleton`. On `-1`, returns immediately as an exact no-op.
  2. Calls `HideBone(BoneIndex, PhysBodyOption)`:
     - Checks `BoneVisibilityStates` (reflected `ArrayProperty` of `EBoneVisibilityStatus` bytes on
       `Engine.SkeletalMeshComponent`): if `SkeletalMesh != None` and
       `BoneVisibilityStates.Num() != SkeletalMesh.RefSkeleton.Num()`, resizes `BoneVisibilityStates` to
       `RefSkeleton.Num()` and initializes every entry to `1` (`BVS_Visible`).
     - If `BoneIndex < SpaceBases.Num()`, zeroes the scale vector of `SpaceBases[BoneIndex]`.
     - Sets **`BoneVisibilityStates[BoneIndex] = 2`** (`BVS_ExplicitlyHidden`).
     - Rebuilds child visibility across `BoneVisibilityStates` in index order:
       - Entries already set to `2` (`BVS_ExplicitlyHidden`) remain `2`.
       - For every other bone, reads its parent index from `RefSkeleton`. When that parent index is non-zero and the
         parent's visibility state is not `1`, sets the bone's state to `0` (`BVS_HiddenByParent`); otherwise sets it to
         `1` (`BVS_Visible`). (Because the check tests `parent != 0` rather than the child's own index, neither bone `0`
         nor its direct children whose parent index is `0` inherit `BVS_HiddenByParent` from bone `0`.)
     - Clears a native-only cached update frame stamp (no reflected property write).
     - **Physics bodies (`PhysBodyOption != 0` and `PhysicsAssetInstance != None`):**
       - `PhysBodyOption == 1` (`PBO_Term`): terminates rigid bodies at and below `BoneName` (`TermBodiesBelow`).
       - `PhysBodyOption == 2` (`PBO_Disable`): disables rigid-body collision at and below `BoneName`
         (`SetBlockRigidBody(false)`).
       - When `PhysBodyOption == 0` (`PBO_None`) or `PhysicsAssetInstance == None`, performs no physics work.

- **Recommended `ParityMode::Off` implementation:**
  - Look up `BoneName` in the skeletal mesh's reference skeleton (`MatchRefBone`); return `Ok(())` on miss.
  - Resize and update the reflected `BoneVisibilityStates` array per step 2 (and zero scale on `SpaceBases[BoneIndex]`
    if `SpaceBases` is populated).
  - Only when `PhysBodyOption != 0` and `PhysicsAssetInstance != None`, refuse with
    `NotYet::layer_absent("HideBoneByName rigid-body teardown", "a physics layer (rigid bodies)", ...)`.

### 1.2 `Actor.AttachComponent` on an already-attached component (`attach_mesh.rs:176`)

- **Native flow** (UNVERIFIED in game):
  1. `Actor.AttachComponent(NewComponent)` guards `!bDeleteMe && !IsPendingKill() && NewComponent != None`.
  2. Builds the actor's local-to-world matrix and optional orthonormalized lighting vector, then calls
     `NewComponent.ConditionalAttach(World.Scene, this, LocalToWorld, LightingVector)`.
  3. Inside `ConditionalAttach`, **if `NewComponent.bAttached` is set**, calls `NewComponent.ConditionalDetach()` first:
     - **If `NewComponent.Owner == None`:** calls `NewComponent.Detach(false)`, clears `NewComponent.Scene = 0`, and
       clears `NewComponent.Owner = None`.
     - **If `NewComponent.Owner != None`:** calls `OldOwner.DetachComponent(NewComponent)` (which removes all copies of
       `NewComponent` from `OldOwner.Components`, notifies the scene manager if it is a `PrimitiveComponent`, calls
       `Detach(false)`, and clears `Scene` and `Owner`). If `bAttached` is somehow still set afterward, scans
       `OldOwner.Components` for `SkeletalMeshComponent`s and recursively detaches `NewComponent` from nested
       `SkeletalMeshComponent.Attachments`.
  4. Continues with the attach: clears `bNeedsReattach` and `bNeedsUpdateTransform`, sets `Scene` and `Owner = this`,
     sets parent transform and lighting, attaches to scene, appends `NewComponent` to `this.Components` (with no
     duplicate check), and notifies the scene manager for `PrimitiveComponent`s.

- **Recommended `ParityMode::Off` implementation:**
  - Replace `ATTACH_DETACH` (`NotRead`) by performing the detach cleanup before attaching: when `component.bAttached` is
    set, if `component.Owner` is `Some(old_owner)`, remove every occurrence of `component` from `old_owner.Components`
    (matching `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.5); clear `bAttached`, prior `Owner`, and `Scene` (for
    both owned and ownerless components), then proceed with the existing empty-scene attach writes
    (`bNeedsReattach = false`, `bNeedsUpdateTransform = false`, `Owner = Some(actor)`, append to `actor.Components`).

---

## 2. Deferred reattach and deferred transform updates (`component_setters.rs`, `particle_activation.rs`, `pickup_rb.rs`)

Covers **12 sites** across three files: `component_setters.rs:163, 176, 271`, `particle_activation.rs:362, 365, 509, 513, 523, 525, 621`, and `pickup_rb.rs:245, 252`.

- **`ActorComponent.BeginDeferredReattach()`** (UNVERIFIED in game):
  1. Sets `bNeedsReattach = true`.
  2. **When `Owner` is `None`** (`REATTACH_SCENE`): performs a scoped reattach whenever the component is attached (or
     does not recreate its proxy on transform updates) and holds a non-zero `Scene`: detaches with reattach pending,
     saves and clears `Scene` and `Owner`, immediately restores `Scene` and `Owner`, reattaches to `Scene`, and notifies
     the scene manager for `PrimitiveComponent`s. Reflected gameplay state is unchanged (`Scene` and `Owner` end up as
     they started, and `bNeedsReattach` stays `true`); this is pure render/scene proxy recreation.
  3. **When `Owner` is non-null** (`REATTACH_OWNER`): checks whether `Owner` is static or has ticking disabled while
     remaining live and non-template (`bStatic` or `bTickIsDisabled` set, with `bDeleteMe`, pending-kill, and template
     flags clear). When that holds, invokes **`Owner.ForceUpdateComponents(false)`**, which computes `Owner`'s
     local-to-world transform and lighting vector and walks `Owner.Components` in index order, updating each non-null
     component with collision updates disabled:
     - Attached components marked `bNeedsReattach` detach with reattach pending, clear `Scene` and `Owner`, and reattach
       (clearing `bNeedsReattach` and `bNeedsUpdateTransform`, restoring `Scene` and `Owner`, and re-registering proxies).
     - Attached components marked only `bNeedsUpdateTransform` refresh their transform and bounds and clear
       `bNeedsUpdateTransform`.
     - Unattached components attach (clearing `bNeedsReattach` and `bNeedsUpdateTransform` and setting `Scene` and
       `Owner`).
     - Each updated component then runs its non-collision post-update hook.

- **`ActorComponent.BeginDeferredUpdateTransform()`** (UNVERIFIED in game):
  1. Sets `bNeedsUpdateTransform = true`.
  2. **When `Owner` is `None`** (`D`): if `bAttached` is set, refreshes bounds and scene/physics transform and clears
     `bNeedsUpdateTransform` (pure render/scene transform update).
  3. **When `Owner` is non-null** (`C2`): tests the exact same static/tick-disabled live non-template owner predicate as
     `BeginDeferredReattach` and invokes **`Owner.ForceUpdateComponents(false)`**.

- **Recommended `ParityMode::Off` implementation:**
  - None of `REATTACH_OWNER`, `REATTACH_SCENE`, `C2`, or `D` is an unread native rule anymore.
  - Under the empty headless scene layer (`HeadlessPresentation`, generalizing hub ruling R3 from decision `2026-12-05-06`):
    - **`REATTACH_OWNER` / `C2`:** walk `Owner.Components` in index order and clear `bNeedsReattach` and
      `bNeedsUpdateTransform` on each non-null component (matching `ForceUpdateComponents(false)`'s reflected flag
      updates with zero render/physics proxy calls); or if strict scene-proxy fidelity is requested, reclassify from
      `NotRead` to `LayerAbsent("scene/render layer")`.
    - **`REATTACH_SCENE` / `D`:** reclassify from `NotRead` to `LayerAbsent("scene/render layer")` (or under
      `HeadlessPresentation`, leave `bNeedsReattach = true` for `REATTACH_SCENE` and clear `bNeedsUpdateTransform = false`
      for `D`).

---

## 3. `ParticleSystemComponent` unread branches (`crates/ow-inventory/src/attach_mesh/particle_activation.rs`)

### 3.1 `LoopingAkPlayingInfo` predicate (`particle_activation.rs:423`, `LOOPING_UNREAD`)

- **Native predicate** inside `ParticleSystemComponent.StopAudio` (UNVERIFIED in game):
  - Checks `LoopingAkPlayingInfo` (holding `SourceComponent` and `AkPlayingId`): returns `true` only when
    `SourceComponent` is non-null, `AkPlayingId` is non-zero, and `SourceComponent.IsPlaying(AkPlayingId)` succeeds.
  - When `AkPlayingId` is `0` (even with a non-null `SourceComponent`), the check immediately returns `false`: no
    looping sound is considered active and no audio stop event is posted.
  - Afterward, `StopAudio` unconditionally clears `bStartEventPlayed = false` and zeroes both fields of
    `LoopingAkPlayingInfo`.
- **Recommended `ParityMode::Off` change:** remove `LOOPING_UNREAD` (`NotRead`) at `particle_activation.rs:423`; set
  `holds = id != 0 && source.is_some()` (so only a non-zero `AkPlayingId` paired with a non-null `SourceComponent`
  triggers `LayerAbsent("an audio layer")`).

### 3.2 PhysX template swap (`particle_activation.rs:450`, `PHYSX`)

- Already read in `NATIVE_PARTICLE_ACTIVATION.md` section 2 step 1: `SetTemplate` calls
  `NewTemplate.GetPhysxParticleSystem()`, which replaces `NewTemplate` with `PhysxParticleSystemRef` when
  `bLoadIfPhysXLevelN` matches the machine's PhysX tier (0, 1, or 2).
- **Recommended `ParityMode::Off` change:** reclassify from `NotRead` to `LayerAbsent("PhysX / rendering config")` or
  add an optional `physx_level: Option<u8>` setting to `ParticleEngineFlags` (`None` = PhysX disabled -> no swap).

### 3.3 `ParticleSystemComponent.SetTemplate(None)` (`particle_activation.rs:703`)

- **Native flow when `NewTemplate == None`** (UNVERIFIED in game):
  1. Skips the PhysX swap and `ConditionalPostLoad`.
  2. If `!particles_allowed && !is_editor`: writes `Template = None` and returns immediately.
  3. Writes `bIsViewRelevanceDirty = true`.
  4. Skips the owner conditional update (`NewTemplate == None`).
  5. Writes `bWasCompleted = false`; computes `changed = (old_template != None)`.
  6. If `!IsTemplate()`: calls `ResetParticles(changed)` (resets/frees `EmitterInstances` — `LayerAbsent` if non-empty;
     when `changed`, clears `SMComponents` and `SMMaterialInterfaces`; clears `bIsActive = false`; runs `StopAudio` on
     `old_template`).
  7. Writes `Template = None`.
  8. Clears **`bAcceptsLights = false`**, writes **`WarmupTime = 0.0`**, and **returns** (skips `ActivateSystem`,
     `InitializeSystem`, `LODSettings`, and `BeginDeferredReattach`).
- **Recommended `ParityMode::Off` change:** implement steps 1-8 directly at `particle_activation.rs:703`, removing `NotRead`.

### 3.4 `ParticleSystemComponent.ActivateSystem` with `Template == None` (`particle_activation.rs:756`)

- **Native flow when `this.Template == None`** (UNVERIFIED in game):
  1. Step 0 (template object): returns immediately (no-op).
  2. Step 1 (`!particles_allowed || DetailMode > system_detail_mode`): jumps to step 13 (`LastRenderTime`).
  3. Step 2 (game-thread LOD): `DetermineLODLevelForLocation` returns `0` when `Template == None` (no player view read).
  4. Step 3: if `bFlagAsJustAttached`, sets `bJustAttached = true`.
  5. Step 4 (`Template != None` block): **completely skipped** — `EmitterDelay`, `AudioEventDelay`, and `StopAudio` are
     not touched.
  6. Step 5: snapshots `w = bWasDeactivated`, clears `bWasCompleted`, `bSuppressSpawning`, `bWasDeactivated`, sets
     `bIsActive = true`.
  7. Step 6: if no render proxy, calls `BeginDeferredUpdateTransform()`.
  8. Step 7: if `EmitterInstances` is empty (or editor), calls `InitializeSystem()` (which returns without allocating
     instances when `Template == None`, clearing `AccumTickTime = 0.0` if `bAttached`); if `EmitterInstances` is
     non-empty, `LayerAbsent("a particle simulation layer")`.
  9. Step 8: sets `bHasBeenActivated = true`.
  10. Step 9: computes `automatic`: if `bOverrideLODMethod`, `LODMethod != 1`; else `false` (because `Template == None`).
  11. Step 10: runs the owner conditional update (or ownerless `bAttached` transform update if `w` was set).
  12. Step 11: if `force_lowest`, sets `bOverrideLODMethod = true`, `LODMethod = 1`, and applies LOD level `0`; else if
      `automatic && game_thread_lod`, applies LOD level `0`.
  13. Step 12-13: if `WarmupTime != 0.0`, `LayerAbsent("a particle simulation layer")`; sets `AccumTickTime = 0.0`,
      updates render/audio bookkeeping, and writes `LastRenderTime = WorldInfo.TimeSeconds`.
- **Recommended `ParityMode::Off` change:** remove `NotRead` at `particle_activation.rs:756` and allow `activate_with`
  to take `Option<ObjRef>` for `Template`, skipping the `Template`-only reads when `None`.

---

## 4. `WillowPickup.SpawnPickupParticles` and `InitializePickupForRBPhysics` (`pickup_particles.rs`, `pickup_rb.rs`)

### 4.1 `WillowPickup.SpawnPickupParticles()` (`pickup_particles.rs:252, 315`)

- **`PickupParticles == None` (`PARTICLES_REMOVAL`, `pickup_particles.rs:252`)** (UNVERIFIED in game):
  - Calls `this.DestroyPickupParticles()` and returns immediately.
  - `DestroyPickupParticles()` checks `if PickupParticleComponent != None`: calls
    `this.DetachComponent(PickupParticleComponent)` (removing all copies from `Components`, detaching, clearing `Owner`
    and `Scene`) and sets `PickupParticleComponent = None` (confirming `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section
    4.8).
  - **Recommended Off change:** replace `NotRead` with calling the `DestroyPickupParticles` / `DetachComponent` path.

- **`RARITY_Rainbow` (`A`, `pickup_particles.rs:315`)** (UNVERIFIED in game):
  - When `GlobalsDefinition` exists and `GlobalsDefinition.GetRarityRating(InventoryRarityLevel)` equals `RARITY_Rainbow`
    (enum value `7`):
    1. Checks a static cache for `GD_AnemonePackageDef.ItemSetDef_Anemone` (`DownloadableItemSetDefinition`, from the
       *Commander Lilith & the Fight for Sanctuary* DLC); if null, attempts to load it by name via `StaticLoadObject`.
    2. If the cached `ItemSetDef_Anemone` is non-null AND its **`RainbowRarityLocatorStickOverride`** (`ObjectProperty`
       of `ParticleSystem`) is non-null, passes **`RainbowRarityLocatorStickOverride`** to `SetTemplate` instead of
       `this.PickupParticles`.
    3. Otherwise (DLC not installed / load failed / override field is `None`), falls back to `this.PickupParticles`.
  - **Recommended Off change:** replace `NotRead` with checking whether `GD_AnemonePackageDef.ItemSetDef_Anemone` is
    preloaded/resident: if resident and `RainbowRarityLocatorStickOverride != None`, use it; if the DLC package is not
    installed, fall back to `this.PickupParticles`; if the DLC package is installed but not preloaded, refuse as
    `NotYet::layer_absent("ow-defs", ...)`.

### 4.2 `WillowPickup.InitializePickupForRBPhysics()` without a `PhysicsAsset` (`pickup_rb.rs:258`, `NO_ASSET`)

- **Native flow** (UNVERIFIED in game):
  - Inside `InitializePickupForRBPhysics`, when `CollisionComponent` is **not** a `SkeletalMeshComponent`, OR
    `Inventory == None`, OR `Inventory.GetInventoryDefinition() == None`, OR `InventoryDefinition.PhysicsAsset == None`:
    - Calls `this.InitializeRBPhysics()`, which dispatches to **`Actor.InitRBPhys()`** (already confirmed in
      `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.8, decision `2026-12-04-32` — pure PhysX rigid-body setup with
      zero reflected script-visible writes).
    - Execution then continues directly through the remaining steps of `InitializePickupForRBPhysics`: copies
      `DropImpactEffectMax`/`Delay`/`VelocityAkRtpc`/`Threshold`, enables `bNotifyRigidBodyCollision`, configures
      `RBChannel` and the nine `RBCollideWithChannels` bits, calls `SetPhysics(PHYS_RigidBody)`, applies spin draws or
      `Torque` (`bTorqueTemporary`), and sets the `EnableRagdollCollision` timer.
- **Recommended `ParityMode::Off` change:** replace `NO_ASSET` (`NotRead`) at `pickup_rb.rs:258` with the hub's at-rest
  physics ruling (`#574` and decision `2026-12-04-32` R3): skip the `SkeletalMeshComponent` asset-branch writes
  (`PhysicsWeight`, `PhysicsAsset`, `bHasPhysicsAssetInstance`), log the physics-layer at-rest note for
  `InitializeRBPhysics`, and run the remaining non-physics writes (or refuse as
  `NotYet::layer_absent("a physics layer (rigid bodies)")` when strict PhysX is requested).

---

## 5. `SkeletalMeshComponent.ForceSkelUpdate`, `PrimitiveComponent.SetActorCollision`, and `FindAnimNode` / `FindSkelControl` (`crates/ow-world/src/world/`)

### 5.1 `SkeletalMeshComponent.ForceSkelUpdate()` when `bAttached` is set (`bone_transform.rs:67`, `FORCE_ATTACHED`)

- **Native flow** (UNVERIFIED in game):
  1. If `!bAttached`: returns immediately (already implemented).
  2. Saves `LastRenderTime` and temporarily overwrites `LastRenderTime = WorldInfo.TimeSeconds` so visibility checks
     treat the mesh as rendered this frame.
  3. Checks `ShouldTickAnimNodes` (owner's level is visible/active) && `Animations != None` &&
     `ParentAnimComponent == None`:
     - Calls **`TickAnimNodes(0.0)`**: builds/updates `AnimTickArray` weights, flips `bRelevant` (firing
       `OnBecomeRelevant`/`OnCeaseRelevant` notifications), ticks each relevant node with `DeltaTime = 0.0`, ticks
       `AnimTickArray` non-tree entries, and ticks `SkelControl`s with `DeltaTime = 0.0`.
     - Calls **`TickMorphTargets(0.0)`** (updates active morph targets if present).
  4. Calls **`UpdateLOD()`** (selects skeletal mesh LOD level from camera/render settings).
  5. Calls **`UpdateSkelPose(DeltaTime = 0.0, bIgnoreChildBones = true)`** (evaluates `LocalAtoms` / `SpaceBases`,
     updates attached sockets/components, blends physics if `PhysicsAssetInstance != None`).
  6. Calls **`ConditionalUpdateTransform()`** (updates component bounds and scene/render transform).
  7. If the deferred skeletal-update bit is set and the world holds a deferred-skel-update queue, removes `this` from
     that queue and clears the bit.
  8. Restores the saved `LastRenderTime`.
- **Recommended `ParityMode::Off` change:** replace `FORCE_ATTACHED` (`NotRead`) by preserving `LastRenderTime`
  (temporarily stamping `WorldInfo.TimeSeconds` during the update and restoring the saved value afterward), routing
  step 3 through `world::tree_ticks` (zero-dt tick) when `Animations` is non-null and `ParentAnimComponent` is `None`,
  routing step 5 through the bone-transform layer (`world::skeletal`) when installed, and treating render LOD, skinning,
  and deferred-queue removal as `LayerAbsent("bone-transform / render layer")` (or `HeadlessPresentation` when no render
  layer is attached).

### 5.2 `PrimitiveComponent.SetActorCollision` owner step (`collision_setters.rs:152`, `OWNER_STEP`)

- **Native flow** (UNVERIFIED in game):
  - When `CollideActors` changes AND the new `CollideActors` is `true` AND `AlwaysCheckCollision` is `true` AND
    `Owner != None`: calls **`Owner.FindTouchingActors()`** — the exact spatial collision-hash overlap query documented
    for `Actor.SetCollision` in `NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` section 3.1 (decision `2026-12-05-118`).
- **Recommended `ParityMode::Off` change:** reclassify `collision_setters.rs:152` from `NotYet::not_read` to
  `NotYet::layer_absent("PrimitiveComponent.SetActorCollision: Owner.FindTouchingActors", "spatial collision", ...)` (or
  invoke the spatial overlap query when the collision service is active).

### 5.3 `SkeletalMeshComponent.FindAnimNode` (`GATHER`) and `FindSkelControl` (`FOREIGN`) (`tree_lookup.rs:153, 158, 180, 190`)

- **`FindAnimNode(NodeName)`** (UNVERIFIED in game):
  - `SkeletalMeshComponent.FindAnimNode` forwards directly to `Animations.FindAnimNode(NodeName)` (returning `None` if
    `Animations == None`).
  - Inside `AnimNode.FindAnimNode(NodeName)`:
    1. **Fast path:** if `SkelComponent != None && SkelComponent.Animations == this && SkelComponent.AnimTickArray.Num() > 0`,
       linearly scans `SkelComponent.AnimTickArray` and returns the first node whose `NodeName == NodeName` (whole
       `FName`), else `None`.
    2. **Gather fallback (`GATHER`):** otherwise allocates a temporary `Nodes` array, increments a global traversal tag
       (`SearchTag`), and calls virtual **`this.GetNodes(Nodes)`**:
       - `AnimNode.GetNodes`: if `node.SearchTag != GlobalSearchTag`, stamps `node.SearchTag = GlobalSearchTag` and
         appends `node` to `Nodes`.
       - `AnimNodeBlendBase.GetNodes` (inherited by `AnimTree` and blend nodes): stamps `SearchTag`, appends `this` to
         `Nodes`, and iterates `Children` in array order, visiting each non-null child's `Anim` node recursively.
       - Linearly scans `Nodes` in order and returns the first node whose `NodeName == NodeName` (whole `FName`), else
         `None`.
  - **No `Outer` or copy-membership check exists anywhere in native.**

- **`FindSkelControl(ControlName)`** (UNVERIFIED in game):
  - `SkeletalMeshComponent.FindSkelControl` casts `Animations` to `AnimTree` (returning `None` if `Animations == None`
    or not an `AnimTree`) and calls `AnimTree.FindSkelControl(ControlName)`.
  - Inside `AnimTree.FindSkelControl(ControlName)`:
    1. If `ControlName == NAME_None`, returns `None`.
    2. Walks `SkelControlLists` in array order, following each entry's `ControlHead` and `NextControl` chain until
       `None`, returning the first control whose `ControlName` matches the requested whole `FName`, else `None`.
  - **No `Outer` or copy-membership check exists anywhere in native.**

- **Recommended `ParityMode::Off` change (`tree_lookup.rs:153, 158, 180, 190`):**
  - Remove both `GATHER` and `FOREIGN` `NotRead` stops and drop the artificial `Outer == component` / `TreeLookups`
    copy-membership restriction.
  - For `FindAnimNode`: use the `AnimTickArray` fast path when `SkelComponent != None && SkelComponent.Animations == Animations && !AnimTickArray.is_empty()` (matching the native fast-path check above); otherwise run a depth-first pre-order, cycle-guarded walk starting at `Animations` over `Children[*].Anim`, returning the first match on `NodeName`.
  - For `FindSkelControl`: walk `SkelControlLists[*].ControlHead` -> `NextControl` directly on any resident `AnimTree`.

---

## 6. Load-free residency & harness-service guards (17 sites across 7 files)

The 17 listed residency and harness-service `NotRead` sites across 7 of the 10 target files were read in
`Borderlands2.exe` and observed to have **zero `LoadObject` calls** in native (every referenced definition, component,
template, and evaluator is assumed already resident in memory; UNVERIFIED in the running game):

- `attach_mesh.rs:296` (`plan_owner_no_see`: component not loaded)
- `component_setters.rs:158` (`REATTACH_OWNER_NOT_LOADED`)
- `particle_activation.rs:404, 677, 689` (`OLD_NOT_LOADED`/`T_NOT_LOADED`, `FLAGS` harness service, `require_resident_particle`)
- `pickup_particles.rs:140, 271, 322` (`UNLOADED_DEFINITION`, `G` `ParticlePreload` harness service, `B` template not loaded)
- `pickup_rb.rs:269` (`UNLOADED_DEFINITION`)
- `psc_color.rs:85` (`NOT_LOADED` — `ParticleSystemComponent.SetColorParameter` confirmed pure `InstanceParameters` scan/append with zero `LoadObject`)
- `equip/particle_effect.rs:106, 144, 218, 222, 225, 245` (`COLLECTION_NOT_LOADED`, `EVALUATOR_NOT_LOADED`, `EVALUATOR_CHILDREN_NOT_PROVEN`, `EVALUATOR_CODE_NOT_LOADED`) — both `EffectCollectionDefinition.GetParticleEffect` and `FlagExpressionEvaluator.Evaluate` were read in full and perform zero `LoadObject` calls (`FlagExpressionEvaluator.Evaluate` walks `Expressions` with OR/AND short-circuiting, queries `IFlagManager` / dynamic `FlagDefinition` evaluation, and evaluates `TimeThreshold` via `EvaluateInitializationData`)
- `bone_transform.rs:53` (`ForceSkelUpdate` / `UpdateAnimations` receiver not loaded)

**Recommended `ParityMode::Off` change:** reclassify these 17 listed sites from `NotYet::not_read` to
`NotYet::layer_absent("ow-defs", ...)` / `NotYet::layer_absent("harness / world setup", ...)` so no residency or
harness-service guard is misreported as an unread native rule.

---

## 7. Workspace-wide `NotRead` sanity census (`origin/main` `46d458852`)

A non-comment grep (`NotYet::not_read` / `Missing::NotRead` / `not_read(`) across `crates/` (excluding `*test*` /
`*_tests.rs`) on `origin/main` (`46d458852`) finds **1,114 literal call sites across 204 production files** — reflecting
that the analyst PRs from the recent docs wave (`#973` through `#991`, plus this batch `2026-12-05-119`) are still
awaiting Off implementer lanes to land on `main`, alongside non-simulation asset/host/error-type files (`ow-assets`,
`ow-host`, `ow-core/src/notyet.rs`, `ow-defs`, `ow-object`). Analysis of the 44 listed `NotRead` sites across these 10
target files is recorded here (runtime refusals remain on `main` until Off implementer lanes land).

---

## 8. Live bl-sdk confirmation plan (not yet run; no real-game session granted)

1. **`HideBoneByName`:** drop or spawn a weapon whose `WeaponTypeDefinition` sets `BoneToHideOnMesh`; inspect
   `SkeletalMeshComponent.BoneVisibilityStates` before and after (expect `2` `BVS_ExplicitlyHidden` on the bone and `0`
   `BVS_HiddenByParent` on its non-root descendants).
2. **`AttachComponent` on an already-attached component:** call `ActorB.AttachComponent(Comp)` while `Comp` is attached
   to `ActorA`; confirm `Comp` is removed from `ActorA.Components`, `Comp.Owner == ActorB`, and `Comp` is in
   `ActorB.Components`.
3. **Deferred reattach / transform update:** call `SetHidden` / `SetAbsolute` on a component owned by a `bStatic` or
   `bTickIsDisabled` actor and confirm `bNeedsReattach` / `bNeedsUpdateTransform` is cleared immediately by
   `ForceUpdateComponents(false)`.
4. **`ParticleSystemComponent`:** test `SetTemplate(None)` (expect `Template == None`, `bAcceptsLights == false`,
   `WarmupTime == 0.0`, `bIsActive == false`) and `ActivateSystem` with `Template == None` (expect `bIsActive == true`,
   `bHasBeenActivated == true`, `EmitterDelay` untouched, `LastRenderTime` updated).
5. **`WillowPickup.SpawnPickupParticles`:** call with `PickupParticles == None` (expect `PickupParticleComponent == None`
   and removed from `Components`), and on a `RARITY_Rainbow` pickup with Fight for Sanctuary installed (expect
   `GD_AnemonePackageDef.ItemSetDef_Anemone.RainbowRarityLocatorStickOverride`).
6. **`WillowPickup.InitializePickupForRBPhysics`:** call on a pickup whose `InventoryDefinition.PhysicsAsset == None`
   (e.g. a non-skeletal item drop); confirm `InitializeRBPhysics` runs and `Physics == PHYS_RigidBody`.
7. **`SkeletalMeshComponent.ForceSkelUpdate`:** hook on an attached skeletal mesh component and verify `LastRenderTime`
   is preserved across the call while `SpaceBases` and `AnimTree` node weights update.
8. **`PrimitiveComponent.SetActorCollision`:** toggle `CollideActors` to `true` with `AlwaysCheckCollision == true` on
   an overlapping actor and verify `Touch` fires via `Owner.FindTouchingActors()`.
9. **`FindAnimNode` / `FindSkelControl`:** call `FindAnimNode` when `AnimTickArray` is empty (expect the pre-order
   `GetNodes` result) and `FindSkelControl` on a component referencing a shared/foreign `AnimTree` (expect the matching
   control to be returned).
