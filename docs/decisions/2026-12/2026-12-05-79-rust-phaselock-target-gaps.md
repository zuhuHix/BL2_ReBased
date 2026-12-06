## 2026-12-05: Close all remaining NotRead stops in ow-combat phaselock_target (Off)

AI-assisted (Antigravity)

- **Date:** 2026-12-05
- **Lane:** `IMPL-PHASELOCK-TARGET-GAPS`
- **Status:** Adopted (`ParityMode::Off` only; **UNVERIFIED** in the running game)
- **Clean-room source:** `docs/verification/NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` section 2 (PR #950, decision `2026-12-05-78`). No decompiler/disassembler output or `local/analysis/` files were opened.

## Decision

Close all 10 remaining runtime `NotRead` stops in `crates/ow-combat/src/phaselock_target.rs` in `ParityMode::Off` while leaving `ParityMode::Reference` unchanged and leaving `crates/ow-world/src/world/actor_trace.rs` untouched (owned by a parallel lane):

1. **Full `ITargetable` family dispatch (`is_auto_aim_target`, `is_targetable`, `auto_aim_center`, `auto_aim_radius`, `los_aim_point`):**
   - **`WillowGame.WillowProjectile`** (and subclasses): `is_auto_aim_target` returns `bAutoAimTarget`; `is_targetable` returns `true`; `auto_aim_center` and `los_aim_point` return `Actor.Location`; `auto_aim_radius` returns `MyMeshClone.Bounds.SphereRadius` when `MyMeshClone != None`, else `0.0`.
   - **`WillowGame.WillowInteractiveObject`** (and subclasses): `is_auto_aim_target` and `is_targetable` return `true`; `auto_aim_center` and `los_aim_point` return `Actor.Location` when `InteractiveObjectDefinition == None` or `TargetableOffset == (0, 0, 0)`, rotate non-zero `TargetableOffset` by `Actor.Rotation`, and refuse `NotYet { NotPorted }` when a non-empty `TargetableSocket` requires skeletal bone evaluation on a non-null `ObjectMesh` with non-null `SkeletalMesh`; `auto_aim_radius` returns `NotYet { NotPorted }` (staged multi-component bounding-sphere merge).
   - **`Engine.Pawn` / `Vehicle` hierarchy:** `WillowVehicleBase` and `WillowWeaponPawn` override `is_targetable` to `Driver != None`; `WillowVehicle` overrides `is_targetable` to walk `Seats` (testing `Driver != None` on self-seat else recursing cycle-guarded on `SeatPawn`), overrides `los_aim_point` to check `VehicleDef.TargetableSocket` on `Mesh` (falling back to `Pawn` when socket is `None` or `Mesh.SkeletalMesh == None`, else `NotYet { NotPorted }`), and refuses `is_auto_aim_target` with `NotYet { NotPorted }` for unported vehicle visibility/accessibility flags.
   - Any object outside `Pawn`, `WillowProjectile`, and `WillowInteractiveObject` refuses with `NotYet { NotPorted }`.
2. **`IsAutoAimTarget` evaluation order and `DrivenVehicle` virtuals across all 9 `Vehicle` classes:**
   - Checks `bHidden` (on `WillowAIPawn`) and `bAutoAimTarget` (on all pawns) **before** reading `DrivenVehicle`, short-circuiting to `false` without reading `DrivenVehicle`.
   - When `DrivenVehicle` is non-null:
     - Non-AI pawns run Virtual A: `WillowWeaponPawn` checks `SeatIndexReceived`, `MyVehicle.VehicleDef.Seats[MySeatIndex].SeatDefinition.IsAttachedRiderSeat`; all other 8 vehicle classes return `false`.
     - `WillowAIPawn` runs Virtual B: `WillowVehicle` checks `Driver != None` and `VehicleDef.Seats[0].SeatDefinition.DisplayHealthBarForPassenger`; `WillowWeaponPawn` checks `Driver != None` and matches `MyVehicle.Seats[i].SeatPawn == vehicle` to read `VehicleDef.Seats[i].SeatDefinition.DisplayHealthBarForPassenger`; `Vehicle`, `SVehicle`, and `WillowVehicleBase` return `false`.
   - Unresident objects or engine-native stand-in class chains refuse with `NotYet { NotPorted }`.
3. **`WillowPawn` LOS aim point `"SnapZoom"` socket fallback:**
   - When both `Mesh` and `BodyClass` are non-null, checks `Mesh.SkeletalMesh`: if `None`, immediately falls back to `Actor.Location + (0, 0, BaseEyeHeight)` with zero refusal; if non-null (or undeclared on the mesh class), refuses with `NotYet { NotPorted }`.
4. **Host residency, skipped-decode, and safety boundaries (`is_alive_and_well`, `cloak_prop`, cloak parent cycle, `resident`):**
   - Non-`Pawn` receivers on `Pawn.IsAliveAndWell`, missing cloak fields on incomplete synthetic/stand-in schemas, cyclic `BodyClass.AnimationParentBody` chains, undefined class stubs in `require_non_standin_chain`, and unresident/slotless objects refuse with `NotYet { NotPorted }`.
   - Skipped-on-decode properties (`DefStore::is_skipped_or_inherited` in `scalar_prop` and `cloak_prop`, covering direct, nested-struct, and inherited CDO/archetype skips) refuse write-free with `NotYet { NotRead }` instead of silently falling back to default values.

## Verification

- **Verified:** Synthetic Rust unit tests across the workspace (`cargo build --workspace`, `cargo test --workspace`), crate-edge policy (`tests/crate_edges_test.py`), decision-index check (`tools/decisions_index.py`), and `tools/leak_gate.py`.
- **UNVERIFIED:** All rules above remain **UNVERIFIED** in the running Borderlands 2 game until confirmed via a `bl-sdk` session.
