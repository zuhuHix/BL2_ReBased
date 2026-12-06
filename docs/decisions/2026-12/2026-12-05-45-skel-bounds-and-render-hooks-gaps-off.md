## 2026-12-05: Implement skeletal bounds and render hooks gaps in `ParityMode::Off`

AI-assisted (Antigravity). Clean-room Rust implementation (`IMPL-SKEL-BOUNDS-AND-RENDER-HOOKS-GAPS`) of the own-words
specification in `docs/verification/NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md` (PR `#915`, decision `2026-12-05-42`;
merge dependency on PR `#915` for the referenced verification record) resolving or reclassifying all behavioural
`NotRead` stops in `crates/ow-world/src/world/skeletal_bounds.rs` (8/9, keeping the Hub port guard `TEMPLATE`) and
`crates/ow-world/src/world/render_hooks.rs` (4/11, keeping the 7 VM loader/setup guards).

### Context

`crates/ow-world/src/world/skeletal_bounds.rs` stopped with `Missing::NotRead` on sleeping rigid bodies (`SLEEPING`),
skipped pose updates (`SKIP_POSE`), `DetailMode > 0` (`DETAIL_MODE`), Source a with `SkeletalMesh == None`
(`HIDDEN_NO_MESH`), Source b root offsets (`PARENT_ROOT`), general world transforms (`WORLD_TRANSFORM`), and per-poly
collision bones (`PER_BONE`). `crates/ow-world/src/world/render_hooks.rs` stopped with `Missing::NotRead` on `Pawn`
subclasses outside 5 whitelisted classes (`PAWN_TEST` / `PAWN_UNLISTED`), non-`WillowPlayerController` classes
(`CAMERA_TEST`), and `StaticMeshComponent` lightmaps (`STATIC_LIGHTMAP`).

### Decision

Implement all resolved and reclassified rules in `ParityMode::Off` only (`ParityMode::Reference` unchanged; zero
`native_shadows()`):

1. **`skeletal_bounds.rs` (8/9 sites closed/reclassified; `TEMPLATE` kept unchanged):**
   - **Step 1 (`SLEEPING`):** check `WorldInfo.bBegunPlay` via `Actors::world_info()`; continue when `false` (or no
     world), and refuse with `Missing::LayerAbsent(BOUNDS_LAYER)` when `true` (native keeps previous `Bounds`).
   - **Step 2 (`SKIP_POSE`):** reclassify to `Missing::LayerAbsent(BOUNDS_LAYER)`.
   - **Step 3 (`DETAIL_MODE`):** compare `DetailMode` against `ENGINE_DETAIL_MODE = 2` (`DM_High`, UNVERIFIED PC
     harness constant), forcing `visible = false` (Source a) only when `DetailMode > 2`.
   - **Source a (`HIDDEN_NO_MESH`):** refuse `SkeletalMesh == None` with `VmError::Script` (native dereferences
     `SkeletalMesh` unchecked).
   - **Source b (`PARENT_ROOT`):** read `ParentAnimComponent.RootBoneTranslation` (ignoring `this.RootBoneTranslation`),
     transform `ParentAnimComponent.SkeletalMesh.Bounds` by `this.LocalToWorld`, run step 6's per-bone check on `this`,
     and scale extent by `this.BoundsScale`.
   - **`WORLD_TRANSFORM`:** implement full local-to-world and box-bounds transform using deterministic
     `ow_core::num::{sin_f64, cos_f64, sqrt_f64}` (`Owner` `DrawScale`/`DrawScale3D`/`PrePivot`/`Rotation`/`Location`,
     `AbsoluteTranslation`/`AbsoluteScale`/`AbsoluteRotation`, `Scale`/`bRemoveRootBoneScale`/`Scale3D`/`Rotation`/
     `Translation`, and `SkeletalMesh.Origin`/`RotOrigin` gated on `bForceRawOffset == 0`); refuse socket/bone parent
     attachments (`Owner != receiver` with `Owner` set, or `bTransformFromAnimParent != 0` with `ParentAnimComponent`)
     with `Missing::LayerAbsent("a skeletal mesh component's bone transforms")`.
   - **Step 6 (`PER_BONE`):** reclassify to `Missing::LayerAbsent("a skeletal mesh's per-poly bone KDOPs")`.
   - **Source e (`TEMPLATE`):** kept unchanged as Hub guard until `new` applies component templates.
2. **`render_hooks.rs` (4/11 sites closed/reclassified; 7 VM loader/setup guards kept unchanged):**
   - **`Pawn.IsPlayerPawn` (`PAWN_TEST` / `PAWN_UNLISTED`):** full 21-class `Pawn` census — `WillowPlayerPawn` (and
     subclasses) -> `true`; any other `Engine.Pawn` subclass -> `Controller != None && Controller.bIsPlayer`; non-`Pawn`
     `Engine.Actor` -> `false`.
   - **`PlayerController.UsingFirstPersonCamera` (`CAMERA_TEST`):** full 7-class `PlayerController` census —
     `WillowPlayerController` (and subclasses, including `WillowPendingLevelPlayerController`) -> `!bBehindView &&
     !bViewingThirdPersonMenu`; all other `Engine.PlayerController` subclasses -> `(PlayerCamera == None ||
     PlayerCamera.CameraStyle == 'FirstPerson') && Player != None && Player.IsA(Engine.LocalPlayer)` (with unloaded
     `PlayerCamera` -> `Undecided(NOT_LOADED)`).
   - **Hook 3 (`STATIC_LIGHTMAP`):** reclassify to `Missing::LayerAbsent("a static mesh component's LOD lightmap data")`.
3. **Skipped-decode and undefined-stub guards (`skeletal_bounds.rs`, `render_hooks.rs`):**
   - Check `DefStore::is_skipped_or_inherited` before reading semantic/branch-driving fields in both
     `skeletal_bounds.rs` and `render_hooks.rs`, and refuse undefined `Player` class stubs in `camera_test`,
     returning `NotYet { NotRead }` instead of silently falling back to defaults.

### Verification status

- **UNVERIFIED in the running game.** Every rule is implemented from
  `docs/verification/NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md`, cross-checked against cooked `Engine.upk`,
  `GearboxFramework.upk`, and `WillowGame.upk` (confirming `bRemoveRootBoneScale`, `bForceRawOffset`, and
  `bTransformFromAnimParent` are `Core.IntProperty`, `WorldInfo.bBegunPlay` is `Core.BoolProperty`,
  `PlayerController.PlayerCamera` is `Core.ObjectProperty`, `Camera.CameraStyle` is `Core.NameProperty`, and
  `Engine.LocalPlayer` is a class in `Engine`), and covered by synthetic unit tests in `bounding_cylinder_tests.rs`,
  `body_composition_tests.rs`, and `render_hooks_tests.rs`. No live `bl-sdk` session was run.
