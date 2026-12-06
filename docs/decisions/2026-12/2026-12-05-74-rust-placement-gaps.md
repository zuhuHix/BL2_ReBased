## 2026-12-05: Close remaining NotRead stops in ow-world placement and trace filters (Off)

AI-assisted (Antigravity)

- **Date:** 2026-12-05
- **Lane:** `IMPL-PLACEMENT-GAPS`
- **Status:** Adopted (`ParityMode::Off` only; **UNVERIFIED** in the running game)
- **Clean-room source:** `docs/verification/NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` sections 1–4 (PR #946, decision `2026-12-05-73`). No decompiler/disassembler output or `local/analysis/` files were opened.

## Decision

Close all 10 previously-tracked runtime `NotRead` stops in `crates/ow-world/src/placement.rs` (and supporting filter/spawn rules in `crates/ow-world/src/trace_filter.rs` and `crates/ow-world/src/actors.rs`) in `ParityMode::Off`, while adding Off `DefStore::is_skipped_or_inherited` `NotRead` guards on semantic property reads across `placement.rs` and `trace_filter.rs`, updating `crates/ow-world/src/placement_encroachment.rs` (`check`) to call live-actor `extent_live` after merging PR `#947` (so live `Pawn` encroachment checks do not use the template-only `Pawn.CylinderComponent` fallback), and leaving `ParityMode::Reference` unchanged:

1. **Full `Actor` class-hierarchy dispatch for `GetBoundingCylinder` (`placement.rs` `extent` / `rule`):**
   - Replaces the 6-class exact allowlist with hierarchy dispatch up to 256 super steps:
     - `Engine.NavigationPoint` and subclasses read `CylinderComponent` (radius and height), falling back to `Actor` default if unset;
     - `Engine.Pawn` and subclasses read `CylinderComponent` when set, distinct from `CollisionComponent`, and a cylinder component, falling back to `Actor` default otherwise;
     - every other `Engine.Actor` subclass takes the `Actor` default rule;
     - non-`Actor` or engine-native stand-in template classes refuse with `NotYet { NotPorted }`.
   - Unloaded, failed, or slotless `CollisionComponent` / `CylinderComponent` or `Components` stand-ins refuse with `NotYet { NotPorted }` (the engine never lazy-loads there).
   - Validates scalar `PropKind::Object` / `PropKind::Float` with `array_dim == 1` on read fields.
2. **Two-key sweep hit comparator (`trace_filter.rs` `choose_sweep_hit` + `placement.rs` `Queries::sweep`):**
   - Adds `start_penetrating: bool` to `trace_filter::Hit` (level BSP hits pass `false`).
   - Compares BSP and actor hits within reach (`t_bsp + 5 / length`, capped at `1.0`) by ascending `(fraction, !start_penetrating)`, retiring `UnreadChoice::Comparator`.
   - Non-finite fractions and distinct hits tied on both keys return `Err(UnreadChoice::TieOrder)` -> `NotYet { NotPorted }`.
3. **Trace-filter `Terrain` / `Volume` / `BlockingVolume` / `PhysicsVolume` rules (`trace_filter.rs` + `placement.rs` `actor_walk`):**
   - `Engine.Terrain` and `Engine.LandscapeProxy` (and subclasses) take `Row::Terrain` (`flags & TERRAIN != 0`, bit `8192`) after component-level gates (`BulletListener`, blocking flag, `CollideActors`, `Owner` chains, `bCollideActors`).
   - `Engine.Volume`, `Engine.BlockingVolume`, and `Engine.PhysicsVolume` check scalar bool `bPawnsOnly` against whether the source actor is an `Engine.Pawn` subclass.
   - `Engine.Volume` also checks scalar bool `bBlockProjectiles` (when declared) for `Engine.Projectile` sources after the `bWorldGeometry` shortcut.
   - `Engine.PhysicsVolume` accepts immediately when `PHYSICS_VOLUMES` (`32768`) is set (after `bPawnsOnly`).
   - Remaining unported collision-service / host-boundary refusals in `placement.rs` (`unsupported`, `refusal`, `missing_data`, `PartClass::Uncertain`, `INVALID_BOUNDS`, `Candidate::Unsupported`) are classified as `NotYet { NotPorted }` (0 `NotRead` stops left in `placement.rs`).
4. **`Actor.FindTouchingActors()` fast path for `bNoCollisionFail && bCollideActors` (`placement.rs` `after_pre_begin_play` + `actors.rs` `bDeleteMe` check):**
   - Replaces the unconditional `RELOCATION` `NotRead` stop with `find_touching_actors`: returns `Ok(())` with zero writes when `actor.Touching` is empty (validated as dynamic array of objects when declared) and no other resident colliding actor (excluding self, `WorldInfo`, destroyed actors, `Base`-linked actors, actors without colliding primitives, and primitives proven disjoint by sound `actor_bounds`) overlaps; otherwise refuses with `NotYet { NotPorted }`.
   - `actors.rs` checks `is_destroyed` (`bDeleteMe`) immediately after `after_pre_begin_play`, returning `Ok(None)` if set.

## Verification

- **Verified:** Synthetic Rust unit tests across the workspace (`cargo build --workspace`, `cargo test --workspace`), crate-edge policy (`tests/crate_edges_test.py`), decision-index check (`tools/decisions_index.py`), and `tools/leak_gate.py`.
- **UNVERIFIED:** All rules above remain **UNVERIFIED** in the running Borderlands 2 game until confirmed via a `bl-sdk` session.
