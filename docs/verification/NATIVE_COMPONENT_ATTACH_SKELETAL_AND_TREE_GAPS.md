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
| `attach_mesh.rs:140` | `HIDE_BONE` (`SkeletalMeshComponent.HideBoneByName`) | State + optional PhysX | Resolves `BoneName` against `SkeletalMesh.RefSkeleton` via `MatchRefBone` (no-op when the name is `None`, the mesh is absent, or no bone matches). On a match, resizes reflected `BoneVisibilityStates` to the reference skeleton's bone count filled with `1` (`BVS_Visible`) if lengths differ, zeroes the scale vector of the matching `SpaceBases` entry if in range, sets the matching `BoneVisibilityStates` entry to `2` (`BVS_ExplicitlyHidden`), rebuilds descendant states (`0` `BVS_HiddenByParent` whenever a bone's parent index is non-zero and that parent's visibility state is not `1`, otherwise `1`, so children of bone `0` do not inherit hidden-by-parent), clears a native update frame stamp, and touches PhysX only when `PhysBodyOption` is non-zero and `PhysicsAssetInstance` is present (`1` terminates bodies below; `2` disables rigid-body collision below). | Implement `MatchRefBone` plus the reflected `BoneVisibilityStates` resize/rebuild (and `SpaceBases` scale zeroing when populated); refuse only when `PhysBodyOption` is non-zero and `PhysicsAssetInstance` is present as `LayerAbsent("physics layer (rigid bodies)")`. | high | UNVERIFIED |
| `attach_mesh.rs:176` | `ATTACH_DETACH` (`Actor.AttachComponent` when `bAttached` is set) | State + scene detach | During attachment, if `bAttached` is already set, detaches the component first: without an `Owner`, detaches from its scene and clears `Scene` and `Owner`; with an `Owner`, calls `DetachComponent` on the prior owner (removing all occurrences from the prior owner's `Components`, notifying the scene manager, detaching, and clearing `Scene` and `Owner`), and if the component is still attached afterwards (nested inside a skeletal attachment), scans the prior owner's skeletal mesh components to detach from `Attachments` and clear `ParentAnimComponent` on detached skeletal meshes before attaching to the new actor. | Replace `NotRead` by detaching first: remove every occurrence from the prior owner's `Components` and handle nested `SkeletalMeshComponent.Attachments` detach plus `ParentAnimComponent` cleanup per `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.5 (or refuse write-free with `LayerAbsent("scene detach")` when a nested skeletal attachment is present), clear `bAttached`, prior `Owner`, and `Scene`, then perform the empty-scene attach writes. | high | UNVERIFIED |
| `particle_activation.rs:362, 365` | Immediate `conditional_update` reattach stops (`REATTACH_OWNER` / `REATTACH_SCENE` on an already-attached component with `bNeedsReattach` set) | Immediate component update | Reached directly during an immediate component update whenever the component is already attached and `bNeedsReattach` is set, regardless of whether the owner is static or has ticking disabled. Both current callers of `conditional_update` pass an existing `Owner`, so the ownerless stop at `L365` is unreachable through those callers. With an `Owner` (`L362`) or ownerless with a non-zero `Scene` (`L365`), detaches with reattach pending, clears and restores `Scene` and `Owner`, reattaches to `Scene`, clears `bNeedsReattach` and `bNeedsUpdateTransform`, and refreshes scene/render proxies. | Give `conditional_update` its own contract separate from deferred owner checks: under the empty headless scene layer (`HeadlessPresentation`), clear `bNeedsReattach` and `bNeedsUpdateTransform` while keeping `Owner`; without it, reclassify from `NotRead` to `LayerAbsent("scene/render layer")`. | high | UNVERIFIED |
| `particle_activation.rs:621` | `D` (later ownerless activation transform update in `ActivateSystem`) | Immediate activation transform update | Distinct from `BeginDeferredUpdateTransform` (`L525`): reached later in `ActivateSystem` (after initialization) only when `Owner` is absent, `bAttached` is set, and the component was previously deactivated; refreshes bounds and render/scene transforms and clears `bNeedsUpdateTransform`. | Reclassify `particle_activation.rs:621` from `NotRead` to `LayerAbsent("scene/render layer")` (or under `HeadlessPresentation`, clear `bNeedsUpdateTransform`). | high | UNVERIFIED |
| `component_setters.rs:163`, `particle_activation.rs:509, 523`, `pickup_rb.rs:245` | `REATTACH_OWNER` & `C2` (deferred reattach / deferred transform update on a static or tick-disabled live non-template owner) | Deferred scene/render refresh | Strictly on the deferred paths (`BeginDeferredReattach` and `BeginDeferredUpdateTransform`), checks whether `Owner` is static or has ticking disabled while remaining live and non-template (`bStatic` or `bTickIsDisabled` set, with deletion, pending-kill, and template flags clear), and when that holds invokes `Owner.ForceUpdateComponents(false)` across `Owner.Components` (clearing `bNeedsReattach` and `bNeedsUpdateTransform`, setting `Owner` and `Scene`, and re-registering render/physics proxies). | Under the headless empty-scene layer (`HeadlessPresentation`, matching hub ruling R3 `2026-12-05-06`), walk `Owner.Components` to clear `bNeedsReattach` and `bNeedsUpdateTransform` on each non-null component without render/physics proxy calls; otherwise reclassify from `NotRead` to `LayerAbsent("scene/render layer")`. | high | UNVERIFIED |
| `component_setters.rs:176, 271`, `particle_activation.rs:513, 525`, `pickup_rb.rs:252` | `REATTACH_SCENE` & `D` (ownerless `BeginDeferredReattach` with non-zero `Scene`, or ownerless attached `BeginDeferredUpdateTransform`) | Deferred scene/render proxy | On `BeginDeferredReattach` without an `Owner` and with a non-zero `Scene` (`component_setters.rs:176`, `particle_activation.rs:513`, `pickup_rb.rs:252`), performs a scoped proxy detach and immediate reattach on `Scene` that leaves `Scene`, `Owner`, and `bNeedsReattach` unchanged (zero gameplay writes). On `BeginDeferredUpdateTransform` without an `Owner` when `bAttached` is set (`component_setters.rs:271`, `particle_activation.rs:525`), refreshes bounds and render/scene transforms and clears `bNeedsUpdateTransform`. | Reclassify from `NotRead` to `LayerAbsent("scene/render layer")` (or under `HeadlessPresentation`, leave `bNeedsReattach` set for `REATTACH_SCENE` and clear `bNeedsUpdateTransform` for `D`). | high | UNVERIFIED |
| `particle_activation.rs:423` | `LOOPING_UNREAD` (`LoopingAkPlayingInfo` with zero `AkPlayingId` and non-null `SourceComponent`) | Exact native gate | `StopAudio`'s active-looping check requires a non-null `SourceComponent`, a non-zero `AkPlayingId`, and an active playback confirmation from `SourceComponent.IsPlaying`. Whenever `AkPlayingId` is `0` (even if `SourceComponent` is non-null), the check immediately treats the sound as not playing and skips posting an audio stop event. | Remove `NotRead` at `particle_activation.rs:423`: treat zero `AkPlayingId` as not playing (requiring both non-zero `AkPlayingId` and non-null `SourceComponent` before refusing with `LayerAbsent("an audio layer")`), zeroing `LoopingAkPlayingInfo` and clearing `bStartEventPlayed` cleanly. | high | UNVERIFIED |
| `particle_activation.rs:450` | `PHYSX` (`PhysxParticleSystemRef` template swap) | PhysX / render config | Already read in `NATIVE_PARTICLE_ACTIVATION.md` section 2 step 1: `SetTemplate` queries `GetPhysxParticleSystem` on the template, substituting `PhysxParticleSystemRef` when `bLoadIfPhysXLevelN` matches the machine's PhysX tier (0, 1, or 2). Pure rendering/PhysX hardware tier selection. | Reclassify from `NotRead` to `LayerAbsent("PhysX / rendering config")` or supply an optional PhysX tier setting on `ParticleEngineFlags` (disabled leaves the template unchanged). | high | UNVERIFIED |
| `particle_activation.rs:703` | `SetTemplate(None)` (clearing particle template) | Reflected state | Skips PhysX swap and post-load. When particles are disallowed outside the editor, clears `Template` to `None` and returns immediately. Otherwise marks `bIsViewRelevanceDirty`, skips the owner conditional update, clears `bWasCompleted`, resets active particle state when the receiver is not a template object (freeing emitter instances, clearing `SMComponents` and `SMMaterialInterfaces` if the template changed, clearing `bIsActive`, and running `StopAudio` on the previous template), clears `Template` to `None`, clears `bAcceptsLights`, zeroes `WarmupTime` to `0.0`, and returns without activating, initializing, or reattaching. | Replace `NotRead` at `particle_activation.rs:703` with the `SetTemplate(None)` path above. | high | UNVERIFIED |
| `particle_activation.rs:756` | `ActivateSystem` with null `Template` | Reflected state | Returns as a no-op on template objects; when particles are disallowed or component `DetailMode` exceeds the system detail mode, skips straight to stamping `LastRenderTime`. Otherwise marks `bJustAttached` when requested, skips template-dependent delay and stop-audio work (`EmitterDelay`, `AudioEventDelay`, `StopAudio`), clears deactivation/completion/suppression flags and sets `bIsActive`, requests a deferred transform update if no render proxy exists, runs the empty-template initialization path (requiring empty `EmitterInstances`), sets `bHasBeenActivated`, performs owner/transform and LOD updates (resolving LOD level `0` when the template is null, or forcing fixed LOD method `1` and level `0` when forced lowest), checks non-zero `WarmupTime`, zeroes `AccumTickTime` to `0.0`, and stamps `LastRenderTime` with `WorldInfo.TimeSeconds`. | Replace `NotRead` at `particle_activation.rs:756` by allowing `activate_with` to accept an optional template and skipping template-only reads when `Template` is `None`. | high | UNVERIFIED |
| `pickup_particles.rs:252` | `PARTICLES_REMOVAL` (`SpawnPickupParticles` with null `PickupParticles`) | Reflected state | Calls `DestroyPickupParticles` directly and returns: when `PickupParticleComponent` is non-null, detaches it from the pickup and clears `PickupParticleComponent` to `None`. | Replace `NotRead` at `pickup_particles.rs:252` by invoking the existing `DestroyPickupParticles` / `DetachComponent` cleanup and clearing `PickupParticleComponent` to `None`. | high | UNVERIFIED |
| `pickup_particles.rs:315` | `A` (`SpawnPickupParticles` when rarity is `RARITY_Rainbow`) | DLC asset load | When `GlobalsDefinition.GetRarityRating` on `InventoryRarityLevel` returns `RARITY_Rainbow` (`7`), lazily loads and caches `GD_AnemonePackageDef.ItemSetDef_Anemone` (`DownloadableItemSetDefinition`). When loaded and its `RainbowRarityLocatorStickOverride` (`ParticleSystem`) is non-null, passes that template to `SetTemplate`; otherwise falls back to `PickupParticles`. | Replace `NotRead` at `pickup_particles.rs:315`: if `GD_AnemonePackageDef.ItemSetDef_Anemone` is preloaded/resident, use `RainbowRarityLocatorStickOverride` when non-null else `PickupParticles`; if the DLC package is absent, fall back to `PickupParticles`; if installed but unloaded, refuse as `LayerAbsent("ow-defs / Fight for Sanctuary DLC")`. | high | UNVERIFIED |
| `pickup_rb.rs:258` | `NO_ASSET` (`InitializePickupForRBPhysics` without `SkeletalMeshComponent` or without `PhysicsAsset`) | PhysX / rigid body | When `CollisionComponent` is not a `SkeletalMeshComponent`, or `Inventory`, `InventoryDefinition`, or `InventoryDefinition.PhysicsAsset` is absent, calls `InitializeRBPhysics` (which dispatches directly to `Actor.InitRBPhys` — native analysis in `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.8 and decision `2026-12-04-32`, UNVERIFIED in game, pure PhysX rigid-body setup with zero script-visible writes when no physics scene exists) and then continues the remaining pickup writes (impact fields, collision channels, `PHYS_RigidBody`, spin/torque, and ragdoll collision timer). | Replace `NotRead` at `pickup_rb.rs:258` with `LayerAbsent("a physics layer (rigid bodies)")` by default; apply the logged at-rest physics no-op exception strictly within decision `2026-12-04-32` R3's approved scope (non-skeletal or no-`PhysicsAsset` `WillowItem` pickups on L5 when `#574`'s pickup-at-rest Off setting is enabled), then run the remaining non-physics writes. | high | UNVERIFIED |
| `bone_transform.rs:67` | `FORCE_ATTACHED` (`SkeletalMeshComponent.ForceSkelUpdate` when `bAttached` is set) | Anim tick + pose + render | When `bAttached` is set: saves `LastRenderTime` and temporarily stamps it with `WorldInfo.TimeSeconds`; when the owner's level is visible, `Animations` is present, and `ParentAnimComponent` is absent, runs zero-dt `TickAnimNodes` and `TickMorphTargets`; runs `UpdateLOD`, zero-dt `UpdateSkelPose` (ignoring child bones), and `ConditionalUpdateTransform`; clears any deferred skeletal-update queue entry; and restores the saved `LastRenderTime`. | Replace `NotRead` at `bone_transform.rs:67`: preserve `LastRenderTime` across the update, route zero-dt animation ticking through `world::tree_ticks` when `Animations` is present and `ParentAnimComponent` is absent, route pose refresh through `world::skeletal` when installed, and classify render LOD, skinning, and deferred render-queue cleanup as `LayerAbsent("bone-transform / render layer")` or `HeadlessPresentation`. | high | UNVERIFIED |
| `collision_setters.rs:152` | `OWNER_STEP` (`PrimitiveComponent.SetActorCollision` when `CollideActors` becomes `true` with `AlwaysCheckCollision` set and non-null `Owner`) | Spatial collision | Calls `Owner.FindTouchingActors`, querying the world's spatial actor collision hash for overlaps at the owner's location and rotation, updating `Touching`, and dispatching `Touch`/`EndTouch` events (consistent with `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section 3 and `NATIVE_LINK1_TAIL_SETTERS.md`). | Reclassify `collision_setters.rs:152` from `NotRead` to `NotYet::layer_absent("spatial collision", ...)` (or invoke the spatial overlap query when the collision hash service is installed). | high | UNVERIFIED |
| `tree_lookup.rs:153, 158` | `GATHER` (`SkeletalMeshComponent.FindAnimNode` when `AnimTickArray` fast path does not apply or a node has another outer) | Reflected graph walk | `SkeletalMeshComponent.FindAnimNode` delegates to `Animations.FindAnimNode` (returning `None` if `Animations` is absent). The fast path scans `SkelComponent.AnimTickArray` when `SkelComponent` is present, points to the same `Animations` root, and has a non-empty `AnimTickArray`. Otherwise it gathers reachable nodes via a cycle-guarded depth-first pre-order traversal (`GetNodes`) over each blend/tree node's `Children` array (`Anim` references) and returns the first node whose `NodeName` matches the full name, or `None`. Native performs no `Outer` or copy-membership check. | Replace `GATHER` `NotRead` at `tree_lookup.rs:153, 158` with the depth-first pre-order, cycle-guarded walk over `Animations` (`Children` `Anim` references), removing the artificial outer/copy restriction. | high | UNVERIFIED |
| `tree_lookup.rs:180, 190` | `FOREIGN` (`SkeletalMeshComponent.FindSkelControl` on a tree or control outside the component's own copy) | Reflected list walk | `SkeletalMeshComponent.FindSkelControl` casts `Animations` to `AnimTree` and calls `AnimTree.FindSkelControl`: returns `None` for a `None` control name; otherwise walks `SkelControlLists` in array order and each entry's `ControlHead` / `NextControl` linked list, returning the first control whose `ControlName` matches the full name, or `None`. Native performs no `Outer` or copy-membership check. | Remove the `FOREIGN` `NotRead` at `tree_lookup.rs:180, 190` so any resident `AnimTree` (shared template or component-owned copy) walks `SkelControlLists` identically. | high | UNVERIFIED |
| `attach_mesh.rs:296`, `component_setters.rs:158`, `particle_activation.rs:404, 677, 689`, `pickup_particles.rs:140, 271, 322`, `pickup_rb.rs:269`, `psc_color.rs:85`, `equip/particle_effect.rs:106, 144, 218, 222, 225, 245`, `bone_transform.rs:53` | 17 residency / harness-input / loader-discipline guards (including `FlagExpressionEvaluator` `EVALUATOR_CHILDREN_NOT_PROVEN` at `particle_effect.rs:222`) | Residency / harness | Observed load-free in native: `SetOwnerNoSee`, `BeginDeferredReattach`, `SetTemplate`, `ActivateSystem`, `SetColorParameter`, `SpawnPickupParticles` (outside `RARITY_Rainbow`), `InitializePickupForRBPhysics`, `ForceSkelUpdate`, `UpdateAnimations`, `EffectCollectionDefinition.GetParticleEffect`, and `FlagExpressionEvaluator.Evaluate` perform zero direct `LoadObject` calls — every referenced object and class is assumed resident. `FlagExpressionEvaluator.Evaluate` walks `FlagChain` (`Rule.FlagEvalConditional` entries holding `FlagEvalType`, `FlagDefinition`, and `TimeSeconds` initialization data) using `FlagChainOperator` short-circuiting and resolves `IRuleEngineOwner` / `RuleEngine` / `IFlagProvider` (`NATIVE_FLAG_EXPRESSION_EVALUATE.md` sections 2–4). **Caveat for `particle_effect.rs:222`:** the current Off `FlagExpressionEvaluator` implementation can still lazily load reached handles (including the object returned by a context resolver and class code loaded while `ObjectFunctionFlagValueResolver` resolves `FunctionCall`), so native load-freedom alone does not establish load-freedom without full transitive preflight. | Reclassify the 16 pure residency/harness guards from `NotYet::not_read` to `NotYet::layer_absent("ow-defs", ...)` / `NotYet::layer_absent("harness / world setup", ...)`; for `particle_effect.rs:222`, require transitive residency and loaded-code preflight covering `FlagChain`, context-resolver output objects, and `ObjectFunctionFlagValueResolver`'s `FunctionCall` class code, retaining the write-free refusal wherever load-freedom cannot be established. | high | UNVERIFIED |

---

## 1. `SkeletalMeshComponent.HideBoneByName` and `Actor.AttachComponent` (`crates/ow-inventory/src/attach_mesh.rs`)

### 1.1 `SkeletalMeshComponent.HideBoneByName(BoneName, PhysBodyOption)` (`attach_mesh.rs:140`)

- **Native behavior** (UNVERIFIED in game):
  1. Looks up `BoneName` in `SkeletalMesh.RefSkeleton` via `MatchRefBone`. When `BoneName` is `None`, `SkeletalMesh` is
     absent, or no bone matches, returns immediately as a no-op.
  2. On a match, updates reflected visibility and optional physics state:
     - Checks the reflected `BoneVisibilityStates` byte array (`EBoneVisibilityStatus`) on `Engine.SkeletalMeshComponent`:
       when `SkeletalMesh` is present and the array length differs from `RefSkeleton`'s bone count, resizes
       `BoneVisibilityStates` to match the bone count and fills every slot with `1` (`BVS_Visible`).
     - When the matched bone index lies within `SpaceBases`, zeroes that bone transform's scale vector.
     - Marks the matched bone's `BoneVisibilityStates` entry as `2` (`BVS_ExplicitlyHidden`).
     - Rebuilds descendant visibility across `BoneVisibilityStates` in bone-index order: entries already set to `2`
       (`BVS_ExplicitlyHidden`) remain `2`; for every other bone, inspects its parent index in `RefSkeleton`. When that
       parent index is non-zero and the parent's visibility state is not `1`, marks the bone `0` (`BVS_HiddenByParent`);
       otherwise marks it `1` (`BVS_Visible`). Because this test checks whether the parent index is non-zero rather than
       whether the child's own index is non-zero, neither bone `0` nor direct children whose parent index is `0` inherit
       `BVS_HiddenByParent` from bone `0`.
     - Clears a native-only cached update frame stamp (no reflected property write).
     - **Physics bodies:** only when `PhysBodyOption` is non-zero and `PhysicsAssetInstance` is present, option `1`
       (`PBO_Term`) terminates rigid bodies at and below `BoneName` (`TermBodiesBelow`) and option `2` (`PBO_Disable`)
       disables rigid-body collision at and below `BoneName` (`SetBlockRigidBody(false)`). When `PhysBodyOption` is `0`
       (`PBO_None`) or `PhysicsAssetInstance` is absent, no physics work occurs.

- **Recommended `ParityMode::Off` implementation:**
  - Look up `BoneName` in the skeletal mesh's reference skeleton (`MatchRefBone`); return cleanly on a miss.
  - Resize and update the reflected `BoneVisibilityStates` array per step 2 (and zero the matching `SpaceBases` scale
    vector when `SpaceBases` is populated).
  - Refuse only when `PhysBodyOption` is non-zero and `PhysicsAssetInstance` is present, using
    `NotYet::layer_absent("HideBoneByName rigid-body teardown", "a physics layer (rigid bodies)", ...)`.

### 1.2 `Actor.AttachComponent` on an already-attached component (`attach_mesh.rs:176`)

- **Native behavior** (UNVERIFIED in game):
  1. `Actor.AttachComponent` returns early if the actor is marked for deletion (`bDeleteMe`), pending kill, or the
     component argument is `None`.
  2. Computes the actor's local-to-world transform and optional orthonormalized lighting vector, then enters component
     attachment (`ConditionalAttach`).
  3. Inside `ConditionalAttach`, when the component already has `bAttached` set, detaches it first (`ConditionalDetach`):
     - **Without a prior `Owner`:** detaches the component from its scene and clears `Scene` and `Owner`.
     - **With a prior `Owner`:** calls `DetachComponent` on the prior owner (which removes all occurrences of the
       component from the prior owner's `Components`, notifies the scene manager for primitive components, detaches, and
       clears `Scene` and `Owner`). If `bAttached` is still set afterwards (because the component was attached inside a
       `SkeletalMeshComponent.Attachments` array rather than directly on `Components`), scans the prior owner's
       `AllComponents` / `Components` for `SkeletalMeshComponent`s and invokes `SkeletalMeshComponent.DetachComponent`
       across their `Attachments` until `bAttached` clears — removing the matching `Attachments` entry and clearing
       `ParentAnimComponent` to `None` when the detached component is itself a `SkeletalMeshComponent` (matching
       `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.5).
  4. Proceeds with attaching to the target actor: clears `bNeedsReattach` and `bNeedsUpdateTransform`, assigns the
     world's scene to `Scene` and sets `Owner` to the target actor (matching `NATIVE_ATTACH_MESH_TO_PICKUP.md`), sets
     parent transform and lighting, attaches to the scene, appends the component to the target actor's `Components`
     (with no duplicate check), and notifies the scene manager for primitive components.

- **Recommended `ParityMode::Off` implementation:**
  - Replace `ATTACH_DETACH` (`NotRead`) by performing detach cleanup before attaching when `bAttached` is set:
    - If `Owner` is present, remove every occurrence of the component from the prior owner's `Components`, AND either
      perform nested `SkeletalMeshComponent.Attachments` detach plus `ParentAnimComponent` cleanup (when the detached
      component is a `SkeletalMeshComponent`) per `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.5, OR explicitly
      refuse write-free with `NotYet::layer_absent("nested skeletal component detach", "scene detach", ...)` whenever any
      skeletal mesh component on the prior owner still holds the component in `Attachments` so no stale `Attachments`
      entry or `ParentAnimComponent` is left behind.
    - Clear `bAttached`, prior `Owner`, and `Scene` (for both owned and ownerless components), then run the existing
      empty-scene attach writes (clearing `bNeedsReattach` and `bNeedsUpdateTransform`, setting `Owner` to the target
      actor, and appending to the target actor's `Components`).

---

## 2. Immediate component updates vs deferred reattach and transform updates (`component_setters.rs`, `particle_activation.rs`, `pickup_rb.rs`)

Covers **12 sites** across three files, separated into **immediate** component and activation updates
(`particle_activation.rs:362, 365, 621`) and **deferred** reattach/transform requests (`component_setters.rs:163, 176,
271`, `particle_activation.rs:509, 513, 523, 525`, `pickup_rb.rs:245, 252`).

### 2.1 Immediate component update (`particle_activation.rs:362, 365`) and activation ownerless transform update (`particle_activation.rs:621`)

- **Immediate `conditional_update` (`particle_activation.rs:362, 365`)** (UNVERIFIED in game):
  - During `SetTemplate` and `ActivateSystem`, when the particle component is updated directly on its owner
    (`conditional_update`), the reattach branch is reached whenever the component is already attached and
    `bNeedsReattach` is set — **regardless of whether `Owner` is static or has ticking disabled**.
  - **Call-site reachability note:** both current callers of `conditional_update` (`SetTemplate` and `ActivateSystem`)
    only enter it when an `Owner` is already present, so the ownerless stop at `particle_activation.rs:365` is
    unreachable through those callers (it acts as a defensive guard for an ownerless attached component with a non-zero
    `Scene`).
  - **Owned (`particle_activation.rs:362`)** (and defensively ownerless with non-zero `Scene` at `:365`): detaches with
    reattach pending, clears and restores `Scene` and `Owner`, reattaches to `Scene`, clears both `bNeedsReattach` and
    `bNeedsUpdateTransform`, and refreshes scene/render proxies.
- **Later ownerless activation transform update (`particle_activation.rs:621`)** (UNVERIFIED in game):
  - Distinct from `BeginDeferredUpdateTransform` (`particle_activation.rs:525`): reached later in `ActivateSystem`
    (after `InitializeSystem` and `bHasBeenActivated`) **only** when `Owner` is absent, `bAttached` is set, and
    `bWasDeactivated` was previously set; refreshes bounds and render/scene transforms and clears
    `bNeedsUpdateTransform`.
- **Recommended `ParityMode::Off` contract (distinct from deferred paths):**
  - Do not gate `particle_activation.rs:362` on the static/tick-disabled owner predicate, and keep
    `particle_activation.rs:621` separate from `BeginDeferredUpdateTransform` (`L525`).
  - Under the empty headless scene layer (`HeadlessPresentation`), clear `bNeedsReattach` and `bNeedsUpdateTransform` on
    the component while preserving `Owner` for `L362` (and clear `bNeedsUpdateTransform` for `L621`); without
    `HeadlessPresentation` (or when strict scene-proxy fidelity is requested), reclassify `L362`, `L365`, and `L621`
    from `NotRead` to `LayerAbsent("scene/render layer")`.

### 2.2 Deferred reattach and deferred transform updates (`component_setters.rs:163, 176, 271`, `particle_activation.rs:509, 513, 523, 525`, `pickup_rb.rs:245, 252`)

- **`ActorComponent.BeginDeferredReattach()`** (UNVERIFIED in game):
  1. Sets `bNeedsReattach` to `true`.
  2. **Without an `Owner` (`REATTACH_SCENE`, `component_setters.rs:176`, `particle_activation.rs:513`, `pickup_rb.rs:252`):**
     performs a scoped reattach whenever the component is attached (or does not recreate its proxy on transform updates)
     and holds a non-zero `Scene`: detaches with reattach pending, saves and clears `Scene` and `Owner`, immediately
     restores `Scene` and `Owner`, reattaches to `Scene`, and notifies the scene manager for primitive components.
     Reflected gameplay state is unchanged (`Scene` and `Owner` end as they started and `bNeedsReattach` remains `true`);
     this is pure render/scene proxy recreation.
  3. **With an `Owner` (`REATTACH_OWNER`, `component_setters.rs:163`, `particle_activation.rs:509`, `pickup_rb.rs:245`):**
     checks whether `Owner` is static (`bStatic`) or has ticking disabled (`bTickIsDisabled`) while remaining live and
     non-template (neither marked `bDeleteMe`, pending kill, nor a template object). When that predicate holds, invokes
     **`Owner.ForceUpdateComponents(false)`**, which computes `Owner`'s local-to-world transform and lighting vector and
     walks `Owner.Components` in index order, updating each non-null component with collision updates disabled:
     - Attached components marked `bNeedsReattach` detach with reattach pending, clear `Scene` and `Owner`, and reattach
       (clearing `bNeedsReattach` and `bNeedsUpdateTransform`, restoring `Scene` and `Owner`, and re-registering proxies).
     - Attached components marked only `bNeedsUpdateTransform` refresh their transform and bounds and clear
       `bNeedsUpdateTransform`.
     - Unattached components attach (clearing `bNeedsReattach` and `bNeedsUpdateTransform` and setting `Scene` and
       `Owner`).
     - Each updated component then runs its non-collision post-update hook.

- **`ActorComponent.BeginDeferredUpdateTransform()`** (UNVERIFIED in game):
  1. Sets `bNeedsUpdateTransform` to `true`.
  2. **Without an `Owner` (`D`, `component_setters.rs:271`, `particle_activation.rs:525`):** when `bAttached` is set,
     refreshes bounds and scene/physics transform and clears `bNeedsUpdateTransform` (pure render/scene transform update).
  3. **With an `Owner` (`C2`, `particle_activation.rs:523`):** tests the exact same static/tick-disabled live non-template
     owner predicate as `BeginDeferredReattach` and invokes **`Owner.ForceUpdateComponents(false)`**.

- **Recommended `ParityMode::Off` implementation:**
  - Reserve the static/tick-disabled live non-template owner predicate strictly for these deferred paths.
  - Under the empty headless scene layer (`HeadlessPresentation`, generalizing hub ruling R3 from decision `2026-12-05-06`):
    - **`REATTACH_OWNER` / `C2`:** walk `Owner.Components` in index order and clear `bNeedsReattach` and
      `bNeedsUpdateTransform` on each non-null component (matching `ForceUpdateComponents(false)`'s reflected flag
      updates with zero render/physics proxy calls); otherwise reclassify from `NotRead` to
      `LayerAbsent("scene/render layer")`.
    - **`REATTACH_SCENE` / `D`:** reclassify from `NotRead` to `LayerAbsent("scene/render layer")` (or under
      `HeadlessPresentation`, keep `bNeedsReattach` set for `REATTACH_SCENE` and clear `bNeedsUpdateTransform` for `D`).

---

## 3. `ParticleSystemComponent` unread branches (`crates/ow-inventory/src/attach_mesh/particle_activation.rs`)

### 3.1 `LoopingAkPlayingInfo` predicate (`particle_activation.rs:423`, `LOOPING_UNREAD`)

- **Native behavior** inside `ParticleSystemComponent.StopAudio` (UNVERIFIED in game):
  - Inspects `LoopingAkPlayingInfo` (holding `SourceComponent` and `AkPlayingId`): considers a looping sound active only
    when `SourceComponent` is non-null, `AkPlayingId` is non-zero, and `SourceComponent.IsPlaying` confirms playback for
    that id.
  - Whenever `AkPlayingId` is `0` (even with a non-null `SourceComponent`), no looping sound is considered active and no
    audio stop event is posted.
  - Afterward, `StopAudio` unconditionally clears `bStartEventPlayed` and zeroes both fields of `LoopingAkPlayingInfo`.
- **Recommended `ParityMode::Off` change:** remove `LOOPING_UNREAD` (`NotRead`) at `particle_activation.rs:423`; require
  both a non-zero `AkPlayingId` and a non-null `SourceComponent` before refusing with `LayerAbsent("an audio layer")`,
  allowing zero `AkPlayingId` to zero `LoopingAkPlayingInfo` and clear `bStartEventPlayed` cleanly.

### 3.2 PhysX template swap (`particle_activation.rs:450`, `PHYSX`)

- Already read in `NATIVE_PARTICLE_ACTIVATION.md` section 2 step 1: `SetTemplate` queries `GetPhysxParticleSystem` on the
  incoming template, substituting `PhysxParticleSystemRef` when `bLoadIfPhysXLevelN` matches the machine's PhysX tier
  (`0`, `1`, or `2`).
- **Recommended `ParityMode::Off` change:** reclassify from `NotRead` to `LayerAbsent("PhysX / rendering config")` or
  add an optional PhysX tier setting to `ParticleEngineFlags` (with PhysX disabled leaving the incoming template
  unchanged).

### 3.3 `ParticleSystemComponent.SetTemplate(None)` (`particle_activation.rs:703`)

- **Native behavior when clearing the template to `None`** (UNVERIFIED in game):
  1. Skips the PhysX template swap and post-load.
  2. When particles are disallowed outside the editor, clears `Template` to `None` and returns immediately.
  3. Sets `bIsViewRelevanceDirty` to `true`, skips the owner conditional update, and clears `bWasCompleted`.
  4. When the receiver is not a template object, resets active particle state (`ResetParticles` with whether the template
     changed from a prior non-null template): frees emitter instances (`LayerAbsent` if non-empty), clears `SMComponents`
     and `SMMaterialInterfaces` when the template changed, clears `bIsActive`, and runs `StopAudio` against the previous
     template.
  5. Clears `Template` to `None`, clears `bAcceptsLights`, resets `WarmupTime` to `0.0`, and returns without activating,
     initializing, adjusting LOD settings, or requesting deferred reattach.
- **Recommended `ParityMode::Off` change:** implement the null-template sequence above directly at
  `particle_activation.rs:703`, removing `NotRead`.

### 3.4 `ParticleSystemComponent.ActivateSystem` with null `Template` (`particle_activation.rs:756`)

- **Native behavior when `Template` is `None`** (UNVERIFIED in game):
  - **Template objects:** returns immediately with no state changes.
  - **Particles disallowed or detail-mode gated:** when particles are disallowed or the component's `DetailMode` exceeds
    the active system detail mode, skips activation work and only stamps `LastRenderTime` with `WorldInfo.TimeSeconds`.
  - **Activation flags and skipped template setup:** when requested by `bFlagAsJustAttached`, sets `bJustAttached` to
    `true`. All template-dependent delay and audio teardown steps (`EmitterDelay`, `AudioEventDelay`, and `StopAudio`)
    are skipped when `Template` is `None`. Records whether `bWasDeactivated` was set before clearing `bWasCompleted`,
    `bSuppressSpawning`, and `bWasDeactivated`, and setting `bIsActive` to `true`.
  - **Deferred transform and initialization:** when no render proxy exists, requests a deferred transform update. When
    `EmitterInstances` is empty (or in the editor), runs the null-template initialization path (allocating no instances
    and zeroing `AccumTickTime` to `0.0` when `bAttached` is set); non-empty `EmitterInstances` requires a particle
    simulation layer (`LayerAbsent("a particle simulation layer")`). Marks `bHasBeenActivated` as `true`.
  - **Owner update, LOD selection, and warmup:** runs the owner conditional update (or, when ownerless and `bAttached`,
    performs the transform update if `bWasDeactivated` was previously set). With `Template` absent, automatic LOD
    selection applies only when `bOverrideLODMethod` is set and `LODMethod` is not `1` (fixed), resolving to LOD level
    `0` without reading a player view; if forced to the lowest LOD, sets `bOverrideLODMethod` to `true`, sets `LODMethod`
    to `1`, and applies LOD level `0`. If `WarmupTime` is non-zero, requires a particle simulation layer (`LayerAbsent`).
    Finally zeroes `AccumTickTime` to `0.0`, performs render/audio bookkeeping, and stamps `LastRenderTime` with
    `WorldInfo.TimeSeconds`.
- **Recommended `ParityMode::Off` change:** remove `NotRead` at `particle_activation.rs:756` and allow `activate_with`
  to accept an optional `Template`, skipping the template-only reads and delay/audio steps when `Template` is `None`.

---

## 4. `WillowPickup.SpawnPickupParticles` and `InitializePickupForRBPhysics` (`pickup_particles.rs`, `pickup_rb.rs`)

### 4.1 `WillowPickup.SpawnPickupParticles()` (`pickup_particles.rs:252, 315`)

- **Null `PickupParticles` (`PARTICLES_REMOVAL`, `pickup_particles.rs:252`)** (UNVERIFIED in game):
  - Calls `DestroyPickupParticles` and returns immediately: when `PickupParticleComponent` is non-null, detaches it via
    `DetachComponent` (removing all copies from `Components`, detaching, and clearing `Owner` and `Scene`) and clears
    `PickupParticleComponent` to `None` (consistent with `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.8).
  - **Recommended Off change:** replace `NotRead` with calling the existing `DestroyPickupParticles` / `DetachComponent`
    path.

- **`RARITY_Rainbow` (`A`, `pickup_particles.rs:315`)** (UNVERIFIED in game):
  - When `GlobalsDefinition` exists and `GlobalsDefinition.GetRarityRating` on `InventoryRarityLevel` equals
    `RARITY_Rainbow` (enum value `7`):
    1. Checks a static cache for `GD_AnemonePackageDef.ItemSetDef_Anemone` (`DownloadableItemSetDefinition`, from the
       *Commander Lilith & the Fight for Sanctuary* DLC); if not yet cached, attempts to load it by name via
       `StaticLoadObject`.
    2. When the cached `ItemSetDef_Anemone` is present and its `RainbowRarityLocatorStickOverride` (`ParticleSystem`)
       field is non-null, passes `RainbowRarityLocatorStickOverride` to `SetTemplate` instead of `PickupParticles`.
    3. Otherwise (DLC not installed, load failed, or override field is `None`), falls back to `PickupParticles`.
  - **Recommended Off change:** replace `NotRead` by checking whether `GD_AnemonePackageDef.ItemSetDef_Anemone` is
    preloaded/resident: if resident and `RainbowRarityLocatorStickOverride` is non-null, use it; if the DLC package is
    not installed, fall back to `PickupParticles`; if the DLC package is installed but not preloaded, refuse as
    `NotYet::layer_absent("ow-defs", ...)`.

### 4.2 `WillowPickup.InitializePickupForRBPhysics()` without a `PhysicsAsset` (`pickup_rb.rs:258`, `NO_ASSET`)

- **Native behavior** (UNVERIFIED in game):
  - When `CollisionComponent` is not a `SkeletalMeshComponent`, or `Inventory`, `Inventory.GetInventoryDefinition()`, or
    `InventoryDefinition.PhysicsAsset` is absent:
    - Calls `InitializeRBPhysics`, which dispatches to **`Actor.InitRBPhys`** (recorded via native analysis in
      `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` section 4.8 and decision `2026-12-04-32`, UNVERIFIED in the running game
      — pure PhysX rigid-body setup with zero script-visible writes when no physics scene exists).
    - Execution then continues through the remaining pickup setup steps: copies `DropImpactEffectMax`,
      `DropImpactEffectDelay`, `DropImpactEffectVelocityAkRtpc`, and `DropImpactEffectThreshold`, enables
      `bNotifyRigidBodyCollision`, configures `RBChannel` and the nine `RBCollideWithChannels` bits, sets physics to
      `PHYS_RigidBody`, applies spin draws or `Torque` (clearing `bTorqueTemporary` when used), and starts the
      `EnableRagdollCollision` timer.
- **Recommended `ParityMode::Off` change:** replace `NO_ASSET` (`NotRead`) at `pickup_rb.rs:258` with
  `NotYet::layer_absent("a physics layer (rigid bodies)")` by default. Apply the logged at-rest physics no-op exception
  **strictly within decision `2026-12-04-32` R3's approved scope** (non-skeletal or no-`PhysicsAsset` `WillowItem`
  pickups on L5 when `#574`'s explicit pickup-at-rest Off setting is enabled): only in that approved R3 case, skip the
  skeletal physics-asset writes (`PhysicsWeight`, `PhysicsAsset`, `bHasPhysicsAssetInstance`), log the physics-layer
  at-rest note for `InitializeRBPhysics`, and run the remaining non-physics writes. Outside that approved R3 scope (or
  whenever the at-rest setting is disabled), keep the `LayerAbsent("a physics layer (rigid bodies)")` refusal.

---

## 5. `SkeletalMeshComponent.ForceSkelUpdate`, `PrimitiveComponent.SetActorCollision`, and `FindAnimNode` / `FindSkelControl` (`crates/ow-world/src/world/`)

### 5.1 `SkeletalMeshComponent.ForceSkelUpdate()` when `bAttached` is set (`bone_transform.rs:67`, `FORCE_ATTACHED`)

- **Native behavior** (UNVERIFIED in game):
  1. When `bAttached` is clear, returns immediately (already implemented).
  2. Saves `LastRenderTime` and temporarily stamps it with `WorldInfo.TimeSeconds` so visibility checks treat the mesh as
     rendered this frame.
  3. When the owner's level is visible/active (`ShouldTickAnimNodes`), `Animations` is present, and `ParentAnimComponent`
     is absent:
     - Runs zero-dt `TickAnimNodes`: updates `AnimTickArray` weights, flips `bRelevant` (firing `OnBecomeRelevant` /
       `OnCeaseRelevant` notifications), ticks each relevant node with delta time `0.0`, ticks non-tree `AnimTickArray`
       entries, and ticks `SkelControl`s with delta time `0.0`.
     - Runs zero-dt `TickMorphTargets` to update active morph targets if present.
  4. Runs `UpdateLOD` (selecting skeletal mesh LOD from camera/render settings), zero-dt `UpdateSkelPose` with child-bone
     ignoring enabled (evaluating `LocalAtoms` / `SpaceBases`, updating attached sockets/components, and blending physics
     when `PhysicsAssetInstance` is present), and `ConditionalUpdateTransform` (updating bounds and scene/render
     transforms).
  5. Removes the component from the world's deferred skeletal-update queue and clears its pending deferred-update flag if
     set.
  6. Restores the saved `LastRenderTime`.
- **Recommended `ParityMode::Off` change:** replace `FORCE_ATTACHED` (`NotRead`) by preserving `LastRenderTime` across
  the update (stamping `WorldInfo.TimeSeconds` during the update and restoring the saved value afterward), routing step 3
  through `world::tree_ticks` (zero-dt) when `Animations` is present and `ParentAnimComponent` is absent, routing pose
  evaluation through `world::skeletal` when installed, and classifying render LOD, skinning, and deferred-queue cleanup
  as `LayerAbsent("bone-transform / render layer")` (or `HeadlessPresentation` when no render layer is attached).

### 5.2 `PrimitiveComponent.SetActorCollision` owner step (`collision_setters.rs:152`, `OWNER_STEP`)

- **Native behavior** (UNVERIFIED in game):
  - When `CollideActors` changes to `true` while `AlwaysCheckCollision` is `true` and `Owner` is present, invokes
    **`Owner.FindTouchingActors`** (already noted in `NATIVE_LINK1_TAIL_SETTERS.md` and matching the spatial overlap
    query documented in `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` section 3): queries the world's spatial actor
    collision hash at the owner's location and rotation, adds newly overlapping actors to `Touching` and dispatches
    `Touch`, and removes ended overlaps with `EndTouch`. When both the collision hash and `Touching` are empty, this
    produces zero writes and zero events.
- **Recommended `ParityMode::Off` change:** reclassify `collision_setters.rs:152` from `NotYet::not_read` to
  `NotYet::layer_absent("PrimitiveComponent.SetActorCollision: Owner.FindTouchingActors", "spatial collision", ...)` (or
  invoke the spatial overlap query when the spatial collision service is active).

### 5.3 `SkeletalMeshComponent.FindAnimNode` (`GATHER`) and `FindSkelControl` (`FOREIGN`) (`tree_lookup.rs:153, 158, 180, 190`)

- **`FindAnimNode(NodeName)`** (UNVERIFIED in game):
  - `SkeletalMeshComponent.FindAnimNode` delegates directly to `Animations.FindAnimNode` (returning `None` when
    `Animations` is absent).
  - Inside `AnimNode.FindAnimNode`:
    1. **Fast path:** when `SkelComponent` is present, its `Animations` points to this root node, and `AnimTickArray` is
       non-empty, scans `AnimTickArray` in order and returns the first node whose `NodeName` matches the full requested
       name, or `None`.
    2. **Gather fallback (`GATHER`):** otherwise gathers all reachable nodes in depth-first pre-order using a
       per-traversal cycle-guard tag (`SearchTag`) via `GetNodes`: plain `AnimNode`s visit themselves once, while
       `AnimNodeBlendBase` / `AnimTree` nodes visit themselves once and then recurse through each non-null child's `Anim`
       reference in `Children` array order. Returns the first gathered node whose `NodeName` matches the full requested
       name, or `None`.
  - **No `Outer` or copy-membership check exists anywhere in native.**

- **`FindSkelControl(ControlName)`** (UNVERIFIED in game):
  - `SkeletalMeshComponent.FindSkelControl` casts `Animations` to `AnimTree` (returning `None` when `Animations` is
    absent or not an `AnimTree`) and delegates to `AnimTree.FindSkelControl`.
  - Inside `AnimTree.FindSkelControl`: returns `None` when the requested control name is `None`; otherwise walks
    `SkelControlLists` in array order and follows each entry's `ControlHead` and `NextControl` chain until `None`,
    returning the first control whose `ControlName` matches the full requested name, or `None`.
  - **No `Outer` or copy-membership check exists anywhere in native.**

- **Recommended `ParityMode::Off` change (`tree_lookup.rs:153, 158, 180, 190`):**
  - Remove both `GATHER` and `FOREIGN` `NotRead` stops and drop the artificial `Outer` / `TreeLookups` copy-membership
    restriction.
  - For `FindAnimNode`: use the `AnimTickArray` fast path when `SkelComponent` is present, points to `Animations`, and
    has a non-empty `AnimTickArray`; otherwise run a depth-first pre-order, cycle-guarded walk starting at `Animations`
    over `Children`'s `Anim` references and return the first match on `NodeName`.
  - For `FindSkelControl`: walk `SkelControlLists` (`ControlHead` and `NextControl` chains) directly on any resident
    `AnimTree`.

---

## 6. Load-free residency & harness-service guards (17 sites across 7 files)

The 17 listed residency and harness-service `NotRead` sites across 7 of the 10 target files were read in
`Borderlands2.exe` and observed to have **zero direct `LoadObject` calls** in native (every referenced definition,
component, template, and evaluator is assumed already resident in memory; UNVERIFIED in the running game):

- `attach_mesh.rs:296` (`plan_owner_no_see`: component not loaded)
- `component_setters.rs:158` (`REATTACH_OWNER_NOT_LOADED`)
- `particle_activation.rs:404, 677, 689` (`OLD_NOT_LOADED`/`T_NOT_LOADED`, `FLAGS` harness service, `require_resident_particle`)
- `pickup_particles.rs:140, 271, 322` (`UNLOADED_DEFINITION`, `G` `ParticlePreload` harness service, `B` template not loaded)
- `pickup_rb.rs:269` (`UNLOADED_DEFINITION`)
- `psc_color.rs:85` (`NOT_LOADED` — `ParticleSystemComponent.SetColorParameter` confirmed pure `InstanceParameters` scan/append with zero `LoadObject`)
- `equip/particle_effect.rs:106, 144, 218, 222, 225, 245` (`COLLECTION_NOT_LOADED`, `EVALUATOR_NOT_LOADED`, `EVALUATOR_CHILDREN_NOT_PROVEN`, `EVALUATOR_CODE_NOT_LOADED`):
  - Both `EffectCollectionDefinition.GetParticleEffect` and `FlagExpressionEvaluator.Evaluate` perform zero direct
    `LoadObject` calls in native. Per `NATIVE_FLAG_EXPRESSION_EVALUATE.md` sections 2–4, `FlagExpressionEvaluator.Evaluate`
    walks `FlagChain` (`Rule.FlagEvalConditional` entries holding `FlagEvalType`, `FlagDefinition`, and `TimeSeconds`
    initialization data), combines results with `FlagChainOperator` (`CEOP_Or` / `CEOP_And`) short-circuiting, resolves
    the context's `IRuleEngineOwner` / `RuleEngine` / `IFlagProvider` flag store, and on the definition path evaluates
    `FlagDefinition`'s `EvaluationExpression`, `ContextResolverChain`, and `ValueResolver`.
  - **Transitive load-freedom requirement for `particle_effect.rs:222` (`EVALUATOR_CHILDREN_NOT_PROVEN`):** because the
    current Off `FlagExpressionEvaluator` implementation can lazily load reached handles during evaluation, the absence
    of a direct native `LoadObject` call does **not** by itself make `particle_effect.rs:222` load-free. Before
    reclassifying `particle_effect.rs:222` from `NotRead` to `LayerAbsent("ow-defs")`, the implementer must extend
    `check_dispatch` (or `FlagExpressionEvaluator`'s read-only preflight) to verify transitively, without loading:
    1. every reachable `FlagChain` entry's `FlagDefinition`, nested `EvaluationExpression` evaluators (and their loaded
       `Evaluate` code), `ContextResolverChain` and `ValueResolver` objects, `TimeSeconds` initialization operands, and
       reachable context `RuleEngine` / `IFlagProvider` objects are already resident;
    2. **context-resolver output objects:** any object returned by a `ContextResolverChain` entry (which the Rust
       evaluator can otherwise lazily load) is already resident before evaluation; AND
    3. **`ObjectFunctionFlagValueResolver` class code:** the class code needed to resolve `FunctionCall` on the
       resolved object is already loaded (preventing lazy class-code loads during value resolution).
    Wherever load-freedom across any of these paths cannot be established write-free in preflight, **retain the
    write-free refusal** (refusing unloaded handles or class code before any evaluation runs).
- `bone_transform.rs:53` (`ForceSkelUpdate` / `UpdateAnimations` receiver not loaded)

**Recommended `ParityMode::Off` change:** reclassify the 16 pure residency/harness guards from `NotYet::not_read` to
`NotYet::layer_absent("ow-defs", ...)` / `NotYet::layer_absent("harness / world setup", ...)`, and reclassify
`equip/particle_effect.rs:222` to `NotYet::layer_absent("ow-defs", ...)` only alongside the full transitive residency
and loaded-code preflight above (retaining the write-free refusal wherever load-freedom cannot be established).

---

## 7. Workspace-wide `NotRead` sanity census (`origin/main` `46d458852`)

A non-comment grep (`NotYet::not_read` / `Missing::NotRead` / `not_read(`) across `crates/` (excluding `*test*` /
`*_tests.rs`) on `origin/main` (`46d458852`) finds **1,114 literal call sites across 204 production files** — reflecting
that the recent analyst wave (including this batch `2026-12-05-119`) is still awaiting Off implementer lanes to land on
`main`, alongside non-simulation asset/host/error-type files (`ow-assets`, `ow-host`, `ow-core/src/notyet.rs`, `ow-defs`,
`ow-object`). Analysis of the 44 listed `NotRead` sites across these 10 target files is recorded here (runtime refusals
remain on `main` until Off implementer lanes land).

---

## 8. Live bl-sdk confirmation plan (not yet run; no real-game session granted)

1. **`HideBoneByName` (non-root bone AND root-index exception):**
   - Drop or spawn a weapon whose `WeaponTypeDefinition` sets `BoneToHideOnMesh` (a non-root bone) and inspect
     `SkeletalMeshComponent.BoneVisibilityStates` before and after (expect `2` `BVS_ExplicitlyHidden` on the target bone
     and `0` `BVS_HiddenByParent` on its descendants).
   - Also call `HideBoneByName` on the skeleton's root bone (bone index `0`, with `PhysBodyOption` set to `0` `PBO_None`)
     and inspect direct children whose parent index is `0` (expect bone `0` to be `2` `BVS_ExplicitlyHidden` while direct
     children with parent index `0` remain `1` `BVS_Visible`, confirming the native non-zero parent-index guard).
2. **`AttachComponent` on an already-attached component (including nested skeletal attachments):** call
   `ActorB.AttachComponent(Comp)` while `Comp` is attached to `ActorA` (both directly in `ActorA.Components` and nested
   inside a `SkeletalMeshComponent.Attachments` entry on `ActorA`); confirm `Comp` is removed from `ActorA.Components`
   (or the skeletal mesh's `Attachments`, with `ParentAnimComponent` cleared when `Comp` is a `SkeletalMeshComponent`),
   `Comp.Owner` becomes `ActorB`, and `Comp` is appended to `ActorB.Components`.
3. **Immediate vs deferred reattach / transform update:** call `SetHidden` / `SetAbsolute` on a component owned by a
   static (`bStatic`) or tick-disabled (`bTickIsDisabled`) actor and confirm `bNeedsReattach` / `bNeedsUpdateTransform`
   clears immediately via `ForceUpdateComponents(false)`, and separately call `SetTemplate` on an already-attached
   component with `bNeedsReattach` set on a normal ticking actor to confirm immediate `conditional_update` reattach runs
   independent of tick flags.
4. **`ParticleSystemComponent` (`SetTemplate(None)` and `ActivateSystem` with null `Template`):**
   - Use a live non-template `ParticleSystemComponent` (not a `Default__*` template object) in a world where particles
     are enabled and the component's `DetailMode` is less than or equal to the active system detail mode, starting from
     an active non-null template with `bAcceptsLights` set and non-zero `WarmupTime`.
   - Call `SetTemplate(None)` and confirm `Template` becomes `None`, `bAcceptsLights` clears to `false`, `WarmupTime`
     zeroes to `0.0`, and `bIsActive` clears to `false`.
   - Set a distinctive non-zero `EmitterDelay` and call `ActivateSystem(true)` while `Template` is `None` (same live
     non-template component, particles enabled, detail mode passing); confirm `bJustAttached`, `bIsActive`, and
     `bHasBeenActivated` become `true`, `EmitterDelay` remains untouched, `AccumTickTime` zeroes to `0.0`, and
     `LastRenderTime` updates to `WorldInfo.TimeSeconds`.
5. **`WillowPickup.SpawnPickupParticles`:** call with `PickupParticles` set to `None` (expect `PickupParticleComponent`
   cleared to `None` and removed from `Components`), and on a `RARITY_Rainbow` pickup with Fight for Sanctuary installed
   (expect `GD_AnemonePackageDef.ItemSetDef_Anemone.RainbowRarityLocatorStickOverride`).
6. **`WillowPickup.InitializePickupForRBPhysics`:** call on a pickup whose `InventoryDefinition.PhysicsAsset` is `None`
   (e.g. a non-skeletal `WillowItem` drop); confirm `InitializeRBPhysics` runs and `Physics` becomes `PHYS_RigidBody`.
7. **`SkeletalMeshComponent.ForceSkelUpdate`:** hook on an attached skeletal mesh component and verify `LastRenderTime`
   is preserved across the call while `SpaceBases` and `AnimTree` node weights update.
8. **`PrimitiveComponent.SetActorCollision`:** toggle `CollideActors` to `true` with `AlwaysCheckCollision` set on an
   overlapping actor and verify `Touch` fires via `Owner.FindTouchingActors`.
9. **`FindAnimNode` / `FindSkelControl`:** call `FindAnimNode` when `AnimTickArray` is empty (expect the pre-order
   `GetNodes` result) and `FindSkelControl` on a component referencing a shared/foreign `AnimTree` (expect the matching
   control to be returned).
