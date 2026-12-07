# Native rules for Sanctuary bring-up and tick 1: navigation handles, rotation physics, actor base tick guard, AI walking physics, and AtLoad Matinee tracks (2026-12-07)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane `ANALYST-HOST-TICK1-PHYSICS` (clean room, `docs/LANE_BRIEF.md`, decision `2026-12-07-NNN`). This record specifies the native engine behavior needed by follow-up implementer lane `H-WORLD-TICK2` to unblock Sanctuary bring-up and tick 1 in `ow-host --play` on `origin/main` (`21fb48ef8`):

1. `Controller.InitNavigationHandle()` and `WillowMind.InitNavigationHandle()` (the live Sanctuary bring-up stop observed in `bring_up_map_for_play`).
2. `PHYS_Rotating` (`Actor.performPhysics` and `Actor.physicsRotation`, plus the `Pawn` and `WillowAIPawn` overrides).
3. `World::tick` actor-base guard correction (`crates/ow-world/src/world.rs`, lines 530-536, correcting `NATIVE_ENGINE_CORE.md` actor tick step 5).
4. `PHYS_Walking` and `PHYS_NavMeshWalking` for placed `WillowAIPawn` actors, including idle/stationary tick-1 fast paths and the Gearbox navmesh fallback rule.
5. Sanctuary's `AtLoad` Matinee track classes (`InterpTrackVisibility`, `InterpTrackToggle`, `InterpTrackFloatProp`, `InterpTrackVectorProp`, `InterpTrackColorProp`, `InterpTrackFloatMaterialParam`, `InterpTrackVectorMaterialParam`, `InterpTrackAkEvent`, `InterpTrackAnimControl`, `InterpTrackDirector` / `InterpGroupDirector`) and `bUseQuatInterpolation` on `InterpTrackMove`, separating gameplay-state tracks from pure rendering/audio presentation (`LayerAbsent` / headless no-op) tracks.

All binary rules were read locally from `Borderlands2.exe` with Ghidra 12.1.4 (headless, read-only), UnrealScript bodies with `research/script_disasm.py`, and class/CDO defaults from the installed cooked packages under `CookedPCConsole`. Raw tool outputs stay under ignored `local/analysis/`. Written in own words as behavior only: no decompiler or disassembler listings, addresses, byte offsets, alignments, storage widths, vtable indices, binary cross-reference counts, or game-derived payloads are reproduced here. **Every binary-derived rule in this record is UNVERIFIED in the running game** until confirmed by a live bl-sdk session (section 6).

**Clean room.** This analyst lane edits documentation only and writes no production Rust or C++ code. A fresh implementer lane works from this record alone.

## Summary matrix

| Area | Native / rule | Guidance for `H-WORLD-TICK2` | Confidence | Status |
|---|---|---|---|---|
| 1. Navigation handle | `Controller.InitNavigationHandle` and `WillowMind.InitNavigationHandle` | Construct `NavigationHandleClass` with `Outer = self`, cast to `Engine.NavigationHandle`, store on `Controller.NavigationHandle`; on `WillowMind` also cast to `WillowNavigationHandle` and store on `WillowMind.WillowNav`. No-op if `NavigationHandleClass == None`. Zero lazy package loads. | high | UNVERIFIED |
| 2. Rotation physics | `Actor.performPhysics` + `Actor.physicsRotation` (`PHYS_Rotating`) | Gate on `!bDeleteMe`, low-16-bit bitwise OR of `RotationRate` components non-zero, and `Physics` neither `PHYS_Interpolating` nor `PHYS_RigidBody`. Advance `Rotation` by `trunc_toward_zero(float(RotationRate) * DeltaTime)` without wrapping; compare against low-16-bit masked `OldRot`; apply via `MoveActor` with zero delta (no collision sweep for non-encroachers); always update `AngularVelocity`. | high | UNVERIFIED |
| 3. `Actor.Base` tick guard | `Actor.TickAuthoritative` vs `NATIVE_ENGINE_CORE.md` correction | Remove the erroneous `Base.is_some()` `NotRead` stop at `crates/ow-world/src/world.rs:530-536`. `Actor.TickAuthoritative` actually checks `WorldInfo == None` or `!WorldInfo.bStatusMenuOnly` before `performPhysics`, never `Base`. Implement optional `Pawn.bNeedsBaseTickedFirst` pre-tick when true. | high | UNVERIFIED |
| 4. AI walking physics | `Pawn.physWalking` + `GearboxPawn.physNavMeshWalking` | On `PHYS_Walking`: return early after zeroing `Acceleration`/`Velocity` when `Controller == None && !bRunPhysicsWithNoController`; skip `MoveActor` when move delta is below `0.0001` per axis; skip `FindFloor` when stationary on a `bWorldGeometry` base with unchanged `RelativeLocation` and `!bForceFloorCheck`. On `PHYS_NavMeshWalking`: exit if `bDeleteMe` or `bIsDead`; fall back to `PHYS_Walking` for the tick whenever `GetNavigationHandle()` is `None`, `NeedsRegularWalkingPhysics()` is true, or `Anchor` is invalid. | high | UNVERIFIED |
| 5. `AtLoad` Matinee tracks | 10 track/group classes + `InterpTrackMove.bUseQuatInterpolation` | Implement gameplay-state tracks (`Visibility`, `Toggle` script `OnInterpToggle`, `FloatProp`/`VectorProp`/`ColorProp`, `Director` view-target/notify state, `bUseQuatInterpolation` slerp); classify pure shader/audio presentation (`FloatMaterialParam`, `VectorMaterialParam`, `AkEvent`, light/lens-flare/emitter presentation halves of `Toggle`, and skeletal blend/slot playback of `AnimControl`) as `LayerAbsent` / headless no-ops with explicit notes on `SetAnimPosition` and `bEnableRootMotion`. | high | UNVERIFIED |

---

## 1. `Controller.InitNavigationHandle()`

### Script callers

Disassembly of `Engine.upk` (`Controller.PostBeginPlay` and `PlayerController.PostBeginPlay`) shows two script call sites during level bring-up:

1. `Controller.PostBeginPlay`:
   - Calls `Super.PostBeginPlay()`.
   - If `!bDeleteMe && WorldInfo.NetMode != NM_Client`:
     - If `bIsPlayer`, calls `InitPlayerReplicationInfo()`.
     - Calls `InitNavigationHandle()`.
   - Initializes `SightCounter = 0.2 * FRand()`.
2. `PlayerController.PostBeginPlay`:
   - Calls `Super.PostBeginPlay()` (which already runs `InitNavigationHandle()` on standalone and listen/dedicated servers).
   - At the end of `PlayerController.PostBeginPlay`, if `WorldInfo.NetMode == NM_Client`, calls `InitNavigationHandle()` on the client as well.

Both `Controller.InitNavigationHandle` and `WillowMind.InitNavigationHandle` take zero parameters, return void, and dispatch virtually through the same native script thunk.

### Class hierarchy and CDO defaults

Across the controller hierarchy (`Controller`, `AIController`, `PlayerController`, `WillowPlayerController`, `GearboxMind`, `WillowMind`):

- Only two native implementations exist:
  1. `Controller.InitNavigationHandle`, inherited unchanged by `AIController`, `PlayerController`, `WillowPlayerController`, and `GearboxMind`.
  2. `WillowMind.InitNavigationHandle`, which overrides it on `WillowMind`.
- Default values of `NavigationHandleClass` in the cooked class default objects:
  - `Default__Controller` (inherited by `AIController`, `PlayerController`, and `WillowPlayerController`): `Engine.NavigationHandle`.
  - `Default__GearboxMind`: `GearboxFramework.GearboxNavigationHandle`.
  - `Default__WillowMind`: `WillowGame.WillowNavigationHandle`.

### Exact behavior of `Controller.InitNavigationHandle` (`UNVERIFIED`)

1. Read `self.NavigationHandleClass`.
2. If `self.NavigationHandleClass == None`: return immediately without modifying `self.NavigationHandle` (an already-present `NavigationHandle` is preserved, not cleared).
3. Otherwise, construct a new object via `StaticConstructObject` with:
   - `Class = self.NavigationHandleClass`
   - `Outer = self` (the `Controller` instance)
   - `Name = None` (auto-numbered instance name)
   - `Flags = 0`
   - `Template = None` (initialized from `NavigationHandleClass`'s class default object)
   - No lazy package load occurs because `NavigationHandleClass` is already a resident class reference; an unloaded handle in the host is a host residency boundary (`NotPorted`), not a native lazy load.
   - Construction is unconditional even if `self.NavigationHandle` was previously non-`None` (the old reference is overwritten, not reused).
4. Cast the newly constructed object to `Engine.NavigationHandle`. If `NavigationHandleClass` does not derive from `Engine.NavigationHandle`, the cast yields `None` (the object was still constructed).
5. Write the cast result to `self.NavigationHandle`.
6. No additional properties on the new `NavigationHandle` are written inside `InitNavigationHandle`; every field starts from the handle class's CDO defaults.

### Exact behavior of `WillowMind.InitNavigationHandle` (`UNVERIFIED`)

1. Call `Controller.InitNavigationHandle()` (executing steps 1 through 6 above).
2. Read `self.NavigationHandle` and cast it to `WillowGame.WillowNavigationHandle`.
3. Write the cast result to `self.WillowNav` (if `self.NavigationHandle` is `None` or not a `WillowNavigationHandle`, `self.WillowNav` becomes `None`).

### Guidance for `H-WORLD-TICK2`

- Bind `Controller.InitNavigationHandle` (and ensure virtual dispatch selects the `WillowMind` override for `WillowMind` instances and its subclasses).
- Preflight: verify `NavigationHandleClass`, if non-`None`, is resident and constructible from its CDO (`NotPorted` if the class object is not resident).
- Commit: construct the new handle with `Outer = self`, assign `self.NavigationHandle`, and for `WillowMind` also assign `self.WillowNav` when the handle is a `WillowNavigationHandle` (or `None` otherwise).
- Synthetic test coverage:
  - `Controller` with `NavigationHandleClass = Engine.NavigationHandle` creates a fresh handle owned by `self` and stores it in `NavigationHandle`.
  - `Controller` with `NavigationHandleClass = None` is a no-op and leaves an existing `NavigationHandle` untouched.
  - Calling `InitNavigationHandle()` twice allocates a second handle and replaces `NavigationHandle`.
  - `WillowMind` with `NavigationHandleClass = WillowGame.WillowNavigationHandle` populates both `NavigationHandle` and `WillowNav` with the same object; with `Engine.NavigationHandle`, populates `NavigationHandle` and writes `None` to `WillowNav`.

---

## 2. `PHYS_Rotating` (`Actor.performPhysics` and `Actor.physicsRotation`)

### Correction on UE2-era actor properties

UE3 `Engine.Actor` in Borderlands 2 has **no** `bRotateToDesired`, `DesiredRotation`, or `bFixedRotationDir` properties. Those properties do not exist on `Engine.Actor`:

- On `Engine.Actor`, pure rotation is driven solely by `RotationRate` (`Rotator`) and `DeltaTime`.
- On `Engine.Pawn`, rotation toward a target uses `DesiredRotation`, `bDesiredRotationSet`, `bLockDesiredRotation`, `bUnlockWhenReached`, `bRollToDesired`, and `bCrawler`, which are evaluated inside `Pawn.physicsRotation` (summarized below), not `Actor.physicsRotation`.

### Entry from `Actor.performPhysics` (`UNVERIFIED`)

When `Actor.TickAuthoritative` (or the `Role == ROLE_None` physics-only tick path) invokes `Actor.performPhysics(DeltaTime)`:

1. If `self.PhysicsVolume == None`, the actor refreshes its zone (`SetZone(bTest = false, bForceRefresh = false)`).
2. Switch on `self.Physics`:
   - `PHYS_None` (0): returns immediately; `physicsRotation` is never called.
   - `PHYS_Rotating` (5): performs no translation work in the switch body and falls directly through to step 3.
   - Note for `Pawn`: `Pawn.startNewPhysics` does not support `PHYS_Rotating`; its default branch calls `SetPhysics(PHYS_None)`.
3. Post-switch rotation gate (runs for `PHYS_Rotating` and for non-interpolating, non-rigid-body moving modes):
   - Requires `!self.bDeleteMe`,
   - Requires `((RotationRate.Pitch | RotationRate.Yaw | RotationRate.Roll) & 65535) != 0` (bitwise OR of all three integer components masked to the low 16 bits is non-zero),
   - Requires `self.Physics != PHYS_Interpolating` (8) and `self.Physics != PHYS_RigidBody` (10).
   - Edge case: because the gate masks the bitwise OR to the low 16 bits, a `RotationRate` whose three components are all exact multiples of `65536` (for example `(0, 65536, 0)`) tests as zero and skips `physicsRotation` completely.
4. When the gate passes, calls virtual `self.physicsRotation(DeltaTime, OldVelocity)`.

### Exact behavior of `Actor.physicsRotation` (`UNVERIFIED`)

1. Snapshot `OldRot = self.Rotation`.
2. Compute `NewRot` component-wise in single-precision float, truncating each delta toward zero to a signed 32-bit integer:
   - `NewRot.Pitch = OldRot.Pitch + trunc_toward_zero((float)RotationRate.Pitch * DeltaTime)`
   - `NewRot.Yaw = OldRot.Yaw + trunc_toward_zero((float)RotationRate.Yaw * DeltaTime)`
   - `NewRot.Roll = OldRot.Roll + trunc_toward_zero((float)RotationRate.Roll * DeltaTime)`
   - **No wrap or 16-bit mask is applied to `NewRot`.** The signed integer sum is kept as-is (for example, `65500 + 100 = 65600`, not `64`).
3. Change test (note the intentional asymmetry in the binary):
   - Compare `NewRot.Pitch != (OldRot.Pitch & 65535) || NewRot.Yaw != (OldRot.Yaw & 65535) || NewRot.Roll != (OldRot.Roll & 65535)`.
   - `OldRot` components are masked to their low 16 bits; `NewRot` components are unmasked.
   - If any component differs, call `MoveActor(self, Delta = (0, 0, 0), NewRotation = NewRot, MoveFlags = 0, Hit)`.
4. `AngularVelocity` update (runs **unconditionally**, even when step 3 skipped `MoveActor`):
   - Computes angular velocity from `(OldRot, NewRot, DeltaTime)`:
     - If `OldRot == NewRot` component-wise, returns `(0, 0, 0)`.
     - Otherwise computes `DeltaRot = NewRot - OldRot`, builds its rotation matrix from the engine's 14-bit sine/cosine table (wrapping angles modulo 65536), converts to a quaternion, extracts axis and angle (`radians`), and divides the axis-angle vector by `DeltaTime`.
   - Stores the resulting vector in `self.AngularVelocity`.

### Collision and `MoveActor` behavior for pure rotation (`Delta == (0, 0, 0)`) (`UNVERIFIED`)

When `Actor.physicsRotation` calls `MoveActor` with zero translation delta and `NewRotation = NewRot`:

1. Early refusals: `MoveActor` returns false without changing `Rotation` if `self.bDeleteMe` is true, or during gameplay if `self.bStatic || !self.bMovable`.
2. Non-encroacher path (the common case for `PHYS_Rotating` actors): when `!bCollideActors`, OR when `Physics != PHYS_RigidBody && Physics != PHYS_Interpolating && !bCollideAsEncroacher`:
   - The collision sweep trace is gated on the translation delta having non-zero length.
   - Because `Delta == (0, 0, 0)`, **no collision sweep runs and `bCollideActors` cannot block rotation**.
   - `self.Rotation` is written directly to `NewRot` (unmasked), owned components update their transforms, and any children in `self.Attached` are updated:
     - Attached children with `BaseSkelComponent != None` are skipped here (skeletal bone/socket attachment updates with the skeletal mesh component).
     - Children that are `PHYS_Interpolating` or have `bHardAttach && !bBlockActors` receive a rigid base-relative transform update from `RelativeLocation` and `RelativeRotation`, honoring `bIgnoreBaseRotation`.
3. Encroacher path: when `bCollideActors && bCollideAsEncroacher` (and `!bNoEncroachCheck`):
   - Calls `CheckEncroachment` at `(Location, NewRot)`. If encroachment fails (a blocking actor cannot be pushed out), `MoveActor` returns false and `self.Rotation` is not updated.
   - In a headless host without world encroachment geometry, a `PHYS_Rotating` actor with `bCollideActors && bCollideAsEncroacher && !bNoEncroachCheck` is a typed collision-layer boundary (`LayerAbsent`), whereas a normal non-encroacher `PHYS_Rotating` actor needs no collision queries at all.

### Summary of `Pawn.physicsRotation` and `WillowAIPawn.physicsRotation` (`UNVERIFIED`)

For completeness (since `APawn::performPhysics` also calls `physicsRotation` for walking and falling pawns):

- `Pawn.physicsRotation` returns early if `Controller == None` or if the pawn is in a root-motion-only state. Otherwise it reads `DesiredRotation` (honoring `bDesiredRotationSet`, `bLockDesiredRotation`, `bUnlockWhenReached`, and asking `Controller` for a delta rotator), zeroes `DesiredRotation.Pitch` during walking/falling/navmesh-walking unless `bRollToDesired` is set, advances each axis toward `DesiredRotation` via `fixedTurn` (masks both current and desired angles to `0..65535`, steps along the shortest arc by `|RotationRate * DeltaTime|`, and masks the result to `0..65535`), updates `AngularVelocity`, and applies `NewRot` through `MoveActor` with zero delta.
- `WillowAIPawn.physicsRotation` overrides `Pawn.physicsRotation` and drives turning from `WillowMind`, `WillowNav`, `AIComponent`, and `BodyClass`. In addition, `WillowAIPawn.TickAuthoritative` explicitly calls `physicsRotation` even when `Physics == PHYS_None`.

---

## 3. `World::tick` `Actor.Base` rigid-body guard (correction to `NATIVE_ENGINE_CORE.md`)

### Correction of the earlier note

`docs/verification/NATIVE_ENGINE_CORE.md` ("Actor tick order", step 5) previously stated:

> Physics (the actor's movement step) when the actor is not destroyed, `Physics` is not none, `Role` is not simulated-proxy and (the actor has no `Base` or its base is not itself being moved by a rigid-body step).

That caused `crates/ow-world/src/world.rs` (lines 530-536) to raise a `NotRead` stop for every placed actor on Sanctuary that has a non-`None` `Base` (23 actors on Sanctuary).

**Direct re-inspection of `Actor.TickAuthoritative` in `Borderlands2.exe` shows that the earlier note misidentified the field.** The condition inside `Actor.TickAuthoritative` reads `self.WorldInfo` (not `self.Base`) and checks `WorldInfo.bStatusMenuOnly` (not a rigid-body state on `Base`).

### Exact `Actor.TickAuthoritative` physics gate (`UNVERIFIED`)

Inside `Actor.TickAuthoritative(DeltaSeconds, TickType)`:

1. Runs timers, latent actions, state/script `Tick(DeltaSeconds)` (unless `bTickIsDisabled`), and `LifeSpan` countdown as already described in `NATIVE_ENGINE_CORE.md`.
2. Calls `self.performPhysics(DeltaSeconds)` when **all four** of the following hold:
   - `!self.bDeleteMe`
   - `self.Physics != PHYS_None`
   - `self.Role != ROLE_SimulatedProxy`
   - `self.WorldInfo == None || !self.WorldInfo.bStatusMenuOnly`

**`Actor.TickAuthoritative` does not inspect `Base`, `Base.Physics`, `bHardAttach`, or `BaseSkelComponent` before calling `performPhysics`.**

### Complete inventory of where `Base`, `bHardAttach`, and `BaseSkelComponent` are checked during tick (`UNVERIFIED`)

1. **World tick-group actor loops (`UWorld` tick groups):**
   - Skip actors with `bDeleteMe` or pending-kill, defer actors whose `TickGroup` is later than the active group, skip actors already marked with `bTicked == World.Ticked`, call `Actor.Tick(DeltaSeconds, TickType)`, and tick or defer each component in `AllComponents` by component `TickGroup`.
   - No `Base` or `PHYS_RigidBody` guard exists in the world tick-group loops.
2. **`Actor.Tick(DeltaSeconds, TickType)`:**
   - Marks `bTicked = World.Ticked`, checks tick-type eligibility, dispatches to `TickAuthoritative` (authority / autonomous proxy / `Role == ROLE_DumbProxy`), `TickSimulated` (simulated proxy), or the `Role == ROLE_None` physics-only step (`PHYS_Falling`, `PHYS_Rotating`, `PHYS_Projectile`, `PHYS_Interpolating`), then calls virtual `TickSpecial` and checks `bComponentOutsideWorld`.
   - No `Base` guard exists in `Actor.Tick`.
3. **`Pawn.Tick(DeltaSeconds, TickType)` (pre-tick base ordering only):**
   - Before delegating to `Actor.Tick`, `Pawn.Tick` checks:
     `Base != None && bNeedsBaseTickedFirst && Base.bTicked != World.Ticked && !Base.bStatic && !Base.bTickIsDisabled && TickGroup == Base.TickGroup`.
   - When all of those hold, it calls `Base.Tick(DeltaSeconds, TickType)` first so the base updates before the pawn standing on it.
   - Note: `Default__Pawn`, `Default__GearboxPawn`, `Default__WillowPawn`, `Default__WillowAIPawn`, and `Default__WillowPlayerPawn` all have `bNeedsBaseTickedFirst = false`.
4. **`Pawn.TickSimulated(DeltaSeconds)` (network client simulated proxy only, not standalone authority):**
   - If `bHardAttach` is set on a simulated proxy pawn, it zeroes `Acceleration`, sets `Physics = PHYS_None` (through `SetPhysics` if currently `PHYS_RigidBody`, or by direct write unless `PHYS_Interpolating`), and skips simulated physics.
5. **Base-relative attachment updates (`MoveActor` and `GearboxPawn.MoveOnNavMesh`):**
   - Driven by the **parent (`Base`) moving**, not by the child's own tick.
   - When a parent moves, it walks `parent.Attached`, skips children with `BaseSkelComponent != None` (those follow the skeletal mesh bone/socket during skeletal update), and pushes base-relative movement onto children (`PHYS_Interpolating` or `bHardAttach && !bBlockActors` use rigid `RelativeLocation`/`RelativeRotation` transforms, honoring `bIgnoreBaseRotation`).
6. **`Actor.SetPhysics` (`NATIVE_ACTOR_SET_PHYSICS.md`):**
   - On `WillowAIPawn`, `bHardAttach` rejects mode changes other than `PHYS_Interpolating`.

### Guidance for `H-WORLD-TICK2`

- In `crates/ow-world/src/world.rs` (lines 530-536), remove the `Base.is_some()` `NotRead` refusal.
- Replace it with the actual `Actor.TickAuthoritative` gate: run `performPhysics` when `!bDeleteMe && Physics != PHYS_None && Role != ROLE_SimulatedProxy && (WorldInfo == None || !WorldInfo.bStatusMenuOnly)`.
- Optionally support `Pawn.bNeedsBaseTickedFirst` pre-tick ordering before `Actor.Tick` when a pawn has `bNeedsBaseTickedFirst == true` and shares `TickGroup` with an unticked, non-static, tick-enabled `Base`.
- Keep base-relative attachment propagation on the parent's `MoveActor` step (skipping children with `BaseSkelComponent != None`).

---

## 4. `PHYS_Walking` and `PHYS_NavMeshWalking` for placed `WillowAIPawn` actors

On Sanctuary, placed AI pawns (`WillowAIPawn`) arrive on tick 1 in `PHYS_Walking` (9 actors) or `PHYS_NavMeshWalking` (2 actors).

### Tick and `performPhysics` entry chain for `WillowAIPawn` (`UNVERIFIED`)

1. `GearboxPawn.Tick`: if `CoverManager != None && WorldInfo != None && WorldInfo.NetMode != NM_Client`, ticks `CoverManager`; then calls `Pawn.Tick`.
2. `Pawn.Tick`: performs the `bNeedsBaseTickedFirst` pre-tick check (section 3), then calls `Actor.Tick`.
3. `WillowAIPawn.TickAuthoritative`: calls `Actor.TickAuthoritative`. If `self.Physics == PHYS_None` after `Actor.TickAuthoritative`, it still invokes `self.physicsRotation(DeltaSeconds, OldVelocity)`.
4. `Pawn.performPhysics(DeltaTime)` (called when `Actor.TickAuthoritative`'s physics gate passes):
   - Early return without moving if in-game, `Mesh != None`, `Mesh.RootMotionMode == RMM_Accel` (3), no root-motion velocity override is active, and `!bForceRegularVelocity`.
   - Refreshes `PhysicsVolume` via `SetZone` if `PhysicsVolume == None`.
   - Updates crouch/uncrouch state (`bWantsToCrouch`, `bCanCrouch`, `bIsCrouched`, `bTryToUncrouch`).
   - Calls `Pawn.startNewPhysics(DeltaTime, Iterations = 0)`:
     - Immediately returns if `DeltaTime < 0.0003` or `Iterations >= 8`.
     - Dispatches `PHYS_Walking` (1) to `Pawn.physWalking`, `PHYS_Falling` (2) to `Pawn.physFalling`, `PHYS_NavMeshWalking` (12) to virtual `physNavMeshWalking`, and unsupported modes (including `PHYS_Rotating`) to `SetPhysics(PHYS_None)`.
   - Runs `WillowPawn`'s post-physics step (skid/stop-sound transition check when moving drops to stopped; audio presentation only).
   - Updates `bSimulateGravity` (true when `Physics` is `PHYS_Walking`, `PHYS_Falling`, or `PHYS_NavMeshWalking`), marks `bNetDirty` when authority physics changed state, and runs post-move uncrouch checks.
   - If `Controller != None`, decrements `Controller.MoveTimer -= DeltaTime`.
   - If `(Controller != None || bRunPhysicsWithNoController)` and `Physics` is neither `PHYS_RigidBody` nor `PHYS_Interpolating`, calls virtual `physicsRotation`.
   - Updates `AvgPhysicsTime = AvgPhysicsTime * 0.8 + DeltaTime * 0.2`.

### `Pawn.physWalking` (`PHYS_Walking == 1`) (`UNVERIFIED`)

1. **Controller-less idle fast path (first check on entry):**
   - If `Controller == None && !bRunPhysicsWithNoController`:
     - Sets `Acceleration = (0, 0, 0)` and `Velocity = (0, 0, 0)`,
     - **Returns immediately with zero collision sweeps and zero floor traces.**
   - Default `bRunPhysicsWithNoController` is `false` on `Default__Pawn` through `Default__WillowAIPawn`.
2. **Velocity integration (when `Controller != None || bRunPhysicsWithNoController`):**
   - Clears `Velocity.Z = 0.0` and `Acceleration.Z = 0.0`.
   - Calls `CalcVelocity(AccelDir, DeltaTime, GroundSpeed, PhysicsVolume.GroundFriction, bFluid = false, bBrake = true, bBuoyant = false)` (full math in `NATIVE_PLAYER_MOVEMENT.md`, section 4). When `Acceleration == (0, 0, 0)` and `Velocity == (0, 0, 0)`, braking leaves `Velocity == (0, 0, 0)`.
   - If `PhysicsVolume != None && PhysicsVolume.bVelocityAffectsWalking`, adds `PhysicsVolume.ZoneVelocity * 25.0 * DeltaTime` to horizontal velocity.
3. **Sub-step loop (`subTime = min(remainingTime, 0.05)`, up to 8 iterations):**
   - Computes `Delta = MoveVel * subTime` (with `Delta.Z = 0`).
   - **Zero-move fast path:** if `|Delta.X| < 0.0001 && |Delta.Y| < 0.0001 && |Delta.Z| < 0.0001`:
     - Sets `bZeroMove = true` and `remainingTime = 0.0`, skipping `MoveActor` completely.
   - **Stationary floor-trace skip:** after the move step, if `bZeroMove` is true, no step-up hit occurred, `Base != None`, `Base.bWorldGeometry` is true (and `Base` has `bCollideActors` or is `WorldInfo`, so `bForceFloorCheck` was not set), `RelativeLocation == Location - Base.Location`, and `!bForceFloorCheck`:
     - **Skips `FindFloor` completely**, keeping the existing `Base` and `Floor` normal with a synthetic floor distance of `2.4` (within the `[1.9, 2.4]` no-snap deadband, so no vertical snap `MoveActor` runs either).
   - Otherwise runs `FindFloor` downward by `MaxStepHeight + 2.0`, snaps Z toward `2.15` when the floor distance is `< 1.9` or `> 2.4`, transitions to `PHYS_Falling` if no walkable floor (`Floor.Z < WalkableFloorZ`) is found, recomputes `Velocity` from actual displacement, and calls `Controller.MoveUpdate` if `Controller != None`.

### `GearboxPawn.physNavMeshWalking` (`PHYS_NavMeshWalking == 12`) (`UNVERIFIED`)

Stock `Pawn.physNavMeshWalking` is **completely overridden** by `GearboxPawn.physNavMeshWalking`, which is inherited by `WillowPawn`, `WillowAIPawn`, and `WillowPlayerPawn`.

Exact execution order:

1. **Dead/deleting guard:** checks `bDeleteMe || bIsDead`. If either flag is true, returns immediately without modifying physics state.
2. **Navigation handle lookup:** calls virtual `GetNavigationHandle()`:
   - On `WillowAIPawn`: on `NM_Client`, lazily constructs a `WillowNavigationHandle`; on standalone/authority, delegates to `GearboxPawn.GetNavigationHandle`, which reads `Controller.NavigationHandle` (returning `None` if `Controller == None`) and casts it to `GearboxNavigationHandle`.
3. **Regular-walking override check (`NeedsRegularWalkingPhysics`):**
   - Returns `true` when `pawn.Base != None && pawn.Base.Physics == PHYS_Interpolating` (for example standing on a moving `InterpActor`), OR when `nav.ActiveSpecialNavMeshMove == 2`.
4. **Anchor refresh and validation (only when `nav != None && !nav.NeedsRegularWalkingPhysics()`):**
   - Calls `nav.UpdateAnchor(bForce = false)` (skipped when `WillowNavigationHandle.FixMode == 4`).
   - Checks `IsAnchorValid(nav.Anchor)`: true only when `Anchor.NavMesh != None && Anchor.PolyIndex >= 0 && Anchor.PolyIndex < Anchor.NavMesh.PolyCount`.
5. **Automatic fallback to `PHYS_Walking`:**
   - Whenever `nav == None`, OR `nav.NeedsRegularWalkingPhysics()` is true, OR `!IsAnchorValid(nav.Anchor)`:
     - Sets `self.Physics = PHYS_Walking` and `self.WalkingPhysics = PHYS_Walking`,
     - Calls `self.startNewPhysics(DeltaTime, 0)` (executing `Pawn.physWalking` above!),
     - If `self.Physics` is still `PHYS_Walking` afterwards (that is, `physWalking` did not transition to `PHYS_Falling` or another mode), restores `self.Physics = PHYS_NavMeshWalking`,
     - Unconditionally restores `self.WalkingPhysics = PHYS_NavMeshWalking`, and returns.
6. **NavMesh-guided movement (only when `nav != None`, `!NeedsRegularWalkingPhysics()`, and `IsAnchorValid(nav.Anchor)`):**
   - Clears `Velocity.Z = 0.0` and `Acceleration.Z = 0.0`, calls `CalcVelocity`, and replaces any `NaN` velocity with `(0, 0, 0)`.
   - Computes `Delta = (Velocity.X * DeltaTime, Velocity.Y * DeltaTime, 0.0)` and calls `GearboxPawn.MoveOnNavMesh(Delta, DeltaTime, bUpdateVelocity = true)`:
     - **Stationary branch (`|Delta| < 1e-8`):** skips navmesh edge sliding, still projects Z onto the anchor navmesh polygon (polygon height `+ 2.0`, vertically clamped to `max(DeltaTime * 120.0, horizDist * 1.73)`), validates point-in-polygon, and skips base/velocity/touch/attached updates.
     - **Moving branch (`|Delta| >= 1e-8`):** slides along `GBXNavMesh` polygon edges, updates `Anchor`, projects Z onto the polygon, updates `Floor`, calls `SetBase` if the floor actor changed, recomputes `Velocity`, and updates components, touches, `Attached` children, and zone.

### `WillowAIPawn.setPhysics` check for `PHYS_NavMeshWalking` (`UNVERIFIED`)

Closing the open item in `NATIVE_ACTOR_SET_PHYSICS.md`: when `WillowAIPawn.setPhysics` is asked to enter `PHYS_NavMeshWalking`, it looks up `WillowNav`, forces `UpdateAnchor(bForce = true)`, records `LastValidAnchor` if valid, and downgrades the requested mode to `PHYS_Walking` if `WillowNav` has active `CachedPathParams` and either `NeedsRegularWalkingPhysics()` is true or the anchor is invalid.

### What separates `PHYS_NavMeshWalking` from `PHYS_Walking`

- `PHYS_Walking` moves through 3D world collision sweeps (`MoveActor`), step-up probes, downward `FindFloor` traces, and `PHYS_Falling` transitions when no walkable floor is found.
- `PHYS_NavMeshWalking` on `WillowAIPawn` bypasses 3D world collision sweeps and `FindFloor` traces by sliding across 2D `GBXNavMesh` polygons and projecting Z onto the anchor polygon, **and automatically falls back to `PHYS_Walking` for that tick** whenever no valid `GearboxNavigationHandle` anchor is available or the pawn is standing on an interpolating mover.

### Guidance for `H-WORLD-TICK2` on Sanctuary tick 1

For a placed stationary `WillowAIPawn` (`Velocity == (0, 0, 0)`, `Acceleration == (0, 0, 0)`):

1. In `PHYS_NavMeshWalking`:
   - If `bDeleteMe || bIsDead`, return immediately.
   - Without a loaded `GBXNavMesh` anchor (or when `Controller == None` / `NavigationHandle == None`), the binary's own rule falls back to `PHYS_Walking` for the tick and restores `Physics = PHYS_NavMeshWalking` if `physWalking` stayed in `PHYS_Walking`.
   - If a valid `GBXNavMesh` anchor is present and `|Delta| < 1e-8`, only polygon-height Z projection runs (`LayerAbsent` if navmesh polygon heights are not yet bound to `GearboxNavigationHandle`).
2. In `PHYS_Walking` (directly or via `PHYS_NavMeshWalking` fallback):
   - If `Controller == None && !bRunPhysicsWithNoController`: zero `Acceleration` and `Velocity` and return cleanly (no world collision needed).
   - If `Controller != None` and `|Delta| < 0.0001` on all axes and `Base != None && Base.bWorldGeometry && !bForceFloorCheck && RelativeLocation == Location - Base.Location`: skip both `MoveActor` and `FindFloor` cleanly (no world collision needed).
   - If `Controller != None` and `Base == None` (or `bForceFloorCheck` is true, or `!Base.bWorldGeometry`): `FindFloor` requires world collision geometry (`LayerAbsent`, not `NotRead`).

---

## 5. Sanctuary's `AtLoad` Matinee track classes and `bUseQuatInterpolation`

### Track dispatch reminder (`InterpGroup.UpdateGroup` and `InterpTrack.UpdateTrack`) (`UNVERIFIED`)

As established in `NATIVE_KISMET_MATINEE.md` and confirmed in the binary:

- `InterpGroup.UpdateGroup` skips tracks with `bDisableTrack` or `bIsRecording`, updates all non-FaceFX tracks in array order, runs FaceFX tracks last, and finishes with a group post-step that pushes evaluated `InterpTrackAnimControl` slot weights and morph weights to the group actor.
- `InterpTrack.UpdateTrack` wrapper checks `bDisableTrack`, `ActiveCondition` (`ETAC_Always`, `ETAC_GoreEnabled`, `ETAC_GoreDisabled` against `SeqAct_Interp.bShouldShowGore`), and `TrackPlayDirection` (both, forward-only, reverse-only against `bReversePlayback`). When active, it calls virtual `UpdateTrack(NewPos, TrackInst, bJump)`; when inactive, it calls `TrackInst.RestoreActorState(Track)`.

### Classification: gameplay-state vs mixed vs pure presentation (`LayerAbsent` / headless no-op)

| Track / group class | Classification | Gameplay-visible state mutated | Headless `ow-host --play` policy |
|---|---|---|---|
| `InterpTrackVisibility` | **Gameplay-state** | Mutates `Actor.bHidden` (via `Actor.SetHidden`) and `bNetDirty` | **Implement** |
| `InterpTrackToggle` | **Mixed** | Generic `Actor`: invokes script `OnInterpToggle(bool bActive)`. `Emitter` / `LensFlareSource` / `Light`: toggles active/enabled visual state (`Emitter.bCurrentlyActive`, `LensFlareComp.bIsActive`, `LightComponent.bEnabled`). | **Implement** key-window scan + `OnInterpToggle` dispatch for generic actors; `Emitter`/`LensFlareSource`/`Light` visual toggling is presentation (`LayerAbsent` / no-op after recording `bCurrentlyActive` if tracked) |
| `InterpTrackFloatProp` | **Gameplay-state** | Reflectively writes named float property on group actor or owned component and invokes optional `PropertyUpdateCallback` | **Implement** reflective float write (target property may be gameplay-affecting such as `DrawScale`, or visual such as light `Brightness`) |
| `InterpTrackVectorProp` | **Gameplay-state** | Reflectively writes named vector property on group actor or owned component and invokes optional `PropertyUpdateCallback` | **Implement** reflective vector write |
| `InterpTrackColorProp` | **Gameplay-state** | Reflectively writes named `Color` (BGRA) property on group actor or owned component with linear-to-sRGB gamma conversion and optional `PropertyUpdateCallback` | **Implement** reflective `Color` write |
| `InterpTrackFloatMaterialParam` | **Pure rendering presentation** | Creates `MaterialInstanceConstant` wrappers (`MICInfos`) and writes shader scalar parameters only | **`LayerAbsent` / headless no-op** (no gameplay state) |
| `InterpTrackVectorMaterialParam` | **Pure rendering presentation** | Creates `MaterialInstanceConstant` wrappers (`MICInfos`) and writes shader vector parameters only | **`LayerAbsent` / headless no-op** (no gameplay state) |
| `InterpTrackAkEvent` | **Pure audio presentation** | Posts Wwise `AkEvent` audio triggers on group actor only | **`LayerAbsent` / headless no-op** (no gameplay state) |
| `InterpTrackAnimControl` | **Mixed (primarily animation presentation)** | Drives `AnimNodeSlot` blending/playback, invokes actor `SetAnimPosition(...)` event, fires anim notifies unless `bSkipAnimNotifiers`, and restores skeletal root-motion modes on `TermTrackInst` when `bEnableRootMotion` | **Skeletal playback is `LayerAbsent` (animation presentation)**; check whether bound Sanctuary actors override `SetAnimPosition` in script or set `bEnableRootMotion` before treating as a pure no-op |
| `InterpGroupDirector` + `InterpTrackDirector` | **Mixed (camera + controller state)** | Binds local `PlayerController`s, mutates `PlayerController` view target (`SetViewTarget`), sets/clears director camera-cut flags, invokes `PlayerController.NotifyDirectorControl(bool, SeqAct_Interp)`, and saves/restores `PlayerCamera` rendering overrides | **Implement** `PlayerController` view-target / `NotifyDirectorControl` state when a `PlayerController` is bound; `PlayerCamera` rendering overrides are rendering presentation (`LayerAbsent` / no-op). On `AtLoad` before any player joins, no `PlayerController` is bound so the director track does nothing until `AddPlayerToDirectorTracks`. |
| `InterpTrackMove` (`bUseQuatInterpolation`) | **Gameplay-state** | Moves actor `Location` and `Rotation` via `Actor.physInterpolating` | **Implement** quaternion slerp path alongside existing Euler path |

### Own-words specification per track class (`UNVERIFIED`)

#### 5.1 `InterpTrackVisibility`

- **Enums (from `Engine.upk`):**
  - `EVisibilityTrackAction`: `EVTA_Hide = 0`, `EVTA_Show = 1`, `EVTA_Toggle = 2`.
  - `EVisibilityTrackCondition`: `EVTC_Always = 0`, `EVTC_GoreEnabled = 1`, `EVTC_GoreDisabled = 2`.
- **`InitTrackInst`:** default no-op (`LastUpdatePosition` starts at `0.0`).
- **`UpdateTrack(NewPos, TrackInst, bJump)`:**
  1. Resolve the group actor; return if `None`.
  2. Determine direction: `bGoingBackwards = (bIsPlaying && bReversePlayback) || (bJump && !bIsPlaying && NewPos < LastUpdatePosition)`.
  3. Build scan window `[low, high]` and direction-firing gate:
     - If `bGoingBackwards`: `low = NewPos` (nudged to `NewPos - 0.0001` if `NewPos == 0.0`), `high = LastUpdatePosition`, direction flag = `bFireEventsWhenBackwards`.
     - If forward: `low = LastUpdatePosition`, `high = NewPos` (nudged to `NewPos + 0.0001` if `NewPos == InterpLength`), direction flag = `bFireEventsWhenForwards`.
     - If `high < low` (for example after wrapping on a loop), reset `low = 0.0`.
  4. If the direction flag is true AND (`!bJump || bFireEventsWhenJumpingForwards`):
     - Iterate `VisibilityTrack` keys in ascending index order when forward, or descending index order when `bGoingBackwards`.
     - Key matches when `low < key.Time && key.Time <= high` (backward) or `low <= key.Time && key.Time <= high` (forward, both endpoints inclusive).
     - Check key `ActiveCondition`: skip if `EVTC_GoreEnabled` and `!bShouldShowGore`, or if `EVTC_GoreDisabled` and `bShouldShowGore`.
     - Apply action via `Actor.SetHidden(bNewHidden)`:
       - `EVTA_Hide` (0): `SetHidden(!bGoingBackwards)` (hides forward, shows backward).
       - `EVTA_Show` (1): `SetHidden(bGoingBackwards)` (shows forward, hides backward).
       - `EVTA_Toggle` (2): `SetHidden(!Actor.bHidden)`.
     - If `!SeqAct_Interp.bClientSideOnly` and `key.ActiveCondition == EVTC_Always`, mark `Actor.bNetDirty = true` and refresh net relevancy.
  5. Store `TrackInst.LastUpdatePosition = NewPos`.

#### 5.2 `InterpTrackToggle`

- **Enum (from `Engine.upk`):** `ETrackToggleAction`: `ETTA_Off = 0`, `ETTA_On = 1`, `ETTA_Toggle = 2`, `ETTA_Trigger = 3`.
- **`InitTrackInst`:** if `!bFireEventsWhenJumpingForwards`, initializes `TrackInst.LastUpdatePosition = SeqAct_Interp.Position`.
- **`SaveActorState` / `RestoreActorState`:** saves and restores active state on `Emitter` (`bCurrentlyActive`), `LensFlareSource` (`LensFlareComp.bIsActive`), and `Light` (`LightComponent.bEnabled`).
- **`UpdateTrack(NewPos, TrackInst, bJump)`:**
  1. Resolve the group actor; return if `None`.
  2. `Emitter` special case: when the actor is an `Engine.Emitter` and `bActivateSystemEachUpdate` is true, on non-jump forward advances (`NewPos > LastUpdatePosition`), activates or deactivates the particle system according to the last key in `ToggleTrack` (pure rendering presentation).
  3. General case:
     - `bGoingBackwards = (bIsPlaying && bReversePlayback) || (bJump && !bIsPlaying && NewPos < LastUpdatePosition)`.
     - On jump (`bJump` true), suppresses firing unless `bFireEventsWhenJumpingForwards && !bGoingBackwards` (forward jumps only).
     - Window nudges: backward at `NewPos == 0.0` nudges `low = NewPos - 0.0001`; forward at `NewPos == InterpLength` nudges `high = NewPos + 0.0001`. If `high < low`, resets `low = 0.0`.
     - Direction flag: `bFireEventsWhenBackwards` (backward) or `bFireEventsWhenForwards` (forward).
     - Scans `ToggleTrack` keys in index order; key matches when `low < key.Time && key.Time <= high` (backward) or `low <= key.Time && key.Time < high` (forward, half-open).
     - For `ETTA_Trigger` (3) on an `Emitter`, triggers the particle system immediately during the scan; otherwise records the last matching non-Trigger key index (highest index forward, lowest index backward via scan order).
     - Dispatches the selected key by actor class:
       - `Engine.Emitter`: sets particle active state and `bCurrentlyActive`, marks `bNetDirty` (presentation except `bCurrentlyActive`).
       - `Engine.LensFlareSource`: toggles `LensFlareComp` (pure rendering presentation).
       - `Engine.Light`: calls `LightComponent.SetEnabled` (pure rendering presentation).
       - **Any other `Actor` (gameplay-state):** looks up a script/native function named `OnInterpToggle` with 1 parameter on the actor and invokes it with `bActive = (Action == ETTA_On || Action == ETTA_Trigger)`, inverted when `bGoingBackwards` (note `ETTA_Toggle` passes `false` forward / `true` backward in this generic-actor branch).
  4. Store `TrackInst.LastUpdatePosition = NewPos`.

#### 5.3 `InterpTrackFloatProp`, `InterpTrackVectorProp`, and `InterpTrackColorProp`

All three inherit from `InterpTrackInstProperty` for reflective property access:

- **`InitTrackInst`:** resolves `PropertyName` on the group actor (or on its owned components via the engine's property-reference lookup `GetFloatPropertyRef` / `GetVectorPropertyRef` / `GetColorPropertyRef`), caches the target property location and `PropertyOuterObjectInst`, and binds `PropertyUpdateCallback` if the owning object's class registers an update setter for that property.
- **`SaveActorState` / `RestoreActorState`:** snapshots the current property value into `ResetFloat` / `ResetVector` / `ResetColor` and restores it when the track is deactivated or rewound.
- **`TermTrackInst`:** clears `PropertyUpdateCallback` and `PropertyOuterObjectInst`.
- **`UpdateTrack(NewPos, TrackInst, bJump)`:**
  - `InterpTrackFloatProp`: evaluates `FloatTrack` (`InterpCurveFloat`) at `NewPos` (defaulting to the property's current float value if the curve is empty), writes the float, and runs `PropertyUpdateCallback` if bound; otherwise marks owned components for transform/render update (except `DirectionalLight`).
  - `InterpTrackVectorProp`: evaluates `VectorTrack` (`InterpCurveVector`) at `NewPos` (defaulting to the current vector), writes the vector, and runs `PropertyUpdateCallback` or component update.
  - `InterpTrackColorProp`: reads the current `Color` (`B, G, R, A` bytes), converts `R, G, B` bytes to linear float via the engine's byte-to-linear LUT as the curve default, evaluates `VectorTrack` at `NewPos`, converts each `(X=R, Y=G, Z=B)` channel back to sRGB byte via `clamp(trunc(pow(max(c, 0), 1.0 / 2.2) * 255.0), 0, 255)` (the binary uses `(double)(1.0f / 2.2f)` and `255.0f`) with `A = 255`, writes the `Color` property, and runs `PropertyUpdateCallback` or component update.
- **Note for `H-WORLD-TICK2`:** Because `PropertyName` can target either gameplay properties (such as `DrawScale` or actor variables) or visual component properties (such as light brightness/color), evaluate and write the property reflectively whenever the property exists on the actor/component, rather than skipping these three classes wholesale.

#### 5.4 `InterpTrackFloatMaterialParam` and `InterpTrackVectorMaterialParam`

- **`InitTrackInst`:** gathers target material references from `Materials` / `Material`, creates runtime `MaterialInstanceConstant` wrappers in `MICInfos`, and assigns them onto the actor's primitive/decal components.
- **`UpdateTrack`:** evaluates `FloatTrack` or `VectorTrack` (converting the vector to a `LinearColor` with `A = 1.0`) and calls `SetScalarParameterValue` or `SetVectorParameterValue` on each entry in `MICInfos`.
- **Headless classification:** Pure shader/rendering presentation (`LayerAbsent` / no-op). Mutates no gameplay state.

#### 5.5 `InterpTrackAkEvent`

- **`InitTrackInst`:** sets `LastUpdatePosition = SeqAct_Interp.Position`.
- **`UpdateTrack(NewPos, TrackInst, bJump)`:**
  - If `bJump` is true: **only updates `LastUpdatePosition = NewPos` and returns without firing any sound.**
  - Otherwise scans `AkEvents` in `[LastUpdatePosition, NewPos)` (forward, nudging `InterpLength` by `+0.0001`) or `(NewPos, LastUpdatePosition]` (reverse, nudging `0.0` by `-0.0001`), honoring a boundary skip flag at the track end, and posts each `AkEvent` to the Wwise audio device on the group actor.
- **Headless classification:** Pure audio presentation (`LayerAbsent` / no-op). Mutates no gameplay state.

#### 5.6 `InterpTrackAnimControl`

- **`InitTrackInst`:** sets `LastUpdatePosition = SeqAct_Interp.Position`.
- **`UpdateTrack(NewPos, TrackInst, bJump)`:**
  - Skips work if `!bJump && bLastAnimFinished`.
  - Evaluates slot weight from `FloatTrack`, locates the active `AnimSeqs` key for `NewPos` (handling looping, reverse playback, `bSkipAnimNotifiers`, and `bEnableRootMotion`), and invokes the actor's `SetAnimPosition` event via `ProcessEvent` with `(SlotName, ChannelIndex, InAnimSeqName, InPosition, bFireNotifies, bLooping, bEnableRootMotion)`.
  - When a non-looping final animation finishes, sets `bLastAnimFinished = true` and notifies the actor's anim-finished virtual hook.
- **`InterpGroup.UpdateGroup` post-step:** evaluates `AnimControl` `FloatTrack` weights and pushes them to the actor's animation slots.
- **`TermTrackInst`:** if `bEnableRootMotion` is set, restores `SkeletalMeshComponent` root-motion and rotation modes on `Pawn` or `SkeletalMeshActor`.
- **Headless classification:** Skeletal animation blending and `AnimNodeSlot` playback are animation presentation (`LayerAbsent`). However, because `UpdateTrack` dispatches `SetAnimPosition` (and anim notifies when `!bSkipAnimNotifiers`) and `TermTrackInst` restores root-motion flags when `bEnableRootMotion` is set, `H-WORLD-TICK2` should check whether Sanctuary's `AtLoad` bound actors override `SetAnimPosition` in script or set `bEnableRootMotion`; for standard ambient `SkeletalMeshActor` / `InterpActor` tracks with no script override, treating `InterpTrackAnimControl` as `LayerAbsent` (animation presentation) is safe.

#### 5.7 `InterpGroupDirector` and `InterpTrackDirector`

- **`InterpGroupDirector.UpdateGroup`:** delegates directly to `InterpGroup.UpdateGroup`.
- **Player binding (`SeqAct_Interp.InitInterp` and `AddPlayerToDirectorTracks`):**
  - When `AttachedGroupName == None`, creates an `InterpGroupInstDirector` for every local `PlayerController`; when `AttachedGroupName` is set, matches controllers/pawns for that group.
  - Late-joining players are bound through `AddPlayerToDirectorTracks`.
- **`InterpTrackInstDirector.InitTrackInst`:** if the group actor is a `PlayerController` with a `PlayerCamera` and the director track is enabled with non-empty `CutTrack`, saves `OldRenderingOverrides` from the camera and applies `SeqAct_Interp`'s rendering overrides (rendering presentation).
- **`InterpTrackDirector.UpdateTrack(NewPos, TrackInst, bJump)`:**
  - Runs for a `PlayerController` when authoritative, `bClientSideOnly`, or `bSimulateCameraCutsOnClients`.
  - Resolves `CutGroupName = GetCutTrackNameAtTime(NewPos)`: if `CutTrack` is non-empty and `NewPos > CutTrack[0].Time`, selects the latest `CutTrack` entry with `Time <= NewPos`; otherwise returns the director group's own name.
  - If the resolved cut targets another group's actor (not the `PlayerController` itself): saves `OldViewTarget`, sets director camera-cut flags on the `PlayerController`, invokes script event `NotifyDirectorControl(true, SeqAct_Interp)`, and calls `SetViewTarget(TargetActor, TransitionTime)`.
  - If the cut returns to the `PlayerController` or ends while `OldViewTarget != None`: restores `OldViewTarget`, invokes `NotifyDirectorControl(false, SeqAct_Interp)`, and clears the director flags and `OldViewTarget`.
- **`InterpTrackInstDirector.TermTrackInst`:** restores `OldViewTarget`, invokes `NotifyDirectorControl(false, SeqAct_Interp)`, clears director flags, and restores `OldRenderingOverrides`.
- **Headless classification:** Mixed. Camera rendering overrides are rendering presentation (`LayerAbsent`), while `SetViewTarget` and `NotifyDirectorControl` mutate `PlayerController` state and run UnrealScript. On Sanctuary `AtLoad` before any `PlayerController` exists, no `InterpGroupInstDirector` is bound so the track does nothing until a player joins.

#### 5.8 `bUseQuatInterpolation` on `InterpTrackMove` (and runtime pose resolution)

Also resolves the open question in `NATIVE_KISMET_MATINEE.md` regarding `InterpTrackMove`'s empty runtime `UpdateTrack`: during gameplay, `InterpTrackMove` does not apply transforms in `UpdateTrack` (editor `PreviewUpdateTrack` is preview-only). Instead, `Actor.physInterpolating` (and `SeqAct_Interp.SetPosition`) queries `InterpTrackMove.GetLocationAtTime` and moves the actor through `MoveActor`.

When `InterpTrackMove.GetKeyTransformAtTime` evaluates rotation with `bUseQuatInterpolation == true`:

1. **Sub-track override:** if `SubTracks` is non-empty, `bUseQuatInterpolation` is ignored and sub-tracks supply rotation normally.
2. **Position:** `PosTrack` is still evaluated normally (unchanged by `bUseQuatInterpolation`).
3. **Key selection on `EulerTrack.Points` (ignoring `InterpMode` and tangents):**
   - `0` points: returns identity rotation `(0, 0, 0)`.
   - `1` point, or `t <= Points[0].InVal`: evaluates key `0` (resolving `LookupTrack` if bound).
   - `t >= Points[N - 1].InVal`: evaluates key `N - 1`.
   - Otherwise finds the first index `i` with `t < Points[i].InVal` and interpolates between keys `i - 1` and `i` with linear fraction `alpha = clamp((t - Points[i - 1].InVal) / (Points[i].InVal - Points[i - 1].InVal), 0.0, 1.0)`.
4. **Quaternion slerp:**
   - Converts each endpoint's Euler degrees `(X = Roll, Y = Pitch, Z = Yaw)` to rotator units via `trunc_toward_zero(deg * 65536.0 / 360.0)`, builds its rotation matrix, and converts to unit quaternions `Q0` and `Q1`.
   - Computes `dot = Q0 . Q1` and `raw_cos = |dot|`.
   - If `raw_cos >= 0.9999`, uses linear blend `(1.0 - alpha) * Q0 + sign * alpha * Q1` (where `sign = -1.0` if `dot < 0.0`, else `+1.0`).
   - Otherwise computes exact shortest-arc slerp:
     - `omega = acos(clamp(raw_cos, -1.0, 1.0))`
     - `scale0 = sin((1.0 - alpha) * omega) / sin(omega)`
     - `scale1 = sin(alpha * omega) / sin(omega)` (negated when `dot < 0.0`)
     - `Q = scale0 * Q0 + scale1 * Q1`.
   - Converts `Q` back to a rotation matrix and extracts `Rotator` (so multi-turn winding beyond 360 degrees is discarded by the quaternion round-trip).

---

## 6. Open items and live bl-sdk verification checks

No live real-game `bl-sdk` session was granted for this lane, so every binary-derived rule above stays **`UNVERIFIED` in the running game**. The following live checks would promote them to verified:

1. **`Controller.InitNavigationHandle`:** Spawn or inspect a `WillowPlayerController` and a `WillowMind` on Sanctuary; confirm `NavigationHandle` is owned by the controller, `WillowMind.WillowNav == WillowMind.NavigationHandle`, and calling `InitNavigationHandle()` with `NavigationHandleClass = None` preserves an existing handle.
2. **`PHYS_Rotating`:** Spawn a non-encroacher `PHYS_Rotating` actor with a known `RotationRate` and confirm unmasked `Rotation` accumulation, zero collision blocking on pure rotation, and `AngularVelocity` updates; test a multiple-of-65536 `RotationRate` to confirm the low-16-bit OR gate skips rotation.
3. **`Actor.Base` tick guard:** Observe a placed Sanctuary actor with a non-`None` `Base` and active physics while `WorldInfo.bStatusMenuOnly` toggles false vs true, confirming `bStatusMenuOnly` (not `Base`) gates `performPhysics`.
4. **`WillowAIPawn` walking physics:** Inspect placed Sanctuary `WillowAIPawn` actors on tick 1 to verify which have `Controller == None` vs a `WillowMind` with an anchored `WillowNavigationHandle`, and confirm fallback to `PHYS_Walking` when the navmesh anchor is cleared.
5. **Sanctuary `AtLoad` Matinee tracks:** Inspect live `SeqAct_Interp` instances active at Sanctuary load to confirm `Visibility` `bHidden` flips, `Toggle` `OnInterpToggle` calls, `FloatProp`/`VectorProp`/`ColorProp` property writes, and `bUseQuatInterpolation` shortest-arc rotation.
