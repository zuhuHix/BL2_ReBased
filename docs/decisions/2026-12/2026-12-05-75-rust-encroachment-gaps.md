## 2026-12-05: Close all 6 remaining runtime NotRead stops in placement_encroachment.rs in ParityMode::Off

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-ENCROACHMENT-GAPS`, branch `fix/rust-encroachment-gaps`,
implementing the `placement_encroachment.rs` half of `docs/verification/NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` from
PR `#946` / decision `2026-12-05-73` without reading `local/analysis/`, Ghidra, or disassembly output). Every
behavioral rule implemented here remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Close all 6 previously-tracked runtime `Missing::NotRead` stops in `crates/ow-world/src/placement_encroachment.rs` in
`ParityMode::Off` without touching `crates/ow-world/src/placement.rs`, while guarding every semantic property read
with `DefStore::is_skipped_or_inherited` (typed `NotRead` on skipped/tainted package decodes) and checking `actor`
residency at entry (`ParityMode::Reference` unchanged, zero new native shadows):

1. **Per-component `ConditionalBeginPlay` (§5, closing `ATTACH_STEP` and unloaded component stop):**
   - Check residency (`is_unloaded || is_failed || short`) on every non-null component in `CollisionComponent` and
     `Components`, reclassifying unloaded/failed/short entries from `NotRead` to `NotPorted`.
   - Treat detached components (`!bAttached`) and all non-overriding component classes (143/155 native classes,
     including `ActorComponent`, `PrimitiveComponent`, `CylinderComponent`, `StaticMeshComponent`, `BrushComponent`,
     `TerrainComponent`, `ParticleSystemComponent`) as an exact no-op.
   - Refuse only attached components deriving from one of the 4 override families (`SkeletalMeshComponent` subtree,
     `DynamicLightEnvironmentComponent` / `ParticleLightEnvironmentComponent`, `AudioComponent`, `DecalComponent`) with
     `NotPorted` (`ATTACH_STEP`).
2. **Encroacher `MOVE_STEP` gate (§6):**
   - Implement `Actor.IsEncroacher()` (`bCollideActors` and `Physics` in `{PHYS_Interpolating (7), PHYS_RigidBody (10)}`
     or `bCollideAsEncroacher`), enforcing scalar `array_dim == 1` and `PropKind` checks.
   - Skip the move block unconditionally for non-encroachers even when `Location` or `Rotation` changed; refuse
     encroachers with changed `Location` or `Rotation` with `NotPorted` (`MOVE_STEP`).
3. **Remove `LEVEL_PART` BSP query (§7):**
   - Remove the `model.box_test` check completely from `placement_encroachment.rs` (`CheckEncroachment` never
     queries level BSP).
4. **Overlap walk pre-filters, default `Actor.IsBlockedBy`, and host boundaries (§8):**
   - Skip the overlap walk when `actor` has no qualifying attached colliding primitive (`CollisionComponent` or
     `AlwaysCheckCollision`, `bAttached`, `CollideActors`).
   - Apply read-only pre-filters in `walk` (`other == actor`, destroyed/`bPendingDelete`, `WorldInfo`,
     `!other.bCollideActors`, `other.bWorldGeometry`, resident `Base` chain with unloaded link -> `NotPorted` and
     cyclic chain -> `VmError::Script`, two-encroacher / two-static-brush exclusions on non-`TravelStation`, candidate
     primitive `CollideActors` / `!BulletListener` / `BlockZeroExtent` vs `BlockNonZeroExtent`, and non-overlapping
     sound bounds).
   - Reclassify missing or unsound collision-service bounds (`OVERLAP_QUERY`) and surviving candidates requiring
     primitive `IsOverlapping` geometry, script dispatch (`EncroachingOn`/`RanInto`/`EncroachedBy`/`BeginTouch`),
     encroacher push, or specialized overrides (`PER_CLASS_TEST`) from `NotRead` to `NotPorted`.
   - Implement `default_is_blocked_by` matching §8.2's exact default `Actor.IsBlockedBy` matrix.

### Verification

- **Automated tests (synthetic fixtures):**
  - `cargo build --workspace -j 8`: exit `0`, 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: `4,334 passed / 0 failed / 59 ignored` (`ow-world` 870/0/7, including
    4 new unit tests in `placement_encroachment_tests.rs` and 4 updated encroachment tests in `world/tests.rs`).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK (1 added, 0 edited).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors (local run without private names list;
    desktop gate runs before PR publish).
  - `git diff --check`: clean; `CR=0, BOM=False` on all touched blobs; `placement.rs` untouched.
- **Visual / runtime / real-game parity:** not run in this lane; every native rule remains **UNVERIFIED** in the
  running game until confirmed with `bl-sdk`.
