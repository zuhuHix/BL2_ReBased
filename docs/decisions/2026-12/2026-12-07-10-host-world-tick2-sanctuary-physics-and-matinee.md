## 2026-12-07: Sanctuary bring-up navigation handles, tick-1 physics, and AtLoad Matinee tracks (H-WORLD-TICK2)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

`docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` (decision `2026-12-07-09`) recorded the five engine
behaviors blocking Sanctuary bring-up and tick 1 in `ow-host --play` (`ParityMode::Off`) after `H-WORLD-TICK1`
(decision `2026-12-07-03`):

1. `Controller.InitNavigationHandle()` and `WillowMind.InitNavigationHandle()` during `PostBeginPlay`.
2. `Actor.performPhysics` / `Actor.physicsRotation` for `PHYS_Rotating` (2 placed `InterpActor`s on Sanctuary).
3. `Actor.TickAuthoritative` physics gate correction (replacing the erroneous `Actor.Base` `NotRead` stop at
   `crates/ow-world/src/world.rs:530-536` with the actual `WorldInfo == None || !WorldInfo.bStatusMenuOnly` gate and
   optional `Pawn.bNeedsBaseTickedFirst` pre-tick ordering).
4. `Pawn.physWalking` and `GearboxPawn.physNavMeshWalking` tick-1 fast paths and fallbacks for placed `WillowAIPawn`
   actors (9 `PHYS_Walking`, 2 `PHYS_NavMeshWalking`).
5. Sanctuary's `AtLoad` Matinee track/group classes (`InterpTrackVisibility`, `InterpTrackToggle`,
   `InterpTrackFloatProp`, `InterpTrackVectorProp`, `InterpTrackColorProp`, `InterpTrackFloatMaterialParam`,
   `InterpTrackVectorMaterialParam`, `InterpTrackAkEvent`, `InterpTrackAnimControl`, `InterpGroupDirector` /
   `InterpTrackDirector`) and `InterpTrackMove.bUseQuatInterpolation` shortest-arc slerp.

This lane implements all five areas clean-room from `docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` alone
(no binary inspection, no REA, no `src/` C++ reads). No dependency was added, no `Cargo.toml` / `Cargo.lock` /
`THIRD_PARTY.md` file was edited, no bounds check was loosened, and no heavy installed run (`--slice-gate`, `--walk`,
`--play`) or real-game `bl-sdk` session was performed. **Every game rule implemented below stays `UNVERIFIED` in the
running game.**

### Decision

1. **`Controller.InitNavigationHandle` and `WillowMind.InitNavigationHandle`
   (`crates/ow-world/src/world/init_nav_handle.rs`, `crates/ow-world/src/world.rs`):**
   - Registered in `ParityMode::Off` inside `ow_world::world::Pack::register` (keep-existing per package-qualified key
     for `Engine.Controller.InitNavigationHandle()` and `WillowGame.WillowMind.InitNavigationHandle()`), so both
     `ow-host` map bring-up and `ow-cli` receive them automatically.
   - Preflight validates receiver residency, `Engine.Controller` inheritance, scalar `NavigationHandleClass` /
     `NavigationHandle` (and `WillowNav` on `WillowGame.WillowMind` subclasses), and `is_skipped_or_inherited` before
     any write or allocation. An unloaded `NavigationHandleClass` package refuses write-free and load-free with
     `NotYet::not_ported` (zero lazy package loads).
   - Preserves an existing `NavigationHandle` when `NavigationHandleClass == None`; otherwise constructs a fresh object
     from its CDO with `Outer = self`, casts it to `Engine.NavigationHandle`, writes `self.NavigationHandle`, and on
     `WillowMind` also casts `self.NavigationHandle` to `WillowGame.WillowNavigationHandle` and writes `self.WillowNav`.
   - `ParityMode::Reference` binds neither key and direct calls refuse write-free with `NotYet::not_ported`.

2. **`Actor.TickAuthoritative` physics gate correction (`crates/ow-world/src/world.rs`):**
   - In `ParityMode::Off`, replaced the erroneous `Base.is_some()` `NotRead` stop with
     `WorldInfo == None || !WorldInfo.bStatusMenuOnly` (checking residency, scalar bool kind, and
     `is_skipped_or_inherited`), and added `Pawn.bNeedsBaseTickedFirst` pre-tick base ordering within the same
     `TickGroup` for unticked, non-static, tick-enabled bases.
   - `ParityMode::Reference` keeps the prior `Base.is_some()` `NotRead` stop unchanged.

3. **`PHYS_Rotating` (`crates/ow-world/src/world/physics.rs`, `crates/ow-world/src/world/set_physics.rs`):**
   - Implements `perform_physics_rotating` in `ParityMode::Off`: `Pawn` delegates `PHYS_Rotating` to
     `SetPhysics(PHYS_None)` via `set_physics::run_native`; non-`Pawn` actors gate on `!bDeleteMe`, non-zero low-16-bit
     bitwise OR of `RotationRate`, and `Physics` neither `PHYS_Interpolating` nor `PHYS_RigidBody`; advance `Rotation`
     by `trunc_i32((float)RotationRate * dt)` without 16-bit wrapping; apply the asymmetric `NewRot != (OldRot & 65535)`
     check; apply zero-delta `MoveActor` directly for non-encroachers (honoring `bStatic || !bMovable`, skipping
     `BaseSkelComponent != None` attached children, updating rigid `PHYS_Interpolating` / `bHardAttach && !bBlockActors`
     attached children, and refusing colliding encroachers write-free with `LayerAbsent` and non-rigid attached children
     write-free with `NotRead`); and unconditionally update `AngularVelocity`.
   - `ParityMode::Reference` refuses write-free with `NotYet::not_ported`.

4. **`Pawn.physWalking` and `GearboxPawn.physNavMeshWalking` (`crates/ow-world/src/world/physics.rs`):**
   - Implements `perform_physics_walking` in `ParityMode::Off`: `Mesh.RootMotionMode == RMM_Accel` early exit, crouch
     resize `NotRead` guard, controller-less zero-and-return fast path (`Controller == None &&
     !bRunPhysicsWithNoController`), horizontal velocity integration, `< 0.0001` per-axis zero-move skip, stationary
     `Base.bWorldGeometry` `FindFloor` skip, typed `LayerAbsent` refusals when 3D `MoveActor` sweeps or `FindFloor`
     traces are required, and post-physics updates (`bSimulateGravity`, `Controller.MoveTimer`, `AvgPhysicsTime`, and
     `physicsRotation` with `NotRead` for `WillowAIPawn` desired-rotation turning).
   - Implements `perform_physics_nav_mesh_walking` in `ParityMode::Off`: `bDeleteMe || bIsDead` guard,
     `GetNavigationHandle()` lookup, `NeedsRegularWalkingPhysics()` check (`Base.Physics == PHYS_Interpolating` or
     `ActiveSpecialNavMeshMove == 2`), `Anchor` (`NavMesh`, `PolyIdx`) check (refusing valid-looking anchors write-free
     with `LayerAbsent` for the absent `GBXNavMesh` polygon layer), and automatic fallback to `PHYS_Walking` with
     `Physics` / `WalkingPhysics` restoration to `PHYS_NavMeshWalking`.
   - `WillowAIPawn.setPhysics` `PHYS_NavMeshWalking` handling was already present in `set_physics.rs`
     (`resolve_nav_mesh_walking`); `set_physics::run_native` was factored out so `Pawn.startNewPhysics` can invoke it
     directly without duplicating preflight/commit logic.
   - `ParityMode::Reference` refuses write-free with `NotYet::not_ported`.

5. **Host physics dispatch and Sanctuary `AtLoad` Matinee tracks (`crates/ow-host/src/world.rs`,
   `crates/ow-host/src/world/matinee.rs`, `crates/ow-host/src/world/matinee/track.rs`):**
   - Added `run_physics_step_with_matinee` (wired by `install_physics_with_matinee`) dispatching `PHYS_Rotating`,
     `PHYS_Walking`, and `PHYS_NavMeshWalking` to `ow_world::world::physics` in `ParityMode::Off` while preserving
     `physics_rule` unchanged for `ParityMode::Reference`.
   - Implemented `InterpTrackMove.bUseQuatInterpolation` shortest-arc slerp (ignoring `InterpMode` and tangents,
     discarding multi-turn winding via quaternion round-trip).
   - Implemented gameplay-state tracks: `InterpTrackVisibility` (`bHidden` / `bNetDirty`, forward/reverse, gore
     condition), `InterpTrackToggle` (generic actor `OnInterpToggle(bool)` dispatch plus `Emitter` / `LensFlareSource` /
     `Light` presentation handling), `InterpTrackFloatProp`, `InterpTrackVectorProp`, and `InterpTrackColorProp`
     (reflective actor and owned-component property writes, linear-to-sRGB gamma 2.2 conversion with `A = 255`, and
     `RestoreActorState` when inactive), and `InterpGroupDirector` + `InterpTrackDirector` (`PlayerController` binding,
     0-player `AtLoad` no-op, `NotifyDirectorControl` + `SetViewTarget` + restoration on cut end / `Deactivated`).
   - Classified pure rendering/audio/ambient-animation presentation tracks (`InterpTrackFloatMaterialParam`,
     `InterpTrackVectorMaterialParam`, `InterpTrackAkEvent`, and `InterpTrackAnimControl` with
     `bEnableRootMotion == false`) as `LayerAbsent` headless no-ops recorded on `OpRuntime::presentation_tracks`, while
     refusing `InterpTrackAnimControl` with `bEnableRootMotion == true` as `LayerAbsent` and keeping unread track
     classes (such as `InterpTrackFaceFX`) strictly `NotYet::not_read`.

### Verification

- Automated checks run on this branch (synthetic fixtures only; no heavy installed run):
  - `cargo build --workspace --locked -j 8` (with `CARGO_PROFILE_DEV_DEBUG=0`, `JAVA_HOME\bin` on `PATH`): exited 0, 0
    warnings.
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: 5,389 passed / 0 failed / 60 ignored, 0 warnings (new
    synthetic tests in `ow-world::world::init_nav_handle::tests`, `ow-world::world::physics::tests`,
    `ow-world::world::tests`, `ow-host::world::matinee::track::tests`, and `ow-host::world::tests` covering all five
    areas plus `ParityMode::Reference` write-free invariance).
  - `python tests/crate_edges_test.py`: 20/20 OK.
  - `python -I -S tools/decisions_index.py --check --baseline origin/main --at HEAD`: only the literal `NNN`
    placeholder filename warning requested by the hub.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings.
- Real-game parity and installed host runs: not run (`UNVERIFIED` in the running game; heavy installed runs belong to
  Runner R).
