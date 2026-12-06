# Link 5 loot toss and pickup spawn: toss open question 3 and DropLootOnDeath to WillowPickup (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-L5-LOOT-TOSS-AND-PICKUP-SPAWN (decision `2026-12-04-32`).
Analyst only (docs only, 0 production code edits): **a separate implementer lane codes from this note alone** (clean
room).

**Sources:**
- **bl-sdk live reads:** none (no live session was granted);
- **installed script:** `research/script_disasm.py` on `WillowGame.upk` and `Engine.upk` across
  `WillowPawn.DropLootOnDeath`, `WillowPawn.Died`, `WillowInventory` / `WillowWeapon` / `WillowItem` / `Weapon` /
  `Inventory` `DropFrom`, `WillowInventory.CreatePickup`, `GetDroppedPickupRotation`, `WillowInventoryManager`
  (`RemoveFromInventory`, `DiscardInventory`, `OnDroppedInventory`, `RemoveInventoryFromBackpack`,
  `UpdateBackpackInventoryCount`, `ServerUpdateBackpackInventoryCount`), `Engine.InventoryManager`
  (`RemoveFromInventory`, `ClearInventoryReferences`, `IsPendingFire`, `GetPendingFireLength`), `WillowPickup`
  (`PostBeginPlay`, `InitializeFromInventory`, `InitializeDropLifespan`, `InventoryAssociated`,
  `UpdateTouchRadiusForAutomaticallyPickedUpInventory`, `SetPickupability`, `RegisterMissionDirector`,
  `SetMissionMaterialParameter`, `TryToSetInteractParticles`, `SetInteractParticles`, `ShrinkPickupBeforeDestruction`,
  `AdjustPickupPhysicsAndCollisionForBeingDropped`, `Landed`, `Destroyed`), `DroppedPickup`
  (`IsPickupableInventoryAutomaticallyPickedUp`), `WillowHUD.AddPostRenderedActor`, `WillowItem.InitializeInternal` /
  `InitMeshes` / `PickupAssociated`, and `Behavior_SpawnItems` / `Behavior_SpawnLoot` / `Behavior_SpawnLootAroundPoint`;
- **class layouts:** `tools/ghidra/class_layout.py` against the installed cooked packages (`Actor`, `Pawn`,
  `WillowPawn`, `WillowAIPawn`, `WillowInventory`, `WillowWeapon`, `WillowItem`, `WillowPickup`, `DroppedPickup`,
  `CylinderComponent`, `SkeletalMeshSocket`, `RecentDropList`, `WeaponDefinitionData`, `ItemDefinitionData`);
- **native code:** Ghidra 12.1.4 headless, read-only, under `tools/ue_lock.ps1`. Raw decompiler output and helper
  scripts stay under ignored `local/analysis/l5loot/`.

This note is written in our own words: no decompiler output, pseudo-code, addresses, byte offsets, storage widths,
vtable indices, or listing structure are reproduced here. **Every rule is UNVERIFIED in the running game.**

**Why it matters.** Slice link 5 (`loot_drop_on_kill`) runs `WillowPawn.DropLootOnDeath` on link 3's bullymong kill.
`NATIVE_LOOT_SPAWN.md` left `GetItemTossVelocity` open question 3 unresolved (blocking `crates/ow-combat/src/death/
toss.rs`), and the full drop-to-pickup path reaches several additional unread natives
(`RecordItemSpawnedEventForAllPlayers`, `WillowInventory.GetUniqueID`, `RecentDropList.Add`,
`SkeletalMeshComponent.GetSocketWorldLocationAndRotation`, `CylinderComponent.SetCylinderSize`,
`Actor.DetachComponent`, `ActorComponent.DetachFromAny`, `SkeletalMeshComponent.DetachComponent`,
`WillowWeapon.PreRemoveNotify`, `WillowWeapon.NotifyWeaponBoneControl`,
`WillowWeapon.SetViewDistanceScaleWeaponZoomFactor`, `WillowPickup.InitializeRBPhysics`, and
`WillowPickup.DestroyPickupParticles`).

---

## 1. Summary

| Area / Native | Kind | On L5 (`loot_drop_on_kill`) | Confidence | Status |
|---|---|---|---|---|
| `WillowPawn.GetItemTossVelocity` forward rotation `F` via `IWorldBody.GetWorldBodyRotation` (`Actor`/`Pawn`/`WillowPawn`/`WillowAIPawn` = `Actor.Rotation`; `WillowPlayerPawn` = horizontal `Controller.Rotation.Yaw` or `RemoteViewYaw * 256`) | native | yes (bullymong takes `Actor.Rotation`) | high | UNVERIFIED |
| `WillowAIPawn.GetItemTossVelocity` (`ItemTossSpeed` identified by layout fit, UNVERIFIED (fitted); zero-vector `(0, 0, 0)` fallback for flight time below 0.0001) and `WillowAIPawn.GetClosestTossTarget` | native | yes (empty `ItemTossTargetActors` falls through to `WillowPawn`) | high | UNVERIFIED |
| `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers` / `RecordItemSpawnedEventForPlayer` | native | yes (every dropped item) | high | UNVERIFIED |
| `WillowInventory.GetUniqueID` (`WillowInventory` pure virtual; `WillowWeapon` / `WillowItem` return `DefinitionData.UniqueId`) | native | yes (when dead pawn has `InvManager`) | high | UNVERIFIED |
| `RecentDropList.Add` / `Contains` (200-entry circular ring buffer `RecentDrops` + `NextIndex`) | native | yes (when `InvManager.RecentStuff` is non-None) | high | UNVERIFIED |
| `SkeletalMeshComponent.GetSocketWorldLocationAndRotation` (used by `WillowWeapon.GetDroppedPickupRotation`) | native | yes (every dropped `WillowWeapon`) | high | UNVERIFIED |
| `Actor.SpawnForMap` (`ISpawnActor.SpawnForMap`, 7 arguments; `CreatePickup` passes `bNoCollisionFail = true`) | native | yes (spawns `DroppedPickupClass`) | high | UNVERIFIED |
| `CylinderComponent.SetCylinderSize` (used by `UpdateTouchRadiusForAutomaticallyPickedUpInventory`) | native | yes (auto-pickup drops: money, ammo, health) | high | UNVERIFIED |
| `Actor.DetachComponent`, `ActorComponent.DetachFromAny`, `SkeletalMeshComponent.DetachComponent` | native | yes (`WillowWeapon.DetachWeapon`, `InventoryAssociated`, `DestroyPickupParticles`) | high | UNVERIFIED |
| `WillowWeapon.PreRemoveNotify`, `WillowWeapon.NotifyWeaponBoneControl`, `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor` | native | `PreRemoveNotify` and `NotifyWeaponBoneControl` yes (dropped weapon); zoom factor only if dropped while zoomed | medium-high | UNVERIFIED |
| `WillowPickup.InitializeRBPhysics` (dispatches to `Actor`'s rigid-body init `InitRBPhys`) | native | yes (dropped items without `SkeletalMeshComponent` or without `PhysicsAsset`, e.g. money/ammo/non-skeletal items) | high | UNVERIFIED |
| `WillowPickup.DestroyPickupParticles` (detaches and clears `PickupParticleComponent`) | native | only when `PickupParticles` is cleared | high | UNVERIFIED |
| `WillowPickup.InitializeDropLifespan` and `WillowPickup.SetPickupability` | script | yes (every dropped pickup) | high | UNVERIFIED |

---

## 2. Closing `NATIVE_LOOT_SPAWN.md` open question 3: `GetItemTossVelocity` and `GetClosestTossTarget`

Both `WillowPawn.GetItemTossVelocity(optional bool)` and `WillowAIPawn.GetItemTossVelocity(optional bool)` share one
exec wrapper that reads one optional boolean (`false` when omitted) and dispatches to the class's override.
`WillowPlayerPawn` inherits `WillowPawn`'s body; `WillowAIPawn` overrides it.

### 2.1 Exact forward direction `F` in `WillowPawn.GetItemTossVelocity`

`WillowPawn.GetItemTossVelocity` obtains its orientation by calling the pawn's `IWorldBody` interface method
**`GetWorldBodyRotation()`** (verified alongside `IWorldBody`'s sibling `GetWorldBodyLocation`, which reads
`Actor.Location`, and `GetWorldBodyVelocity`, which reads `Actor.Velocity`):

- **`Actor`, `Pawn`, `WillowPawn`, and `WillowAIPawn`** share `Actor`'s `IWorldBody.GetWorldBodyRotation()` body:
  it returns the actor's full **`Actor.Rotation`** (`Pitch`, `Yaw`, `Roll`).
- **`WillowPlayerPawn`** overrides `IWorldBody.GetWorldBodyRotation()`:
  - `Pitch` is always `0` and `Roll` is always `0`;
  - when `Pawn.Controller` is non-None, `Yaw` is **`Controller.Rotation.Yaw`**;
  - when `Pawn.Controller` is None, `Yaw` is **`RemoteViewYaw * 256`** (the unsigned byte `Pawn.RemoteViewYaw` x 256,
    at 65,536 units per turn).

`GetItemTossVelocity` then converts that rotator's `Pitch` and `Yaw` into the unit forward vector
`F = (cos(Pitch) * cos(Yaw), cos(Pitch) * sin(Yaw), sin(Pitch))`, ignoring `Roll` (using the engine's standard
16,384-entry sine lookup table over 65,536 units per turn). On `WillowPlayerPawn`, `Pitch` is `0`, so `F` is always
horizontal `(cos(Yaw), sin(Yaw), 0)`. On `WillowAIPawn` (including the L5 bullymong), `F` uses the pawn's own
`Actor.Rotation` (`Pitch` and `Yaw`).

**Confirmed arithmetic and edge details of `WillowPawn.GetItemTossVelocity(bFixed)`:**
1. **When `bFixed` is true:** returns `F * 200.0 + (0.0, 0.0, 150.0)` with **no** RNG draw and **no** 400-speed cap.
2. **When `bFixed` is false** (what `WillowPawn.DropLootOnDeath` passes):
   - Draws a random unit direction `R` by rejection sampling from the shared C-runtime `rand()` stream: three draws
     per try (`x`, then `y`, then `z`), each mapped to `[-1, 1]` as `rand() * (1.0 / 32767.0) * 2.0 - 1.0`. Retries
     while `x*x + y*y + z*z > 1.0` (a squared length of exactly `1.0` is accepted). Because `32767` is odd, no 15-bit
     `rand()` draw produces exact `0.0`, so every accepted vector has strictly positive squared length and is
     normalized to unit length (`rsqrt` + one Newton-Raphson step in single precision).
   - Computes `along = dot(Actor.Velocity, F) + 200.0` and `v = F * along + R * 50.0 + (0.0, 0.0, 150.0)`.
   - Speed cap: checks `v.x*v.x + v.y*v.y + v.z*v.z > 160000.0` (`400.0 * 400.0`). When strictly greater, scales `v`
     to length `400.0` using UE3's safe-normal rule (squared length `< 1e-8` maps to `(0, 0, 0)`, exact `1.0` is
     unchanged, otherwise normalized and multiplied by `400.0`).

### 2.2 `WillowAIPawn.GetClosestTossTarget` and `WillowAIPawn.GetItemTossVelocity`

1. **`WillowAIPawn.GetClosestTossTarget()`** (also exposed as a script native on `WillowAIPawn`):
   - Walks `ItemTossTargetActors` in ascending index order, skipping `None` entries.
   - Computes squared 3D straight-line distance `(pawn.Location - target.Location)^2`.
   - The first non-None entry becomes the current best; any later non-None entry replaces it only when its squared
     distance is **strictly less** than the best (ties keep the earlier entry).
   - Returns `None` if `ItemTossTargetActors` is empty or contains only `None`.
2. **No target (`GetClosestTossTarget() == None`):**
   - `WillowAIPawn.GetItemTossVelocity(bFixed)` delegates directly to `WillowPawn.GetItemTossVelocity(bFixed)`. Since
     `WillowAIPawn` inherits `Actor`'s `IWorldBody.GetWorldBodyRotation()`, `F` comes from `Actor.Rotation`.
   - The stock regular bullymong has an empty `ItemTossTargetActors`, so link 5 takes this branch.
3. **With a target (`Target = GetClosestTossTarget()`):**
   - **`ItemTossSpeed` identified by layout fit, UNVERIFIED (fitted).** The float divisor read by
     `WillowAIPawn.GetItemTossVelocity` matches `ItemTossSpeed` by layout fit (a plain scalar `FloatProperty`, not an
     attribute; remains `UNVERIFIED` in the running game).
   - **Gravity `g`:** `WorldInfo.WorldGravityZ` when `WorldInfo` is non-None, else `-500.0`.
   - **Flight time:** `dist = sqrt((pawn.x - target.x)^2 + (pawn.y - target.y)^2 + (pawn.z - target.z)^2)`,
     `t = dist / ItemTossSpeed` (single precision).
   - **Fallback vector when `t < 0.0001`, compared in double precision (closing open question 3):** returns the
     engine's read-only zero vector **`(0.0, 0.0, 0.0)`** (all three components zero, never modified).
   - **Normal ballistic launch (`t >= 0.0001`, compared in double precision):**
     - `dx = target.x - pawn.x`, `dy = target.y - pawn.y`, `dz = target.z - pawn.z`;
     - `inv_t = 1.0 / t`, `horiz_sq = dx*dx + dy*dy`, `horiz_speed = sqrt(horiz_sq) * inv_t`;
     - `(nx, ny)` = `(dx, dy)` normalized with UE3's safe-normal rule (`horiz_sq < 1e-8` gives `(0, 0)`, exact `1.0`
       kept unchanged, otherwise scaled by `1 / sqrt(horiz_sq)`);
     - returns `(nx * horiz_speed, ny * horiz_speed, (dz - 0.5 * g * t * t) * inv_t)`.
   - Draws **no** RNG and applies **no** 400-speed cap.
   - **Edge cases and strict finite-output Off rule:** in native IEEE 754 arithmetic, `ItemTossSpeed == 0.0` produces
     `t = NaN` (when `dist == 0.0`) or `t = +inf` (producing `NaN` in Z when `dist > 0.0`), while `ItemTossSpeed < 0.0`
     with `dist >= 0.0` gives `t <= 0.0 < 0.0001` and returns `(0, 0, 0)`. To keep Off strictly finite (matching
     `#858`), Off preflight refuses any non-finite `ItemTossSpeed`, location, or gravity and refuses
     `ItemTossSpeed <= 0.0` with a script/data error before any draw or write.

**Off preflight contract for `GetItemTossVelocity` / `GetClosestTossTarget`:**

- **Read since (2026-12-05, decision `2026-12-05-90`):** [NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md](NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md) section 3 confirms zero package or on-demand asset loads across all three loot-toss natives and `IWorldBody.GetWorldBodyRotation`, reclassifying all 6 `resident()` stops in `crates/ow-combat/src/death/toss.rs` from `NotRead` to `LayerAbsent("ow-defs")` (UNVERIFIED in game).
- Load-free and write-free before any RNG draw.
- `WillowPawn` / `WillowAIPawn`: validate `Actor.Rotation` (rotator, three int components), `Actor.Velocity` (vector);
  for `WillowPlayerPawn`, validate `Pawn.Controller` (if non-None, must be resident and declare `Rotation`) and
  `Pawn.RemoteViewYaw` (byte). Refuse an unloaded `Controller` or unloaded non-None `ItemTossTargetActors` entry with
  typed `NotRead` before any draw.
- For `WillowAIPawn` with a non-None target: validate finite `Location` on pawn and every non-None target, finite
  `ItemTossSpeed > 0.0` as scalar `FloatProperty`, and `WorldInfo` (if non-None, must be resident and declare finite
  `WorldGravityZ`).
- On `WillowPawn` with `bFixed == false`, draw from the shared loot-pool C-runtime stream in the exact draw order
  recorded in `NATIVE_LOOT_SPAWN.md`.
- `Reference` remains unchanged (unbound).

---

## 3. Full L5 script-to-native call chain: `WillowPawn.DropLootOnDeath` to finished `WillowPickup`

Walking `WillowPawn.Died` -> `WillowPawn.DropLootOnDeath` -> `DropFrom` -> `CreatePickup` -> `WillowPickup` setup in
exact execution order:

### 3.1 Entry from `WillowPawn.Died` and `WillowPawn.DropLootOnDeath` (script)

1. `WillowPawn.Died` detaches any `WillowPickup` already in `Attached` (calling
   `AdjustPickupPhysicsAndCollisionForBeingDropped` — which sets `PHYS_Falling`, collision, `bCollideWorld = true`,
   `bUseRBPhysics = true` — computes an inline toss velocity from `Actor.Rotation` and calls
   `InitializePickupForRBPhysics`). For stock bullymongs, `Attached` holds no pickups.
2. When `InvManager != None && !bDeleteMe && !OverrideDestroyInventoryContents(false)` and `WorldInfo.Game != None &&
   !WorldInfo.Game.bLevelChange`, `WillowPawn.Died` calls `DropLootOnDeath(Killer, DamageType,
   GetPipelineDamageType(Pipeline))`.
3. `WillowPawn.DropLootOnDeath` evaluates:
   - `bDiedBelowKillZ = (Location.Z < WorldInfo.KillZ)`;
   - `ItemGameStage = GetGameStageForSpawnedInventory()` (`NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md`, `#837`);
   - `AwesomeLevel = GetAwesomeLevel()` (`NATIVE_LOOT.md`).
4. For each `ItemPoolList` entry whose `ItemPool.bAutoReadyItems` is false:
   - draws `FRand()` (`native_195`), evaluates `PoolProbability` with `Controller`, scales once per death by
     `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier(Controller, GetGameStage())` when the initialization
     definition is named `AmmoDrops_PerPlayer`, and fires when `chance > 0.0 && roll <= chance`;
   - calls `ItemPool.SpawnBalancedInventoryFromPool(Pool, ItemGameStage, AwesomeLevel, Self, SpawnedInventory)`
     (`NATIVE_LOOT.md`, `NATIVE_LOOT_SPAWN.md`), which runs `InitializeInventory` (`GenerateUniqueID`,
     `ComputeMonetaryValue`, `GetManufacturer`, `InitializeInternal` -> parts, card, meshes).
5. For each `Inv` in `SpawnedInventory` (in spawn order):
   - eligible if `Inv.bDropOnDeath && (!bDiedBelowKillZ || WillowWeapon(Inv) == None)`;
   - ineligible: `Inv.Destroy()` (`NATIVE_ENGINE_CORE.md`);
   - eligible, in order:
     1. **`WillowLeviathanService.RecordItemSpawnedEventForAllPlayers(2, Inv, Inv.SourceResponsibleName,
        Inv.SourceDefinitionName)`** (section 4.1);
     2. `Inv.ItemLocation = 2` (plain `ByteProperty` with no package enum; `2` is world-dropped loot, `6` is
        world-body-attached loot in `Behavior_SpawnItems`);
     3. `Inv.SetOwner(Self)` (`NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md`);
     4. `Inv.Instigator = Self`;
     5. `Inv.DropFrom(Location, GetItemTossVelocity())` (defaults: `bForceNoRBPhysics = false`, `bTorque = false`,
        `Torque = (0, 0, 0)`).
6. Clears `SpawnedInventory` (`Length = 0`) before moving to the next pool.

### 3.2 `DropFrom` and `CreatePickup` (script)

- **`WillowItem.DropFrom`** forwards directly to `Engine.WillowInventory.DropFrom`.
- **`WillowWeapon.DropFrom`** calls `StopZoom(true)` -> `ClientStopZoom(true)`:
  - clears `ZoomWeaponAttributeModifiers` and `ZoomExternalAttributeModifiers` (empty on fresh loot);
  - calls `DisplayScope(false)` (exits immediately if `!IsScoped()`; otherwise hides `FirstPersonMesh` and player
    `Arms`, neither applicable to fresh AI loot);
  - only when `ZoomState != 0` (`ZST_NotZoomed`, default `0` on fresh loot): calls `SetZoomState(3)` (which can call
    `SetViewDistanceScaleWeaponZoomFactor(1.0)` when `ZoomState` transitions to `0`, section 4.7).
  - Then calls `Engine.Weapon.DropFrom`:
    1. checks `CanThrow()` (`bCanThrow` and `CanInventoryBeDroppedByOwner()`), returning `None` if false;
    2. `GotoState('Inactive')`;
    3. `ForceEndFire()` (exits immediately when `InvManager == None`; if `InvManager != None`, loops
       `0..GetPendingFireLength()` testing `PendingFire(i)` — both are pure script on `Engine.InventoryManager`);
    4. `WillowWeapon.DetachWeapon()`:
       - if `bDeRezzed`: `PlayRezEffect()`;
       - `StopLoopingSounds()` (no-op when `BarrelSpinState != 2` and `MagazineSpinState != 2`, default `0`);
       - `bAttachedToInstigator = false`;
       - `DetachFirstPersonMesh()`: clears `WeaponAnimNodeSlot` and `ArmAnimNodeSlot`, calls
         **`PreRemoveNotify(FirstPersonMesh)`** (section 4.6), **`FirstPersonMesh.DetachFromAny()`** (section 4.5), and
         `FirstPersonMesh.SetLightEnvironment(None)` (`NATIVE_ATTACH_MESH_TO_PICKUP.md`);
       - `DetachThirdPersonMesh()`: sets `bAttachedToInstigator = false`, calls **`NotifyWeaponBoneControl(None, 1)`**
         (section 4.6), `EnableAnimations(false)` (sets `SetForceRefPose(true)` and `bNoSkeletonUpdate = true` on
         `ThirdPersonMesh` and `ExtraSlots`), **`PreRemoveNotify(ThirdPersonMesh)`**,
         **`ThirdPersonMesh.DetachFromAny()`**, `ThirdPersonMesh.SetLightEnvironment(None)`, and repeats for each
         non-None `ExtraSlots[i].Mesh`;
       - `DetachMuzzleFlash()`: returns early if `FirstPersonMesh == None` or `ThirdPersonMesh == None`; otherwise
         calls **`SkeletalMeshComponent.DetachComponent`** (section 4.5) on any non-None muzzle-flash, light, or
         shell-casing attachments;
       - skips `ChangeOwnerVisibility` / `UpdateForegroundFOV` / `WeaponChanged` when `Instigator.Weapon != Self` and
         `Instigator.OffHandWeapon != Self` (true for fresh loot).
    5. calls `Engine.WillowInventory.DropFrom`, then sets `AIController = None`.
- **`Engine.WillowInventory.DropFrom`**:
  1. if `MissionDenyPickup()` (script: base returns `false`), calls `Destroy()` and returns `None`;
  2. calls `Pickup = CreatePickup(true, true, StartLocation)`:
     1. checks `CanInventoryBeDroppedByOwner()`, returning `None` if false (for an AI `Owner`, casting `Controller` or
        `DrivenVehicle.Controller` to `PlayerController` yields `None`, so this check passes);
     2. sets `bForceNetUpdate = true`, `NetUpdateFrequency = 1.0`;
     3. **if `Instigator != None && Instigator.InvManager != None`**: calls
        `Instigator.InvManager.RemoveFromInventory(Self)` (with `bCanDrop` defaulting to `true`).
        - **Important L5 reachability:** a dead bullymong has an `InvManager`, so even freshly spawned loot that is not
          in `ItemChain` or `InventoryChain` enters `WillowInventoryManager.RemoveFromInventory`:
          - for a `WillowItem`: calls `ClientOnDroppedInventory(Item.GetUniqueID())` -> `OnDroppedInventory(Id)` ->
            if `RecentStuff != None`: **`RecentDropList.Add(Id)`** (sections 4.2, 4.3); walks `ItemChain` via
            `ItemActors` (no match); then runs `RemoveInventoryFromBackpack(Item)` (removes from `Backpack`, calls
            `OnDroppedInventory(Item.GetUniqueID())` again, updates `BackpackInventoryCount` if `Role != 3`) and
            `UpdateBackpackInventoryCount()` -> `ServerUpdateBackpackInventoryCount(Backpack.Length)`;
          - for a `WillowWeapon`: checks `Weapon == Instigator.Weapon || Weapon == Instigator.OffHandWeapon` (false on
            fresh loot); calls `ClientOnDroppedInventory(Weapon.GetUniqueID())` -> `OnDroppedInventory(Id)` ->
            `RecentDropList.Add(Id)`; calls `Engine.InventoryManager.RemoveFromInventory(Weapon)`
            (`ClearInventoryReferences`, walks `InventoryChain`, no match); skips `ReplaceHolsteredWeapon` when
            `bHolsteredOnBody` is false;
     4. if `DroppedPickupClass == None`, returns `None`;
     5. queries `ISpawnActor` on `Self` (`Core.Object.QueryInterface`) and calls **`ISpawnActor.SpawnForMap`** with
        `(DroppedPickupClass, None, None, StartLocation, GetDroppedPickupRotation(), None, true)` (section 4.4):
        - `WillowInventory.GetDroppedPickupRotation()` returns `(0, 0, 0)`;
        - `WillowWeapon.GetDroppedPickupRotation()` casts `Instigator` to `WillowPawn` and calls
          **`Instigator.Mesh.GetSocketWorldLocationAndRotation`** on
          `DefinitionData.WeaponTypeDefinition.AttachmentData.ThirdPersonAttachmentSocket` (section 4.4); returns
          `WeaponRot` on hit, else `(0, 0, 0)`;
        - during spawn, `WillowPickup.PostBeginPlay()` runs `Actor.PostBeginPlay()`, `WillowGlobals.AddPickup(Self)`
          (`NATIVE_WILLOW_GLOBALS.md`), and for each `LocalPlayerControllers` with a `WillowHUD`,
          `WillowHUD.AddPostRenderedActor(Self)` (script: inserts `Self` into the first `None` slot or appends to
          `HUD.PostRenderedActors` if not already present);
     6. if `Pickup == None`, returns `None`;
     7. sets `AdditionalQueryInterfaceSource = Pickup`, calls `SetBase(Pickup)` (`NATIVE_ACTOR_SETBASE.md`), clears
        **`Instigator = None`**, calls `GotoState('None')`, and returns `Pickup`;
  3. back in `DropFrom`: if `Pickup == None`, calls `Destroy()` and returns `None`;
  4. calls `SetOwner(None)` on the inventory;
  5. calls `Pickup.SetPhysics(PHYS_Falling)` (`2`, `NATIVE_ACTOR_SET_PHYSICS.md`) and sets `Pickup.Velocity =
     StartVelocity`;
  6. if `bForceNoRBPhysics`: sets `Pickup.bUseRBPhysics = false`;
  7. sets pickup torque in precedence order (`bTorque` arg with `bTorqueTemporary = true`, else `InvDef.bTorque` with
     `bTorqueTemporary = false`, else `Pickup.bTorque = false`);
  8. calls `Pickup.InitializeFromInventory(Self, Instigator, true)` — note that step 2.7 already cleared
     `Self.Instigator = None`, so `DropFrom` passes `None` as `InInstigator` to `InitializeFromInventory`!

### 3.3 `WillowPickup.InitializeFromInventory`, `InitializeDropLifespan`, `InventoryAssociated`, and `SetPickupability`

1. **`WillowPickup.InitializeFromInventory(InInv, InInstigator, bEnablePickup)`** (script):
   - writes `InventoryRarityLevel = InInv.RarityLevel`, `Inventory = InInv`, `Instigator = InInstigator`,
     `Manufacturer = Inventory.GetManufacturer()`;
   - checks `MissionItemDefinition(Inventory.GetInventoryDefinition())` (skipped for ordinary L5 loot);
   - calls `InitializeDropLifespan()`, then `InventoryAssociated()`, then `SetPickupability(bEnablePickup)`.
2. **`WillowPickup.InitializeDropLifespan()`** (script; closes lifespan half of `NATIVE_LOOT_SPAWN.md` open question 4):
   - sets `LifeSpanType`: `3` (`DLST_Infinite`) when `bIsMissionItem` is true, else
     `WillowGlobals.GetGlobalsDefinition().GetDropLifeSpanType(InventoryRarityLevel)` (`NATIVE_WILLOW_GLOBALS.md`);
   - computes drop lifespan: if `!bIsMissionItem && InvDef.PickupLifeSpan > 0.0`, uses `InvDef.PickupLifeSpan`;
     otherwise switches on `LifeSpanType`: `0 -> VeryShortLivedDropLifeSpan`, `1 -> ShortLivedDropLifeSpan`,
     `2 -> LongLivedDropLifeSpan`, `3` or `4 -> 0.0`;
   - sets `Actor.LifeSpan` to that value;
   - if `LifeSpan > 0.0`, calls `SetTimer(LifeSpan - PickupShrinkDuration, false, 'ShrinkPickupBeforeDestruction')`
     (`NATIVE_ENGINE_CORE.md`).
3. **`WillowPickup.InventoryAssociated()`** (script):
   - calls `UpdateTouchRadiusForAutomaticallyPickedUpInventory()` (script):
     - when `IsPickupableInventoryAutomaticallyPickedUp()` (`GetPickupableInventoryDefinition().bAutomaticallyPickup`)
       or `(bIsMissionItem && !bIsMissionDirector)`, and `CollisionComponent != None`: casts `CollisionComponent` to
       `CylinderComponent`, reads `GlobalsDefinition.PlayerInteractionDistance`, and calls
       **`CylinderComponent.SetCylinderSize(PlayerInteractionDistance, TouchCylinder.CollisionHeight)`** (section 4.5);
   - if `CollisionComponent != None && CollisionComponent.IsA('MeshComponent')`: calls
     **`Actor.DetachComponent(CollisionComponent)`** (section 4.5) and clears `CollisionComponent = None`;
   - calls `Inventory.AttachMeshToPickup(Self)`:
     - `WillowWeapon`: `new(Pickup) SkeletalMeshComponent(ThirdPersonMesh)`, `SetAnimTreeTemplate(None)`,
       `SetForceRefPose(true)`, `SetHidden(false)`, `SetOwnerNoSee(false)`, `HideBonesInMesh`, `AttachComponent`,
       `Pickup.CollisionComponent = PrimaryMesh` (`NATIVE_ATTACH_MESH_TO_PICKUP.md`,
       `NATIVE_LINK67_PICKUP_GUN_INIT.md`);
     - `WillowItem`: `new(Pickup) Mesh.Class(Mesh)`, `SetScale(DefinitionData.ItemDefinition.ThirdPersonMeshScale)`
       (`NATIVE_PRIMITIVE_SETSCALE.md`), `AttachComponent`, `Pickup.CollisionComponent = NewMesh`;
   - calls `MeshComponent(CollisionComponent).SetLightEnvironment(DynamicLightEnvironment)`
     (`NATIVE_ATTACH_MESH_TO_PICKUP.md`);
   - calls `InitializePickupForRBPhysics()` (`NATIVE_PICKUP_RB_MINIMAL.md`):
     - for a `SkeletalMeshComponent` whose definition has a non-None `PhysicsAsset`, takes the asset branch (already
       read);
     - for any non-`SkeletalMeshComponent` (such as a `StaticMeshComponent` from a `WillowItem` like money/ammo/gear,
       or the default `CylinderComponent`) or missing `PhysicsAsset`, takes the else-branch calling
       **`WillowPickup.InitializeRBPhysics()`** (section 4.8);
   - calls `Inventory.PickupAssociated(Self)` (empty on `WillowInventory` / `WillowWeapon`; calls
     `WillowItem.OnPickupAssociated(Self)` on `WillowItem`, `NATIVE_INVENTORY_EQUIP.md`).
4. **`WillowPickup.SetPickupability(bNewPickupability)`** (script; closes remaining half of `NATIVE_LOOT_SPAWN.md` open
   question 4):
   - writes `bPickupable = bNewPickupability`;
   - calls `RegisterMissionDirector()` (script: no-op unless `MissionItemDefinition` with non-None `MissionDirective`);
   - calls `SetMissionMaterialParameter()` (script: no-op unless `bIsMissionItem`);
   - calls `TryToSetInteractParticles(bPickupable)`: when `!bIsMissionDirector`:
     - if `bTurnParticlesOn && PickupParticles == None && bPickupable`: calls
       `SetInteractParticles(GlobalsDefinition.PartPickup)` -> writes `PickupParticles`, `bNetDirty = true`, calls
       `SpawnPickupParticles()` (`NATIVE_SPAWN_PICKUP_PARTICLES.md`);
     - if `!bTurnParticlesOn && PickupParticles != None`: calls `SetInteractParticles(None)` -> `SpawnPickupParticles()`
       -> **`DestroyPickupParticles()`** (section 4.8).

### 3.4 Note on `Behavior_SpawnItems` / `Behavior_SpawnLoot*`

`NATIVE_LOOT_SPAWN.md` already established that the stock regular bullymong has no loot-spawn behaviors, so
`Behavior_SpawnItems` and `Behavior_SpawnLoot*` are not on L5. Script inspection confirms `Behavior_SpawnItems` shares
the same `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers`, `ItemLocation` (`2` dropped, `6` attached),
`ItemPool.SpawnBalancedInventoryFromPool`, `WillowInventory.DropFrom`, and `WillowInventory.GetPickup` (which calls
`CreatePickup(false, bEnablePickup)` -> `InitializeFromInventory`) natives documented above; no additional L5-only
native hook exists in those behaviors.

---

## 4. Newly read natives on the L5 drop and pickup-spawn path

### 4.1 `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers` and `RecordItemSpawnedEventForPlayer`

- **Signatures:**
  - `static native function RecordItemSpawnedEventForAllPlayers(byte EventType, WillowInventory Inv,`
    `name SourceResponsibleName, name SourceDefinitionName)`
  - `static native function RecordItemSpawnedEventForPlayer(WillowPlayerController WPC, byte EventType,`
    `WillowInventory Inv, name SourceResponsibleName, name SourceDefinitionName)`
- **Reads:** its arguments only (if `Inv != None`, serializes an inventory descriptor string).
- **Does:** submits an item-spawned telemetry event for all online players (or for the given player in
  `RecordItemSpawnedEventForPlayer`); no gameplay writes.
- **Side effects:** pure online telemetry only. Writes **no** game object or VM field, draws **no** RNG, performs
  **no** package load.
- **Off answer (approved ruling R1):** see section 5. `Reference` unchanged.

### 4.2 `WillowInventory.GetUniqueID`

- **Signature:** `native function int GetUniqueID()`
- **Does:** virtual dispatch on `WillowInventory`:
  - **`WillowInventory`** (base): pure virtual stub; logs a pure-virtual error and returns `0`.
  - **`WillowWeapon`**: returns `DefinitionData.UniqueId` (scalar `IntProperty`).
  - **`WillowItem`**: returns `DefinitionData.UniqueId` (scalar `IntProperty`).
- **Side effects:** none (pure read, load-free, write-free, RNG-free).
- **Off contract:** validate receiver is `WillowWeapon` or `WillowItem`, read `DefinitionData.UniqueId` as scalar
  `IntProperty` (`VmError::Script` if missing or mistyped; `NotRead` on an unknown `WillowInventory` subclass). Base
  `WillowInventory` returns `0` (or `NotRead` if called on an abstract base instance). `Reference` unchanged.

### 4.3 `RecentDropList.Add` and `RecentDropList.Contains`

- **Signatures:**
  - `native final function Add(int InventoryId)`
  - `native final function bool Contains(int InventoryId)`
- **Fields (`WillowGame.RecentDropList`):** fixed-size int array `RecentDrops[200]` and scalar `IntProperty`
  `NextIndex`.
- **`Add(Id)`:**
  1. If `Id != 0`, linearly scans all 200 entries of `RecentDrops[0..=199]`; if any entry equals `Id`, returns
     immediately without writing or advancing `NextIndex`.
  2. Otherwise (including when `Id == 0`), writes `RecentDrops[NextIndex] = Id`, increments `NextIndex` by `1`, and if
     `NextIndex > 199` resets `NextIndex = 0`.
- **`Contains(Id)`:**
  1. If `Id == 0`, returns `false` immediately (never matches zero entries).
  2. Otherwise linearly scans `RecentDrops[0..=199]`, returning `true` on the first match, else `false`.
- **Off contract:** preflight checks `RecentDrops` (fixed array of 200 ints) and `NextIndex` (scalar int in `0..=199`;
  out-of-range index returns `VmError::Script`, never loosens bounds) before any write. Load-free, RNG-free.
  `Reference` unchanged.

### 4.4 `Actor.SpawnForMap` (`ISpawnActor.SpawnForMap`) and `SkeletalMeshComponent.GetSocketWorldLocationAndRotation`

- **`Actor.SpawnForMap`** (extends `NATIVE_ENGINE_CORE.md`):
  - **Confirmed 7-argument stream order:** `(class<Actor> SpawnClass, optional Actor SpawnOwner, optional name SpawnTag,
    optional vector SpawnLocation, optional rotator SpawnRotation, optional Actor ActorTemplate, optional bool
    bNoCollisionFail)`.
  - Defaults when omitted: `SpawnLocation = self.Location`, `SpawnRotation = self.Rotation`, `SpawnOwner = None`,
    `SpawnTag = None` (ignored), `ActorTemplate = None`, `bNoCollisionFail = false`.
  - Target level: when `SpawnOwner != None`, uses `SpawnOwner.Outer`'s level; when `SpawnOwner == None` (the
    `CreatePickup` case), asks the engine world info for its persistent/current level.
  - Passes `self.Instigator` as the spawned actor's `Instigator` and `bNoCollisionFail` through to the world spawn
    routine. Returns `None` without spawning if `SpawnClass == None`.
  - **`CreatePickup` call site:** passes `SpawnClass = DroppedPickupClass`, `SpawnOwner = None`, `SpawnTag = None`,
    `SpawnLocation = StartLocation`, `SpawnRotation = GetDroppedPickupRotation()`, `ActorTemplate = None`,
    **`bNoCollisionFail = true`**. Because `bNoCollisionFail` is true, no collision spot-search runs when spawning
    the dropped pickup.
- **`SkeletalMeshComponent.GetSocketWorldLocationAndRotation(name InSocketName, out vector OutLocation, optional out
  rotator OutRotation, optional int Space)`**:
  - **Reads:** `SkeletalMesh`, `GestaltData.SocketMappings`, `SkeletalMesh.Sockets`, reference skeleton bones, bone
    transforms, and (when `Space == 1`; omitted `Space` defaults to `0`) the component's `LocalToWorld` transform.
  - **Step-by-step behavior:**
    1. Remaps `InSocketName` through `GestaltData.SocketMappings` (first entry whose first name matches replaces it
       with the second name; unchanged if no match).
    2. Failure fast-path (returns `false` and zeroes `OutLocation = (0, 0, 0)` and, if supplied, `OutRotation =
       (0, 0, 0)`):
       - `SkeletalMesh == None`; OR
       - remapped socket name is `None`; OR
       - no `SkeletalMeshSocket` in `SkeletalMesh.Sockets` has `SocketName` equal to the remapped name; OR
       - the matching socket's `BoneName` is `None`; OR
       - `BoneName` is not found in the skeletal mesh's reference skeleton (index `-1`).
    3. On a match: queries the bone's transform matrix, composes the socket's `RelativeRotation` and `RelativeLocation`
       (ignoring `RelativeScale`), optionally transforms by `LocalToWorld` when `Space == 1`, writes `OutLocation` and
       (when passed) Euler `OutRotation` (Pitch, Yaw, Roll via `atan2` into Unreal rotator units), and returns `true`.
  - **Off contract:**
    - Load-free, write-free on component/mesh state (writes only `OutLocation` and optional `OutRotation`).
    - When `SkeletalMesh == None`, or remapped `SocketName == None`, or socket/bone lookup via the installed skeletal
      mesh data layer (`skeletal::sockets`, `skeletal::reference_skeleton`) misses: zeroes `OutLocation` and optional
      `OutRotation` and returns `false` (no bone-transform layer required!). On L5, if the dead bullymong's `Mesh` has
      no `ThirdPersonAttachmentSocket` socket matching the weapon's socket name (or has no `SkeletalMesh`), this
      returns `false` and `WillowWeapon.GetDroppedPickupRotation()` cleanly falls back to `(0, 0, 0)`.
    - When a socket AND bone match: needs the component's bone transform (`SpaceBases` / bone-transform layer,
      `NATIVE_BONE_TRANSFORM_LAYER.md`); without that layer or with unpopulated `SpaceBases`, returns typed
      `LayerAbsent` / `NotRead` before writing outputs. `Reference` unchanged.

### 4.5 `CylinderComponent.SetCylinderSize` and component detach natives

- **`CylinderComponent.SetCylinderSize(float NewRadius, float NewHeight)`**:
  - Writes `CollisionHeight = NewHeight` and `CollisionRadius = NewRadius` on the cylinder component (note parameter
    order: first argument is `NewRadius`, second is `NewHeight`), then runs the **deferred reattach** already
    documented in `NATIVE_ATTACH_MESH_TO_PICKUP.md` sections 2 and 2.1 (`bNeedsReattach = true`; owner component
    update only when `Owner` is non-None and `bStatic || bTickIsDisabled` and `!bDeleteMe` and not pending kill /
    template; on-the-spot detach/reattach only when `Owner == None && Scene != 0`).
  - **Off contract:** preflight checks scalar float declarations `CollisionRadius` and `CollisionHeight` plus the
    existing deferred-reattach preflight (`NATIVE_ATTACH_MESH_TO_PICKUP.md` section 2.1.1) before writing either field.
    On an L5 auto-pickup `WillowPickup` (`bStatic == false`, `bTickIsDisabled == false`, `Owner == Pickup`), the owner
    update does not run, so the only writes are `CollisionRadius`, `CollisionHeight`, and `bNeedsReattach = true`.
- **`Actor.DetachComponent(ActorComponent ExComponent)`**:
  1. If `ExComponent == None`: no-op.
  2. Removes **all** occurrences of `ExComponent` from `Actor.Components` (preserving the order of remaining entries).
  3. Only when at least one entry was removed:
     - if `ExComponent` is a `PrimitiveComponent`: notifies the engine's render/scene manager (scene layer);
     - calls conditional detach on `ExComponent`: if `ExComponent.bAttached` is set, calls `ExComponent`'s virtual
       `Detach(false)`; then clears `ExComponent.Owner = None` and `ExComponent.Scene = 0`.
  - **Off contract (with the existing empty scene layer of `NATIVE_ATTACH_MESH_TO_PICKUP.md` §3.4):** if `ExComponent`
    is `None` or not present in `Actor.Components`, exact no-op. When present and `ExComponent.bAttached` is false and
    `ExComponent.Scene` is zero, removes all matching entries from `Components` and clears `ExComponent.Owner = None`
    and `ExComponent.Scene = 0`. When `ExComponent.bAttached` is true (or `Scene` non-zero), returns typed `LayerAbsent`
    (render/scene detach) before any write. `Reference` unchanged.
- **`ActorComponent.DetachFromAny()`**:
  1. If **`bAttached` is clear**: returns immediately with **no writes** (exact no-op!).
  2. If `bAttached` is set and `Owner == None`: calls virtual `Detach(false)`, clears `Scene = 0` and `Owner = None`.
  3. If `bAttached` is set and `Owner != None`:
     - calls `Actor.DetachComponent(Self)` on `Owner`;
     - if `bAttached` is STILL set afterwards (i.e. `Self` was attached to a `SkeletalMeshComponent` rather than
       directly in `Owner.Components`), walks `Owner.AllComponents` looking for `SkeletalMeshComponent`s and recursively
       calls `SkeletalMeshComponent.DetachComponent(Self)` across their `Attachments` until `bAttached` clears.
  - **Off contract:** load-free, write-free preflight on `bAttached`. When `bAttached` is false (the headless empty
    scene layer and fresh loot weapons on L5), exact no-op with zero writes. When `bAttached` is true, returns typed
    `LayerAbsent` (scene detach) unless handled by an explicit scene layer. `Reference` unchanged.
- **`SkeletalMeshComponent.DetachComponent(ActorComponent Component)`**:
  1. If `Component == None`: no-op.
  2. Searches `SkeletalMeshComponent.Attachments` in order for the first entry whose component pointer equals
     `Component`. If not found: returns with no writes.
  3. On match: notifies the render/scene manager if `Component` is a `PrimitiveComponent`, runs conditional detach on
     `Component` (if `bAttached`, calls `Detach(false)`; clears `Owner = None` and `Scene = 0`), removes that entry
     from `Attachments`, and if `Component` is a `SkeletalMeshComponent`, clears `Component.ParentAnimComponent = None`.
  - **Off contract:** if `Component == None` or not present in `Attachments`, exact no-op. When present and `!bAttached`
    and zero `Scene`, removes the matching `Attachments` entry, clears `Owner` and `Scene`, and (if
    `SkeletalMeshComponent`) clears `ParentAnimComponent = None`; when `bAttached` or non-zero `Scene`, returns typed
    `LayerAbsent`. `Reference` unchanged.

### 4.6 `WillowWeapon.PreRemoveNotify` and `WillowWeapon.NotifyWeaponBoneControl`

- **`WillowWeapon.PreRemoveNotify(SkeletalMeshComponent Comp)`**:
  - If `Comp == None`: no-op.
  - Otherwise asks the material-overlay manager to clear active material overlays and viewport material offsets
    referencing `Comp` on `Comp.Owner` (and checks a render shadow flag on `Comp`).
  - **Side effects:** visual/rendering overlay cleanup only; no gameplay state, no RNG, no package load.
  - **Off answer (approved ruling R2):** see section 5.
- **`WillowWeapon.NotifyWeaponBoneControl(name BoneControlName, byte Action, optional byte Filter = -1)`**:
  - Walks `WillowWeapon.WeaponPartBoneControllers` in order. **When `WeaponPartBoneControllers` is empty, returns
    immediately with zero writes.**
  - For each entry with a non-None controller object, matching `Filter` (or `Filter == -1`), and matching
    `BoneControlName` (or `BoneControlName == None`), invokes one of four animation bone-controller virtuals (`0`..`3`,
    e.g., detach passes `Action = 1`).
  - **Off contract:** read-only, load-free check of `WeaponPartBoneControllers` (`ArrayProperty`; `VmError::Script` if
    missing or mistyped). Empty array: exact no-op (covers fresh loot weapons and weapons without bone controllers).
    Non-empty array: typed `NotRead` (bone-controller virtual actions not read). `Reference` unchanged.

### 4.7 `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor(float Scale)`

- **Does:** if the global rendering view-distance zoom override float is below `1.0`, stores `Scale` in a second global
  rendering view-distance float (read only by the renderer's LOD/view-distance calculations).
- **Side effects:** pure rendering LOD global write; no gameplay object write, no RNG, no load. Not reached on fresh
  L5 loot drops (`ZoomState == 0`), only if dropping an actively zoomed weapon.
- **Off answer (approved ruling R2):** see section 5.

### 4.8 `WillowPickup.InitializeRBPhysics` and `WillowPickup.DestroyPickupParticles`

- **`WillowPickup.InitializeRBPhysics()`**:
  - Dispatches directly to **`Actor`'s rigid-body initialization (`InitRBPhys`)**, shared identically by `Actor`,
    `DroppedPickup`, and `WillowPickup` (same routine read for `WillowPawn` in `NATIVE_LINK1_RBPHYSICS_AND_AFTER.md`
    section 2.A).
  - If `!Actor.bDeleteMe` and the engine's global rigid-body physics scene exists: loops over `Actor.Components`; for
    each non-None `bAttached` component where `Physics != PHYS_RigidBody` (10) or `comp == CollisionComponent`, calls
    the component's `InitComponentRBPhys(Physics != PHYS_RigidBody)`.
  - Writes no script-visible fields directly when no physics scene exists.
  - **Off contract:** `LayerAbsent` ("a rigid-body physics layer") by default; see Hub Ruling R3 (section 5) for
    extending the existing pickup-at-rest setting (`#574`) to cover this branch for non-skeletal / non-`PhysicsAsset`
    `WillowItem` pickups on L5.
- **`WillowPickup.DestroyPickupParticles()`**:
  - Reads `WillowPickup.PickupParticleComponent`.
  - If `None`: exact no-op.
  - If non-None: calls `Actor.DetachComponent(PickupParticleComponent)` (section 4.5), then sets
    `PickupParticleComponent = None`.
  - **Off contract:** load-free preflight on `PickupParticleComponent` and `Actor.DetachComponent` preflight before any
    write. `Reference` unchanged.

---

## 5. Hub rulings (approved 2026-12-04; Off only, `Reference` unchanged, `UNVERIFIED`)

Extending `2026-12-04-05` (and prior telemetry/at-rest rulings in `NATIVE_MISSION_TEXT_LIST.md`,
`NATIVE_RECORD_MISSION_OBJECTIVE_CHANGED.md`, and `NATIVE_PICKUP_RB_MINIMAL.md`):

- **Ruling R1 — Item-spawned Leviathan telemetry no-op (Off only):**
  - Bind `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers` and
    `WillowLeviathanService.RecordItemSpawnedEventForPlayer` as exact no-ops in Off (validating arguments, performing
    zero writes, zero loads, zero RNG draws). `Reference` unchanged.
- **Ruling R2 — Weapon detach/zoom rendering hooks no-op in headless Off (Off only):**
  - Under the headless presentation setting (logged as harness inputs, matching `2026-12-04-05`), allow presentation
    no-ops for `WillowWeapon.PreRemoveNotify` (material-overlay cleanup notification) and
    `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor` (rendering LOD view-distance global). Without the headless
    setting, return typed `LayerAbsent` (rendering/material-overlay layer). `Reference` unchanged.
- **Ruling R3 — `WillowPickup.InitializeRBPhysics` under the existing pickup-at-rest setting (Off only):**
  - Extend `#574`'s existing pickup-at-rest headless harness setting (`NATIVE_PICKUP_RB_MINIMAL.md`) so that
    `WillowPickup.InitializeRBPhysics()` (the non-`SkeletalMeshComponent` / no-`PhysicsAsset` branch of
    `InitializePickupForRBPhysics`, reached by dropped `WillowItem` pickups such as money, ammo, health, shields, and
    grenade mods on L5) succeeds as a logged physics-layer no-op when the at-rest setting is enabled, while keeping
    typed `LayerAbsent` when that setting is off. `Reference` unchanged.

---

## 6. Synthetic test oracle checklist (for the implementer)

All tests use invented values with `package()` / `tag()`. Every refusal must leave heap writes, lazy loads, RNG
streams, and the name table unchanged.

1. **`WillowPawn.GetItemTossVelocity` rotation source:**
   - `WillowPawn` and `WillowAIPawn` (with empty `ItemTossTargetActors`): `bFixed = true` uses `Actor.Rotation`
     (`Pitch` and `Yaw`, ignoring `Roll`), draws 0 RNG, no 400 cap; `bFixed = false` adds `dot(Velocity, F)` and
     `R * 50`, draws 3 `rand15()` per rejection try, caps length at `400.0`.
   - `WillowPlayerPawn` with resident `Controller`: `bFixed = true` ignores pawn `Actor.Rotation` and
     `Controller.Rotation.Pitch`, uses horizontal `F` from `Controller.Rotation.Yaw` (`F.z == 0`).
   - `WillowPlayerPawn` with `Controller = None`: uses horizontal `F` from `RemoteViewYaw * 256` (`F.z == 0`).
   - `WillowPlayerPawn` with unloaded `Controller`: returns typed `NotRead` before any RNG draw.
2. **`WillowAIPawn.GetClosestTossTarget` and targeted `GetItemTossVelocity`:**
   - Empty or all-`None` `ItemTossTargetActors`: returns `None`; `GetItemTossVelocity` falls through to `WillowPawn`.
   - Multiple targets: picks strictly closest by squared 3D distance; equal distances keep the earlier index; skips
     `None` entries.
   - Ballistic trajectory with `WorldInfo != None` (`WorldGravityZ`) and `WorldInfo == None` (`-500.0`): verifies exact
     horizontal and vertical velocity, 0 RNG draws, and no 400 cap.
   - Flight time `t < 0.0001` (compared in double precision, e.g. pawn at target location): returns exact
     `(0.0, 0.0, 0.0)`.
   - Non-finite `ItemTossSpeed` / `Location` / `WorldGravityZ` or `ItemTossSpeed <= 0.0` (including `0.0` with
     `dist == 0` and `dist > 0`): refused with a script/data error before any writes or RNG draws.
   - Unloaded target actor or unloaded `WorldInfo`: returns typed `NotRead` with zero writes and zero draws.
3. **`WillowLeviathanService.RecordItemSpawnedEventForAllPlayers` / `ForPlayer`:**
   - Under R1, succeeds with zero heap writes, zero loads, and zero RNG draws (both with `Inv = None` and non-None).
4. **`WillowInventory.GetUniqueID`:**
   - Returns `DefinitionData.UniqueId` on `WillowWeapon` and `WillowItem`; missing/mistyped field gives
     `VmError::Script`.
5. **`RecentDropList.Add` and `Contains`:**
   - Duplicate non-zero `Id` does not write or advance `NextIndex`; `Id == 0` writes `0` and advances `NextIndex`;
     `NextIndex` wraps from `199` to `0`; `Contains(0)` is always `false`; `Contains(non-zero)` finds added IDs and
     returns `false` once overwritten after 200 distinct entries.
6. **`SkeletalMeshComponent.GetSocketWorldLocationAndRotation`:**
   - Missing `SkeletalMesh`, `None` socket name, or unknown socket/bone name returns `false` and zeroes `OutLocation`
     and optional `OutRotation` without requiring the bone-transform layer.
   - Matching socket + bone without bone-transform layer returns typed `LayerAbsent` without modifying outputs.
7. **`CylinderComponent.SetCylinderSize`:**
   - Writes `CollisionRadius = arg0`, `CollisionHeight = arg1`, and `bNeedsReattach = true` on a non-static owner;
     verifies parameter order is `(NewRadius, NewHeight)`.
8. **`Actor.DetachComponent`, `ActorComponent.DetachFromAny`, `SkeletalMeshComponent.DetachComponent`:**
   - `DetachFromAny` on `!bAttached` is an exact no-op; on `bAttached` refuses with `LayerAbsent`.
   - `Actor.DetachComponent` removes all occurrences from `Components`, preserves order, clears `Owner` and `Scene`
     when `!bAttached`; absent component or `None` is a no-op.
   - `SkeletalMeshComponent.DetachComponent` removes first matching `Attachments` entry, clears `Owner`/`Scene` and
     `ParentAnimComponent` (for `SkeletalMeshComponent`) when `!bAttached`.
9. **`WillowWeapon.NotifyWeaponBoneControl`, `PreRemoveNotify`, `SetViewDistanceScaleWeaponZoomFactor`:**
   - `NotifyWeaponBoneControl` with empty `WeaponPartBoneControllers` is an exact no-op; non-empty refuses `NotRead`.
   - `PreRemoveNotify` and `SetViewDistanceScaleWeaponZoomFactor` no-op under R2 headless setting, refuse `LayerAbsent`
     without it.
10. **`WillowPickup.InitializeRBPhysics` and `DestroyPickupParticles`:**
    - `InitializeRBPhysics` refuses `LayerAbsent` by default; no-ops under R3 at-rest setting.
    - `DestroyPickupParticles` is a no-op when `PickupParticleComponent == None`; when non-None and `!bAttached`,
      removes it from `Components`, clears its `Owner`/`Scene`, and sets `PickupParticleComponent = None`.
11. **`Reference` parity:** every newly bound Off native leaves `ParityMode::Reference` unchanged.

---

## 7. Live confirmation checklist (`bl-sdk`, the RTSE way; not run — no session granted)

1. Hook `WillowPawn.GetItemTossVelocity` and `WillowAIPawn.GetItemTossVelocity`:
   - on a bullymong kill (empty `ItemTossTargetActors`), compare `F` against the pawn's `Actor.Rotation` (including a
     sloped or pitched pawn);
   - on Maya dropping a weapon while pitching the camera up/down (`WillowPlayerPawn`), confirm the toss direction is
     strictly horizontal (`Pitch = 0`) and tracks `Controller.Rotation.Yaw` rather than `Actor.Rotation.Yaw`;
   - on an AI pawn with an `ItemTossTargetActors` entry at the pawn's own location (`t < 0.0001`), confirm returned
     velocity is `(0, 0, 0)`.
2. Hook `WillowInventory.CreatePickup` and `WillowWeapon.GetDroppedPickupRotation` during a bullymong death drop:
   - confirm `SpawnForMap` receives `bNoCollisionFail = true` and `SpawnOwner = None`;
   - confirm `Instigator` is cleared before `DropFrom` calls `InitializeFromInventory`;
   - confirm `WillowInventoryManager.RemoveFromInventory` runs on the dead bullymong's `InvManager` and calls
     `GetUniqueID` / `RecentDropList.Add`.
3. Drop both a weapon and an auto-pickup item (money or ammo) from a bullymong:
   - confirm `CylinderComponent.SetCylinderSize` widens the auto-pickup cylinder to `PlayerInteractionDistance` (350);
   - confirm `WillowPickup.LifeSpan` matches `GetDropLifeSpanType` / `PickupLifeSpan` and arms
     `ShrinkPickupBeforeDestruction`.

---

## 8. Open items

1. **UNVERIFIED in game:** every rule in this note awaits live `bl-sdk` confirmation.
2. **Non-empty `WeaponPartBoneControllers`:** virtual actions `0..3` in `WillowWeapon.NotifyWeaponBoneControl` were
   not read (not needed for empty arrays on L5; returns typed `NotRead` if non-empty) — **read since (2026-12-05,
   decision `2026-12-05-102`):** closed in `NATIVE_VM_INTERFACE_INSTANCING_AND_PICKUP_SPAWN_GAPS.md` section 3
   (complete 3-class `IWeaponBoneController` census, `SkelControlBase.ControlName` matcher, all 4 actions `0..=3`,
   complete 15-class `GetUniqueID` census adding `Engine.Weapon -> 0`, and `NotPorted` residency classification for
   `l5_pickup_spawn.rs`; UNVERIFIED in game).
3. **`SkeletalMeshComponent.GetSocketWorldLocationAndRotation` bone-transform path:** exact world-matrix calculation
   when a socket AND bone both match depends on the bone-transform layer (`NATIVE_BONE_TRANSFORM_LAYER.md`); on L5,
   a dead bullymong without matching weapon socket takes the `false` fallback to `(0, 0, 0)`.
4. **Attached-component render/scene detach:** the scene-manager virtual called when detaching a `PrimitiveComponent`
   with `bAttached == true` belongs to the render/scene layer (`LayerAbsent` in headless Off).
5. **Hub rulings R1, R2, and R3** (section 5) were approved on 2026-12-04 (decision `2026-12-04-32`).
