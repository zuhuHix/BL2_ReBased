## 2026-12-04: Link 5 loot-toss and pickup-spawn natives in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-L5-LOOT-TOSS-AND-PICKUP-NATIVES, branched from `origin/main`
(`0c70b77e09`). Clean room: implemented solely from the tracked verification note
`docs/verification/NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` (PR #854, decision `2026-12-04-32`, Hub rulings R1–R3);
this lane did not read `Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No real-game session was run. **Every
rule is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged.

- **Problem:** Link 5 (`loot_drop_on_kill`) left `WillowPawn.GetItemTossVelocity`,
  `WillowAIPawn.GetItemTossVelocity`, and `WillowAIPawn.GetClosestTossTarget` refusing with `NotRead` in
  `crates/ow-combat/src/death/toss.rs` (open question 3), and lacked Off bindings for the drop-to-pickup native
  surface (`WillowLeviathanService` item-spawned telemetry, `WillowInventory.GetUniqueID`, `RecentDropList.Add` /
  `Contains`, `SkeletalMeshComponent.GetSocketWorldLocationAndRotation`, `Actor.SpawnForMap` /
  `ISpawnActor.SpawnForMap`, `CylinderComponent.SetCylinderSize`, `Actor.DetachComponent`,
  `ActorComponent.DetachFromAny`, `SkeletalMeshComponent.DetachComponent`, `WillowWeapon.NotifyWeaponBoneControl`,
  `WillowWeapon.PreRemoveNotify`, `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor`,
  `WillowPickup.InitializeRBPhysics`, and `WillowPickup.DestroyPickupParticles`).
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **Closed open question 3 in `crates/ow-combat/src/death/toss.rs`:**
    1. `WillowGame.WillowPawn.GetItemTossVelocity(optional bool bFixed)`: computes forward vector `F` through
       `IWorldBody.GetWorldBodyRotation` (`Actor.Rotation` on `Actor` / `Pawn` / `WillowPawn` / `WillowAIPawn`;
       horizontal `Controller.Rotation.Yaw` or `RemoteViewYaw * 256` with `Pitch = 0` on `WillowPlayerPawn`),
       preflighting residency, class, rotation, velocity, and vector return layout strictly write-free and load-free
       before any draw on the shared `CrtStream::LootPool` stream.
    2. `WillowGame.WillowAIPawn.GetClosestTossTarget()`: selects the strictly closest non-`None` resident target in
       `ItemTossTargetActors` by squared 3D distance (ties keep the earlier index; returns `None` when empty or
       all-`None`).
    3. `WillowGame.WillowAIPawn.GetItemTossVelocity(optional bool bFixed)`: falls through to `WillowPawn` when
       `GetClosestTossTarget()` returns `None`; otherwise reads `ItemTossSpeed` (`UNVERIFIED` (fitted)) and
       `WorldInfo.WorldGravityZ` (falling back to `-500.0` when `WorldInfo == None`), returning `(0.0, 0.0, 0.0)`
       when `(double)t < 0.0001` and otherwise the ballistic launch velocity with zero RNG draws and no 400-speed cap.
  - **New module `crates/ow-combat/src/l5_pickup_spawn.rs` (`pub mod l5_pickup_spawn;` in `lib.rs`, wired into
    `crates/ow-combat/src/go_down.rs` so `ow_combat::hit::Pack` binds all 19 unique keys in Off, zero duplicate keys
    against existing packs):**
    1. **Hub ruling R1 (pure telemetry no-op):** `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers` and
       `RecordItemSpawnedEventForPlayer` validate argument kinds and object residency and perform zero writes, zero
       loads, and zero RNG draws.
    2. **`WillowInventory.GetUniqueID` (`Engine.WillowInventory`, `WillowWeapon`, `WillowItem`):** returns
       `DefinitionData.UniqueId` on `WillowWeapon` / `WillowItem`, `0` on exact base `Engine.WillowInventory`,
       typed `NotRead` on unknown subclasses, and `VmError::Script` on mistyped receivers or fields.
    3. **`RecentDropList.Add` / `Contains`:** 200-entry circular ring buffer (`RecentDrops[200]` + `NextIndex`);
       duplicate non-zero `Id` performs zero writes and leaves `NextIndex` unchanged; `Id == 0` writes `0` and
       advances `NextIndex`; `NextIndex` wraps `199 -> 0`; `Contains(0)` always returns `false`; out-of-range
       `NextIndex` refuses write-free with `VmError::Script`.
    4. **`SkeletalMeshComponent.GetSocketWorldLocationAndRotation`:** requires `GestaltData` via `scalar_prop`
       (returning `VmError::Script` if absent, matching `ow-inventory/src/gestalt.rs`), resolves
       `GestaltData.SocketMappings`, and queries `ow_world::world::skeletal::{find_socket, find_bone}`; returns
       `false` and zeroes `OutLocation` and optional `OutRotation` on missing `SkeletalMesh`, `None` socket name, or
       unknown socket/bone; refuses with typed `LayerAbsent` (bone-transform layer) without modifying outputs on a
       matching socket + bone.
    5. **`Actor.SpawnForMap` and `ISpawnActor.SpawnForMap`:** 7-arg stream delegating to `ow_world::actors::spawn`
       (inheriting §4.4's level choice from `Actor.Spawn`), supporting `bNoCollisionFail = true` and accepting
       `Value::None` for `bNoCollisionFail` (matching `ow_world::actors::arg_bool`).
    6. **`CylinderComponent.SetCylinderSize(NewRadius, NewHeight)`:** validates finite floats and
       `ow_world::world::component_setters::reattach_check`, then writes `CollisionRadius`, `CollisionHeight`, and
       `bNeedsReattach = true`.
    7. **`ActorComponent.DetachFromAny`, `Actor.DetachComponent`, `SkeletalMeshComponent.DetachComponent`:**
       unattached / zero-`Scene` detach removes matching component entries (`Actor.Components` all occurrences in
       order; `SkeletalMeshComponent.Attachments` first match) and clears `Owner`, `Scene`, and (for skeletal child)
       `ParentAnimComponent`; attached or non-zero-`Scene` refuses write-free with typed `LayerAbsent`.
    8. **`WillowWeapon.NotifyWeaponBoneControl`:** exact no-op on empty `WeaponPartBoneControllers`, typed `NotRead`
       on non-empty.
    9. **Hub ruling R2 (`HeadlessWeaponPresentationNoOp` / `enable_headless_weapon_presentation_no_op`):**
       `WillowWeapon.PreRemoveNotify` (always an exact no-op when `Mesh == None`) and
       `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor` refuse with typed `LayerAbsent` by default; for R2, the
       slice harness must explicitly enable the Off opt-in setting `HeadlessWeaponPresentationNoOp` (via
       `ow_combat::l5_pickup_spawn::enable_headless_weapon_presentation_no_op`), turning both into logged `UNVERIFIED`
       harness-input no-ops (refused in `Reference`).
    10. **Hub ruling R3 (`ow_inventory::pickup_take::AtRestBodyPose` / `enable_pickup_at_rest_rb_no_op`):**
        `WillowPickup.InitializeRBPhysics` returns cleanly when `bDeleteMe` is set, refuses with typed `LayerAbsent`
        by default, and acts as a logged `UNVERIFIED` physics-layer no-op when `#574`'s pickup-at-rest setting is
        enabled (refused in `Reference`).
    11. **`WillowPickup.DestroyPickupParticles`:** exact no-op when `PickupParticleComponent == None`; otherwise
        preflights `Actor.DetachComponent` and clears `PickupParticleComponent = None` after detach.
- **Tests (synthetic fixtures):**
  - `crates/ow-combat/src/death/toss.rs` (8 tests): covers §6 test oracles 1–2 (`WillowPawn`, `WillowPlayerPawn`
    with resident/None/unloaded `Controller`, `WillowAIPawn.GetClosestTossTarget`, ballistic launch with `WorldInfo`
    and `-500.0` fallback, `t < 0.0001` zero velocity, write-free/load-free/name-free/RNG-free refusal checks, and
    `Reference` invariance).
  - `crates/ow-combat/src/l5_pickup_spawn_tests.rs` (11 tests): covers §6 test oracles 3–11, `SpawnForMap` (including
    `Value::None` for `bNoCollisionFail`), `GestaltData.SocketMappings` (and missing-`GestaltData` refusal),
    `crate::hit::Pack` alone binding all 19 keys in Off (and none in Reference), strict write-free/load-free/log-free
    refusal checks, and `Reference` invariance.
- **Verified:** automated workspace build (0 warnings), workspace tests, `tests/crate_edges_test.py`, and
  `tools/leak_gate.py` (0 errors, 0 warnings); exact counts reported in the lane hand-back.
- **Not verified:** every rule remains UNVERIFIED in the running game; `forward_of` is `UNVERIFIED (precision: §2.1
  sine table not modelled)`; the rsqrt / reciprocal-length normalisation steps in `death/toss.rs` are `UNVERIFIED`;
  socket world-matrix evaluation, attached component scene detach, non-empty `WeaponPartBoneControllers`,
  rendering/material-overlay hooks (outside R2), and rigid-body physics setup (outside R3) remain `LayerAbsent` /
  `NotRead`.
- **Sensitive files:** none.
