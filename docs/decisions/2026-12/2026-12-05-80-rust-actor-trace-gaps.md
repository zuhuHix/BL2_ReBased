## 2026-12-05: Close all 9 remaining runtime NotRead stops in actor_trace.rs in ParityMode::Off

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-ACTOR-TRACE-GAPS`, branch `fix/rust-actor-trace-gaps`,
implementing the `actor_trace.rs` half of `docs/verification/NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` section 3
from PR `#950` / decision `2026-12-05-78` without reading `local/analysis/`, Ghidra databases, or disassembly output).
Every behavioral rule implemented here remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Close all 9 remaining behavioral/residency `Missing::NotRead` stops in `crates/ow-world/src/world/actor_trace.rs` in
`ParityMode::Off`, keeping **`ParityMode::Reference` unchanged**, zero new native shadows, and `phaselock_target.rs` /
`placement.rs` / `trace_filter.rs` untouched, while guarding direct or inherited skipped decode properties
(`DefStore::is_skipped_or_inherited`) write-free with `NotYet { NotRead }`:

1. **T2 options (`ExtraTraceFlags`, `bTraceBulletListeners`, `BulletListenerSource`, `HitInfo`; §3.1):**
   - Map all 12 `ExtraTraceFlags` bits (`1`, `2`, `4`, `8`, `8192`, `16384`, `32768`, `65536`, `131072`, `262144`,
     `524288`, `1048576`) in `trace_flags(...)`; ignore every unmapped bit.
   - Implement bit `4` (`EXTRA_NO_MOVERS`, clearing `MOVERS`) and bit `8` (`EXTRA_BLOCKING`) directly; refuse other
     mapped bits whose collision-layer effects are not yet ported with `NotPorted`.
   - Treat `BulletListenerSource` as a pure no-op when `bTraceBulletListeners` is false and bit `131072` is clear; when
     either is active, refuse `NotifyBulletListeners` dispatch with `NotPorted`.
   - Support `HitInfo` (`TraceHitInfo` out struct, adding `TRACE_MATERIAL = 2048`): on a miss with resident
     `EngineObject`, write `Material = None`, `PhysMaterial = GEngine.DefaultPhysMaterial`, `Item = -1`,
     `LevelIndex = -1`, `BoneName = None`, and `HitComponent = None` after `check_out` preflight; refuse with
     `NotPorted` when `EngineObject` is absent or on a BSP hit (surface material resolution not ported).
2. **T3 `Actor.GetAController` full-hierarchy dispatch (§3.2):**
   - Remove the narrow `WillowAIPawn` / `NATIVE_DESCENDANTS` allowlist: walk `this`'s loaded `Engine.Actor` class chain
     across all 322 `Actor` classes.
   - `Engine.Controller` subclasses trace as resident `this.Pawn` when non-null (else `this`); every other
     `Engine.Actor` subclass traces as `this`; non-`Actor` or engine-native stand-in classes blocking the chain refuse
     with `NotPorted`.
3. **T6 BSP hit identity & segment shortening (§3.3):**
   - On `Sweep::Hit`, shorten the actor-walk segment by
     `min(1.0, ((|HitLocation - Start| + 5.0) * t_bsp) / (|HitLocation - Start| + 0.0001))`.
   - When all actor candidates clear the shortened segment and `WorldInfo` is resident in `Actors`, preflight
     `check_out` on `HitLocation`/`HitNormal`, write them, and return `WorldInfo`; when `WorldInfo` is absent or a
     competing actor meets the shortened segment, refuse with `NotPorted`.
4. **T7 terrain bit `8192`, bidirectional `Owner`-chain exclusion, and source-aware filters (§3.4):**
   - Skip `Terrain` / `LandscapeProxy` primitives when `TERRAIN` (`8192`) is clear; otherwise refuse meeting bounds
     with `NotPorted(TERRAIN_HANDLING)`.
   - Apply bidirectional `Owner`-chain exclusion (`owner` -> `source` and `source` -> `owner`, checking residency on
     traversed links), `Volume`/`BlockingVolume`/`PhysicsVolume` `bPawnsOnly` and `bBlockProjectiles`,
     `Pawn.bIgnoreAllTraces`, `Mover` `MOVERS` bit, and primitive `BulletListener`/`Block*Extent` filters to prove
     misses; surviving candidates refuse with `NotPorted(SOURCE_FILTERS)`.
5. **Host residency, stand-in, and collision-service boundaries (§3.5):**
   - Reclassify `resident` (`is_unloaded || is_failed || short`), `BAD_QUERY`, `LEVEL_SWEEP`, `STAND_IN_PART`, and
     `BAD_BOUNDS` from `NotRead` to `NotPorted`, enforcing scalar `PropKind` + `array_dim == 1` and write-free
     preflight with `after_counted_writes`.

### Verification

- **Automated tests (synthetic fixtures):**
  - `cargo build --workspace -j 8`: exit `0`, 0 warnings in `ow-world`.
  - `cargo test --workspace -j 8 --no-fail-fast`: `4,334 passed / 0 failed / 59 ignored` (`ow-world` 870/0/7, including
    24 unit tests in `actor_trace_tests.rs` covering all 9 closed stops).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK (1 added, 0 edited).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings (worktree run without local
    private-names list; desktop gate runs before PR publish).
  - `git diff --check`: clean; `CR=0, BOM=False` across all touched blobs.
- **Visual / runtime / real-game parity:** not run; every native rule remains **UNVERIFIED** in the running game until
  confirmed with `bl-sdk`.
