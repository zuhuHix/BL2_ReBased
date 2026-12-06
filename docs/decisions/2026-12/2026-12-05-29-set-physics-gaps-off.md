## 2026-12-05: Close `Actor.SetPhysics`, `FindBase`, and `SetBase` native gaps in ParityMode::Off

AI-assisted (Antigravity).

**Merge dependency:** depends on docs PR `#900` (`docs/decisions/2026-12/2026-12-05-27-native-set-physics-gaps.md` and `docs/verification/NATIVE_SET_PHYSICS_GAPS.md`).

### Decision

Implement the remaining unread native gaps in `crates/ow-world/src/world/set_physics.rs` and `crates/ow-world/src/world/set_base.rs` in `ParityMode::Off` only, coded clean-room from `NATIVE_SET_PHYSICS_GAPS.md` (`2026-12-05-27`). `ParityMode::Reference` is unchanged. Every rule remains **UNVERIFIED** in the running game until confirmed via a live `bl-sdk` session.

### Summary of changes

- **`crates/ow-world/src/world/set_base.rs`:**
  - Extended `SetBase` across all 410 `Engine.Actor` subclasses into the three distinct native behaviours:
    - `Engine.Actor` and non-`Pawn` `Actor` subclasses: existing `Actor.SetBase` body.
    - `Engine.Pawn` and non-`WillowAIPawn` `Pawn` subclasses: writes `Pawn.Floor = NewFloor` before `Actor.SetBase` (including when `Actor.SetBase` early-returns).
    - `WillowGame.WillowAIPawn` (`WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor` and subclasses): saves prior `Pawn.Floor`, runs `Pawn`'s `SetBase`, and restores prior non-zero `Pawn.Floor` when `AIClass != None && AIClass.bIsCrawler`.
  - Exposed `preflight_native` and `run_native` for native `SetPhysics` (`BASE_CLEAR`) and `FindBase` (`BASE_SETTER`) callers without changing `preflight` / `run` signatures.
- **`crates/ow-world/src/world/set_physics.rs`:**
  - Replaced the 6-class `layers()` allowlist with full 410-class `Engine.Actor` dispatch: `ApexDestructibleActor` / `WillowAICranePawn` (exact no-op), `DeployableTurretActor` (forces `PHYS_Custom (14)` into `WillowAIPawn`), `WillowAIPawn`, `WillowPawn` / `WillowPlayerPawn`, `SVehicle` and subclasses (forwards only `PHYS_RigidBody`, `PHYS_None`, `PHYS_Interpolating`, or `bAllowPhysFlying && PHYS_Flying`; ignores all other modes), `Pawn` subclasses, and all remaining `Actor` subclasses.
  - Implemented `WillowAIPawn` `PHYS_NavMeshWalking (12)` (`MyWillowMind == None` / `WillowNav == None` skip; `old != 12 && FixMode != PathFix_Failed (4)` -> `LayerAbsent`; downgrade to `PHYS_Walking (1)` when `CachedPathParams.SearchExtent != (0, 0, 0)` and either `ActiveSpecialNavMeshMove == 2`, `Outer`/pawn `Base.Physics == 7`, or invalid `Anchor`) and `PHYS_RigidBody (10)` (`!bTearOff && Role != ROLE_Authority` -> dispatches `WillowAIPawn.Stagger(None)` before `bHardAttach` and same-mode exits).
  - Wired `BASE_CLEAR` (`SetBase(None, (0, 0, 1))`) and `FindBase` `BASE_SETTER` (`SetBase(outActor, outNormal)`) through `set_base::preflight_native` / `set_base::run_native`.
  - Added `NavigationPoint`, `TargetPoint`, and `DynamicPylon` `FindBase` exact no-op when `WorldInfo.bBegunPlay == true`.
  - Replaced `BASE_EXTENT` with `Actor.GetBoundingCylinder` fallback (`bounding_cylinder::answer`) when `CollisionComponent` is `None` or not a `CylinderComponent`.
  - Implemented `CylinderComponent.LineCheck` (`cylinder_line_check`) under `NoLevelBaseSearch` for non-`Volume` `CylinderComponent` candidates while retaining `BASE_CANDIDATE` (`NotRead`) for non-cylinder primitives and `Volume` owners.
  - Guarded semantic property reads in `set_physics.rs` and `set_base.rs` with `DefStore::is_skipped_or_inherited` (write-free `NotYet { NotRead }`), enforced scalar `array_dim == 1` in `set_base::field`, refused undefined class stubs in `resident` / `get_layout`, and switched partial-write marking to `Counters::read` + `after_counted_writes` (`vm.class_code_loads()`).

### Verification status

- **Cooked UPK cross-check:** all added/touched Unreal classes, properties, structs, functions, and enum names verified via `ow-package --exports` and `--names` against `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`, and `WillowGame.upk`.
- **Automated tests:** synthetic unit tests added across `crates/ow-world/src/world/set_physics_tests.rs`, `crates/ow-world/src/world/proxy_natives_tests.rs`, `crates/ow-world/src/world/tests.rs`, and `crates/ow-combat/src/default_physics_tests.rs`; `cargo build --workspace`, `cargo test --workspace`, `tests/crate_edges_test.py`, and `tools/leak_gate.py` run cleanly.
- **Runtime / real-game parity:** **UNVERIFIED** (no live `bl-sdk` session run for this branch).
