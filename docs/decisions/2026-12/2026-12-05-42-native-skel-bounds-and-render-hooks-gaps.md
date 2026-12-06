## 2026-12-05: Close listed behavioural NotRead gaps in skeletal_bounds and render_hooks

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-SKEL-BOUNDS-AND-RENDER-HOOKS-GAPS`, branch
`docs/native-skel-bounds-and-render-hooks-gaps`); no runtime code is edited here, and a separate clean-room lane
implements these contracts from
[NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md](../../verification/NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md). Every
rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room behavioural contracts for a follow-up implementation lane to close the listed behavioural `NotRead`
stops in `crates/ow-world/src/world/skeletal_bounds.rs` (8 of 9 listed sites resolved or reclassified; Hub port guard
`TEMPLATE` kept until `new` applies templates) and `crates/ow-world/src/world/render_hooks.rs` (4 of 11 listed sites
resolved or reclassified; 7 VM loader/setup guards kept unchanged; runtime refusals remain on `main` awaiting
implementation):

1. **`Engine.SkeletalMeshComponent` bounds update and local-to-world transform (`skeletal_bounds.rs`):**
   - **`SLEEPING` (line 117):** the unread test checks whether the world has begun play (`WorldInfo.bBegunPlay`), not
     an owner physics property; when true alongside `Owner.Physics == PHYS_RigidBody` and `FramesPhysicsAsleep > 5`,
     native returns early keeping previous `Bounds`, reclassifying to `LayerAbsent(BOUNDS_LAYER)`.
   - **`SKIP_POSE` (line 122):** native returns early keeping previous `Bounds`, reclassifying to
     `LayerAbsent(BOUNDS_LAYER)`.
   - **`DETAIL_MODE` (line 126):** compares `DetailMode` against the engine's global detail-mode setting (default PC
     `DM_High` = 2 harness constant, logged UNVERIFIED), forcing visibility false (Source a) when above the engine
     detail mode.
   - **`HIDDEN_NO_MESH` (line 138):** confirmed native dereferences `SkeletalMesh` unchecked on Source a, yielding
     `VmError::Script`.
   - **`PARENT_ROOT` (line 156):** confirmed Source b adds `ParentAnimComponent.RootBoneTranslation` (not the
     component's own `RootBoneTranslation`), transforms by the component's `LocalToWorld`, and scales extent by the
     component's `BoundsScale`.
   - **`WORLD_TRANSFORM` (lines 154 and 264):** exact local-to-world (`Owner` `LocalToWorld` with `PrePivot`,
     `AbsoluteTranslation`/`AbsoluteRotation`/`AbsoluteScale`, `M_comp * M_parent` with `bRemoveRootBoneScale`, and
     `SkeletalMesh.Origin`/`RotOrigin` when `bForceRawOffset` is zero) and bounding-box transform formula.
   - **`PER_BONE` (line 267):** exact per-bone KDOP AABB transform and union read, reclassifying to
     `LayerAbsent("a skeletal mesh's per-poly bone KDOPs")`.
   - **`TEMPLATE` (line 177):** native Source e is base `Engine.PrimitiveComponent` bounds update (origin 0, extent
     262144); keep the Hub port guard unchanged until `new` applies component templates.
2. **Body-composition render hooks and `Engine.Pawn.IsPlayerPawn` (`render_hooks.rs`):**
   - **`PAWN_TEST` / `PAWN_UNLISTED` (lines 249 and 304):** complete 21-class `Engine.Pawn` census — only 2 native
     bodies exist (`WillowPlayerPawn` always `true`; all other 20 `Pawn` subclasses return `true` iff `Controller` is
     non-null and `Controller.bIsPlayer` is true; non-`Pawn` `Actor` returns `false`).
   - **`CAMERA_TEST` (line 327):** complete 7-class `Engine.PlayerController` census — only 2 native bodies exist
     (`WillowPlayerController` and `WillowPendingLevelPlayerController`: `true` iff both `bBehindView` and
     `bViewingThirdPersonMenu` are false; all other 5 subclasses: `true` iff `Player` is non-null and an
     `Engine.LocalPlayer`, and either `PlayerCamera` is null or `PlayerCamera.CameraStyle` matches `'FirstPerson'`
     case-insensitively).
   - **`STATIC_LIGHTMAP` (line 392):** reclassify undecoded native `StaticMeshComponent.LODData` lightmap check to
     `LayerAbsent("a static mesh component's LOD lightmap data")`.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check`, `python -I -S tools/leak_gate.py`, and `git diff --check`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
