## 2026-12-05: Close all 11 `class_route` `NotRead` stops in `ParityMode::Off` (`ow-world`)

AI-assisted (Antigravity). Lane `IMPL-CLASS-ROUTE-GAPS`, branched from `origin/main` (`36afe7232`). Clean room:
implemented strictly from `docs/verification/NATIVE_CLASS_ROUTE_GAPS.md` (decision `2026-12-05-65`) and
`docs/verification/NATIVE_PLAYER_CLASS.md` (decision `2026-11-19-41`); this lane did not read the executable. No
real-game session was run. **Every behavioral rule remains UNVERIFIED in the running game.** `ParityMode::Reference`
is unchanged (both natives stay unbound).

- **Problem:** `crates/ow-world/src/world/class_route.rs` still carried 11 `NotYet { NotRead }` stops across
  `GBXDefinition.GetDefinition` (7 sites: bare names, `ExactClass=false` subclass filter, Step 3 retry fixed text,
  unnameable top-level candidates) and `WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync` (4 sites: bare paths,
  async-load miss, `IStreamingDataEvent` "no", and `RunStreamingDataEvent` signature mismatch).
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; previously-tracked `NotRead` stops closed,
  plus Off `DefStore::is_skipped_or_inherited` `NotRead` guards on candidate `bDeleteMe` reads):**
  - **`GBXDefinition.GetDefinition(DefinitionClass, DefinitionName)`:**
    - Uses `IsA(DefinitionClass)` (`ExactClass=false`) on both in-memory lookup (`space.live(class)`) and
      definition-store preflight (`holder_is_a` via `CodeIndex::is_child_of`, falling back to `ClassTable::is_child_of`
      and path checks for synthetic classes with no `CodeIndex` key), preserving the pre-load class check so unrelated
      exports on disk return `None` without loading into the heap.
    - Bare names (no `.`) scan live resident `IsA(DefinitionClass)` instances in reverse allocation order (newest
      allocated wins, skipping unloaded/failed handles, guarding candidate `bDeleteMe` with
      `DefStore::is_skipped_or_inherited` in Off) and return `None` directly on a miss (bare names never load from
      disk).
    - Qualified paths skip top-level runtime objects (`Outer == None`, non-export/resource/default) because they have
      no `.` in their path; any remaining non-top-level object with an unnameable `path_name` refuses with
      `NotYet { NotPorted }`.
    - Step 3 retry misses in the already-indexed `DefStore` (and unparseable dotted paths) return `None` cleanly.
      `DefStore` errors propagate via `?` (`From<DefError>`) rather than `map_err(VmError::Def)`.
  - **`WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync(...)`:**
    - Bare paths (no `.`) match only live top-level (`Outer == None`, non-packaged) objects in reverse allocation
      order, delivering the synchronous callback on a hit and acting as an exact no-op on a miss (never matching
      packaged exports).
    - Dotted-path in-memory misses refuse with `NotYet { NotPorted }` (async `LoadPackageAsync` streaming not ported).
    - Resolves `GearboxFramework.IStreamingDataEvent` into a defined class layout without loading class code (preserving
      cold-context zero-code-load behavior and guarding `StoreError::PackageNotFound`), dispatches through
      `Vm::query_interface(PlayerContext, IStreamingDataEvent)` (returning `None` cleanly when `QueryInterface`
      declines), verifies target residency (`is_unloaded || is_failed || short`), uses `find_loaded_method` fast path
      before `find_method`, validates scalar (`array_dim == 1`) `RunStreamingDataEvent` parameters `(name,
      object/interface, object/interface, int, float)` (`VmError::Script` on mismatch) plus `Vm::check_call`, marks any
      `NotYet` after class-code loads or writes with `after_partial_writes`, and invokes `RunStreamingDataEvent` on the
      answering target.
- **Tests (synthetic fixtures only):**
  - `crates/ow-world/src/world/class_route/tests.rs` (12 tests): covers exact and subclass `IsA` lookups in memory and
    on disk (including nested classes under an outer group and `Class'...'` wrapper), unrelated-class skips and
    no-load guarantees, bare-name newest-wins semantics, synthetic classes without `CodeIndex` entries, top-level vs.
    unnameable non-top-level `NotPorted`, `LoadPlayerPawnDataAsync` bare top-level vs. packaged no-op, dotted miss
    `NotPorted`, direct and `QueryInterface`-delegated `IStreamingDataEvent` dispatch, declining cold-context zero
    code loads, slotless target `NotPorted`, mismatched / non-scalar (`array_dim != 1`) callback `VmError::Script`,
    zero `native_shadows()`, and `ParityMode::Reference` staying unbound.
- **Verification:** automated synthetic Rust unit tests and workspace gates (`cargo build --workspace`,
  `cargo test --workspace`, `tests/crate_edges_test.py`, `tools/decisions_index.py --check --baseline origin/main`,
  `tools/leak_gate.py --range origin/main..HEAD`). Not verified in the running game (UNVERIFIED).
