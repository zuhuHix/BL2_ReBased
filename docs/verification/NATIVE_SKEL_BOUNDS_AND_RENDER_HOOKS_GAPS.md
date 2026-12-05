# Skeletal bounds (`skeletal_bounds.rs`) and body-composition render hooks (`render_hooks.rs`) gaps (2026-12-05)

AI-assisted (Antigravity). Analyst lane `ANALYST-SKEL-BOUNDS-AND-RENDER-HOOKS-GAPS`, placeholder decision
`docs/decisions/2026-12/2026-12-05-NNN-native-skel-bounds-and-render-hooks-gaps.md`. Clean-room analyst only: no
runtime code is edited here; a separate implementer lane implements these contracts from this note alone.

**Sources:**
- `Borderlands2.exe`, read locally with the project's Ghidra 12.1.4 tooling (`tools/ghidra/run.ps1 -ReadOnly`, under the
  machine lock `tools/ue_lock.ps1`) and a read-only local PE vtable census;
- the nine cooked code packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `AkAudio`, `IpDrv`,
  `OnlineSubsystemSteamworks`, `GearboxFramework`, `WillowGame`), read with `tools/ghidra/class_layout.py` and
  `research/script_disasm.py`.

Raw decompiler and inspection output stays under ignored `local/analysis/`. This document is written in our own words:
no decompiler output, pseudo-code, addresses, offsets, bit positions, storage widths, vtable indices or listing
structure appear here. **Every rule in this document is UNVERIFIED in the running game** (no live `bl-sdk` session was
run).

**Scope.** This note closes every remaining behavioural `NotRead` stop in two `ow-world` modules:
- `crates/ow-world/src/world/skeletal_bounds.rs` (9 `NotRead` sites: 8 behavioural sites resolved or reclassified to
  their exact `LayerAbsent` / `VmError::Script` boundary; 1 intentional Hub port guard `TEMPLATE` documented and kept
  until `new` applies templates);
- `crates/ow-world/src/world/render_hooks.rs` (11 `NotRead` sites: 3 behavioural sites closed across full class
  censuses, 1 reclassified to `LayerAbsent`, and 7 VM loader/setup guards kept unchanged).

It extends [NATIVE_COMPONENT_BOUNDS.md](NATIVE_COMPONENT_BOUNDS.md) (section 9) and
[NATIVE_BODYCOMP_RENDER_HOOKS.md](NATIVE_BODYCOMP_RENDER_HOOKS.md) (sections 6 and 7).

---

## 0. Complete `NotRead` disposition map

### 0.1 `crates/ow-world/src/world/skeletal_bounds.rs` (9 sites)

| Line | Guard / constant | Kind | Disposition | Section |
|---|---|---|---|---|
| 117 | `SLEEPING` (sleeping rigid body's owner test) | Behavioural | **Closed:** the unread test is `GWorld.HasBegunPlay()` (`WorldInfo.bBegunPlay`); when true (sleeping body keeps previous bounds), reclassify to `LayerAbsent(BOUNDS_LAYER)` | Section 1.1 |
| 122 | `SKIP_POSE` (`bSkipUpdateSkelPose` keeps previous bounds) | Layer gap | **Reclassified:** native returns early keeping previous `Bounds` -> `LayerAbsent(BOUNDS_LAYER)` | Section 1.2 |
| 126 | `DETAIL_MODE` (`DetailMode > 0`) | Behavioural | **Closed:** compares `DetailMode > GSystemSettings.DetailMode` (forces `visible = false` -> Source a when above engine detail mode; `DM_High` = 2 default PC harness input) | Section 1.3 |
| 138 | `HIDDEN_NO_MESH` (Source a with `SkeletalMesh == None`) | Behavioural | **Closed:** native dereferences `SkeletalMesh` without null check -> `VmError::Script` | Section 1.4 |
| 154 | `WORLD_TRANSFORM` (Source b non-simple transform) | Behavioural | **Closed:** exact `USkeletalMeshComponent::CalcLocalToWorld` and `FBoxSphereBounds::TransformBy` formula | Section 1.6 |
| 156 | `PARENT_ROOT` (Source b root offset) | Behavioural | **Closed:** adds `ParentAnimComponent.RootBoneTranslation` (not `this.RootBoneTranslation`), transforms by `this.LocalToWorld`, scales extent by `this.BoundsScale` | Section 1.5 |
| 177 | `TEMPLATE` (Source e, no `SkeletalMesh`) | Hub port guard | **Keep unchanged** until `new` applies component templates (native Source e is completely read: `PrimitiveComponent::UpdateBounds` sets origin 0, extent 262144, returns at once) | Section 1.8 |
| 264 | `WORLD_TRANSFORM` (Sources a/f non-simple transform) | Behavioural | **Closed:** exact `CalcLocalToWorld` and `TransformBy` formula | Section 1.6 |
| 267 | `PER_BONE` (`SpaceBases > 0 && PerPolyCollisionBones > 0`) | Behavioural + layer | **Closed / reclassified:** exact per-bone KDOP AABB transform and bounds union read -> `LayerAbsent("a skeletal mesh's per-poly bone KDOPs")` | Section 1.7 |

### 0.2 `crates/ow-world/src/world/render_hooks.rs` (11 sites)

| Line | Guard / constant | Kind | Disposition | Section |
|---|---|---|---|---|
| 137 | `NOT_SETTLED` (unloaded/failed template) | VM loader guard | **Keep unchanged** (a load is a write) | Section 2.4 |
| 145, 149 | `GEAR_INTERFACE` (interface class not resolved at setup) | VM setup guard | **Keep unchanged** | Section 2.4 |
| 169 | `GEAR_UNRESOLVED` (class interface entry unresolved) | VM loader guard | **Keep unchanged** | Section 2.4 |
| 234 | `NOT_LOADED` (hook 2 unloaded `Controller`) | VM loader guard | **Keep unchanged** (apply to unloaded `PlayerCamera` too) | Section 2.4 |
| 240 | `PAWN_NOT_LOADED` (`IsPlayerPawn` receiver unloaded) | VM loader guard | **Keep unchanged** | Section 2.4 |
| 246 | `PAWN_CONTROLLER_NOT_LOADED` (`IsPlayerPawn` `Controller` unloaded) | VM loader guard | **Keep unchanged** | Section 2.4 |
| 249 | `PAWN_UNLISTED` (`IsPlayerPawn` unlisted native class) | Behavioural | **Closed:** full 21-class `Pawn` census (only 2 native bodies across all 21 classes) | Section 2.1 |
| 304 | `PAWN_TEST` (hook 2 unlisted pawn class) | Behavioural | **Closed:** same 21-class `Pawn` census | Section 2.1 |
| 327 | `CAMERA_TEST` (`UsingFirstPersonCamera` non-Willow PC) | Behavioural | **Closed:** full 7-class `PlayerController` census (only 2 native bodies; base reads `PlayerCamera.CameraStyle == 'FirstPerson'` and `Player.IsA(LocalPlayer)`) | Section 2.2 |
| 392 | `STATIC_LIGHTMAP` (`StaticMeshComponent.LODData[0].LightMap`) | Layer gap | **Reclassified:** native rule already read; undecoded native bulk `LODData` -> `LayerAbsent("a static mesh component's LOD lightmap data")` | Section 2.3 |

---

## 1. `USkeletalMeshComponent::UpdateBounds` and `CalcLocalToWorld` (`skeletal_bounds.rs`)

**Status:** UNVERIFIED in game.

### 1.1 Step 1 (`SLEEPING`) — the unread test is `WorldInfo.bBegunPlay`

In [NATIVE_COMPONENT_BOUNDS.md](NATIVE_COMPONENT_BOUNDS.md) section 9.3 step 1, `USkeletalMeshComponent::UpdateBounds`
returns early (keeping its previous `Bounds`) when `Owner != None`, `Owner.Physics == PHYS_RigidBody`,
`FramesPhysicsAsleep > 5`, and an unidentified test passes.

Reading the call site and callee proves that the test is **`GWorld.HasBegunPlay()`**: it checks that the world's
persistent level has a non-null `WorldInfo` (first actor of the persistent level) whose **`bBegunPlay`** bool property
is true. It is **not** a physics-state property on `Owner`.

**`ParityMode::Off` contract:**
- Check `WorldInfo.bBegunPlay` (already maintained by `ow-world`; `false` when no world or play has not begun).
- If `!bBegunPlay`, or `Owner == None`, or `Owner.Physics != PHYS_RigidBody`, or `FramesPhysicsAsleep <= 5`: the early
  return does **not** trigger; continue to step 2 with no refusal.
- If all four hold (`bBegunPlay && Owner.Physics == PHYS_RigidBody && FramesPhysicsAsleep > 5`): the native keeps its
  previously stored `Bounds`, which the port does not store. Refuse with **`NotYet { LayerAbsent(BOUNDS_LAYER) }`**
  (layer `"a primitive component's stored bounds"`), closing `SLEEPING`.

### 1.2 Step 2 (`SKIP_POSE`) — early return keeping previous `Bounds`

When `bSkipUpdateSkelPose` is true, `USkeletalMeshComponent::UpdateBounds` immediately returns without writing
`Bounds`, preserving whatever `Bounds` the component previously held. There is no unread logic here; because the port
stores no previous `Bounds`, reclassify `SKIP_POSE` from `NotRead` to **`NotYet { LayerAbsent(BOUNDS_LAYER) }`**.

### 1.3 Step 3 (`DETAIL_MODE`) — comparison against `GSystemSettings.DetailMode`

`UpdateBounds` compares the component's `DetailMode` byte (`Engine.Scene.EDetailMode`: `DM_Low = 0`, `DM_Medium = 1`,
`DM_High = 2`) against the engine's global detail-mode setting (`GSystemSettings.DetailMode`):
- If `(int)DetailMode > GSystemSettings.DetailMode`, the component is forced **`visible = false`** (so step 4 enters
  Source a, using the mesh's fixed stored bounds).
- Otherwise (in game, where `GIsGame` is true and `GIsEditor` is false), `visible` is
  `(!HiddenGame && (Owner == None || !Owner.bHidden || bIgnoreOwnerHidden)) || bCastHiddenShadow`.

**`ParityMode::Off` contract:** treat the engine's detail mode as a logged **UNVERIFIED** PC harness constant
`DM_High` (`2`, the default PC detail mode, matching `GIsGame = true` / `GIsEditor = false` in
[NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md), or configurable on the world if a test overrides it).
When `DetailMode` is greater than that setting, set `visible = false` (routing to Source a); otherwise evaluate
`visible` normally with no `DETAIL_MODE` refusal.

### 1.4 Source a (`HIDDEN_NO_MESH`) — unchecked `SkeletalMesh` dereference

Confirmed directly in `USkeletalMeshComponent::UpdateBounds`: when `!visible || bComponentUseFixedSkelBounds`, the
native reads `SkeletalMesh` and immediately reads the mesh's stored `Bounds` **with no null check**. A hidden or
fixed-bounds `SkeletalMeshComponent` with `SkeletalMesh == None` dereferences a null pointer in the game executable.

**`ParityMode::Off` contract:** replace `HIDDEN_NO_MESH` (`NotRead`) with `VmError::Script` ("Actor.GetBoundingCylinder:
hidden or fixed-bounds SkeletalMeshComponent has SkeletalMesh == None").

### 1.5 Source b (`PARENT_ROOT`) — uses `ParentAnimComponent.RootBoneTranslation`

Confirmed directly in `USkeletalMeshComponent::UpdateBounds`: when visible, `!bComponentUseFixedSkelBounds`, and
`ParentAnimComponent` is set with its own `bComponentUseFixedSkelBounds` true and a non-null `SkeletalMesh`:
- The local box origin is **`ParentAnimComponent.SkeletalMesh.Bounds.Origin + ParentAnimComponent.RootBoneTranslation`**
  (it adds the **parent** component's `RootBoneTranslation`, **not** `this.RootBoneTranslation`).
- That local box (`origin`, `ParentAnimComponent.SkeletalMesh.Bounds.BoxExtent`, `SphereRadius`) is transformed by
  **`this.LocalToWorld`** (section 1.6), then widened by any per-bone step on `this` (section 1.7), and finally its
  extent and radius are multiplied by **`this.BoundsScale`**.

**`ParityMode::Off` contract:** close `PARENT_ROOT` by reading `ParentAnimComponent.RootBoneTranslation` and passing
the parent mesh's stored bounds + parent root translation through the same `LocalToWorld` transform and `this.BoundsScale`
as Sources a and f.

### 1.6 `WORLD_TRANSFORM` — exact `LocalToWorld` and `FBoxSphereBounds::TransformBy` rules

Reading `UPrimitiveComponent::SetTransformedToWorld`, `USkeletalMeshComponent::SetTransformedToWorld`,
`USkeletalMeshComponent::CalcLocalToWorld`, and `USkeletalMeshComponent::UpdateBounds` gives the complete, exact
transform maths for Sources a, b, and f (using UE3 row-vector matrix convention `v_world = v_local * M`, where rows
`M[0]`, `M[1]`, `M[2]` are the transformed X, Y, Z basis axes and row `M[3]` is the translation):

1. **Parent matrix `M_parent` (`ParentToWorld`):**
   - For a component attached directly to its `Owner` (when `Owner == receiver` and not transform-driven by a parent
     skeletal attachment): `M_parent` is `Owner`'s actor `LocalToWorld`:
     `Scale(Owner.DrawScale * Owner.DrawScale3D) * Translation(-Owner.PrePivot) * Rotation(Owner.Rotation) *
     Translation(Owner.Location)`.
   - (If `Owner` is `None`, `M_parent` is the identity matrix. If `Owner != receiver` or `bTransformFromAnimParent != 0`
     with a `ParentAnimComponent`, `ParentToWorld` comes from a socket/bone attachment on the parent skeletal component
     -> refuse with `NotYet { LayerAbsent("a skeletal mesh component's bone transforms") }`.)
2. **Component `Absolute*` modifiers applied to `M_parent` (in exact order):**
   - If `AbsoluteTranslation` is true: zero row `M_parent[3][0..3] = (0, 0, 0)`.
   - If `AbsoluteScale` is true: normalize each of the three basis rows `M_parent[0]`, `M_parent[1]`, `M_parent[2]`
     whenever its squared length exceeds `1e-8` (removing parent scale).
   - If `AbsoluteRotation` is true: replace the upper 3x3 with a diagonal matrix containing the Euclidean lengths of rows
     `0`, `1`, and `2` (removing parent rotation while keeping remaining scale; if both `AbsoluteScale` and
     `AbsoluteRotation` are set, the upper 3x3 becomes identity).
3. **Component local matrix `M_comp`:**
   - Effective component scalar scale `s_comp`: `1.0` if `bRemoveRootBoneScale != 0` (`IntProperty` on
     `SkeletalMeshComponent`), else `Component.Scale`.
   - Component 3-axis scale: `(s_comp * Scale3D.X, s_comp * Scale3D.Y, s_comp * Scale3D.Z)`.
   - Rotation matrix `R(Component.Rotation)` using UE3 Euler angles (`Pitch` in `[0..65535]` -> `2*pi` around Y, `Yaw`
     around Z, `Roll` around X):
     - Row 0 (`X`): `(cos(Yaw)*cos(Pitch), sin(Yaw)*cos(Pitch), sin(Pitch)) * scale_x`
     - Row 1 (`Y`): `(sin(Pitch)*sin(Roll)*cos(Yaw) - cos(Roll)*sin(Yaw), sin(Pitch)*sin(Roll)*sin(Yaw) + cos(Roll)*cos(Yaw), -cos(Pitch)*sin(Roll)) * scale_y`
     - Row 2 (`Z`): `(-(cos(Roll)*sin(Pitch)*cos(Yaw) + sin(Roll)*sin(Yaw)), cos(Yaw)*sin(Roll) - cos(Roll)*sin(Pitch)*sin(Yaw), cos(Pitch)*cos(Roll)) * scale_z`
     - Row 3 (`W`): `(Translation.X, Translation.Y, Translation.Z, 1.0)`.
   - Compose `M = M_comp * M_parent`. Note that `Component.Translation` is transformed by `M_parent`'s upper 3x3 (so
     the owner's scale and rotation act on `Component.Translation`, whereas the component's own `Scale`/`Scale3D` do not).
4. **Skeletal mesh asset origin / rotation offset (`M_mesh`):**
   - When `SkeletalMesh != None` **and** `bForceRawOffset == 0` (`IntProperty` on `SkeletalMeshComponent`) **and**
     (`ParentAnimComponent == None` or `bTransformFromAnimParent == 0`):
     - Build `M_mesh = Translation(SkeletalMesh.Origin) * Rotation(SkeletalMesh.RotOrigin)` (the same mesh-asset fields
       already read in `skeletal_mesh.rs`, [NATIVE_SKELMESH_MESH_CHANGE.md](NATIVE_SKELMESH_MESH_CHANGE.md) step 11).
     - Left-multiply: **`LocalToWorld = M_mesh * M`**. (When `Origin == (0,0,0)` and `RotOrigin == (0,0,0)`, `M_mesh` is
       identity and `LocalToWorld == M`.)
5. **Transforming the stored box (`FBoxSphereBounds::TransformBy(LocalToWorld)`):**
   - Local origin `o = mesh.Bounds.Origin + root_bone_translation` (using `this.RootBoneTranslation` on Sources a/f,
     `ParentAnimComponent.RootBoneTranslation` on Source b).
   - World origin: `Origin[k] = o.x * M[0][k] + o.y * M[1][k] + o.z * M[2][k] + M[3][k]`.
   - World box extent (taking the per-axis maximum over all eight `(+/-ex, +/-ey, +/-ez)` corners):
     `BoxExtent[k] = |ex * M[0][k]| + |ey * M[1][k]| + |ez * M[2][k]|`.
   - Step 7 (`BoundsScale`): multiply `BoxExtent[k]` by `this.BoundsScale` (origin is not scaled, nothing is added).

**`ParityMode::Off` contract:** replace the `simple_transform` restriction and `WORLD_TRANSFORM` `NotRead` stops at
lines 154 and 264 with this full `LocalToWorld` + `TransformBy` calculation (validating the newly read properties:
`bRemoveRootBoneScale`, `bForceRawOffset`, `bTransformFromAnimParent`, `SkeletalMesh.Origin`, `SkeletalMesh.RotOrigin`;
refusing with `LayerAbsent` only if `Owner != receiver` or `bTransformFromAnimParent != 0` with a `ParentAnimComponent`).

### 1.7 Step 6 (`PER_BONE`) — per-poly collision bone KDOP union

Confirmed directly in `USkeletalMeshComponent::UpdateBounds`: after Sources a, b, c, d, or f (skipped on Source e),
when `SkeletalMesh != None` and `SpaceBases.len() > 0`, the native loops over `i = 0 .. SkeletalMesh.PerPolyBoneKDOPs.len() - 1`:
1. Looks up `bone_idx = SkeletalMesh.MatchRefBone(SkeletalMesh.PerPolyCollisionBones[i])`.
2. If `bone_idx != -1` and `PerPolyBoneKDOPs[i]` has non-empty KDOP nodes:
   - Computes `M_bone = GetBoneMatrix(bone_idx)` (composing `SpaceBases[bone_idx]` — or
     `ParentAnimComponent.SpaceBases[ParentBoneMap[bone_idx]]` when `ParentAnimComponent != None` — with
     `this.LocalToWorld`).
   - Skips this bone if `|det3x3(M_bone)| <= 0.0001`.
   - Transforms the 8 corners of `PerPolyBoneKDOPs[i]`'s local AABB (`Min..Max`) by `M_bone`, builds the world AABB of
     those 8 corners, and unions it into `this.Bounds` (`Bounds = Bounds + bone_world_box`).

Because `PerPolyBoneKDOPs` is cooked native collision tree data on `SkeletalMesh` that `ow-world`'s skeletal data layer
does not decode, reclassify `PER_BONE` (line 267) from `NotRead` to
**`NotYet { LayerAbsent("a skeletal mesh's per-poly bone KDOPs") }`** when `SpaceBases.len() > 0 &&
PerPolyCollisionBones.len() > 0`.

### 1.8 Source e (`TEMPLATE`, line 177) — Hub port guard

In the native, Source e (`SkeletalMesh == None` on a visible, non-fixed-bounds component with no parent/physics source)
is completely read: it calls `UPrimitiveComponent::UpdateBounds`, setting `Origin = (0, 0, 0)`,
`BoxExtent = (262144.0, 262144.0, 262144.0)`, `SphereRadius = sqrt(3) * 262144.0`, and returning immediately (skipping
per-bone union and `BoundsScale`).

`skeletal_bounds.rs:177` (`TEMPLATE`) is **not** an unread native gap — it is an intentional Hub guard (review r1 of
`#707`) protecting against the port's `new` ignoring component templates (which produces components with `SkeletalMesh ==
None` where the game had a template mesh). Keep `TEMPLATE` unchanged until `new` applies templates.

---

## 2. Body-composition render hooks and `Pawn.IsPlayerPawn` (`render_hooks.rs`)

**Status:** UNVERIFIED in game.

### 2.1 Complete 21-class census of `Pawn.IsPlayerPawn()` (`PAWN_TEST` and `PAWN_UNLISTED`)

Across all **21** classes in the `Engine.Pawn` hierarchy in the nine cooked packages (20 native classes plus 1
script-only class, `WillowGame.WillowVehicle_Turret`, which inherits `WillowVehicle`), `IsPlayerPawn()` has only
**two** native virtual implementations:

| Implementation | Classes (21 total) | Native behaviour |
|---|---|---|
| **`WillowPlayerPawn`** (1 class) | `WillowGame.WillowPlayerPawn` | Always returns **`true`** (does not read `Controller`) |
| **Base `Engine.Pawn`** (20 classes) | `Engine.Pawn`, `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`, `Engine.MatineePawn`, `Engine.Scout`, `Engine.Vehicle`, `Engine.SVehicle`, `WillowGame.WillowPawn`, `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, `WillowGame.DeployableTurretActor`, `WillowGame.WillowScout`, `WillowGame.WillowVehicleBase`, `WillowGame.WillowVehicle`, `WillowGame.WillowWeaponPawn`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_Turret`, `WillowGame.WillowVehicle_WheeledVehicle` | Returns **`Controller != None && Controller.bIsPlayer`** |

(Any non-`Pawn` `Engine.Actor` inherits `Actor::IsPlayerPawn()`, which returns `false`.)

**`ParityMode::Off` contract:**
- In `render_hooks::pawn_rule`:
  - If the receiver's class is `WillowGame.WillowPlayerPawn` (or a subclass of it): `PawnRule::Pass` (`true`).
  - Else if the receiver's class is `Engine.Pawn` (or any subclass of it): read `Controller` (`None` -> `Fail`; unloaded
    -> `ControllerNotLoaded`; resident -> `Controller.bIsPlayer`).
  - Else if the receiver's class is `Engine.Actor` (not a `Pawn`): `PawnRule::Fail` (`false`).
- This completely eliminates `PAWN_UNLISTED` (line 249) and `PAWN_TEST` (line 304) for every `Pawn` (and `Actor`) class
  in the game!

### 2.2 Complete 7-class census of `PlayerController.UsingFirstPersonCamera()` (`CAMERA_TEST`)

Across all **7** classes in the `Engine.PlayerController` hierarchy in the nine cooked packages (5 native classes plus
2 script-only classes: `Engine.Admin` extending `PlayerController`, and `WillowGame.WillowPendingLevelPlayerController`
extending `WillowPlayerController`), `UsingFirstPersonCamera()` has only **two** native virtual implementations:

| Implementation | Classes (7 total) | Native behaviour |
|---|---|---|
| **`WillowPlayerController`** (2 classes) | `WillowGame.WillowPlayerController`, `WillowGame.WillowPendingLevelPlayerController` | Returns **`!bBehindView && !bViewingThirdPersonMenu`** |
| **Base `Engine.PlayerController`** (5 classes) | `Engine.PlayerController`, `Engine.Admin`, `Engine.DebugCameraController`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxPlayerController` | Returns **`(PlayerCamera == None \|\| PlayerCamera.CameraStyle == 'FirstPerson') && Player != None && Player.IsA(Engine.LocalPlayer)`** |

Every property read by base `Engine.PlayerController::UsingFirstPersonCamera()` is cross-checked in `Engine.upk`:
- `Engine.PlayerController.PlayerCamera`: `ObjectProperty` (`Engine.Camera`)
- `Engine.Camera.CameraStyle`: `NameProperty` (case-insensitive `FName` comparison against `"FirstPerson"`)
- `Engine.PlayerController.Player`: `ObjectProperty` (`Engine.Player`)
- `Engine.LocalPlayer`: class in `Engine` (subclass of `Engine.Player`)

**`ParityMode::Off` contract:**
- In `render_hooks::camera_test`:
  - If `pc`'s class is `WillowGame.WillowPlayerController` (or a subclass, covering `WillowPendingLevelPlayerController`):
    if unloaded -> `Undecided(not_loaded())`; else `!bBehindView && !bViewingThirdPersonMenu`.
  - Else if `pc`'s class is `Engine.PlayerController` (or any subclass, covering `PlayerController`, `Admin`,
    `DebugCameraController`, `GamePlayerController`, `GearboxPlayerController`):
    - If `pc` is unloaded -> `Undecided(not_loaded())`.
    - Read `PlayerCamera` (object field on `pc`):
      - If `Some(cam)`: if `cam` is unloaded -> `Undecided(not_loaded())`; else read `cam.CameraStyle` (name field;
        if not `"FirstPerson"` case-insensitively -> `Test::Fail`).
    - Read `Player` (object field on `pc`):
      - If `None` -> `Test::Fail`.
      - Check whether `Player`'s class is `Engine.LocalPlayer` (or subclass; the class is carried on the handle, so
        even a lazy `Player` handle can be judged by class without loading!) -> `Test::Pass` if `IsA(Engine.LocalPlayer)`,
        else `Test::Fail`.
- This completely eliminates `CAMERA_TEST` (line 327) across every `PlayerController` subclass in the game!

### 2.3 Hook 3 on `StaticMeshComponent` (`STATIC_LIGHTMAP`, line 392)

As already documented in [NATIVE_BODYCOMP_RENDER_HOOKS.md](NATIVE_BODYCOMP_RENDER_HOOKS.md) section 7, hook 3 on a made
`StaticMeshComponent` with `bAcceptsLights == true` checks whether `LODData` is non-empty and `LODData[0].LightMap`
(an `Object.Pointer` inside `Engine.StaticMeshComponent.StaticMeshComponentLODInfo`) is non-null: if so, it skips
`SetLightEnvironment` so baked lighting is preserved; otherwise, if `LightingChannels.Static` is set, it clears
`bUsePrecomputedShadows` and refreshes lighting, then calls `SetLightEnvironment(Pawn.LightEnvironment)`.

Because `StaticMeshComponent.LODData` is serialized natively (not as tagged properties) and carries native lightmap
pointers that the port does not decode, `STATIC_LIGHTMAP` (line 392) is a missing rendering/static-mesh data layer,
not unread behaviour: reclassify it from `NotRead` to
**`NotYet { LayerAbsent("a static mesh component's LOD lightmap data") }`**.

### 2.4 Unchanged VM loader and setup guards in `render_hooks.rs` (7 sites)

The remaining 7 `NotRead` sites in `crates/ow-world/src/world/render_hooks.rs` are VM residency and setup guards (not
unread native behaviour) and stay unchanged:
- `NOT_SETTLED` (line 137): component template handle not loaded at setup.
- `GEAR_INTERFACE` (lines 145 and 149): interface class not present in class table / code index.
- `GEAR_UNRESOLVED` (line 169): class interface table entry not resolved at setup.
- `NOT_LOADED` (line 234): hook 2 `Controller` (and now `PlayerCamera` when needed) not loaded.
- `PAWN_NOT_LOADED` (line 240) and `PAWN_CONTROLLER_NOT_LOADED` (line 246): `Pawn.IsPlayerPawn()` receiver or
  `Controller` not loaded.

---

## 3. Synthetic test plan (for the implementer)

All tests use synthetic packages and objects only (no game-derived data).

1. **`skeletal_bounds.rs`:**
   - **Step 1 (`SLEEPING`):** `Owner.Physics == PHYS_RigidBody` and `FramesPhysicsAsleep == 6` with
     `WorldInfo.bBegunPlay == false` -> proceeds normally (no refusal!); with `WorldInfo.bBegunPlay == true` ->
     refuses with `NotYet { LayerAbsent(BOUNDS_LAYER) }` (not `NotRead`).
   - **Step 2 (`SKIP_POSE`):** `bSkipUpdateSkelPose == true` -> `NotYet { LayerAbsent(BOUNDS_LAYER) }`.
   - **Step 3 (`DETAIL_MODE`):** `DetailMode == 1` (`DM_Medium`) and `DetailMode == 2` (`DM_High`) pass under default PC
     detail mode (`2`); `DetailMode == 3` (above engine detail mode) forces `visible = false` and takes Source a.
   - **Source a (`HIDDEN_NO_MESH`):** `HiddenGame == true` (or `bComponentUseFixedSkelBounds == true`) with
     `SkeletalMesh == None` -> `VmError::Script`.
   - **Source b (`PARENT_ROOT`):** `ParentAnimComponent` with `bComponentUseFixedSkelBounds == true`, resident parent
     mesh with stored bounds, non-zero `ParentAnimComponent.RootBoneTranslation`, and distinct `this.RootBoneTranslation`:
     origin uses `ParentAnimComponent.RootBoneTranslation` (ignoring `this.RootBoneTranslation`), transformed by
     `this.LocalToWorld`, with extent scaled by `this.BoundsScale`.
   - **`WORLD_TRANSFORM`:** test non-zero `Owner.Rotation` (e.g. 90-degree yaw), non-uniform `DrawScale3D` / `Scale3D`,
     non-zero `Owner.PrePivot`, scaled + translated component (`Component.Translation` scaled by `Owner`'s scale),
     `AbsoluteTranslation` / `AbsoluteRotation` / `AbsoluteScale`, `bRemoveRootBoneScale != 0` (ignoring component
     `Scale`), and non-zero `SkeletalMesh.Origin` / `RotOrigin` (applied when `bForceRawOffset == 0`, skipped when
     `bForceRawOffset != 0`).
   - **Step 6 (`PER_BONE`):** `SpaceBases` non-empty and `PerPolyCollisionBones` non-empty ->
     `NotYet { LayerAbsent("a skeletal mesh's per-poly bone KDOPs") }`.
   - **Source e (`TEMPLATE`):** `SkeletalMesh == None` on visible non-fixed component -> keeps `TEMPLATE` guard.
2. **`render_hooks.rs`:**
   - **`Pawn.IsPlayerPawn` (`PAWN_TEST` / `PAWN_UNLISTED`):** `WillowVehicle`, `SVehicle`, `DeployableTurretActor`,
     `Scout`, `GamePawn` with `Controller.bIsPlayer == true` -> `true`; with `Controller == None` or `bIsPlayer ==
     false` -> `false`; `WillowPlayerPawn` with `Controller == None` -> `true`. No `PAWN_UNLISTED` / `PAWN_TEST`
     refusal for any `Pawn` subclass.
   - **`PlayerController.UsingFirstPersonCamera` (`CAMERA_TEST`):**
     - `GearboxPlayerController`, `Engine.PlayerController`, `DebugCameraController`, `Admin` with `PlayerCamera == None`
       and `Player` an `Engine.LocalPlayer` -> `Pass`; with `PlayerCamera.CameraStyle == 'FirstPerson'` and `LocalPlayer`
       -> `Pass`; with `PlayerCamera.CameraStyle == 'ThirdPerson'` -> `Fail`; with `Player == None` or a non-`LocalPlayer`
       `Player` -> `Fail`; with unloaded `PlayerCamera` -> `Undecided(NOT_LOADED)`.
     - `WillowPendingLevelPlayerController` (script subclass of `WillowPlayerController`) uses the `!bBehindView &&
       !bViewingThirdPersonMenu` rule.
   - **Hook 3 (`STATIC_LIGHTMAP`):** made `StaticMeshComponent` with `bAcceptsLights == true` ->
     `NotYet { LayerAbsent("a static mesh component's LOD lightmap data") }` (not `NotRead`).

---

## 4. Live checks that would confirm the rules (`bl-sdk`, none run)

No real-game session was granted or run. The rules above stay **UNVERIFIED** until confirmed live:

1. On a rotated and non-uniformly scaled skeletal mesh actor with `bComponentUseFixedSkelBounds = true`, read
   `Bounds.Origin` and `Bounds.BoxExtent` and compare against the `CalcLocalToWorld` + `TransformBy` + `BoundsScale`
   formula (including `SkeletalMesh.Origin` / `RotOrigin` and `Owner.PrePivot`).
2. On a skeletal attachment with `ParentAnimComponent.bComponentUseFixedSkelBounds = true` and non-zero
   `ParentAnimComponent.RootBoneTranslation`, verify `Bounds.Origin` includes `ParentAnimComponent.RootBoneTranslation`.
3. Call `IsPlayerPawn()` on a player-driven `WillowVehicle` (expect `true`) vs. an empty `WillowVehicle` (expect
   `false`), and on a `DeployableTurretActor` (expect `false`).
4. On a `PlayerController` using `CameraStyle = 'FirstPerson'` vs. `'ThirdPerson'` with a `LocalPlayer`, verify
   `UsingFirstPersonCamera()` returns `true` vs. `false`.
