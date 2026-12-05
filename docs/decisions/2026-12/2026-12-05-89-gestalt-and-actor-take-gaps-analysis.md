## 2026-12-05: Clean-room analysis of remaining NotRead stops in ow-inventory gestalt and ow-world actor_take

AI-assisted (Antigravity). Lane `ANALYST-GESTALT-AND-ACTOR-TAKE-GAPS` (docs only, clean room, `docs/LANE_BRIEF.md`).

## Context

`crates/ow-inventory/src/gestalt.rs` (8 `NotRead` paths) and `crates/ow-world/src/world/actor_take.rs` (6 `NotRead`
paths: 5 direct calls plus 1 `reattach_check` delegation) together hold 14 remaining `NotRead` stops from earlier
partial bindings (`docs/verification/NATIVE_BUILD_COMPOSITE_MESH.md`, decision `2026-11-19-200`;
`docs/verification/NATIVE_INIT_GESTALT_MESH_DATA.md`, decision `2026-11-19-204`;
`docs/verification/NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md`, decision `2026-11-26-43`). This decision records the
clean-room binary and package analysis that closes all 14 `NotRead` stops so follow-up implementer lanes can replace
every remaining `NotRead` in both files with either the exact native rule or a clearly scoped `NotPorted` boundary.

## Decision

Record the complete behavior specifications and host-boundary reclassifications in
`docs/verification/NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md` (with cross-pointers in
`docs/verification/NATIVE_BUILD_COMPOSITE_MESH.md`, `docs/verification/NATIVE_INIT_GESTALT_MESH_DATA.md`,
`docs/verification/NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md`, `docs/verification/NATIVE_INDEX.md`, and
`docs/verification/GATES.md`):

1. **`crates/ow-inventory/src/gestalt.rs` (8 of 8 `NotRead` paths closed):**
   - Binary inspection confirms `WillowWeapon.BuildCompositeMesh` performs zero lazy `LoadObject` calls and
     `SkeletalMeshComponent.InitGestaltMeshDataFromOther` is an exact no-op on self-copy (`this == ComponentToCopyFrom`,
     because its dynamic-array copy helpers guard against self-assignment and scalar fields overwrite with identical
     values).
   - All 8 `NotRead` paths (`NOT_LOADED` for `WeaponTypeDefinition`, `GestaltMesh`, and walked weapon parts; `STAND_IN`
     for slotless stand-in definitions; `COMPONENT_NOT_LOADED`; `RECEIVER_NOT_LOADED`; `ARGUMENT_NOT_LOADED`; and
     `NOT_DECODED` delegated to `gestalt_data::held_whole`) are strictly host residency / stand-in / decode boundaries
     and reclassify from `NotRead` to `NotPorted`.
2. **`crates/ow-world/src/world/actor_take.rs` (6 of 6 `NotRead` paths closed):**
   - **`Actor.ComponentList` (`COMPONENTS_CHANGED`):** Native `Engine.Actor.ComponentList` walks `this.Components`
     using a live 0-based index re-checked against live `Components.len()` before each iteration. Refusing loop-body
     mutation under `ow-vm`'s current pre-collected `IteratorResult` API reclassifies from `NotRead` to `NotPorted`
     until stateful step-iterators exist.
   - **`Controller.IsUsingVehicle` (`NOT_LOADED`, `PAWN_ANSWER`, `VEHICLE_ANSWER`):** Exhaustive inspection of all 21
     `Pawn` subclasses across all 9 script packages (all 19 native dispatch tables plus script-only
     `WillowVehicle_Turret`) proves `Engine.Pawn.GetAVehicle()` returns `this` (true) for all 10 `Engine.Vehicle`
     subclasses and null (false) for all 11 non-`Vehicle` `Pawn` subclasses, with zero exceptions. Both `PAWN_ANSWER`
     and `VEHICLE_ANSWER` close with a direct `Engine.Vehicle` inheritance check on `Pawn` and (when
     `bCheckDrivenVehicle` is true) on `Pawn.DrivenVehicle`. Unloaded/failed `Pawn` (`NOT_LOADED`) reclassifies to
     `NotPorted`.
   - **`Actor.SetOwner` (`REFRESH_CHANGED` and `reattach_check`):** `Engine.Actor.SetOwner` never pre-plans the
     owner-visibility refresh before `LostChild`/`GainedChild`; it iterates `this.AllComponents` live **after** both
     script events return, executing `BeginDeferredReattach()` inline (`bNeedsReattach = true` confirmed directly, no
     longer by fit; `Owner == None` enqueues onto the global deferred-reattach list without reading `Scene`;
     `bStatic`/`bTickIsDisabled` owner runs `UpdateComponentsInternal(false)`), then sets `bNetDirty = true`. Apply the
     post-event refresh plan directly (closing `REFRESH_CHANGED`) and reclassify unported `BeginDeferredReattach`
     owner-update / global-queue cases to `NotPorted`.

## Verification status

- **UNVERIFIED in the running game:** Every native behavior rule above is derived from local package and binary
  inspection; no bl-sdk live session was run.
- **Clean-room and docs-only:** No production code was edited; raw analysis output remains under ignored
  `local/analysis/gestalt_take_gaps/`.
