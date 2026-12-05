## 2026-12-05: Native rules for remaining `Actor.SetPhysics`, `FindBase`, and `SetBase` gaps

AI-assisted (Antigravity). Analyst lane `ANALYST-SET-PHYSICS-GAPS` (docs only, clean room, supplying behavioural
contracts for a follow-up implementation lane to close the remaining `NotRead` stops in
`crates/ow-world/src/world/set_physics.rs` and expand `SetBase` / `FindBase` coverage across all 410 `Engine.Actor`
subclasses; runtime refusals remain on `main` until implemented).

### Context

`crates/ow-world/src/world/set_physics.rs` currently handles only six native `Actor` classes in `layers()` and stops
with `NotRead` on `WillowAIPawn`'s `PHYS_NavMeshWalking` and `PHYS_RigidBody` client paths (`NAV_MESH`, `RIGID_EVENT`),
on base clearing and base setting (`BASE_CLEAR`, `BASE_SETTER` — blocked because pawn `SetBase` overrides and native
callers were unread), on non-cylinder `CollisionComponent` extents (`BASE_EXTENT`), and on `CylinderComponent` floor
candidates (`BASE_CANDIDATE`).

### Decision

Record the own-words native behaviour and `ParityMode::Off` implementation contracts in
[NATIVE_SET_PHYSICS_GAPS.md](../../verification/NATIVE_SET_PHYSICS_GAPS.md):

1. **Full 410-class `Engine.Actor.SetPhysics` census (339 native + 71 script-only):** exactly 7 distinct native
   implementations exist across the nine cooked code packages — `Engine.Actor` (318 native), `Engine.Pawn` (7 native),
   `Engine.SVehicle` (8 native: forwards only `PHYS_RigidBody`, `PHYS_None`, `PHYS_Interpolating`, or `PHYS_Flying`
   when `bAllowPhysFlying` is true; ignores all other modes), `WillowGame.WillowPawn` (2 native: `WillowPawn`,
   `WillowPlayerPawn`), `WillowGame.WillowAIPawn` (1 native), `WillowGame.DeployableTurretActor` (1 native: forces
   `PHYS_Custom (14)` into `WillowAIPawn`), and `Engine.ApexDestructibleActor` / `WillowGame.WillowAICranePawn` (2
   native: exact no-op).
2. **`WillowAIPawn` `NAV_MESH` and `RIGID_EVENT`:** `PHYS_NavMeshWalking (12)` skips nav-mesh work cleanly when
   `MyWillowMind == None` or `WillowMind.WillowNav == None`; otherwise refreshes `Anchor`/`LastValidAnchor` when
   `Physics != 12` (no-op if `FixMode == PathFix_Failed (4)`, else nav-mesh geometry) and downgrades to
   `PHYS_Walking (1)` when `CachedPathParams.SearchExtent != (0, 0, 0)` and either the actor is based on a
   `PHYS_Interpolating` base, `ActiveSpecialNavMeshMove == GBXNAVSPECIALMOVE_ForceMoveToDestination (2)`, or `Anchor`
   is invalid. `PHYS_RigidBody (10)` with `bTearOff` false and `Role != ROLE_Authority` dispatches
   `WillowAIPawn.Stagger(None)` before the `bHardAttach` and same-mode gates.
3. **Full 410-class `Engine.Actor.SetBase` census (`BASE_CLEAR` and `BASE_SETTER`):** `Engine.Actor.SetPhysics` clears
   `Base` via `SetBase(None, (0, 0, 1), true, None, None)` and `Engine.Actor.FindBase` calls `SetBase(outActor,
   outNormal, true, None, None)` when `outActor != Base`. Across all 410 `Actor` classes, `SetBase` has only 3 distinct
   behaviours: `Engine.Actor` (319 native classes including 5 identical forwarding overrides), `Engine.Pawn` (17 native
   classes: writes `Pawn.Floor = NewFloor` before `Engine.Actor.SetBase`), and `WillowGame.WillowAIPawn` (3 native
   classes: restores prior non-zero `Pawn.Floor` after `Engine.Pawn.SetBase` when `AIClass` is non-`None` with
   `AIClass.bIsCrawler` true).
4. **Full 410-class `FindBase` / `FindFloor` census and `BASE_EXTENT`:** `Engine.Actor`'s cylinder-extent lookup falls
   back to `Engine.Actor.GetBoundingCylinder` when `CollisionComponent` is `None` or not a `CylinderComponent` (using
   `Location` alone when `CollisionComponent == None`). `NavigationPoint`, `TargetPoint`, and `DynamicPylon` `FindBase`
   are exact no-ops once `WorldInfo.bBegunPlay == true`. `WillowGame.WillowVehicle.FindFloor` falls back to
   `Engine.Actor.FindFloor` when `Mesh` has no active rigid-body physics asset instance.
5. **`Engine.CylinderComponent` swept-box line test and boundaries:** exact swept-box-vs-cylinder equations and
   IEEE-754 behaviour are documented; non-cylinder mesh/level geometry, nav-mesh geometry, and rigid-body component
   physics remain `LayerAbsent` / `NotRead`. No Hub rulings are required, and `ParityMode::Reference` is unchanged.

### Verification status

- **UNVERIFIED in the running game:** all rules come from read-only Ghidra analysis of `Borderlands2.exe` under
  `tools/ue_lock.ps1` and full 410-class cooked UPK inspection across all nine code packages.
- Docs-only lane: no runtime code edited and no Rust or C++ test suites run; verified with
  `python tools/decisions_index.py --check`, `python -I -S tools/leak_gate.py`, and `git diff --check`.
