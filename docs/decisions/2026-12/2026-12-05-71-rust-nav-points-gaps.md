## 2026-12-05: Close all 7 remaining NotRead stops in WorldInfo.AllNavigationPoints (ParityMode::Off)

AI-assisted (Antigravity). Code implementation lane `IMPL-NAV-POINTS-GAPS`, clean room from
`NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` section 1 (PR `#943`, decision `2026-12-05-70`) and
`NATIVE_MAP_LOAD.md` section 5. No `local/analysis/`, Ghidra databases, or disassembly output was read. No
dependency, license, or bounds check was added or loosened. **Every behavioral rule implemented here remains
UNVERIFIED in the running game** until confirmed via `bl-sdk`.

### Decision

Close all 7 remaining rule-gap `NotRead` stops in `crates/ow-world/src/world/nav_points.rs` in `ParityMode::Off`, while
keeping `ParityMode::Reference` unbound and `0 native_shadows()`:

1. **Unfiltered fast path (`NONE_BASE` retired):** `BaseClass == None` (or `Engine.NavigationPoint`) yields every
   entry in `WorldInfo.NavigationPointList` in list order; any other `BaseClass` filters by `is_child_of(class,
   BaseClass)`.
2. **Walk only `NavigationPointList` -> `nextNavigationPoint` (`UNPLACED`, `DELETED`, `UNREACHED` removed):**
   - Removed the `Actors` service dependency and all `Level.Actors` membership / unreached-point scans: placed
     `NavigationPoint`s outside `NavigationPointList` are ignored (matching real levels such as `Sanctuary_Dynamic`),
     and unplaced live `NavigationPoint`s linked in `NavigationPointList` are visited.
   - Removed all `bDeleteMe`, `bPendingDelete`, and heap `destroyed` refusals: entries linked in `NavigationPointList`
     are kept in the walk regardless of deletion flags.
3. **Corrupt list invariants, residency, and skipped-decode boundaries (`LOOP`, dangling `UNPLACED`, `NOT_A_POINT` retired):**
   - Cycles (tracked via `DetSet`), dangling handles (`!space.heap.contains(o)`), non-`NavigationPoint` entries
     (checked before residency, with unloaded/undefined class stubs returning `NotYet { NotPorted }`), and missing or
     non-scalar/wrong-kind `NavigationPointList`/`nextNavigationPoint` declarations (`PropKind::Object`,
     `array_dim == 1`) return `VmError::Script` before yielding anything or modifying the cursor.
   - Unloaded or failed `DefStore` handles and short/slotless stand-ins on `WorldInfo` or any visited list node return
     `NotYet { NotPorted }` (write-free and load-free) before yielding anything.
   - Skipped-on-decode `NavigationPointList` / `nextNavigationPoint` tags (direct or inherited via
     `DefStore::is_skipped_or_inherited`) refuse write-free with `NotYet { NotRead }` instead of silently returning
     `None`.

### Verification

- Synthetic fixtures only (`AGENTS.md` rule 9): updated `crates/ow-world/src/world/nav_points_tests.rs` (12 tests)
  covering `BaseClass == None`, `Actors` independence, `bDeleteMe`/`bPendingDelete`/destroyed entries, cycles,
  dangling handles, non-`NavigationPoint` entries, non-scalar property declarations, unloaded `DefStore` handles,
  short/slotless stand-ins, undefined `Engine.NavigationPoint`/`Engine.WorldInfo` class stubs, foreign `NameId`
  formatting safety (`NotPorted`, zero loads/writes), direct and inherited skipped-decode `NotRead` guards, `0
  native_shadows()`, and `ParityMode::Reference` unbound.
- Verified with `cargo build --workspace -j 8` (0 warnings in touched crates), `cargo test --workspace -j 8
  --no-fail-fast`, `python tests/crate_edges_test.py`, `python tools/decisions_index.py --check --baseline
  origin/main`, `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check
  origin/main...HEAD`.
- Visual validation: N/A (engine iterator logic only). Real-game validation: not run (**UNVERIFIED**).
