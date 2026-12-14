## 2026-12-14: Parallelize PackageStore::find_global candidate scanning and populate FileExports in build_global_index

AI-assisted (Antigravity / Gemini 4 Neon). Lane `PERF-R3-PARALLEL-FIND-GLOBAL` (`lane/perf-r3-parallel-find-global`).

### Problem and scope

Profiling `Sanctuary_P` `Scene::load` on `origin/main` (`59c47a84f`) showed `PackageStore::find_global` (`crates/ow-package/src/store.rs`, a sensitive file under `AGENTS.md`) spending roughly half of total `Scene::load` wall time (~4.7–5.6 s of 10.4 s on desktop) serially re-decoding candidate `.upk` files on one core:

1. On the first global lookup, `build_global_index` already decoded all 914 cooked packages in parallel (up to `INDEX_THREADS = 16`) to collect `roots_of(&package)`, and then dropped each decoded `Package` without keeping its `FileExports` path-hash summary.
2. Immediately afterward, `find_global` re-decoded 741 of those same candidate packages serially on one core (for example, 218 uncached candidates / 3,043 ms on the first `find_global` call alone) to populate `global_files`.
3. Even when multiple uncached or rewritten candidates genuinely require loading during `find_global`, `find_global` previously loaded them strictly sequentially.

No bounds check, offset, container decoder, `Reader` limit, or C++ file was modified. Zero third-party crates and zero `unsafe` blocks were added.

### What changed

1. **`crates/ow-package/src/store.rs` (sensitive file under `AGENTS.md`):**
   - **Single-pass `FileExports` population during `build_global_index` (`index_files`):**
     - Replaced `file_roots` with `index_files`, which captures `file_stamp(path)` before `Package::load(path)`, computes both `roots_of(&package)` and `FileExports::read(&package, stamp)` while the package is already decoded in memory, and drops the `Package` immediately on the worker thread.
     - Switched `index_files` from static contiguous chunks to `AtomicUsize` work-stealing across `1..=INDEX_THREADS` (`16`, `std::thread::scope`), placing results into scan-order slots and folding both `by_root`/`any_root` and `self.global_files` in exact scan order.
     - Files that fail to load (or hit the `ResolveCheck::fail_in_build` test seam) still return `(None, None)`, stay in `any_root`, and are not inserted into `global_files`, so `find_global` retries them on later lookups. Files rewritten on disk with a changed size or mtime fail the `FileStamp` check and are reloaded afresh.
   - **Parallel candidate wave scanning in `find_global` (`find_global_with_threads`, `scan_candidate_wave`, `eval_candidate`):**
     - Filtered `merge(rooted, &index.any_root)` candidates against `global_files` in scan order into `CandidateWork::Verify` (hash hit requiring a fresh `try_file` confirmation load) and `CandidateWork::Load` (uncached, stale-stamp, or previously failed file requiring `Package::load` + `find_export` + `FileExports::read`).
     - Scanned `work` in deterministic waves ending at each `Verify` candidate (avoiding speculative loads past a 64-bit hash hit while continuing seamlessly on hash collisions).
     - Executed multi-candidate waves concurrently across bounded `1..=FIND_GLOBAL_THREADS` (`4`) workers using stdlib `std::thread::scope`, dynamic `AtomicUsize` work-stealing, and an atomic `earliest_match` cutoff so no worker starts candidates strictly after an earlier match. Worker panics are re-raised via `std::panic::resume_unwind`.
     - Sorted worker outcomes by scan index and folded `global_files` updates and the winning `(Arc<Package>, i32)` in exact scan order, preserving `FirstInScanOrder` semantics bit-for-bit.
   - **Tests:**
     - Updated three white-box `global_files` / `global_file_loads` count assertions (`the_global_fallback_reads_each_candidate_file_once`, `a_failed_or_rewritten_candidate_is_read_again`, `the_summary_follows_find_export_past_a_broken_path_and_keeps_scan_order`) to reflect single-pass `FileExports` population during `build_global_index` (with `ResolveCheck` full-scan agreement preserved on every lookup).
     - Added four synthetic unit tests comparing parallel (`FIND_GLOBAL_THREADS = 4`) against sequential (`1` worker) `find_global_with_threads`: `parallel_find_global_matches_sequential_for_single_match`, `parallel_find_global_matches_sequential_for_multiple_candidates`, `parallel_find_global_matches_sequential_for_missing_export`, and `parallel_find_global_repeated_cached_lookups_match_sequential`.

### Verification and status

- **Automated synthetic tests (Windows, Temurin JDK `21.0.13+9`):**
  - `cargo test -p ow-package`: **90 passed; 0 failed; 1 ignored** (all 4 new parallel-vs-sequential tests + `ResolveCheck` oracle tests pass).
  - `cargo test -p ow-assets --lib scene`: **16 passed; 0 failed; 0 ignored**.
  - `cargo check --workspace --all-targets`: passed with **0 warnings**.
  - `python tests/crate_edges_test.py`: **21/21 OK**.
  - `cargo test --workspace -- --quiet`: **6,166 passed; 0 failed; 151 ignored** (48 suites).
  - `ctest`: not run (`build/` is not configured in this worktree; no C++ files were touched).
- **Installed-package differential check (Windows BL2 install, Rust `ow-package` reader):**
  - `python tools/verify_packages.py --reader target/debug/ow-package.exe`: **9/9 core packages** match decoded bytes, counts, and export fields; **3,339/3,339 class bodies exact**.
- **Installed Sanctuary load & digest benchmark (Windows, release build, under `tools/ue_lock.ps1`):**
  - Command: `cargo test --release -p ow-host --lib sanctuary_load_digest_on_the_installed_game -- --ignored --nocapture`
  - Before (`origin/main` `59c47a84f`, `perf-r3-before`): `store open 3 ms; Scene::load 10,415 ms; MaterialLibrary::read 350 ms; SceneLights::read 63 ms; total 10,833 ms`.
  - After (`lane/perf-r3-parallel-find-global`, clean runs `perf-r3-after-trial` / `perf-r3-after-2` / `perf-r3-after-3`):
    - `store open 3 ms; Scene::load 5,489 ms; MaterialLibrary::read 370 ms; SceneLights::read 68 ms; total 5,931 ms`
    - `store open 3 ms; Scene::load 5,779 ms; MaterialLibrary::read 362 ms; SceneLights::read 64 ms; total 6,210 ms`
    - `store open 3 ms; Scene::load 5,609 ms; MaterialLibrary::read 384 ms; SceneLights::read 65 ms; total 6,063 ms`
    - *(One contended run `perf-r3-after` during concurrent machine load measured `store open 7 ms; Scene::load 10,569 ms; MaterialLibrary::read 733 ms; SceneLights::read 144 ms; total 11,455 ms` with identical digests.)*
  - Bit-for-bit digests identical across every before and after run:
    - `digest scene`: `9226a6d280ceb44f` over `46222450` bytes
    - `digest materials`: `65a9dd2aa692772a` over `1124867` bytes
    - `digest lights`: `d2600afee8cf9021` over `348983` bytes
- **UNVERIFIED:**
  - Host worker-count heuristics (`FIND_GLOBAL_THREADS = 4`, `INDEX_THREADS = 16`) and wave scheduling are `UNVERIFIED` (host performance choices only).
  - The global fallback's `FirstInScanOrder` selection rule itself remains `UNVERIFIED` against the running game (`docs/verification/PACKAGE_GLOBAL_INDEX.md`); no real-game `bl-sdk` session was run.
  - Timings were measured on one Windows desktop machine only.

### Sensitive files touched

- `crates/ow-package/src/store.rs`: parallelized `find_global` candidate scanning (`1..=4` workers via `std::thread::scope`) and populated `FileExports` hashes during `build_global_index` (`index_files` with `AtomicUsize` work-stealing). No bounds check, offset, header/table parser, or container validation changed.
