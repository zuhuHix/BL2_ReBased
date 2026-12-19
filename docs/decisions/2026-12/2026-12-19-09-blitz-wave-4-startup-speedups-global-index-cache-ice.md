## 2026-12-19: Blitz Wave 4 — Startup Speedups, Global Index Cache, Ice/Sanctuary E2E, and Visual P0 Fixes

AI-assisted (Antigravity / Gemini 4 Neon; adversarial review by Gemini Helium).

## Decision

Land **Blitz Wave 4** (`WE-7`, `W4-1`–`W4-10`, and Wave 4 visual P0 fixes) onto `main`:

1. **Map Startup & Asset Decoding Speedups (`W4-1`–`W4-7`, `W4-9`, `W4-10`)**:
   - **Sensitive crate change — `crates/ow-package/src/store.rs` (`W4-10`)**:
     - Added a bounded process-wide `OnceLock<RwLock<GlobalIndexCacheState>>` (`4,096`-entry FIFO cap, `PackageStore::clear_global_index_cache()`) caching per-file `index_files` results `(Option<Arc<FixedHashSet<String>>>, FileExports)` keyed by `(normalized_path, file_len, modified_nanos, fnv1a_64 <= 256 KiB)` (exact NTFS/ext4-safe invalidation matching `Package::load`, strictly bypassed when `fail_in_build.is_some()` or metadata fails).
     - Added `PackageStore::global_candidates_matching` and `PackageStore::visit_global_candidates_matching` using `FileExports::may_hold` with fresh `(size, mtime)` checks while preserving exact scan order and keeping `global_candidates` intact.
     - **Bounds / validation safety**: No package, container, header, or table bounds/validation checks were loosened. Every file in `index_files` is still fully validated through `Package::load(path)`, corrupt files still fail and fall into `any_root` without being cached, and `tools/verify_packages.py` passes 9/9 core packages (3,339/3,339 class bodies exact).
   - **`crates/ow-defs/src/store.rs` (`W4-10`)**:
     - Switched `IdentityPolicy::FirstInScanOrder` holder lookups (`Linker::holder_of`) and `DefStore::owners` to hash-pruned candidate matching (`visit_global_candidates_matching` / `global_candidates_matching`), eliminating speculative prefetching of hundreds of unrelated same-root `.upk` files (`716 -> 37` files on `Glacial_P`), plus a bounded `128`-entry process-wide `FileIndex` cache (`DefStore::clear_file_index_cache()`).
   - **`crates/ow-assets/src/scene.rs` (`W4-1`)**:
     - Added per-package `ClassPathCache`, lightweight `CodeIndex::find_class`/`is_child_of` checks, fused parallel level pre-scans (`std::thread::scope`, deterministic ascending fold), direct tagged-property + cached CDO readers under `FirstInScanOrder` without overlays (automatic `DefStore::load_export` fallback on overlays/archetypes/errors), shared material-chain step caching, and single-pass parallel WIO/actor extractors.
   - **`crates/ow-assets/src/{tfc.rs,texture.rs,mesh.rs}` (`W4-2`)**:
     - Added bounded positional TFC handle + directory index cache (`read_exact_at`/`seek_read`) and faster DXT1/DXT5/G8/ARGB texture & `StaticMesh` decoders while keeping all bounds/truncation checks strict.
   - **`crates/ow-assets/src/{wwise.rs,localization.rs}` (`W4-3`)**:
     - Added bounded Wwise PCK/BNK/store caches, binary-search indices (first-entry-wins on unsorted/duplicate tables), and parallel cached `.int` localization loading.
   - **`crates/ow-assets/src/{skeletal_lods.rs,anim_seq.rs}` (`W4-4`)**:
     - Optimized `SkeletalMesh` LOD & `AnimSequence` decoding with LUTs and deterministic `decode_anim_sequences_parallel`.
   - **`crates/ow-assets/src/{swf_movie.rs,tactical_map.rs,skill_tree.rs,mission_log.rs,challenges.rs}` (`W4-5`, `W4-9`)**:
     - Added bounded NTFS/ext4-safe extraction/conversion caches, parallel SWF image conversion, and single-pass export indices across all four ECHO/tactical-map extractors.
   - **`crates/ow-host/src/{inventory_thumbs.rs,weapon_firing_data.rs,interact.rs}` (`W4-6`, `W4-7`, `W4-8`)**:
     - Added reusable scratch/staging pool + 128-entry LRU + `ThumbnailRenderBudget` in `inventory_thumbs.rs`, single-pass `WeaponPackageIndex` + parallel 33-weapon decode in `weapon_firing_data.rs`, and hold-`[E]` 380 uu consumable vacuum, direct-equip, overlap disambiguation, and zero-alloc `InteractFocusCache` in `interact.rs`.

2. **Real-Install `Ice_P` & `Sanctuary_P` E2E Bots (`WE-7`)**:
   - Added `crates/ow-host/tests/ice_and_sanctuary_e2e.rs` covering 8 `Ice_P` invariants (including live Catch-A-Ride vehicle spawn/drive/boost/exit) and 9 `Sanctuary_P` hub invariants (9/9 named NPC anchors, 8 vendors, Fast Travel 40 destinations, 7/7 interactive doors, all 5 StatusMenu tabs, and `.sav` roundtrip), with zero hardcoded real coordinates, export indices, or verbatim game text.

3. **Wave 4 Visual P0 Fixes**:
   - `crates/ow-assets/src/story_cast.rs`: Added yaw-invariant Z-alignment check (`qz^2 + qw^2` on `r * conj(b)` vs `conj(r) * conj(b)`) to `align_root_track_to_bind_convention` for vertical-tilted bind roots rotating across full Z-yaw turns.
   - `crates/ow-host/src/anim/gpu.rs`: Decoupled synthetic HDR blue-overshoot fog clamping (`blue_excess`) from the `0.22` near-range cutoff and widened combat-range character fog attenuation (`smoothstep(0.08, 0.58, fog.factor)`) so Knuckle Dragger and Bullymongs at `600..1500 uu` display cooked `Master_Creature` textures instead of solid indigo silhouettes (non-HDR daylight maps remain bit-invariant).
   - `crates/ow-host/src/render.rs`: Toned down unshadowed baked `StaticLightCollectionActor` fill (`0.50 -> 0.16`, soft-knee `1.50`) on unlightmapped static meshes (`!has_lm`) while keeping true dynamic lights full-strength.
   - `crates/ow-host/src/anim/arms.rs`: Updated `native_sight_idle_weapon_delta` to evaluate `weapon_socket_in_camera_space` (including `SkeletalMeshSocket_0 "Weapon"`) instead of raw `R_Weapon_Bone`.
   - `crates/ow-host/src/hud_movie.rs`: Explicitly synced `p1.crosshairs._visible` via cached `AppliedHudCache::crosshairs_visible` so hipfire crosshairs reliably reappear after `p1.init` `"health"` finishes.

## Verified vs `UNVERIFIED`

- **Verified (synthetic + real-install structural/parity checks)**:
  - `tools/verify_packages.py`: 9/9 core packages, 3,339/3,339 class bodies exact.
  - `Glacial_P` `Scene::load_at` bit-for-bit identical scene digest (`910057e236d81917`) and identical placement/asset counts before and after `W4-1` + `W4-10`, dropping release load time from `3.3 s` to `1.94 s` cold / `0.87 s` warm (`3.8x` faster warm loads).
  - `glacial_full_playthrough_e2e` (22/22), `southern_shelf_e2e` (11/11), `ice_and_sanctuary_e2e` (17/17), `all_weapons_runtime_parity` (33/33 in `0.07 s` release), `perf_benchmark_real_install`, `ctest`, `cargo test --workspace`, `crate_edges_test.py`, and `leak_gate.py`.
- **`UNVERIFIED` in the running game (`Borderlands2.exe`)**:
  - Host cache capacity heuristics (`4,096` / `128` / LRU sizes), thread worker counts, `ThumbnailRenderBudget` defaults, `HoldInteractConfig` timings/380 uu vacuum radius, skinned combat-range fog attenuation/static-light fill scaling, and `align_root_track_to_bind_convention` heuristics remain `UNVERIFIED` host stand-ins until live real-game verification.
