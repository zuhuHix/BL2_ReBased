## 2026-12-04: Record L5 loot toss and pickup spawn analysis

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-L5-LOOT-TOSS-AND-PICKUP-SPAWN, analyst only. Docs only: no
code, no dependency, and no bounds check changed.

- **Why:** Slice link 5 (`loot_drop_on_kill`) was blocked behind two documentation gaps: (1) `NATIVE_LOOT_SPAWN.md`
  open question 3 left `WillowPawn.GetItemTossVelocity`'s rotation source and `WillowAIPawn.GetItemTossVelocity`'s
  `ItemTossSpeed` confirmation and short-flight-time fallback unresolved (refused in `crates/ow-combat/src/death/
  toss.rs`); and (2) the full `WillowPawn.DropLootOnDeath` -> `DropFrom` -> `CreatePickup` -> `WillowPickup` setup
  path reaches additional unread natives and presentation/telemetry hooks.
- **What:**
  - new clean-room behavior note `docs/verification/NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md`;
  - "Read since (2026-12-04)" pointer in `docs/verification/NATIVE_LOOT_SPAWN.md`;
  - concise entries in `docs/verification/NATIVE_INDEX.md` and a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local `research/script_disasm.py` traces of `WillowGame.upk` and `Engine.upk`,
  `tools/ghidra/class_layout.py` layouts, and headless read-only Ghidra 12.1.4 readings under `tools/ue_lock.ps1`
  (vtables and `IWorldBody` interface tables for `Actor`, `Pawn`, `WillowPawn`, `WillowAIPawn`, `WillowPlayerPawn`,
  `WillowInventory`, `WillowWeapon`, `WillowItem`, `DroppedPickup`, and `WillowPickup`, plus all newly read execs and
  callees). Raw output stays under ignored `local/analysis/l5loot/`.
- **Findings** (UNVERIFIED in game):
  - `WillowPawn.GetItemTossVelocity` reads orientation through `IWorldBody.GetWorldBodyRotation()`: `Actor`, `Pawn`,
    `WillowPawn`, and `WillowAIPawn` share `Actor`'s body returning `Actor.Rotation` (`Pitch` and `Yaw` form `F`);
    `WillowPlayerPawn` overrides it to return horizontal `(0, Yaw, 0)` where `Yaw` is `Controller.Rotation.Yaw` when
    `Controller` is non-None, else `RemoteViewYaw * 256`.
  - `WillowAIPawn.GetItemTossVelocity` uses `WillowAIPawn.GetClosestTossTarget()` (strictly closest non-None entry of
    `ItemTossTargetActors`, ties to earlier index), reads `ItemTossSpeed` (identified by layout fit, UNVERIFIED
    (fitted)), and returns the zero vector `(0.0, 0.0, 0.0)` when `flight_time < 0.0001` (compared in double precision).
  - Traced `DropLootOnDeath` -> `DropFrom` -> `CreatePickup` -> `WillowPickup` setup end to end, reading
    `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers` / `ForPlayer` (pure Leviathan telemetry),
    `WillowInventory.GetUniqueID` (`DefinitionData.UniqueId` on `WillowWeapon` / `WillowItem`), `RecentDropList.Add` /
    `Contains` (200-entry ring buffer), `Actor.SpawnForMap` (7-arg stream, `CreatePickup` passes `bNoCollisionFail =
    true`), `SkeletalMeshComponent.GetSocketWorldLocationAndRotation` (fast-path `false` + zero outputs on missing
    mesh/socket/bone), `CylinderComponent.SetCylinderSize`, `Actor.DetachComponent`, `ActorComponent.DetachFromAny`,
    `SkeletalMeshComponent.DetachComponent`, `WillowWeapon.PreRemoveNotify`, `WillowWeapon.NotifyWeaponBoneControl`
    (no-op on empty `WeaponPartBoneControllers`), `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor`,
    `WillowPickup.InitializeRBPhysics` (dispatches to `Actor`'s `InitRBPhys`), and
    `WillowPickup.DestroyPickupParticles`, plus script `InitializeDropLifespan` and `SetPickupability`.
- **Hub rulings (approved 2026-12-04, extending `2026-12-04-05`):** (Off only, `Reference` unchanged, UNVERIFIED):
  - **R1:** pure telemetry no-op for `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers` / `ForPlayer`;
  - **R2:** headless presentation no-ops (logged as harness inputs, `LayerAbsent` when off) for
    `WillowWeapon.PreRemoveNotify` and `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor`;
  - **R3:** allow `WillowPickup.InitializeRBPhysics` as a logged physics-layer no-op under `#574`'s existing
    pickup-at-rest headless setting (keeping `LayerAbsent` when off) for non-skeletal / no-`PhysicsAsset` `WillowItem`
    drops on L5.
- **Review r1 (#854):** Rebased onto `origin/main` (`ee2fe65c1`); removed stale placeholder clause (`MED-1`), updated
  `GATES.md` to "records approved Hub rulings R1-R3" (`MED-2`), changed `ItemTossSpeed` wording to "identified by layout
  fit, UNVERIFIED (fitted)" without memory-position claims (`MED-3`), trimmed internal telemetry and overlay buffer
  narration (`MED-4`), fixed a single strict finite-output Off rule for `ItemTossSpeed <= 0.0` / non-finite inputs with
  matching test oracle (`MED-5`), and applied all eight phrasing/range/pointer cleanups.
