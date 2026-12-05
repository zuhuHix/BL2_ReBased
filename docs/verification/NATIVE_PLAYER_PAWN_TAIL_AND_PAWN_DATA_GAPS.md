# Native notes: `player_pawn_tail` (`InitializeRBPhysics`) and `pawn_data` (`WillowPlayerPawnDataManager`) gaps

AI-assisted (Antigravity).

Own-words behavioural notes closing every remaining behavioural `NotRead` stop in
`crates/ow-world/src/world/player_pawn_tail.rs` (14 `NotRead`/`not_read` mentions: 5 runtime refusal sites) and
`crates/ow-world/src/world/pawn_data.rs` (11 `NotRead`/`not_read` mentions: 6 runtime refusal sites), from static
native analysis of `Borderlands2.exe` and cooked package inspection across all 9 installed packages (`Core.upk`,
`Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`, `WillowGame.upk`, `GFxUI.upk`, `IpDrv.upk`,
`OnlineSubsystemSteamworks.upk`, `AkAudio.upk`).

**Verification status:** every rule in this document is **`UNVERIFIED` in game** until confirmed with a live `bl-sdk`
session (section 6).

---

## 0. Complete 11-site runtime `NotRead` disposition map

### 0.1 `crates/ow-world/src/world/player_pawn_tail.rs` (14 mentions; 5 runtime sites)

| Line | Current `NotRead` site | Disposition | Section / replacement rule |
|---:|---|---|---|
| 163 | `check_entry` -> `NOT_LOADED`: unloaded/failed/slotless entry component | **KEEP** | VM loader/residency guard ("a load is a write"; not unread native behaviour). |
| 199 | `require_resident` -> `NOT_LOADED`: unloaded/failed/slotless mesh or attachment component | **KEEP** | VM loader/residency guard. |
| 253 | `UNREAD_CLASS`: rigid-body set-up for any `ActorComponent` outside the 11-class allowlist | **CLOSED** | §1.1: Complete 160-class `ActorComponent` census across all 9 packages collapses to 6 exact dispatch buckets: 137 exact no-ops, 8 skeletal classes (shared rule), and 15 body-creating primitive classes (`StaticMeshComponent`, `NxForceFieldComponent`, `BrushComponent`, `TerrainComponent`, `LandscapeHeightfieldCollisionComponent`) whose guards either no-op or map to `NotYet { LayerAbsent("a physics layer (rigid bodies)") }`. |
| 285 | `CLOTH`: skeletal cloth set-up when `ClothSim` is zero and `SkeletalMesh.bClothMetal` is set | **CLOSED** | §1.2: `CLOTH_BOOL` is confirmed to be `SkeletalMesh.bClothMetal` (not merely fitted), and the cloth-metal helper immediately checks `ClothSim != None`; because `InitComponentRBPhys` only calls it when `ClothSim == None` (without creating `ClothSim` first in this build), the cloth step is an **exact no-op** with zero writes. |
| 301 | `UNRECORDED_ATTACHMENT`: `Attachments` component back-linked via `AttachedToSkelComponent` but absent from `actors::attached_to` | **RECLASSIFY** | §1.3: Native only checks `Component != None && Component.bAttached` (never reads `AttachedToSkelComponent`). In the port, unknown live attachment is a port-tracking layer boundary matching Refusal L (`LayerAbsent`, `BOUNDS_LAYER`), not unread native behaviour. |

### 0.2 `crates/ow-world/src/world/pawn_data.rs` (11 mentions; 6 runtime sites)

| Line | Current `NotRead` site | Disposition | Section / replacement rule |
|---:|---|---|---|
| 86 | `set_up`: existing live `WillowPlayerPawnDataManager` (`NATIVE_PAWN_DATA.md` open question 2) | **CLOSED** | §2.2: Native iterates live `WillowPlayerPawnDataManager` instances (excluding CDO and archetype objects), checks `UObject::IsPendingKill()`, and picks the first non-pending-kill instance; otherwise constructs a new unnamed instance in the `Transient` package and adds it to the root set. |
| 105 | `get_manager`: `ThePlayerPawnDataManager == None` (`NATIVE_PAWN_DATA.md` open question 1) | **CLOSED** | §2.1: Exact setup call site located: `UWorld::Init` creates the world's `WillowGlobals` and immediately invokes its initialisation virtual before any map actor or controller script runs. `WillowGlobals.GetPlayerPawnDataManager()` itself is a plain field read returning `None` when unset (no lazy creation, no refusal). |
| 126 | `find_loaded`: empty path `""` | **CLOSED** | §3.1: `FindAlreadyLoadedObject` invokes `StaticFindObject(Object, None, Path, false)`. For `""`, `ResolveName` leaves `InOuter = None` and looks up `NAME_None` with `AnyPackage = false` (requiring `Outer == None` and `Name == NAME_None`), which matches no UE3 object and returns `None`. |
| 134 | `find_loaded`: partial path without `.` (`NATIVE_PAWN_DATA.md` open question 3) | **CLOSED** | §3.2: After optional `Class'...'` unquoting and `:`-to-`.` normalization, when no `.` is present `InOuter` remains `None` and `AnyPackage` is `false`, so lookup matches **only** a live top-level object with `Outer == None` whose own `Name` equals `Path` case-insensitively (e.g. a top-level package; never a sub-object inside a package). |
| 200 | `lookup`: path exists in an installed package but is not loaded (`LoadPlayerPawnData` family not read) | **CLOSED / RECLASSIFY** | §3.3: Full `LoadPlayerPawnData` / `LoadPlayerPawnDataAsync` / `LoadDataPackage` family read. `FindAlreadyLoadedObject` itself **never loads** and returns `None` for any unloaded package object. If the port keeps a harness residency guard for unloaded definitions until `LoadPlayerPawnData*` is wired, classify it as `NotYet { LayerAbsent("on-demand package loading") }` (or return `None` once preloading is trusted), not `NotRead`. |
| 210 | `lookup`: unnamed runtime object matching `leaf` | **CLOSED (non-`Transient`)** | §3.4: Dotted paths walk every outer segment from `Outer == None`, so a path whose top-level package is not `Transient` can never match a transient/outerless runtime object; skip outerless runtime objects for all non-`Transient` dotted paths (only a `Transient.<leaf>` query remains a port-naming limitation). |

**Summary:** Every behavioural `NotRead` across both modules is closed by native analysis; only the 2 loader/residency
guards (`player_pawn_tail.rs` lines 163, 199) remain `NotRead` (or port residency/layer guards where the port chooses
to guard absent physics/on-demand-loading/attachment-tracking layers).

---

## 1. `WillowPawn.InitializeRBPhysics` (`crates/ow-world/src/world/player_pawn_tail.rs`)

### 1.1 Complete 160-class `ActorComponent` rigid-body set-up census (`UNVERIFIED` in game)

`WillowPawn.InitializeRBPhysics` calls `Actor::InitRBPhys`, which visits each attached component (or only
`CollisionComponent` when `Physics == PHYS_RigidBody`) and invokes the component's `InitComponentRBPhys(bFixed)`
virtual (`bFixed = (Physics != PHYS_RigidBody)`).

Enumerating every `Engine.ActorComponent` class across all 9 cooked packages gives exactly **160 classes** (64
non-primitive `ActorComponent` classes and 96 `PrimitiveComponent` classes). Inspecting `InitComponentRBPhys` (and, for
`PrimitiveComponent` subclasses sharing the base primitive routine, their `GetRB_BodySetup` shape virtual) partitions
all 160 classes with zero remainder into **6 buckets**:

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
     bind `InitComponentRBPhys` to the same empty no-op body.
   - **All 68 shape-less `PrimitiveComponent` subclasses** (66 native classes inheriting `PrimitiveComponent`'s base
     routine whose `GetRB_BodySetup` returns `None`, plus 2 script-only arrow subclasses `DebugArrowComponent` and
     `RotationArrowComponent`): includes `PrimitiveComponent`, `CylinderComponent`, `SphereComponent`,
     `BulletListenerComponent`, `MeshComponent`, `ModelComponent`, `ParticleSystemComponent`, `DecalComponent`,
     `SpriteComponent`, `SpriteRTTComponent`, `ArrowComponent`, `LensFlareComponent`, `FluidSurfaceComponent`,
     `FluidInfluenceComponent`, `FoliageComponent`, `LandscapeComponent`, `SplineComponent`, `SocketComponent`,
     `HomingTargetComponent`, `LineBatchComponent`, `CameraConeComponent`, `RB_ConstraintDrawComponent`,
     `RB_RadialImpulseComponent`, and all editor/navigation/population/sound/path/draw rendering components. Because
     `GetRB_BodySetup` returns `None`, `PrimitiveComponent`'s set-up creates nothing and writes nothing.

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
     - `StaticMesh == None`, or no physics scene, or `BodyInstance != None`, or `bDisableAllRigidBody` is set.
     - If `Engine.GetPhysXLevel() > 0`, native first updates `bBlockRigidBody` by OR-ing in `BlockRigidBodyPhysX` (a
       `BoolProperty` on `StaticMeshComponent`) before testing `bBlockRigidBody`.
     - If `bBlockRigidBody` is clear: returns immediately (no body created).
     - If the mesh uses simple collision (`StaticMesh.BodySetup != None` and either owner is not static, or
       `bUseCompartment`/collision-override applies, or complex-collision eligibility fails): delegates to
       `PrimitiveComponent`'s single-body set-up (`LayerAbsent`).
     - Otherwise (complex triangle-mesh collision): if `!bFixed` (dynamic rigid body), returns immediately without
       creating a body (PhysX triangle meshes are static/fixed only); if `bFixed`, builds/reuses a cooked triangle-mesh
       `BodyInstance` and PhysX actor (`LayerAbsent`).
   - **ParityMode::Off contract:** when `StaticMesh == None`, `BodyInstance != None`, `bDisableAllRigidBody`, or
     `!bBlockRigidBody` (assuming `GetPhysXLevel() == 0` unless configured otherwise; if `BlockRigidBodyPhysX` is set
     when `GetPhysXLevel() > 0`, treat as blocking), return `Ok(())` (no-op); otherwise refuse with
     `NotYet { LayerAbsent("a physics layer (rigid bodies)") }` (replacing `UNREAD_CLASS` `NotRead`).

4. **PhysX force-field components (6 of 160 classes — `NxForceFieldComponent` set-up):**
   - `Engine.NxForceFieldComponent`, `Engine.NxForceFieldCylindricalComponent`, `Engine.NxForceFieldGenericComponent`,
     `Engine.NxForceFieldRadialComponent`, `Engine.NxForceFieldTornadoComponent`, and script-only
     `WillowGame.NxFootForceFieldComponent`.
   - **Behaviour:** if `ForceField == None` and a physics scene exists, invokes the component's virtual force-field
     creator in the physics scene; if `ForceField != None`, no-op.
   - **ParityMode::Off contract:** no-op when `ForceField` pointer is non-zero; otherwise
     `NotYet { LayerAbsent("a physics layer (rigid bodies)") }` (replacing `UNREAD_CLASS` `NotRead`).

5. **Brush component (1 of 160 classes — `Engine.BrushComponent`):**
   - **No-op guards:** returns immediately if (`BrushPhysDesc` is zero AND `CachedPhysBrushData` is empty AND
     `Brush == None`), OR no physics scene, OR `BodyInstance != None`, OR `bDisableAllRigidBody`, OR (owner is `bStatic`
     AND `!bBlockRigidBody` AND owner is not a blocking volume with rigid-body override).
   - Otherwise creates a `BodyInstance` and PhysX convex actor (`NotYet { LayerAbsent("a physics layer (rigid bodies)") }`).

6. **Heightfield components (2 of 160 classes — `Engine.TerrainComponent` and `Engine.LandscapeHeightfieldCollisionComponent`):**
   - **No-op guards (identical for both):** returns immediately if `!bBlockRigidBody`, OR no physics scene, OR
     `BodyInstance != None`, OR `bDisableAllRigidBody`.
   - Otherwise builds/reuses `RBHeightfield` and creates a `BodyInstance` and PhysX heightfield actor
     (`NotYet { LayerAbsent("a physics layer (rigid bodies)") }`).

### 1.2 Skeletal cloth step (`CLOTH` at line 285 — proven `bClothMetal`, exact no-op in `InitializeRBPhysics`, `UNVERIFIED` in game)

In `SkeletalMeshComponent`'s `InitComponentRBPhys`:
1. When `ClothSim` is zero:
   - Empties `ClothMeshIndexData` (`ArrayNum = 0`, `ArrayMax = 0`, frees backing storage).
   - If `SkeletalMesh != None` and `SkeletalMesh.bClothMetal` is set, calls the component's cloth-metal attachment
     helper.
     - **Field identity confirmed:** the helper reads the three `SkeletalMesh` float properties immediately following
       `bClothMetal` — `ClothMetalImpulseThreshold`, `ClothMetalPenetrationDepth`, and
       `ClothMetalMaxDeformationDistance` — and passes them directly to PhysX's `attachToCore`. This confirms
       `CLOTH_BOOL` is indeed **`bClothMetal`** (no longer merely fitted).
2. Inside the cloth-metal attachment helper:
   - First checks `this.bEnableClothSimulation` (bool on `SkeletalMeshComponent`).
   - Next checks **`this.ClothSim != None`** AND `this.bHasPhysicsAssetInstance` AND `this.PhysicsAssetInstance != None`
     AND `this.PhysicsAssetInstance.Bodies.Num() == 1`.
   - Only when **all** of those hold does it compute the single body's shape volume (sphere, box, capsule) and attach
     the cloth core to the PhysX actor.
3. **Consequence for `InitializeRBPhysics`:** in this build, `SkeletalMeshComponent::InitComponentRBPhys` does **not**
   create `ClothSim` before calling the cloth-metal helper inside the `if (ClothSim == None)` branch. Therefore, when
   invoked from `InitializeRBPhysics`, `this.ClothSim` is **guaranteed zero**, and the cloth-metal helper **always
   returns immediately with zero writes and zero physics calls**!
- **ParityMode::Off contract:** remove the `CLOTH` `NotRead` refusal at `player_pawn_tail.rs:285` completely (and do
  not even need to inspect `SkeletalMesh.bClothMetal` as a refusal trigger inside `InitializeRBPhysics`; emptying
  `ClothMeshIndexData` when `ClothSim` is zero is the complete script-visible effect of that branch).

### 1.3 Skeletal `Attachments` recursion (`UNRECORDED_ATTACHMENT` at line 301, `UNVERIFIED` in game)

In `SkeletalMeshComponent`'s `InitComponentRBPhys`:
- After updating `bSkelCompFixed`, `ClothMeshIndexData`, and any rigid/soft bodies on `self`, native loops over
  `this.Attachments` in array order.
- For each entry: if `entry.Component != None && entry.Component.bAttached`, native calls
  `entry.Component.InitComponentRBPhys(this.bSkelCompFixed)`.
- Native does **not** read `AttachedToSkelComponent` in this loop; `bAttached` is the sole native attachment check.
- **ParityMode::Off contract:** because live attachment in the port is tracked by `actors::attached_to` (not the
  component's `bAttached` slot), a component whose `AttachedToSkelComponent` names `entry` while absent from
  `actors::attached_to` represents unknown attachment state in the port's attach record. Reclassify line 301 from
  `NotYet::not_read` to **`NotYet::layer_absent(UNRECORDED_ATTACHMENT, BOUNDS_LAYER, RECORD_LAYER)`** (matching
  Refusal L's `LayerAbsent` convention for unrecorded live attachments).

---

## 2. `WillowGlobals.GetPlayerPawnDataManager` and `set_up` (`crates/ow-world/src/world/pawn_data.rs`)

### 2.1 Exact globals setup call site and `GetPlayerPawnDataManager()` (`NATIVE_PAWN_DATA.md` open question 1, `UNVERIFIED` in game)

- **When `ThePlayerPawnDataManager` is filled:** during world initialization (`UWorld::Init`), the engine constructs
  the world's `WillowGlobals` instance, stores it in the world's globals pointer (the exact pointer returned by
  `WillowGlobals.GetWillowGlobals()`), and **immediately invokes `WillowGlobals`'s initialization virtual**. That
  virtual populates all of `WillowGlobals`'s singleton managers (`ThePlayerPawnDataManager`, damage-over-time manager,
  customization manager, obstacle utility, relevance utility, etc.) before any level actor or controller script executes.
- **What `WillowGlobals.GetPlayerPawnDataManager()` does:** it is a one-line getter that returns
  `this.ThePlayerPawnDataManager` directly. It performs no null check, no error check, and no lazy construction. If
  `ThePlayerPawnDataManager` is `None` (for example before `UWorld::Init` has run, or on a freshly constructed
  standalone `WillowGlobals` whose setup was not invoked), native simply returns **`None`**.
- **ParityMode::Off contract (`pawn_data.rs:105`):**
  - Remove the `NotRead` refusal on `None` in `get_manager`: return `Ok(Value::Object(object(&c.vm.space, globals, FIELD)?))` directly.
  - Keep calling `pawn_data::set_up(vm, globals)` during world/globals creation in the host/harness (matching
    `UWorld::Init`), so live worlds always have `ThePlayerPawnDataManager` populated before controller scripts run.

### 2.2 Existing-instance filter and outer during globals setup (`NATIVE_PAWN_DATA.md` open question 2, `UNVERIFIED` in game)

Inside `WillowGlobals`'s initialization virtual, when `this.ThePlayerPawnDataManager == None`:

1. **Search for an existing live manager:**
   - Iterates all live `UObject`s of class `WillowGame.WillowPlayerPawnDataManager` (via `TObjectIterator`, which
     excludes `RF_ClassDefaultObject`, and in non-editor builds also excludes `RF_ArchetypeObject` and pending-kill
     flags).
   - For each candidate, calls **`UObject::IsPendingKill()`** (tests the `RF_PendingKill` object flag).
   - Takes the **first** candidate for which `IsPendingKill()` returns `false` and stores it into
     `this.ThePlayerPawnDataManager`.
2. **Create if none found:**
   - If `this.ThePlayerPawnDataManager` is still `None`, calls `GetTransientPackage()` to obtain the engine's
     **`Transient`** package as the `Outer`.
   - Constructs a new `WillowPlayerPawnDataManager` with `Name = NAME_None` and `Outer = Transient`, stores it into
     `this.ThePlayerPawnDataManager`, and calls `AddToRoot()` (setting `RF_RootSet` so garbage collection never
     collects it).

- **ParityMode::Off contract (`pawn_data.rs:86`):**
  - Remove the `NotRead` refusal when `vm.space.live(class).next().is_some()`.
  - Since `vm.space.live(class)` already yields live non-template/non-CDO instances (and `WillowPlayerPawnDataManager`
    is a non-actor `Object` with no `PendingKill` path in the port unless explicitly flagged), pick the first live
    non-pending-kill `WillowPlayerPawnDataManager` and store it into `ThePlayerPawnDataManager`; if none exists,
    instantiate a new one from defaults and store it.

---

## 3. `WillowPlayerPawnDataManager.FindAlreadyLoadedObject` and `LoadPlayerPawnData` family (`crates/ow-world/src/world/pawn_data.rs`)

### 3.1 Underlying native lookup and empty path `""` (`pawn_data.rs:126`, `UNVERIFIED` in game)

`WillowPlayerPawnDataManager.FindAlreadyLoadedObject(Path)` executes:
- Passes `""` when `Path` is empty, otherwise the string buffer of `Path`.
- Calls **`UObject::StaticFindObject(UObject::StaticClass(), /*InOuter=*/None, Path, /*ExactClass=*/false)`**.
- Does **not** read or mutate any fields of `self` (`WillowPlayerPawnDataManager`), and **never loads** any package or
  object from disk.

Inside `StaticFindObject(Object, None, Path, false)`:
1. **`ResolveName(&InOuter, &InName, bCreate = false, bThrow = false)`:**
   - Expands any `engine-ini:` / `game-ini:` / `input-ini:` / `editor-ini:` / `ui-ini:` config redirection prefix if
     present (rare; not used on gameplay paths).
   - If `InName` contains single quotes (`ClassName'InnerPath'`), strips everything up to the first `'` and from the
     last `'` onward, keeping `InnerPath`.
   - Replaces every `:` separator with `.`.
   - Loops while `InName` contains `.`:
     - Splits off the leftmost segment before `.` as `OuterName`.
     - Looks up an already-loaded `Package` matching `OuterName` within the current `InOuter` (or, if not found as a
       `Package`, any already-loaded `Object` matching `OuterName` — using `ANY_PACKAGE` if `InOuter == None`).
     - If no matching outer object exists in memory, `ResolveName` fails and `StaticFindObject` returns **`None`**.
     - Otherwise advances `InOuter` to the found object and continues with the substring after `.`.
2. **`StaticFindObjectFast(Object, InOuter, FName(InName), bExactClass = false, bAnyPackage = false)`:**
   - Excludes objects marked for destruction (`RF_PendingKill` / GC-excluded flags in non-editor builds).
   - **When `InOuter == None` and `bAnyPackage == false`:** matches **only** a live `Object` whose **`Outer == None`**
     and whose `Name` matches `FName(InName)` (case-insensitive).
   - **When `InOuter != None`:** matches **only** a live `Object` whose **`Outer == InOuter`** and whose `Name` matches
     `FName(InName)` (case-insensitive).
   - Returns the matching object or `None`.

**Exact rule for empty string `""` (`pawn_data.rs:126`):**
- `ResolveName` sees no `.`, leaving `InOuter = None` and `InName = ""`.
- `FName("")` is `NAME_None`.
- `StaticFindObjectFast` searches for a live object with `Outer == None && Name == NAME_None`.
- No UE3 package or live object has `Outer == None` and `Name == NAME_None`, so **`FindAlreadyLoadedObject("")` returns
  `None`** (no error, no refusal).
- **ParityMode::Off contract:** remove the `NotRead` at `pawn_data.rs:126` and return `Ok(Value::Object(None))` for an
  empty path.

### 3.2 Partial path without `.` (`NATIVE_PAWN_DATA.md` open question 3, `pawn_data.rs:134`, `UNVERIFIED` in game)

- When `Path` (after optional `Class'...'` unquoting and `:`-to-`.` normalization) contains **no `.`**:
  - `ResolveName` succeeds immediately with `InOuter = None` and `InName = Path`.
  - `StaticFindObjectFast` runs with `InOuter = None` and `bAnyPackage = false`, so it **requires `obj.Outer == None`**.
  - Therefore, a partial path without `.` matches **only** a live top-level object with no outer (such as a top-level
    `Package`, or an outerless runtime object in the port) whose own `Name` equals `Path` case-insensitively.
  - It **never** matches an object nested inside a package (for example, `"Pawn_Siren"` without its package prefix
    returns **`None`**).
- **ParityMode::Off contract (`pawn_data.rs:134`):**
  - Remove the `NotRead` refusal on paths without `.`.
  - Normalize `Class'...'` quotes and `:` -> `.` first. If the normalized path contains no `.`, match only a live
    top-level object with no outer whose `Name` equals the string case-insensitively (else return `None`).

### 3.3 The `LoadPlayerPawnData` family and unloaded package objects (`pawn_data.rs:200`, `UNVERIFIED` in game)

Reading `WillowPlayerPawnDataManager.LoadPlayerPawnData`, `LoadPlayerPawnDataAsync`, and `LoadDataPackage` settles what
puts player-class pawn archetypes into memory in the running game:

1. **`LoadPlayerPawnData(ObjectPath, bNotifyClients)`:**
   - First calls `FindAlreadyLoadedObject(ObjectPath)` and casts the result to `WillowPlayerPawn`. If found, returns it
     immediately.
   - Otherwise, finds the first `.` in `ObjectPath`. If there is no `.`, returns `None`.
   - Extracts the top-level package name before the first `.` and calls `LoadDataPackage(PackageName, bNotifyClients)`.
   - If `LoadDataPackage` succeeds, loads and returns the `WillowPlayerPawn` at `ObjectPath` via `StaticLoadObject`.
2. **`LoadDataPackage(PackageName, bNotifyClients)`:**
   - When seekfree cooking is enabled and `PackageName` does not already contain `_SF`, appends `_SF`.
   - Calls `LoadPackage(None, PackageName, 0)`.
   - If loading succeeds, registers a referencer for the package on the manager (preventing GC from unloading it), logs
     the package name, and notifies clients (or queues notification when on a client/listen server). Returns `true`; on
     failure returns `false`.
3. **`LoadPlayerPawnDataAsync(ObjectPath, ...)`:**
   - First calls `FindAlreadyLoadedObject(ObjectPath)`. If already resident, invokes the completion callback
     immediately.
   - Otherwise extracts the top-level package prefix before the first `.`, allocates an async request record, and
     either runs `LoadPlayerPawnData` synchronously (during shutdown/non-async mode) or queues an async package load.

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
- In `StaticFindObject`, a dotted path `Pkg.Sub.Leaf` resolves `Pkg` from `Outer == None` first, so it can **only**
  match objects whose outermost package is `Pkg`.
- Therefore, an outerless runtime object (the port's stand-in for `Transient`) can **never** match any dotted path
  whose first segment is not `Transient` (case-insensitive).
- **ParityMode::Off contract (`pawn_data.rs:210`):**
  - When `path` contains `.` (or `:`) and its first segment is **not** `"Transient"` (case-insensitive), simply skip
    outerless runtime objects whose `path_name` is unavailable — do not turn a miss into `NotRead`!
  - Only when a query explicitly starts with `"Transient."` and an outerless runtime object shares the leaf name does
    the port lack the outer needed to decide (`NotYet::layer_absent(..., "transient package naming", RECORD)`).

---

## 4. Implementer checklist

### 4.1 `crates/ow-world/src/world/player_pawn_tail.rs`
1. Replace the 11-class allowlist + `UNREAD_CLASS` (`NotRead` at line 253) with the complete 6-bucket dispatch from
   §1.1 across all 160 `ActorComponent` classes:
   - Bucket 1 (all non-primitive `ActorComponent`s, `ApexComponentBase` tree, `InstancedStaticMeshComponent`, and all
     shape-less `PrimitiveComponent`s): `Ok(())` no-op.
   - Bucket 2 (`SkeletalMeshComponent` and all 7 subclasses): existing skeletal rule.
   - Bucket 3 (`StaticMeshComponent` and 5 non-instanced subclasses): no-op under §1.1 guards, else `LayerAbsent`
     (`RIGID_BODY`, `RIGID_LAYER`).
   - Bucket 4 (`NxForceFieldComponent` and 5 subclasses): no-op if `ForceField` non-zero, else `LayerAbsent`.
   - Bucket 5 (`BrushComponent`): no-op under §1.1 guards, else `LayerAbsent`.
   - Bucket 6 (`TerrainComponent`, `LandscapeHeightfieldCollisionComponent`): no-op under §1.1 guards, else
     `LayerAbsent`.
2. Remove the `CLOTH` `NotRead` at line 285 (and the `bClothMetal` refusal check inside `InitializeRBPhysics`): the
   cloth-metal helper is an exact no-op when `ClothSim` is zero.
3. Reclassify `UNRECORDED_ATTACHMENT` (line 301) from `NotYet::not_read` to `NotYet::layer_absent` (`BOUNDS_LAYER`).
4. Keep the 2 loader/residency guards (`NOT_LOADED` at lines 163 and 199).

### 4.2 `crates/ow-world/src/world/pawn_data.rs`
1. `set_up` (line 86): remove `NotRead`; when `ThePlayerPawnDataManager` is `None`, select the first live
   non-pending-kill `WillowPlayerPawnDataManager` if one exists, else instantiate from defaults.
2. `get_manager` (line 105): remove `NotRead`; return `Value::Object(this.ThePlayerPawnDataManager)` directly (`None`
   when unset).
3. `find_loaded` (lines 126, 134):
   - Return `Ok(Value::Object(None))` on empty string `""`.
   - Normalize optional `Class'...'` quotes and `:` -> `.`.
   - On a single-segment path (no `.`), match only live objects with `Outer == None` and matching `Name`
     (case-insensitive), else return `None`.
4. `lookup` (lines 200, 210):
   - Skip outerless runtime objects when the dotted path's first segment is not `"Transient"` (case-insensitive); keep
     only a `LayerAbsent` guard if the query explicitly starts with `"Transient."`.
   - Reclassify unloaded installed-package hits (line 200) from `NotRead` to `LayerAbsent("on-demand package loading")`
     (or return `None` if/when the host opts into pure `StaticFindObject` semantics).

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
   - Attached `Engine.SkeletalMeshComponent` with `ClothSim` zero and `SkeletalMesh.bClothMetal == true`: succeeds
     (no `NotRead`), sets `bSkelCompFixed`, empties `ClothMeshIndexData`.
   - Attached `Engine.StaticMeshComponent` with `StaticMesh == None` or `bDisableAllRigidBody == true` or
     `bBlockRigidBody == false`: no-op; with `StaticMesh != None`, `BodyInstance == None`, `bDisableAllRigidBody ==
     false`, `bBlockRigidBody == true`, and `fixed == true`: refuses with `LayerAbsent` (`RIGID_LAYER`), not `NotRead`.
   - Attached `Engine.NxForceFieldRadialComponent` with `ForceField` zero: refuses with `LayerAbsent`, not `NotRead`;
     with `ForceField` non-zero: no-op.
   - Attached `Engine.TerrainComponent` or `Engine.LandscapeHeightfieldCollisionComponent` with `bBlockRigidBody == false`:
     no-op; with `bBlockRigidBody == true` and `BodyInstance == None`: refuses with `LayerAbsent`.
   - Attached `Engine.BrushComponent` with `Brush == None`, `BrushPhysDesc` zero, `CachedPhysBrushData` empty: no-op;
     with `Brush != None` and `BodyInstance == None`: refuses with `LayerAbsent`.
   - Back-linked `Attachments` entry missing from `actors::attached_to`: refuses with `LayerAbsent` (`BOUNDS_LAYER`),
     not `NotRead`.
2. **`WillowGlobals.GetPlayerPawnDataManager` and `set_up`:**
   - `GetPlayerPawnDataManager()` on a `WillowGlobals` with `ThePlayerPawnDataManager == None`: returns `None` (no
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
   - Unloaded object present in an installed package: returns `LayerAbsent("on-demand package loading")` (or `None`
     under pure semantics), never `NotRead`.

---

## 6. `bl-sdk` live-check plan (to promote rules from `UNVERIFIED`)

1. **`InitializeRBPhysics` on Maya and non-skeletal components:** attach a `ParticleSystemComponent` and a
   `StaticMeshComponent` (`bBlockRigidBody = false`) to a test pawn in Sanctuary, call `InitializeRBPhysics()`, and
   confirm `BodyInstance` remains `None` on both while `bSkelCompFixed` updates on skeletal components.
2. **Cloth-metal no-op:** inspect a `SkeletalMeshComponent` with `ClothSim == 0` and a mesh whose `bClothMetal == true`
   before and after `InitializeRBPhysics()` and confirm `ClothSim` remains `0` and `ClothMeshIndexData` is emptied.
3. **`WillowGlobals.ThePlayerPawnDataManager`:** at main menu and in Sanctuary, inspect
   `GetWillowGlobals().GetPlayerPawnDataManager()`, confirm its `Outer` is `Transient` and `RF_RootSet` is set, and
   call `GetPlayerPawnDataManager()` on a freshly constructed `WillowGlobals` (`NewObject`) to confirm it returns
   `None`.
4. **`FindAlreadyLoadedObject` edge inputs:** in Sanctuary, call `FindAlreadyLoadedObject("")`,
   `FindAlreadyLoadedObject("Pawn_Siren")` (expect `None`), `FindAlreadyLoadedObject("Engine")` (expect the top-level
   `Engine` package), and `FindAlreadyLoadedObject("WillowPlayerPawn'<Maya archetype path>'")` (expect Maya's
   archetype).
