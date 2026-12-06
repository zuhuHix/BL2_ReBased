# Native notes: `player_pawn_tail` (`InitializeRBPhysics`) and `pawn_data` (`WillowPlayerPawnDataManager`) gaps

AI-assisted (Antigravity).

Own-words behavioural notes closing the listed behavioural `NotRead` stops in
`crates/ow-world/src/world/player_pawn_tail.rs` (14 listed `NotRead`/`not_read` mentions: 5 runtime refusal sites) and
`crates/ow-world/src/world/pawn_data.rs` (11 listed `NotRead`/`not_read` mentions: 6 runtime refusal sites), from
static native analysis of `Borderlands2.exe` and cooked package inspection across all 9 installed packages (`Core.upk`,
`Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`, `WillowGame.upk`, `GFxUI.upk`, `IpDrv.upk`,
`OnlineSubsystemSteamworks.upk`, `AkAudio.upk`).

**Verification status:** every rule in this document is **`UNVERIFIED` in game** until confirmed with a live `bl-sdk`
session (section 6).

---

## 0. Listed 11-site runtime `NotRead` disposition map

### 0.1 `crates/ow-world/src/world/player_pawn_tail.rs` (14 listed mentions; 5 runtime sites)

| Line | Current `NotRead` site | Disposition | Section / replacement rule |
|---:|---|---|---|
| 163 | `check_entry` (`NOT_LOADED`): unloaded/failed/slotless entry component | **KEEP** | VM loader/residency guard ("a load is a write"; not unread native behaviour). |
| 199 | `require_resident` (`NOT_LOADED`): unloaded/failed/slotless mesh or attachment component | **KEEP** | VM loader/residency guard. |
| 253 | `UNREAD_CLASS`: rigid-body set-up for any `ActorComponent` outside the 11-class allowlist | **CLOSED** | §1.1: Complete 160-class `ActorComponent` census across all 9 packages collapses to 6 exact dispatch buckets: 137 exact no-ops, 8 skeletal classes (shared rule), and 15 body-creating primitive classes (`StaticMeshComponent`, `NxForceFieldComponent`, `BrushComponent`, `TerrainComponent`, `LandscapeHeightfieldCollisionComponent`) whose guards either no-op or map to typed `LayerAbsent` ("a physics layer (rigid bodies)"). |
| 285 | `CLOTH`: skeletal cloth set-up when `ClothSim` is zero and `SkeletalMesh.bClothMetal` is set | **CLOSED** | §1.2: `CLOTH_BOOL` is confirmed to be `SkeletalMesh.bClothMetal` (not merely fitted), and the cloth-metal helper immediately requires `ClothSim` to be non-`None`; because component rigid-body initialization only invokes it when `ClothSim` is `None` (without creating `ClothSim` first in this build), the cloth step is an **exact no-op** with zero writes. |
| 301 | `UNRECORDED_ATTACHMENT`: `Attachments` component back-linked via `AttachedToSkelComponent` but absent from `actors::attached_to` | **RECLASSIFY** | §1.3: Native only checks that `Component` is non-`None` and `Component.bAttached` is true (never reads `AttachedToSkelComponent`). In the port, unknown live attachment is a port-tracking layer boundary matching Refusal L (`LayerAbsent`, `BOUNDS_LAYER`), not unread native behaviour. |

### 0.2 `crates/ow-world/src/world/pawn_data.rs` (11 listed mentions; 6 runtime sites)

| Line | Current `NotRead` site | Disposition | Section / replacement rule |
|---:|---|---|---|
| 86 | `set_up`: existing live `WillowPlayerPawnDataManager` (`NATIVE_PAWN_DATA.md` open question 2) | **CLOSED** | §2.2: Native iterates live `WillowPlayerPawnDataManager` instances (excluding CDO and archetype objects), checks the pending-kill object flag, and picks the first non-pending-kill instance; otherwise constructs a new unnamed instance in the `Transient` package and adds it to the GC root set. |
| 105 | `get_manager`: `ThePlayerPawnDataManager == None` (`NATIVE_PAWN_DATA.md` open question 1) | **CLOSED** | §2.1: Exact setup call site located: world initialization creates the world's `WillowGlobals` and immediately invokes its initialization hook before any map actor or controller script runs. `WillowGlobals.GetPlayerPawnDataManager()` itself is a plain field read returning `None` when unset (no lazy creation, no refusal). |
| 126 | `find_loaded`: empty path `""` | **CLOSED** | §3.1: `FindAlreadyLoadedObject` runs an in-memory object lookup with base class `Core.Object`, null outer scope, and subclass matching enabled (non-exact class). For `""`, path resolution leaves the outer scope null and looks up an empty (`None`) name requiring `Outer == None`, which matches no UE3 object and returns `None`. |
| 134 | `find_loaded`: partial path without `.` (`NATIVE_PAWN_DATA.md` open question 3) | **CLOSED** | §3.2: After optional `Class'...'` unquoting and `:`-to-`.` normalization, when no `.` is present the outer scope remains null (no cross-package wildcard search), so lookup matches **only** a live top-level object with `Outer == None` whose own `Name` equals `Path` case-insensitively (e.g. a top-level package; never a sub-object inside a package). |
| 200 | `lookup`: path exists in an installed package but is not loaded (`LoadPlayerPawnData` family not read) | **CLOSED / RECLASSIFY** | §3.3: Full `LoadPlayerPawnData` / `LoadPlayerPawnDataAsync` / `LoadDataPackage` family read. `FindAlreadyLoadedObject` itself **never loads** and returns `None` for any unloaded package object. If the port keeps a harness residency guard for unloaded definitions until `LoadPlayerPawnData*` is wired, classify it as typed `LayerAbsent` ("on-demand package loading") (or return `None` once preloading is trusted), not `NotRead`. |
| 210 | `lookup`: unnamed runtime object matching `leaf` | **CLOSED (non-`Transient`)** | §3.4: Dotted paths walk every outer segment from `Outer == None`, so a path whose top-level package is not `Transient` can never match a transient/outerless runtime object; skip outerless runtime objects for all non-`Transient` dotted paths (only a `Transient.<leaf>` query remains a port-naming limitation). |

**Summary:** The listed behavioural `NotRead` stops across both modules are closed by native analysis; only the 2
loader/residency guards (`player_pawn_tail.rs` lines 163, 199) remain `NotRead` (alongside port residency/layer guards
where the port chooses to guard absent physics, on-demand loading, or attachment-tracking layers).

---

## 1. `WillowGame.WillowPawn.InitializeRBPhysics` (`crates/ow-world/src/world/player_pawn_tail.rs`)

### 1.1 Complete 160-class `Engine.ActorComponent` rigid-body set-up census (`UNVERIFIED` in game)

`WillowGame.WillowPawn.InitializeRBPhysics` invokes actor rigid-body initialization, which visits each attached
component (or only `CollisionComponent` when `Physics == PHYS_RigidBody`) and runs each component's rigid-body
initialization hook (with `fixed = (Physics != PHYS_RigidBody)`).

Enumerating every `Engine.ActorComponent` class across all 9 cooked packages gives exactly **160 classes** (64
non-primitive `ActorComponent` classes and 96 `PrimitiveComponent` classes). Inspecting component rigid-body
initialization (and, for `PrimitiveComponent` subclasses sharing the base primitive routine, their body-setup shape
query) partitions all 160 classes with zero remainder into **6 buckets**:

1. **Exact no-ops (137 of 160 classes — zero writes, zero bodies):**
   - **All 64 non-primitive `ActorComponent` subclasses** (all 63 native classes — including `ActorComponent`,
     `AkComponent`, `WillowAkComponent`, `AudioComponent`, `ComponentLifetimeManagerComponent`, all light and light
     environment components, all fog volume/height fog components, `HeadTrackingComponent`, `RB_Handle`, `RB_Spring`,
     `RadialBlurComponent`, all `SVehicleSim*` / `WillowVehicleSim*` components, all `SceneCapture*` components, wind
     source components, `AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`,
     `GearboxDialogComponent`, `SpecialMoveComponent`, `MovementComponent`, `Drunken*Component`,
     `StatusEffectsComponent`, all `WaypointComponent` subclasses, `WillowCoverComponent`, `WillowPointLight` — plus
     script-only `WillowAIEncounterComponent`): every one inherits `ActorComponent`'s empty no-op body.
   - **All 4 `Engine.ApexComponentBase` subclasses** (`ApexComponentBase`, `ApexDynamicComponent`,
     `ApexStaticComponent`, `ApexStaticDestructibleComponent`) and **`Engine.InstancedStaticMeshComponent`**: all 5
     bind component rigid-body initialization to the same empty no-op body.
   - **All 68 shape-less `PrimitiveComponent` subclasses** (66 native classes inheriting `PrimitiveComponent`'s base
     routine whose body-setup shape query returns `None`, plus 2 script-only arrow subclasses `DebugArrowComponent` and
     `RotationArrowComponent`): includes `PrimitiveComponent`, `CylinderComponent`, `SphereComponent`,
     `BulletListenerComponent`, `MeshComponent`, `ModelComponent`, `ParticleSystemComponent`, `DecalComponent`,
     `SpriteComponent`, `SpriteRTTComponent`, `ArrowComponent`, `LensFlareComponent`, `FluidSurfaceComponent`,
     `FluidInfluenceComponent`, `FoliageComponent`, `LandscapeComponent`, `SplineComponent`, `SocketComponent`,
     `HomingTargetComponent`, `LineBatchComponent`, `CameraConeComponent`, `RB_ConstraintDrawComponent`,
     `RB_RadialImpulseComponent`, and all editor/navigation/population/sound/path/draw rendering components. Because the
     body-setup shape query returns `None`, `PrimitiveComponent`'s set-up creates nothing and writes nothing.

2. **Skeletal mesh components (8 of 160 classes — shared skeletal rule):**
   - `Engine.SkeletalMeshComponent` and all 7 subclasses: `GearboxFramework.GearboxSkeletalMeshComponent`,
     `WillowGame.CustomSkeletalMeshComponent`, `WillowGame.GearLikenessMeshComponent`,
     `WillowGame.WillowPreviewComponent`, `WillowGame.PerchPreviewComponent`,
     `WillowGame.PhysicsJumpPreviewComponent`, and `WillowGame.WillowPopulationPointPreviewComponent`.
   - All 8 share the exact same `SkeletalMeshComponent` rigid-body set-up (already implemented in `player_pawn_tail.rs`,
     updated by §1.2 and §1.3 below).

3. **Static mesh components (6 of 160 classes — `StaticMeshComponent` set-up):**
   - `Engine.StaticMeshComponent` and its 5 non-instanced subclasses: `Engine.BlockingMeshComponent`,
     `Engine.CoverMeshComponent`, `Engine.InteractiveFoliageComponent`, `Engine.SplineMeshComponent`, and
     `GearboxFramework.GearboxStaticMeshComponent`. (Note: `Engine.InstancedStaticMeshComponent` overrides to the empty
     no-op in bucket 1.)
   - **Exact no-op guards (zero writes when any fails):**
     - `StaticMesh` is `None`, no physics scene exists, `BodyInstance` is already non-`None`, or `bDisableAllRigidBody`
       is set.
     - When `Engine.GetPhysXLevel() > 0`, native first ORs `BlockRigidBodyPhysX` (a `BoolProperty` on
       `StaticMeshComponent`) into `PrimitiveComponent.BlockRigidBody` (note: cooked `Engine.upk` declares
       `BlockRigidBody` as a `BoolProperty` with **no** leading `b`) before testing `BlockRigidBody`.
     - When `BlockRigidBody` is clear: returns immediately (no body created).
     - When the mesh uses simple collision (`StaticMesh.BodySetup` non-`None` and either owner is not static, or
       `bUseCompartment` / collision-override applies, or complex-collision eligibility fails): delegates to
       `PrimitiveComponent`'s single-body set-up (`LayerAbsent`).
     - Otherwise (complex triangle-mesh collision): when dynamic (`bFixed` false), returns immediately without creating
       a body (PhysX triangle meshes are static/fixed only); when `bFixed` is true, builds/reuses a cooked triangle-mesh
       `BodyInstance` and PhysX actor (`LayerAbsent`).
   - **ParityMode::Off contract:** write-free preflight before any mutation across attached components; return cleanly
     (no-op) when `StaticMesh` is `None`, `BodyInstance` is non-`None`, `bDisableAllRigidBody` is true, or
     `BlockRigidBody` is false (at `GetPhysXLevel() == 0`, or when both `BlockRigidBody` and `BlockRigidBodyPhysX` are
     false at `GetPhysXLevel() > 0`); otherwise refuse with typed `LayerAbsent` ("a physics layer (rigid bodies)"),
     replacing `UNREAD_CLASS` `NotRead`.

4. **PhysX force-field components (6 of 160 classes — `NxForceFieldComponent` set-up):**
   - `Engine.NxForceFieldComponent`, `Engine.NxForceFieldCylindricalComponent`, `Engine.NxForceFieldGenericComponent`,
     `Engine.NxForceFieldRadialComponent`, `Engine.NxForceFieldTornadoComponent`, and script-only
     `WillowGame.NxFootForceFieldComponent`.
   - **Behaviour:** when `ForceField` is `None` and a physics scene exists, invokes the component's virtual force-field
     creator in the physics scene; when `ForceField` is non-`None`, exact no-op.
   - **ParityMode::Off contract:** no-op when `ForceField` is non-zero; otherwise refuse write-free with typed
     `LayerAbsent` ("a physics layer (rigid bodies)"), replacing `UNREAD_CLASS` `NotRead`.

5. **Brush component (1 of 160 classes — `Engine.BrushComponent`):**
   - **Cooked `Engine.upk` note:** `BrushComponent.CachedPhysBrushData` is a `StructProperty` of struct type
     `KCachedConvexData_Mirror` holding `CachedConvexElements: Array<Int>` (not a top-level `ArrayProperty`).
   - **No-op guards:** returns immediately with zero writes when (`BrushPhysDesc` is zero,
     `CachedPhysBrushData.CachedConvexElements` is empty, and `Brush` is `None`), or when no physics scene exists, or
     `BodyInstance` is non-`None`, or `bDisableAllRigidBody` is true, or (owner is `bStatic`, `BlockRigidBody` is false,
     and owner is not a blocking volume with rigid-body override).
   - Otherwise creates a `BodyInstance` and PhysX convex actor (refuse write-free with typed `LayerAbsent`, "a physics
     layer (rigid bodies)").

6. **Heightfield components (2 of 160 classes — `Engine.TerrainComponent` and `Engine.LandscapeHeightfieldCollisionComponent`):**
   - **No-op guards (identical for both):** returns immediately with zero writes when `BlockRigidBody` is false, no
     physics scene exists, `BodyInstance` is non-`None`, or `bDisableAllRigidBody` is true.
   - Otherwise builds/reuses `RBHeightfield` and creates a `BodyInstance` and PhysX heightfield actor (refuse write-free
     with typed `LayerAbsent`, "a physics layer (rigid bodies)").

### 1.2 Skeletal cloth step (`CLOTH` at line 285 — confirmed `bClothMetal`, exact no-op in `InitializeRBPhysics`, `UNVERIFIED` in game)

In `SkeletalMeshComponent` rigid-body initialization, when `ClothSim` is zero, native empties `ClothMeshIndexData`
and—when `SkeletalMesh` is non-`None` with `SkeletalMesh.bClothMetal` set (confirmed by the cloth-metal helper reading
the three adjacent `SkeletalMesh` floats `ClothMetalImpulseThreshold`, `ClothMetalPenetrationDepth`, and
`ClothMetalMaxDeformationDistance` for PhysX core attachment)—calls the cloth-metal attachment helper. That helper
requires `bEnableClothSimulation`, a non-null `ClothSim`, `bHasPhysicsAssetInstance`, a non-null `PhysicsAssetInstance`,
and exactly 1 entry in `PhysicsAssetInstance.Bodies` before attaching the cloth core to PhysX. Because component rigid-body
initialization does not create `ClothSim` before invoking the helper inside its zero-`ClothSim` branch, `ClothSim` is
guaranteed zero on entry, making the cloth-metal helper an **exact no-op** with zero writes and zero physics calls.

- **ParityMode::Off contract:** remove the `CLOTH` `NotRead` refusal at `player_pawn_tail.rs:285` completely (no need to
  refuse on `SkeletalMesh.bClothMetal` inside `InitializeRBPhysics`; emptying `ClothMeshIndexData` when `ClothSim` is
  zero is the complete script-visible effect of that branch, preflighted write-free with `after_partial_writes` on any
  post-write error).

### 1.3 Skeletal `Attachments` recursion (`UNRECORDED_ATTACHMENT` at line 301, `UNVERIFIED` in game)

In `SkeletalMeshComponent` rigid-body initialization, after updating `bSkelCompFixed`, `ClothMeshIndexData`, and any
rigid/soft bodies on the component itself, native visits each entry in the component's `Attachments` in array order and
recurses into `entry.Component`'s rigid-body initialization with `bSkelCompFixed` whenever `entry.Component` is
non-`None` and `entry.Component.bAttached` is true. Native never reads `AttachedToSkelComponent` here; `bAttached` is
the sole native attachment check.

- **ParityMode::Off contract:** because live attachment in the port is tracked by `actors::attached_to` (not the
  component's `bAttached` slot), a component whose `AttachedToSkelComponent` names `entry` while absent from
  `actors::attached_to` represents unknown attachment state in the port's attach record. Reclassify line 301 from
  `NotRead` to typed `LayerAbsent` (`BOUNDS_LAYER`, matching Refusal L's convention for unrecorded live attachments).

---

## 2. `WillowGame.WillowGlobals.GetPlayerPawnDataManager` and `set_up` (`crates/ow-world/src/world/pawn_data.rs`)

### 2.1 Exact globals setup call site and `GetPlayerPawnDataManager()` (`NATIVE_PAWN_DATA.md` open question 1, `UNVERIFIED` in game)

- **When `ThePlayerPawnDataManager` is filled:** during world initialization, the engine constructs the world's
  `WillowGlobals` instance, stores it in the world's globals slot (the exact object returned by
  `WillowGlobals.GetWillowGlobals()`), and **immediately invokes `WillowGlobals`'s initialization hook**. That hook
  populates `WillowGlobals`'s singleton managers (`ThePlayerPawnDataManager`, damage-over-time manager, customization
  manager, obstacle utility, relevance utility, etc.) before any level actor or controller script executes.
- **What `WillowGlobals.GetPlayerPawnDataManager()` does:** it is a single-field getter that returns
  `ThePlayerPawnDataManager` directly. It performs no null check, no error check, and no lazy construction. When
  `ThePlayerPawnDataManager` is `None` (for example before world initialization has run, or on a freshly constructed
  standalone `WillowGlobals` whose setup was not invoked), native simply returns **`None`**.
- **ParityMode::Off contract (`pawn_data.rs:105`):**
  - Remove the `NotRead` refusal on `None` in `get_manager`: return `ThePlayerPawnDataManager` directly (`None` when
    unset, zero writes).
  - Keep calling `pawn_data::set_up(vm, globals)` during world/globals creation in the host/harness (matching world
    initialization), so live worlds always have `ThePlayerPawnDataManager` populated before controller scripts run.

### 2.2 Existing-instance filter and outer during globals setup (`NATIVE_PAWN_DATA.md` open question 2, `UNVERIFIED` in game)

Inside `WillowGlobals`'s initialization hook, when `ThePlayerPawnDataManager` is `None`, native first scans live
non-CDO, non-archetype `WillowGame.WillowPlayerPawnDataManager` instances and selects the first candidate whose
pending-kill object flag is clear, storing it into `ThePlayerPawnDataManager`. If no non-pending-kill instance exists,
native constructs a new unnamed `WillowPlayerPawnDataManager` with `Outer` set to the `Transient` package, stores it
into `ThePlayerPawnDataManager`, and adds it to the GC root set so garbage collection retains it.

- **ParityMode::Off contract (`pawn_data.rs:86`):**
  - Remove the `NotRead` refusal when a live `WillowPlayerPawnDataManager` already exists.
  - Select the first live non-template, non-pending-kill `WillowPlayerPawnDataManager` if present; otherwise instantiate
    a new one from defaults and store it into `ThePlayerPawnDataManager` (preflighting the field write before creation,
    and marking any post-creation write failure `after_partial_writes`).

---

## 3. `WillowGame.WillowPlayerPawnDataManager.FindAlreadyLoadedObject` and `LoadPlayerPawnData` family (`crates/ow-world/src/world/pawn_data.rs`)

### 3.1 Underlying native lookup and empty path `""` (`pawn_data.rs:126`, `UNVERIFIED` in game)

`WillowPlayerPawnDataManager.FindAlreadyLoadedObject(Path)` neither reads nor mutates any field of the manager and never
loads from disk: it delegates directly to the engine's in-memory object lookup with base class `Core.Object`, a null
outer scope, and subclass matching enabled (non-exact class).

- **Inputs:** string `Path` (optional `*-ini:` config prefix, optional `ClassName'...'` quoting, `:` or `.` separators).
- **Observable results:**
  - Non-creating, non-throwing path resolution expands any `*-ini:` config prefix if present, strips optional
    single-quoted class syntax (`ClassName'InnerPath'` becomes `InnerPath`), normalizes `:` separators to `.`, and walks
    dot-separated outer segments from top-level (`Outer == None`) across already-loaded packages and objects (returning
    `None` if any outer segment is not resident in memory).
  - In-memory lookup (excluding pending-kill objects) matches a live `Core.Object` case-insensitively by `Name` whose
    `Outer` equals the resolved outer object (with cross-package wildcard search disabled, so when the resolved outer is
    `None`, only an object with `Outer == None` can match).
  - **Empty string `""` (`pawn_data.rs:126`):** leaves the outer scope null and the leaf name empty (`None`). Because no
    UE3 package or live object has both `Outer == None` and an empty name, `FindAlreadyLoadedObject("")` returns `None`
    cleanly with zero writes.
- **Side effects and observable ordering constraints:** strictly read-only; zero heap writes and zero disk/package loads.
- **ParityMode::Off contract:** remove the `NotRead` at `pawn_data.rs:126` and return `None` for an empty path.

### 3.2 Partial path without `.` (`NATIVE_PAWN_DATA.md` open question 3, `pawn_data.rs:134`, `UNVERIFIED` in game)

- When `Path` (after optional `Class'...'` unquoting and `:`-to-`.` normalization) contains **no `.`**:
  - Path resolution leaves the outer scope null and keeps `Path` as the leaf name.
  - Because cross-package wildcard lookup is disabled, in-memory lookup **requires `obj.Outer == None`**.
  - Therefore, a partial path without `.` matches **only** a live top-level object with no outer (such as a top-level
    `Package`, or an outerless runtime object in the port) whose own `Name` equals `Path` case-insensitively.
  - It **never** matches an object nested inside a package (for example, `"Pawn_Siren"` without its package prefix
    returns **`None`**).
- **ParityMode::Off contract (`pawn_data.rs:134`):**
  - Remove the `NotRead` refusal on paths without `.`.
  - Normalize `Class'...'` quotes and `:` to `.` first. If the normalized path contains no `.`, match only a live
    top-level object with no outer whose `Name` equals the string case-insensitively (else return `None`).

### 3.3 The `LoadPlayerPawnData` family and unloaded package objects (`pawn_data.rs:200`, `UNVERIFIED` in game)

Behavioral contract for `WillowPlayerPawnDataManager.LoadPlayerPawnData`, `LoadPlayerPawnDataAsync`, and
`LoadDataPackage` (what brings player-class pawn archetypes into memory in the running game):

- **Inputs:** `ObjectPath` (dotted archetype path) or `PackageName`, `bNotifyClients` (`bool`), and (for async) a
  completion callback.
- **Observable results:**
  - **`LoadPlayerPawnData(ObjectPath, bNotifyClients)`:** returns the resident `WillowPlayerPawn` immediately when
    `FindAlreadyLoadedObject(ObjectPath)` finds one; otherwise requires a `.` separator in `ObjectPath` (returning
    `None` if absent), extracts the top-level package name before the first `.`, calls
    `LoadDataPackage(PackageName, bNotifyClients)`, and loads and returns the `WillowPlayerPawn` at `ObjectPath` if
    package loading succeeded (else `None`).
  - **`LoadDataPackage(PackageName, bNotifyClients)`:** appends `_SF` when seekfree cooking is enabled and `PackageName`
    does not already contain `_SF`, loads the package by name, and on success registers a GC referencer on the manager,
    logs the package name, notifies clients (or queues notification on a client/listen server), and returns `true`
    (`false` on failure).
  - **`LoadPlayerPawnDataAsync(ObjectPath, ...)`:** invokes the completion callback immediately if
    `FindAlreadyLoadedObject(ObjectPath)` already finds a resident object; otherwise extracts the top-level package
    prefix before the first `.`, allocates an async request record, and either runs `LoadPlayerPawnData` synchronously
    (during shutdown or non-async mode) or queues an async package load.
- **Side effects and observable ordering constraints:** `FindAlreadyLoadedObject` is always checked before any package
  load; `FindAlreadyLoadedObject` itself never loads from disk.

**Consequence for `FindAlreadyLoadedObject` (`pawn_data.rs:200`):**
- Native `FindAlreadyLoadedObject` **never loads** anything — if an object exists in an installed package on disk that
  has not yet been loaded into memory, native returns **`None`**.
- The reason `pawn_data.rs:200` previously refused with `NotRead` was uncertainty over what `LoadPlayerPawnData*` does.
  That family is now read.
- **ParityMode::Off contract:**
  - In pure native semantics, `FindAlreadyLoadedObject` returns `None` when no live resident object matches `Path`.
  - If the port retains a residency safety guard when an installed package holds `Path` but the harness has not
    preloaded it (so a missing harness preload does not silently drive `BodySelectClass(None)`), reclassify line 200
    from `NotYet::not_read` to **`NotYet::layer_absent(..., "on-demand package loading", RECORD)`** (or allow pure
    `None` once `LoadPlayerPawnData*` / preloading is active), eliminating the `NotRead`.

### 3.4 Outerless runtime objects vs dotted paths (`pawn_data.rs:210`, `UNVERIFIED` in game)

- In native UE3, a runtime object created without a named package outer has `Outer = Transient` (full path
  `Transient.<Name>`).
- In in-memory object lookup, a dotted path `Pkg.Sub.Leaf` resolves `Pkg` from `Outer == None` first, so it can
  **only** match objects whose outermost package is `Pkg`.
- Therefore, an outerless runtime object (the port's stand-in for `Transient`) can **never** match any dotted path
  whose first segment is not `Transient` (case-insensitive).
- **ParityMode::Off contract (`pawn_data.rs:210`):**
  - When `path` contains `.` (or `:`) and its first segment is **not** `"Transient"` (case-insensitive), simply skip
    outerless runtime objects whose `path_name` is unavailable — do not turn a miss into `NotRead`.
  - Only when a query explicitly starts with `"Transient."` and an outerless runtime object shares the leaf name does
    the port lack the outer needed to decide (`NotYet::layer_absent(..., "transient package naming", RECORD)`).

---

## 4. Implementer checklist

### 4.1 `crates/ow-world/src/world/player_pawn_tail.rs`
1. Replace the 11-class allowlist and `UNREAD_CLASS` (`NotRead` at line 253) with the complete 6-bucket dispatch from
   §1.1 across all 160 `ActorComponent` classes:
   - Bucket 1 (all non-primitive `ActorComponent`s, `ApexComponentBase` tree, `InstancedStaticMeshComponent`, and all
     shape-less `PrimitiveComponent`s): no-op.
   - Bucket 2 (`SkeletalMeshComponent` and all 7 subclasses): existing skeletal rule.
   - Bucket 3 (`StaticMeshComponent` and 5 non-instanced subclasses): no-op under §1.1 guards (reading `BlockRigidBody`,
     no leading `b`), else `LayerAbsent` (`RIGID_BODY`, `RIGID_LAYER`).
   - Bucket 4 (`NxForceFieldComponent` and 5 subclasses): no-op if `ForceField` non-zero, else `LayerAbsent`.
   - Bucket 5 (`BrushComponent`): no-op under §1.1 guards (reading `BlockRigidBody` and
     `CachedPhysBrushData.CachedConvexElements`), else `LayerAbsent`.
   - Bucket 6 (`TerrainComponent`, `LandscapeHeightfieldCollisionComponent`): no-op under §1.1 guards (reading
     `BlockRigidBody`), else `LayerAbsent`.
2. Remove the `CLOTH` `NotRead` at line 285 (and the `bClothMetal` refusal check inside `InitializeRBPhysics`): the
   cloth-metal helper is an exact no-op when `ClothSim` is zero.
3. Reclassify `UNRECORDED_ATTACHMENT` (line 301) from `NotRead` to typed `LayerAbsent` (`BOUNDS_LAYER`).
4. Keep the 2 loader/residency guards (`NOT_LOADED` at lines 163 and 199).

### 4.2 `crates/ow-world/src/world/pawn_data.rs`
1. `set_up` (line 86): remove `NotRead`; when `ThePlayerPawnDataManager` is `None`, select the first live
   non-pending-kill `WillowPlayerPawnDataManager` if one exists, else instantiate from defaults.
2. `get_manager` (line 105): remove `NotRead`; return `ThePlayerPawnDataManager` directly (`None` when unset).
3. `find_loaded` (lines 126, 134):
   - Return `None` on empty string `""`.
   - Normalize optional `Class'...'` quotes and `:` to `.`.
   - On a single-segment path (no `.`), match only live objects with `Outer == None` and matching `Name`
     (case-insensitive), else return `None`.
4. `lookup` (lines 200, 210):
   - Skip outerless runtime objects when the dotted path's first segment is not `"Transient"` (case-insensitive); keep
     only a `LayerAbsent` guard if the query explicitly starts with `"Transient."`.
   - Reclassify unloaded installed-package hits (line 200) from `NotRead` to typed `LayerAbsent` ("on-demand package
     loading") (or return `None` if/when the host opts into pure in-memory lookup semantics).

---

## 5. Synthetic test plan (for the follow-up implementation lane)

1. **`InitializeRBPhysics` full 160-class dispatch:**
   - Attached non-primitive component outside old 7-class list (e.g. `Engine.AudioComponent`,
     `GearboxFramework.AIComponent`, `WillowGame.WaypointComponent`): no-op, zero writes.
   - Attached shape-less primitive outside old list (e.g. `Engine.ParticleSystemComponent`, `Engine.SphereComponent`,
     `Engine.DecalComponent`, `Engine.SpriteComponent`, `WillowGame.BulletListenerComponent`,
     `Engine.InstancedStaticMeshComponent`, `Engine.ApexStaticDestructibleComponent`): no-op, zero writes.
   - Attached `WillowGame.WillowPreviewComponent` (skeletal subclass outside old 4-class list): runs skeletal rule,
     sets `bSkelCompFixed`, empties `ClothMeshIndexData`.
   - Attached `Engine.SkeletalMeshComponent` with `ClothSim` zero and `SkeletalMesh.bClothMetal` true: succeeds
     (no `NotRead`), sets `bSkelCompFixed`, empties `ClothMeshIndexData`.
   - Attached `Engine.StaticMeshComponent` with `StaticMesh` absent, `bDisableAllRigidBody` true, or
     `BlockRigidBody` false: no-op; with `StaticMesh` present, `BodyInstance` absent, `bDisableAllRigidBody` false,
     `BlockRigidBody` true, and `fixed` true: refuses with `LayerAbsent` (`RIGID_LAYER`), not `NotRead`.
   - Attached `Engine.NxForceFieldRadialComponent` with `ForceField` zero: refuses with `LayerAbsent`, not `NotRead`;
     with `ForceField` non-zero: no-op.
   - Attached `Engine.TerrainComponent` or `Engine.LandscapeHeightfieldCollisionComponent` with `BlockRigidBody` false:
     no-op; with `BlockRigidBody` true and `BodyInstance` absent: refuses with `LayerAbsent`.
   - Attached `Engine.BrushComponent` with `Brush` absent, `BrushPhysDesc` zero, and
     `CachedPhysBrushData.CachedConvexElements` empty: no-op; with `Brush` present (or non-empty
     `CachedPhysBrushData.CachedConvexElements`) and `BodyInstance` absent: refuses with `LayerAbsent`.
   - Back-linked `Attachments` entry missing from `actors::attached_to`: refuses with `LayerAbsent` (`BOUNDS_LAYER`),
     not `NotRead`.
2. **`WillowGlobals.GetPlayerPawnDataManager` and `set_up`:**
   - `GetPlayerPawnDataManager()` on a `WillowGlobals` with `ThePlayerPawnDataManager` absent: returns `None` (no
     `NotRead`, no lazy creation).
   - `set_up(vm, globals)` when a live `WillowPlayerPawnDataManager` already exists: reuses that exact instance and
     stores it in `ThePlayerPawnDataManager` (no `NotRead`).
   - `set_up(vm, globals)` when none exists: creates a new instance and stores it in `ThePlayerPawnDataManager`.
3. **`WillowPlayerPawnDataManager.FindAlreadyLoadedObject`:**
   - `FindAlreadyLoadedObject("")`: returns `None` (no `NotRead`).
   - `FindAlreadyLoadedObject("Pawn_Siren")` (partial path without `.` when `GD_Siren.Pawn_Siren` is loaded): returns
     `None` (does not match sub-object inside a package).
   - `FindAlreadyLoadedObject("WillowPlayerPawn'GD_Siren.Pawn_Siren'")` and `"GD_Siren:Pawn_Siren"`: resolves to the
     loaded `GD_Siren.Pawn_Siren` object.
   - `FindAlreadyLoadedObject("GD_Siren.Pawn_Siren")` when an unrelated outerless runtime object is also named
     `Pawn_Siren` and `GD_Siren.Pawn_Siren` is not loaded: skips the outerless runtime object (does not emit the
     unnamed-object `NotRead`).
   - Unloaded object present in an installed package: returns typed `LayerAbsent` ("on-demand package loading") (or
     `None` under pure semantics), never `NotRead`.

---

## 6. `bl-sdk` live-check plan (to promote rules from `UNVERIFIED`)

1. **`InitializeRBPhysics` on Maya and non-skeletal components:** attach a `ParticleSystemComponent` and a
   `StaticMeshComponent` (`BlockRigidBody = false`) to a test pawn in Sanctuary, call `InitializeRBPhysics()`, and
   confirm `BodyInstance` remains `None` on both while `bSkelCompFixed` updates on skeletal components.
2. **Cloth-metal no-op:** inspect a `SkeletalMeshComponent` with `ClothSim == 0` and a mesh whose `bClothMetal == true`
   before and after `InitializeRBPhysics()` and confirm `ClothSim` remains `0` and `ClothMeshIndexData` is emptied.
3. **`WillowGlobals.ThePlayerPawnDataManager`:** at main menu and in Sanctuary, inspect
   `GetWillowGlobals().GetPlayerPawnDataManager()`, confirm its `Outer` is `Transient` and it is retained in the GC root
   set, and call `GetPlayerPawnDataManager()` on a freshly constructed `WillowGlobals` (`NewObject`) to confirm it
   returns `None`.
4. **`FindAlreadyLoadedObject` edge inputs:** in Sanctuary, call `FindAlreadyLoadedObject("")`,
   `FindAlreadyLoadedObject("Pawn_Siren")` (expect `None`), `FindAlreadyLoadedObject("Engine")` (expect the top-level
   `Engine` package), and `FindAlreadyLoadedObject("WillowPlayerPawn'<Maya archetype path>'")` (expect Maya's
   archetype).
