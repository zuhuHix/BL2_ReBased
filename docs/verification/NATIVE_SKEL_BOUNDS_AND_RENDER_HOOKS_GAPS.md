# Skeletal bounds (`skeletal_bounds.rs`) and body-composition render hooks (`render_hooks.rs`) gaps (2026-12-05)

AI-assisted (Antigravity). Analyst lane `ANALYST-SKEL-BOUNDS-AND-RENDER-HOOKS-GAPS`, decision
`docs/decisions/2026-12/2026-12-05-42-native-skel-bounds-and-render-hooks-gaps.md`. Clean-room analyst only: no
runtime code is edited here; a separate implementer lane implements these contracts from this note alone.

**Sources:**
- `Borderlands2.exe`, read locally with the project's Ghidra 12.1.4 tooling (`tools/ghidra/run.ps1 -ReadOnly`, under the
  machine lock `tools/ue_lock.ps1`) and a read-only local class-table census;
- the nine cooked code packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `AkAudio`, `IpDrv`,
  `OnlineSubsystemSteamworks`, `GearboxFramework`, `WillowGame`), read with `tools/ghidra/class_layout.py` and
  `research/script_disasm.py`.

Raw decompiler and inspection output stays under ignored `local/analysis/`. This document is written in our own words:
no decompiler output, pseudo-code, addresses, offsets, bit positions, storage widths, vtable indices or listing
structure appear here. **Every rule in this document is UNVERIFIED in the running game** (no live `bl-sdk` session was
run).

**Scope.** This note supplies clean-room behavioural contracts for a follow-up implementation lane to close the listed
behavioural `NotRead` stops across two `ow-world` modules (runtime refusals remain on `main` until implemented):
- `crates/ow-world/src/world/skeletal_bounds.rs` (9 listed `NotRead` sites: 8 behavioural sites resolved or
  reclassified to their exact `LayerAbsent` / `VmError::Script` boundary; 1 intentional Hub port guard `TEMPLATE`
  documented and kept until `new` applies templates);
- `crates/ow-world/src/world/render_hooks.rs` (11 listed `NotRead` sites: 3 behavioural sites closed across full class
  censuses, 1 reclassified to `LayerAbsent`, and 7 VM loader/setup guards kept unchanged).

Both modules are read-only queries over resident state (zero heap writes and zero lazy loads on refusal, so every
refusal is inherently write-free).

It extends [NATIVE_COMPONENT_BOUNDS.md](NATIVE_COMPONENT_BOUNDS.md) (section 9) and
[NATIVE_BODYCOMP_RENDER_HOOKS.md](NATIVE_BODYCOMP_RENDER_HOOKS.md) (sections 6 and 7).

---

## 0. Listed `NotRead` disposition map

### 0.1 `crates/ow-world/src/world/skeletal_bounds.rs` (9 listed sites)

| Line | Guard / constant | Kind | Disposition | Section |
|---|---|---|---|---|
| 117 | `SLEEPING` (sleeping rigid body's owner test) | Behavioural | **Closed:** the unread test checks whether the world has begun play (`WorldInfo.bBegunPlay`); when true (sleeping body keeps previous bounds), reclassify to `LayerAbsent(BOUNDS_LAYER)` | Section 1.1 |
| 122 | `SKIP_POSE` (`bSkipUpdateSkelPose` keeps previous bounds) | Layer gap | **Reclassified:** native returns early keeping previous `Bounds`, reclassifying to `LayerAbsent(BOUNDS_LAYER)` | Section 1.2 |
| 126 | `DETAIL_MODE` (`DetailMode > 0`) | Behavioural | **Closed:** compares `DetailMode` against the engine global detail-mode setting (forcing not-visible / Source a when above engine detail mode; `DM_High` = 2 default PC harness input) | Section 1.3 |
| 138 | `HIDDEN_NO_MESH` (Source a with `SkeletalMesh == None`) | Behavioural | **Closed:** native dereferences `SkeletalMesh` without a null check, yielding `VmError::Script` | Section 1.4 |
| 154 | `WORLD_TRANSFORM` (Source b non-simple transform) | Behavioural | **Closed:** exact skeletal local-to-world and bounding-box transform formula | Section 1.6 |
| 156 | `PARENT_ROOT` (Source b root offset) | Behavioural | **Closed:** adds `ParentAnimComponent.RootBoneTranslation` (not the component's own `RootBoneTranslation`), transforms by the component's `LocalToWorld`, and scales extent by the component's `BoundsScale` | Section 1.5 |
| 177 | `TEMPLATE` (Source e, no `SkeletalMesh`) | Hub port guard | **Keep unchanged** until `new` applies component templates (native Source e is completely read: base `Engine.PrimitiveComponent` bounds update sets origin 0, extent 262144, and returns at once) | Section 1.8 |
| 264 | `WORLD_TRANSFORM` (Sources a/f non-simple transform) | Behavioural | **Closed:** exact skeletal local-to-world and bounding-box transform formula | Section 1.6 |
| 267 | `PER_BONE` (non-empty `SpaceBases` and `PerPolyCollisionBones`) | Behavioural + layer | **Closed / reclassified:** exact per-bone KDOP AABB transform and bounds union read, reclassifying to `LayerAbsent("a skeletal mesh's per-poly bone KDOPs")` | Section 1.7 |

### 0.2 `crates/ow-world/src/world/render_hooks.rs` (11 listed sites)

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
| 392 | `STATIC_LIGHTMAP` (`StaticMeshComponent.LODData[0].LightMap`) | Layer gap | **Reclassified:** native rule already read; undecoded native bulk `LODData` reclassifies to `LayerAbsent("a static mesh component's LOD lightmap data")` | Section 2.3 |

---

## 1. `Engine.SkeletalMeshComponent` bounds update and local-to-world transform (`skeletal_bounds.rs`)

**Status:** UNVERIFIED in game.

### 1.1 Step 1 (`SLEEPING`) — the unread test is `WorldInfo.bBegunPlay`

In [NATIVE_COMPONENT_BOUNDS.md](NATIVE_COMPONENT_BOUNDS.md) section 9.3 step 1, `Engine.SkeletalMeshComponent` bounds
update returns early (keeping its previous `Bounds`) when `Owner` is non-None, `Owner.Physics == PHYS_RigidBody`,
`FramesPhysicsAsleep > 5`, and an unidentified test passes.

Reading the call site and callee shows that the test checks whether the world has begun play: it verifies that the
world's persistent level has a non-null `WorldInfo` (first actor of the persistent level) whose **`bBegunPlay`** bool
property is true. It is **not** a physics-state property on `Owner`.

**`ParityMode::Off` contract:**
- Read `WorldInfo.bBegunPlay` (already maintained by `ow-world`; treated as `false` when no world exists or play has
  not begun).
- Whenever `bBegunPlay` is false, `Owner` is null, `Owner.Physics` is not `PHYS_RigidBody`, or `FramesPhysicsAsleep`
  is 5 or less, the early return does **not** trigger and bounds evaluation proceeds with no refusal.
- Only when all four conditions hold together (`bBegunPlay` true, `Owner` non-null with `Physics` equal to
  `PHYS_RigidBody`, and `FramesPhysicsAsleep > 5`) does the native preserve its previously stored `Bounds`, which the
  port does not store; refuse with `LayerAbsent(BOUNDS_LAYER)` (layer `"a primitive component's stored bounds"`),
  closing `SLEEPING`.

### 1.2 Step 2 (`SKIP_POSE`) — early return keeping previous `Bounds`

When `bSkipUpdateSkelPose` is true, `Engine.SkeletalMeshComponent` bounds update immediately returns without writing
`Bounds`, preserving whatever `Bounds` the component previously held. There is no unread logic here; because the port
stores no previous `Bounds`, reclassify `SKIP_POSE` from `NotRead` to `LayerAbsent(BOUNDS_LAYER)`.

### 1.3 Step 3 (`DETAIL_MODE`) — comparison against engine detail-mode setting

The bounds update compares the component's `DetailMode` byte (`Engine.Scene.EDetailMode`: `DM_Low = 0`,
`DM_Medium = 1`, `DM_High = 2`) against the engine's global detail-mode setting:
- When `DetailMode` is numerically greater than the engine's global detail-mode setting, visibility is forced false
  (routing to Source a, using the mesh's fixed stored bounds).
- Otherwise (in game mode, outside the editor), the component is visible whenever `bCastHiddenShadow` is true, or
  whenever `HiddenGame` is false and at least one of `Owner == None`, `Owner.bHidden` false, or `bIgnoreOwnerHidden`
  true holds.

**`ParityMode::Off` contract:** treat the engine's detail mode as a PC default harness constant `DM_High` (`2`,
logged **UNVERIFIED** in game, matching the in-game non-editor harness defaults in
[NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md), or configurable on the world when a test overrides
it). When `DetailMode` exceeds that setting, treat the component as not visible (routing to Source a); otherwise
evaluate visibility normally with no `DETAIL_MODE` refusal.

### 1.4 Source a (`HIDDEN_NO_MESH`) — unchecked `SkeletalMesh` dereference

Confirmed directly in `Engine.SkeletalMeshComponent` bounds update: when the component is not visible or
`bComponentUseFixedSkelBounds` is true, the native reads `SkeletalMesh` and immediately reads the mesh's stored
`Bounds` **with no null check**. A hidden or fixed-bounds `SkeletalMeshComponent` with `SkeletalMesh == None`
dereferences a null pointer in the game executable.

**`ParityMode::Off` contract:** replace `HIDDEN_NO_MESH` (`NotRead`) with `VmError::Script` ("Actor.GetBoundingCylinder:
hidden or fixed-bounds SkeletalMeshComponent has SkeletalMesh == None").

### 1.5 Source b (`PARENT_ROOT`) — uses `ParentAnimComponent.RootBoneTranslation`

Confirmed directly in `Engine.SkeletalMeshComponent` bounds update: when the component is visible,
`bComponentUseFixedSkelBounds` is false, and `ParentAnimComponent` is set with its own `bComponentUseFixedSkelBounds`
true and a non-null `SkeletalMesh`:
- The local box origin is **`ParentAnimComponent.SkeletalMesh.Bounds.Origin + ParentAnimComponent.RootBoneTranslation`**
  (it adds the **parent** component's `RootBoneTranslation`, **not** the component's own `RootBoneTranslation`).
- That local box (`origin`, `ParentAnimComponent.SkeletalMesh.Bounds.BoxExtent`, `SphereRadius`) is transformed by the
  component's **`LocalToWorld`** (section 1.6), then widened by any per-bone step on the component (section 1.7), and
  finally its extent and radius are multiplied by the component's **`BoundsScale`**.

**`ParityMode::Off` contract:** close `PARENT_ROOT` by reading `ParentAnimComponent.RootBoneTranslation` and passing
the parent mesh's stored bounds plus parent root translation through the same `LocalToWorld` transform and component
`BoundsScale` as Sources a and f.

### 1.6 `WORLD_TRANSFORM` — exact `LocalToWorld` and box-bounds transform rules

Reading primitive and skeletal component world-transform setup, local-to-world computation, and bounds update gives the
complete, exact transform maths for Sources a, b, and f (using UE3 row-vector matrix convention `v_world = v_local * M`,
where rows `M[0]`, `M[1]`, `M[2]` are the transformed X, Y, Z basis axes and row `M[3]` is the translation):

- **Parent matrix `M_parent` (`ParentToWorld`):**
  - For a component attached directly to its `Owner` (where `Owner` is the receiver and the component is not
    transform-driven by a parent skeletal attachment): `M_parent` is `Owner`'s actor `LocalToWorld`:
    `Scale(Owner.DrawScale * Owner.DrawScale3D) * Translation(-Owner.PrePivot) * Rotation(Owner.Rotation) *
    Translation(Owner.Location)`.
  - When `Owner` is `None`, `M_parent` is the identity matrix. When `Owner` differs from the receiver, or when
    `bTransformFromAnimParent` is non-zero with a non-null `ParentAnimComponent`, `ParentToWorld` comes from a
    socket/bone attachment on the parent skeletal component; refuse with
    `LayerAbsent("a skeletal mesh component's bone transforms")`.
- **Component `Absolute*` modifiers applied to `M_parent` (translation, then scale, then rotation):**
  - When `AbsoluteTranslation` is true, clear the translation row `M_parent[3][0..3]` to `(0, 0, 0)`.
  - When `AbsoluteScale` is true, normalize each of the three basis rows `M_parent[0]`, `M_parent[1]`, `M_parent[2]`
    whose squared length exceeds `1e-8`, stripping parent scale.
  - When `AbsoluteRotation` is true, replace the upper 3x3 with a diagonal matrix holding the Euclidean lengths of rows
    `0`, `1`, and `2`, stripping parent rotation while preserving remaining scale (when both `AbsoluteScale` and
    `AbsoluteRotation` are true, the upper 3x3 becomes identity).
- **Component local matrix `M_comp`:**
  - Effective component scalar scale `s_comp` is `1.0` when `bRemoveRootBoneScale` (`IntProperty` on
    `SkeletalMeshComponent`) is non-zero, otherwise `Component.Scale`.
  - Component 3-axis scale is `(s_comp * Scale3D.X, s_comp * Scale3D.Y, s_comp * Scale3D.Z)`.
  - Rotation matrix `R(Component.Rotation)` uses UE3 Euler angles (`Pitch` in `[0..65535]` mapping to `2*pi` around Y,
    `Yaw` around Z, `Roll` around X):
    - Row 0 (`X`): `(cos(Yaw)*cos(Pitch), sin(Yaw)*cos(Pitch), sin(Pitch)) * scale_x`
    - Row 1 (`Y`): `(sin(Pitch)*sin(Roll)*cos(Yaw) - cos(Roll)*sin(Yaw), sin(Pitch)*sin(Roll)*sin(Yaw) + cos(Roll)*cos(Yaw), -cos(Pitch)*sin(Roll)) * scale_y`
    - Row 2 (`Z`): `(-(cos(Roll)*sin(Pitch)*cos(Yaw) + sin(Roll)*sin(Yaw)), cos(Yaw)*sin(Roll) - cos(Roll)*sin(Pitch)*sin(Yaw), cos(Pitch)*cos(Roll)) * scale_z`
    - Row 3 (`W`): `(Translation.X, Translation.Y, Translation.Z, 1.0)`.
  - Compose `M = M_comp * M_parent`. `Component.Translation` is transformed by `M_parent`'s upper 3x3 (so the owner's
    scale and rotation act on `Component.Translation`, whereas the component's own `Scale`/`Scale3D` do not).
- **Skeletal mesh asset origin / rotation offset (`M_mesh`):**
  - Applied whenever `SkeletalMesh` is non-null, `bForceRawOffset` (`IntProperty` on `SkeletalMeshComponent`) is zero,
    and either `ParentAnimComponent` is null or `bTransformFromAnimParent` is zero:
    - Build `M_mesh = Translation(SkeletalMesh.Origin) * Rotation(SkeletalMesh.RotOrigin)` (the same mesh-asset fields
      already read in `skeletal_mesh.rs`, [NATIVE_SKELMESH_MESH_CHANGE.md](NATIVE_SKELMESH_MESH_CHANGE.md) step 11).
    - Left-multiply: **`LocalToWorld = M_mesh * M`** (when `Origin` and `RotOrigin` are both zero, `M_mesh` is identity
      and `LocalToWorld` equals `M`).
- **Transforming the stored box by `LocalToWorld`:**
  - Local origin `o = mesh.Bounds.Origin + root_bone_translation` (using the component's own `RootBoneTranslation` on
    Sources a and f, and `ParentAnimComponent.RootBoneTranslation` on Source b).
  - World origin: `Origin[k] = o.x * M[0][k] + o.y * M[1][k] + o.z * M[2][k] + M[3][k]`.
  - World box extent (the per-axis maximum over all eight `(+/-ex, +/-ey, +/-ez)` corners):
    `BoxExtent[k] = |ex * M[0][k]| + |ey * M[1][k]| + |ez * M[2][k]|`.
  - Step 7 (`BoundsScale`): multiply `BoxExtent[k]` by the component's `BoundsScale` (origin is unscaled and nothing is
    added).

**`ParityMode::Off` contract:** replace the `simple_transform` restriction and `WORLD_TRANSFORM` `NotRead` stops at
lines 154 and 264 with this full `LocalToWorld` plus bounding-box transform calculation (validating the newly read
properties: `bRemoveRootBoneScale`, `bForceRawOffset`, `bTransformFromAnimParent`, `SkeletalMesh.Origin`,
`SkeletalMesh.RotOrigin`; refusing with `LayerAbsent` only when `Owner` differs from the receiver or
`bTransformFromAnimParent` is non-zero with a non-null `ParentAnimComponent`).

### 1.7 Step 6 (`PER_BONE`) — per-poly collision bone KDOP union

Confirmed directly in `Engine.SkeletalMeshComponent` bounds update: after Sources a, b, c, d, or f (not Source e),
whenever `SkeletalMesh` is non-null and `SpaceBases` is non-empty, each entry in `SkeletalMesh.PerPolyBoneKDOPs` paired
with the corresponding bone name in `SkeletalMesh.PerPolyCollisionBones` widens the component's `Bounds` when all of
the following hold: the bone name matches a reference bone index in `SkeletalMesh`, the entry's KDOP tree has non-empty
nodes, and the bone's world matrix `M_bone` has absolute 3x3 determinant strictly greater than `0.0001`. Each bone's
world matrix composes its component-space bone matrix (sourced from `ParentAnimComponent.SpaceBases` via `ParentBoneMap`
when `ParentAnimComponent` is set, otherwise from the component's own `SpaceBases`) with the component's
`LocalToWorld`; transforming the eight corners of the entry's local KDOP AABB (`Min..Max`) by `M_bone` yields a world
AABB that is unioned into the component's `Bounds`.

Because `PerPolyBoneKDOPs` is cooked native collision tree data on `SkeletalMesh` that `ow-world`'s skeletal data layer
does not decode, reclassify `PER_BONE` (line 267) from `NotRead` to
`LayerAbsent("a skeletal mesh's per-poly bone KDOPs")` whenever both `SpaceBases` and `PerPolyCollisionBones` are
non-empty.

### 1.8 Source e (`TEMPLATE`, line 177) — Hub port guard

In the native, Source e (`SkeletalMesh == None` on a visible, non-fixed-bounds component with no parent/physics source)
is completely read: it runs the base `Engine.PrimitiveComponent` bounds update, setting `Origin = (0, 0, 0)`,
`BoxExtent = (262144.0, 262144.0, 262144.0)`, `SphereRadius = sqrt(3) * 262144.0`, and returning immediately (skipping
per-bone union and `BoundsScale`).

`skeletal_bounds.rs:177` (`TEMPLATE`) is **not** an unread native gap — it is an intentional Hub guard (review r1 of
`#707`) protecting against the port's `new` ignoring component templates (which produces components with `SkeletalMesh ==
None` where the game had a template mesh). Keep `TEMPLATE` unchanged until `new` applies templates.

---

## 2. Body-composition render hooks and `Engine.Pawn.IsPlayerPawn` (`render_hooks.rs`)

**Status:** UNVERIFIED in game.

### 2.1 Complete 21-class census of `Engine.Pawn.IsPlayerPawn()` (`PAWN_TEST` and `PAWN_UNLISTED`)

Across all **21** classes in the `Engine.Pawn` hierarchy in the nine cooked packages (20 native classes plus 1
script-only class, `WillowGame.WillowVehicle_Turret`, which inherits `WillowVehicle`), `IsPlayerPawn()` has only
**two** native virtual implementations:

| Implementation | Classes (21 total) | Native behaviour |
|---|---|---|
| **`WillowGame.WillowPlayerPawn`** (1 class) | `WillowGame.WillowPlayerPawn` | Always returns **`true`** (does not read `Controller`) |
| **Base `Engine.Pawn`** (20 classes) | `Engine.Pawn`, `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`, `Engine.MatineePawn`, `Engine.Scout`, `Engine.Vehicle`, `Engine.SVehicle`, `WillowGame.WillowPawn`, `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, `WillowGame.DeployableTurretActor`, `WillowGame.WillowScout`, `WillowGame.WillowVehicleBase`, `WillowGame.WillowVehicle`, `WillowGame.WillowWeaponPawn`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_Turret`, `WillowGame.WillowVehicle_WheeledVehicle` | Returns **`true`** iff `Controller` is non-null and `Controller.bIsPlayer` is true |

(Any non-`Pawn` `Engine.Actor` inherits `Engine.Actor.IsPlayerPawn()`, which returns `false`.)

**`ParityMode::Off` contract:** in `render_hooks::pawn_rule`, dispatch by class hierarchy:
- Any `WillowGame.WillowPlayerPawn` (or subclass) yields `PawnRule::Pass` (`true`) without inspecting `Controller`.
- Any other `Engine.Pawn` subclass reads `Controller`: a null controller yields `Fail`, an unloaded controller yields
  `ControllerNotLoaded`, and a resident controller yields `Pass` when `Controller.bIsPlayer` is true and `Fail`
  otherwise.
- Any non-`Pawn` `Engine.Actor` yields `PawnRule::Fail` (`false`).
- This closes `PAWN_UNLISTED` (line 249) and `PAWN_TEST` (line 304) for every `Pawn` and `Actor` class in the game.

### 2.2 Complete 7-class census of `Engine.PlayerController.UsingFirstPersonCamera()` (`CAMERA_TEST`)

Across all **7** classes in the `Engine.PlayerController` hierarchy in the nine cooked packages (5 native classes plus
2 script-only classes: `Engine.Admin` extending `PlayerController`, and `WillowGame.WillowPendingLevelPlayerController`
extending `WillowPlayerController`), `UsingFirstPersonCamera()` has only **two** native virtual implementations:

| Implementation | Classes (7 total) | Native behaviour |
|---|---|---|
| **`WillowGame.WillowPlayerController`** (2 classes) | `WillowGame.WillowPlayerController`, `WillowGame.WillowPendingLevelPlayerController` | Returns **`true`** iff both `bBehindView` and `bViewingThirdPersonMenu` are false |
| **Base `Engine.PlayerController`** (5 classes) | `Engine.PlayerController`, `Engine.Admin`, `Engine.DebugCameraController`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxPlayerController` | Returns **`true`** iff `Player` is non-null and an instance of `Engine.LocalPlayer`, and either `PlayerCamera` is null or `PlayerCamera.CameraStyle` matches `'FirstPerson'` case-insensitively |

Every property read by base `Engine.PlayerController.UsingFirstPersonCamera()` is cross-checked in `Engine.upk`:
- `Engine.PlayerController.PlayerCamera`: `ObjectProperty` (`Engine.Camera`)
- `Engine.Camera.CameraStyle`: `NameProperty` (case-insensitive name comparison against `"FirstPerson"`)
- `Engine.PlayerController.Player`: `ObjectProperty` (`Engine.Player`)
- `Engine.LocalPlayer`: class in `Engine` (subclass of `Engine.Player`)

**`ParityMode::Off` contract:** in `render_hooks::camera_test`, dispatch by class hierarchy:
- Any `WillowGame.WillowPlayerController` (or subclass, covering `WillowPendingLevelPlayerController`): return
  `Undecided(not_loaded())` when the controller is unloaded; otherwise return `Pass` iff both `bBehindView` and
  `bViewingThirdPersonMenu` are false.
- Any other `Engine.PlayerController` subclass (covering `PlayerController`, `Admin`, `DebugCameraController`,
  `GamePlayerController`, and `GearboxPlayerController`):
  - Return `Undecided(not_loaded())` when the controller itself is unloaded.
  - Check `PlayerCamera`: when non-null and unloaded, return `Undecided(not_loaded())`; when non-null and resident with
    `CameraStyle` not equal to `"FirstPerson"` (case-insensitive), return `Test::Fail`.
  - Check `Player`: when null, return `Test::Fail`; otherwise check whether `Player`'s class is `Engine.LocalPlayer`
    (or a subclass), returning `Test::Pass` when it matches and `Test::Fail` otherwise. Because the class is carried on
    the handle, a lazy `Player` handle can be judged by class without loading.
- This closes `CAMERA_TEST` (line 327) across every `PlayerController` subclass in the game.

### 2.3 Hook 3 on `StaticMeshComponent` (`STATIC_LIGHTMAP`, line 392)

As already documented in [NATIVE_BODYCOMP_RENDER_HOOKS.md](NATIVE_BODYCOMP_RENDER_HOOKS.md) section 7, hook 3 on a made
`StaticMeshComponent` with `bAcceptsLights` true checks whether `LODData` is non-empty and `LODData[0].LightMap`
(an `Object.Pointer` inside `Engine.StaticMeshComponent.StaticMeshComponentLODInfo`) is non-null: when it is non-null,
it skips `SetLightEnvironment` so baked lighting is preserved; otherwise, when `LightingChannels.Static` is set, it
clears `bUsePrecomputedShadows` and refreshes lighting, then calls `SetLightEnvironment(Pawn.LightEnvironment)`.

Because `StaticMeshComponent.LODData` is serialized natively (not as tagged properties) and carries native lightmap
pointers that the port does not decode, `STATIC_LIGHTMAP` (line 392) is a missing rendering/static-mesh data layer,
not unread behaviour: reclassify it from `NotRead` to
`LayerAbsent("a static mesh component's LOD lightmap data")`.

### 2.4 Unchanged VM loader and setup guards in `render_hooks.rs` (7 sites)

The remaining 7 listed `NotRead` sites in `crates/ow-world/src/world/render_hooks.rs` are VM residency and setup guards
(not unread native behaviour) and stay unchanged:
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
     `WorldInfo.bBegunPlay == false` proceeds normally (no refusal); with `WorldInfo.bBegunPlay == true` refuses with
     `LayerAbsent(BOUNDS_LAYER)` (not `NotRead`).
   - **Step 2 (`SKIP_POSE`):** `bSkipUpdateSkelPose == true` yields `LayerAbsent(BOUNDS_LAYER)`.
   - **Step 3 (`DETAIL_MODE`):** `DetailMode == 1` (`DM_Medium`) and `DetailMode == 2` (`DM_High`) pass under default PC
     detail mode (`2`); `DetailMode == 3` (above engine detail mode) forces visibility false and takes Source a.
   - **Source a (`HIDDEN_NO_MESH`):** `HiddenGame == true` (or `bComponentUseFixedSkelBounds == true`) with
     `SkeletalMesh == None` yields `VmError::Script`.
   - **Source b (`PARENT_ROOT`):** `ParentAnimComponent` with `bComponentUseFixedSkelBounds == true`, resident parent
     mesh with stored bounds, non-zero `ParentAnimComponent.RootBoneTranslation`, and distinct component
     `RootBoneTranslation`: origin uses `ParentAnimComponent.RootBoneTranslation` (ignoring the component's own
     `RootBoneTranslation`), transformed by the component's `LocalToWorld`, with extent scaled by the component's
     `BoundsScale`.
   - **`WORLD_TRANSFORM`:** test non-zero `Owner.Rotation` (e.g. 90-degree yaw), non-uniform `DrawScale3D` / `Scale3D`,
     non-zero `Owner.PrePivot`, scaled + translated component (`Component.Translation` scaled by `Owner`'s scale),
     `AbsoluteTranslation` / `AbsoluteRotation` / `AbsoluteScale`, non-zero `bRemoveRootBoneScale` (ignoring component
     `Scale`), and non-zero `SkeletalMesh.Origin` / `RotOrigin` (applied when `bForceRawOffset` is zero, skipped when
     non-zero).
   - **Step 6 (`PER_BONE`):** `SpaceBases` non-empty and `PerPolyCollisionBones` non-empty yields
     `LayerAbsent("a skeletal mesh's per-poly bone KDOPs")`.
   - **Source e (`TEMPLATE`):** `SkeletalMesh == None` on visible non-fixed component keeps the `TEMPLATE` guard.
2. **`render_hooks.rs`:**
   - **`Engine.Pawn.IsPlayerPawn` (`PAWN_TEST` / `PAWN_UNLISTED`):** `WillowVehicle`, `SVehicle`,
     `DeployableTurretActor`, `Scout`, `GamePawn` with `Controller.bIsPlayer == true` yield `true`; with
     `Controller == None` or `bIsPlayer == false` yield `false`; `WillowPlayerPawn` with `Controller == None` yields
     `true`. No `PAWN_UNLISTED` / `PAWN_TEST` refusal for any `Pawn` subclass.
   - **`Engine.PlayerController.UsingFirstPersonCamera` (`CAMERA_TEST`):**
     - `GearboxPlayerController`, `Engine.PlayerController`, `DebugCameraController`, `Admin` with `PlayerCamera == None`
       and `Player` an `Engine.LocalPlayer` yield `Pass`; with `PlayerCamera.CameraStyle == 'FirstPerson'` and
       `LocalPlayer` yield `Pass`; with `PlayerCamera.CameraStyle == 'ThirdPerson'` yield `Fail`; with `Player == None`
       or a non-`LocalPlayer` `Player` yield `Fail`; with unloaded `PlayerCamera` yield `Undecided(NOT_LOADED)`.
     - `WillowPendingLevelPlayerController` (script subclass of `WillowPlayerController`) uses the `WillowPlayerController`
       rule (both `bBehindView` and `bViewingThirdPersonMenu` false).
   - **Hook 3 (`STATIC_LIGHTMAP`):** made `StaticMeshComponent` with `bAcceptsLights == true` yields
     `LayerAbsent("a static mesh component's LOD lightmap data")` (not `NotRead`).

---

## 4. Live checks that would confirm the rules (`bl-sdk`, none run)

No real-game session was granted or run. The rules above stay **UNVERIFIED** until confirmed live:

1. On a rotated and non-uniformly scaled skeletal mesh actor with `bComponentUseFixedSkelBounds = true`, read
   `Bounds.Origin` and `Bounds.BoxExtent` and compare against the local-to-world, box-transform, and `BoundsScale`
   formula (including `SkeletalMesh.Origin` / `RotOrigin` and `Owner.PrePivot`).
2. On a skeletal attachment with `ParentAnimComponent.bComponentUseFixedSkelBounds = true` and non-zero
   `ParentAnimComponent.RootBoneTranslation`, verify `Bounds.Origin` includes `ParentAnimComponent.RootBoneTranslation`.
3. Call `IsPlayerPawn()` on a player-driven `WillowVehicle` (expect `true`) vs. an empty `WillowVehicle` (expect
   `false`), and on a `DeployableTurretActor` (expect `false`).
4. On a `PlayerController` using `CameraStyle = 'FirstPerson'` vs. `'ThirdPerson'` with a `LocalPlayer`, verify
   `UsingFirstPersonCamera()` returns `true` vs. `false`.
