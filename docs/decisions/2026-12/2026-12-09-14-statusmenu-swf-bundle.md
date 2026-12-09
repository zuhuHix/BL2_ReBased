## 2026-12-09: Pure-Rust `UI_StatusMenu.StatusMenu` + `SharedWillowInventory` SWF bundle & `defer_library_imports` (INV1)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `INV1` (`lane/inv1-statusmenu-swf-bundle` from `origin/main` `b81d4bdc7`).

### Scope

Extends `crates/ow-assets/src/swf_movie.rs` (following the architecture of `convert_hud_bundle` / `HudSwfBundle`) to extract and convert Borderlands 2's native ECHO StatusMenu / Inventory Scaleform movies directly in memory from the player's installed `CookedPCConsole` packages (`Startup.upk` and `WillowGame.upk`), ready for Ruffle 0.7.1 in `ow-host`, with zero Python scripts, zero pre-extracted files on disk, and zero new third-party crates.

Owned files only:
- `crates/ow-assets/src/swf_movie.rs`
- `crates/ow-assets/src/swf_movie/tests.rs`
- `docs/decisions/2026-12/2026-12-09-14-statusmenu-swf-bundle.md` (this record)

No edits were made to `crates/ow-host/`, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `crates/ow-container/`, `crates/ow-package/`, or `src/`.

### What changed

1. **Pure-Rust `defer_library_imports` (`crates/ow-assets/src/swf_movie.rs`):**
   - Direct clean-room port of `tools/prepare_inventory_movie.py:defer_library_imports`.
   - Parses the uncompressed `FWS` header, frame `RECT`, frame rate, and frame count (requiring `frame_count == 1`), walks every SWF tag validating short/long record headers and bounds with checked arithmetic, and moves all `ImportAssets` (57) and `ImportAssets2` (71) tags after all other tags and immediately before `End` (0), preserving exact tag bytes and total file length.
   - Refuses non-`FWS` / compressed inputs, header length mismatches, truncated headers (`SwfMovieError::InvalidHeader`), multi-frame or zero-frame movies (`SwfMovieError::UnsupportedFrameCount`), and truncated tags, non-empty `End` tags, trailing bytes after `End`, or missing `End` tags (`SwfMovieError::MalformedTag`).
   - Required as a local Ruffle 0.7.1 workaround so Ruffle finishes loading `SharedWillowInventory.swf`'s definitions (backpack, weapon cells, gear cells, `ItemCard`, ammo panel) instead of stopping preload at nested imports (`docs/verification/INVENTORY_MOVIE_PROTOTYPE.md`).

2. **`StatusMenuSwfBundle`, `ConvertedMovieMeta`, `list_swf_import_urls`, and `convert_status_menu_bundle` (`crates/ow-assets/src/swf_movie.rs`):**
   - Added `ConvertedMovieMeta` (`type ConvertedMovieMeta = MovieConvertSummary`), `StatusMenuSwfBundle` (`status_menu_swf`, `virtual_assets`, `movies`, `deferred_inventory_imports`, plus `resolve_asset`), `list_swf_import_urls`, `convert_status_menu_bundle(&Path)`, and `convert_status_menu_bundle_with_loc(&Path, Option<&Path>)`.
   - Extracts and converts all 5 required movies directly from `Startup.upk` and `WillowGame.upk` in memory (auto-loading `<install>/WillowGame/Localization/INT` when present):
     1. `UI_FontsEn.FontsEn` (`Startup.upk`) -> `gfxfontlib.swf` (plus `UI_StatusMenu/`, `SharedWillowInventory/`, `SharedWillowComponents/`, and `SharedComponents/` folder aliases)
     2. `SharedWillowComponents.SharedWillowComponents` (`WillowGame.upk`) -> `SharedWillowComponents/SharedWillowComponents.swf` (fonts inlined)
     3. `SharedComponents.ConsoleComponents` (`WillowGame.upk`) -> `SharedComponents/ConsoleComponents.swf` (fonts inlined)
     4. `SharedWillowInventory.SharedWillowInventory` (`Startup.upk`) -> `SharedWillowInventory/SharedWillowInventory.swf` (textures + fonts inlined + `.int` localization + `defer_library_imports` applied)
     5. `UI_StatusMenu.StatusMenu` (`Startup.upk`) -> `UI_StatusMenu/StatusMenu.swf` (textures + fonts inlined + `.int` localization)
   - Stores all `virtual_assets` under canonical virtual-root keys compatible with `ow-host`'s `VirtualAssetTable`, while `StatusMenuSwfBundle::resolve_asset` normalizes `\` -> `/` and strips leading `./` / `../` / `/` prefixes case-insensitively.

3. **Tests (`crates/ow-assets/src/swf_movie/tests.rs`):**
   - Synthetic unit tests for `defer_library_imports` (moves tags 57/71 before `End`, preserves exact bytes/length including long-header tags, idempotent, `list_swf_import_urls`, rejects multi-frame/zero-frame/non-`FWS`/length-mismatch/truncated-header/missing-`End`/truncated-tag/non-empty-`End`/trailing-bytes) and `StatusMenuSwfBundle::resolve_asset`.
   - Real-install `#[ignore]` test (`convert_status_menu_bundle_real_install`) validating all 5 converted movies, verifying `deferred_inventory_imports == 3` with all 3 import tags trailing immediately before `End`, and checking that every `ImportAssets`/`ImportAssets2` URL across every movie has forward slashes and resolves in `virtual_assets` with zero missing entries.

### Installed Borderlands 2 conversion results

Against installed `CookedPCConsole` (`Startup.upk`, `WillowGame.upk`, and `Localization/INT`):
- `gfxfontlib.swf` (`UI_FontsEn.FontsEn`, `Startup.upk`): `67,711` bytes, ver `8`, `3` fonts (`565` glyphs, `38` bit-0 skipped), `1` dropped tag (`1000`), imports `[]`.
- `SharedWillowComponents/SharedWillowComponents.swf` (`WillowGame.upk`): `3,546,279` bytes, ver `9`, `3/3` external images (`2` atlases), `65` sub-images, `2` inlined fonts, `1` dropped tag (`1000`), imports `[]`.
- `SharedComponents/ConsoleComponents.swf` (`WillowGame.upk`): `66,324` bytes, ver `9`, `2/2` external images (`2` atlases), `33` sub-images, `1` dropped tag (`1000`), imports `[]`.
- `SharedWillowInventory/SharedWillowInventory.swf` (`Startup.upk`): `2,313,808` bytes, ver `9`, `3/3` external images (`1` atlas), `26` sub-images, `2` inlined fonts, `4/4` localized tokens (`0` untranslated, `0` skipped), `1` dropped tag (`1000`), **`deferred_inventory_imports = 3`**:
  - `../SharedWillowComponents/SharedWillowComponents.swf` (`1` tag) -> `SharedWillowComponents/SharedWillowComponents.swf`
  - `../SharedComponents/ConsoleComponents.swf` (`2` tags) -> `SharedComponents/ConsoleComponents.swf`
- `UI_StatusMenu/StatusMenu.swf` (`Startup.upk`): `3,871,935` bytes, ver `9`, `54` external images (`2` found including `1` atlas + `52` runtime 4x4 `-nopack` slots replaced by transparent placeholders), `48` sub-images, `1` local font (`65` glyphs, `0` skipped), `2` inlined fonts, `30/30` localized tokens (`0` untranslated, `0` skipped), `1` dropped tag (`1000`), `18` `ImportAssets2` tags (all backslash-normalized, `0` missing):
  - `../SharedWillowInventory/SharedWillowInventory.swf` (`7` tags) -> `SharedWillowInventory/SharedWillowInventory.swf`
  - `../SharedWillowComponents/SharedWillowComponents.swf` (`10` tags) -> `SharedWillowComponents/SharedWillowComponents.swf`
  - `../SharedComponents/ConsoleComponents.swf` (`1` tag) -> `SharedComponents/ConsoleComponents.swf`
- Total `virtual_assets`: `9` canonical entries (`gfxfontlib.swf`, `UI_StatusMenu/gfxfontlib.swf`, `SharedWillowInventory/gfxfontlib.swf`, `SharedWillowComponents/gfxfontlib.swf`, `SharedComponents/gfxfontlib.swf`, `SharedWillowComponents/SharedWillowComponents.swf`, `SharedComponents/ConsoleComponents.swf`, `SharedWillowInventory/SharedWillowInventory.swf`, `UI_StatusMenu/StatusMenu.swf`).

### Verification and status

- **Status (`AGENTS.md` rule 7):** Every Scaleform conversion rule and the single-frame `defer_library_imports` Ruffle 0.7.1 workaround remain **UNVERIFIED** in the running game (local Ruffle workaround, not general Scaleform equivalence).
- **Automated tests & gates:**
  - `python tests/crate_edges_test.py`: verified `21/21 OK`.
  - `cargo test -p ow-assets --locked -j 8`: `153 passed; 0 failed; 7 ignored` (`0 warnings`).
  - `cargo test -p ow-assets --locked -j 8 swf_movie -- --ignored --nocapture` (with `OW_BL2_ROOT` set): `2 passed; 0 failed` (`installed_bl2_convert_hud_bundle_converts_all_five_movies` and `convert_status_menu_bundle_real_install`).
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD` and `python tools/leak_gate.py --strict --range origin/main..HEAD`: verified clean on the committed branch.
- **Visual / runtime validation:** not run on this `ow-assets` library lane (Ruffle GPU playback and StatusMenu driver belong to downstream `ow-host` lanes).
- **Real-game parity:** not run (`UNVERIFIED` in the running game).

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `crates/ow-container/`, `crates/ow-package/`, `src/`, and `crates/ow-host/` were untouched).
