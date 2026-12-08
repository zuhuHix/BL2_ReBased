## 2026-12-08: Native UE3 SwfMovie extraction and Scaleform GFX/CFX-to-FWS converter (Track U1)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `U1-NATIVE-SWFMOVIE-CONVERT` (Track U Wave 1, on `origin/main` `03bf15091`).

### Scope

Ports the project's clean-room `GFxUI.SwfMovie` extraction and Scaleform `GFX`/`CFX` -> standard uncompressed `FWS` SWF conversion pipeline (`tools/extract_swfmovie.py`, `tools/gfx_compacted_font.py`, `tools/gfx_to_swf.py`, `tools/prepare_hud_icons.py`) natively into `crates/ow-assets/src/swf_movie.rs`, enabling `ow-host --play` to load Borderlands 2's real `UI_HUD.HUD` Flash movie and its shared libraries directly from the player's installed `.upk` packages in memory with zero Python scripts, zero pre-extracted files on disk, and zero new third-party crates.

Owned files only:
- `crates/ow-assets/src/swf_movie.rs`
- `crates/ow-assets/src/swf_movie/tests.rs`
- `crates/ow-assets/src/lib.rs` (`+1` line: `pub mod swf_movie;` after `pub mod gestalt_mesh;`)
- This decision file (`docs/decisions/2026-12/2026-12-08-NNN-native-swfmovie-converter.md`)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, `src/`, `crates/ow-host/`, or `.github/assets/BL2_ReEngine-logo-512.png`.

### What changed

- `crates/ow-assets/src/swf_movie.rs`:
  - **Pure-Rust RFC 1950 / RFC 1951 zlib codec** (`zlib_decompress`, `zlib_compress_stored`): safe-Rust (`unsafe_code = "forbid"`) DEFLATE inflater supporting stored, fixed Huffman, and dynamic Huffman blocks with strict output caps (`MAX_DECOMPRESSED_SWF_BYTES = 64 MiB`) and Adler-32 verification via `ow_assets::png::adler32`, plus stored-block zlib encoding for `DefineBitsLossless2` bitmaps with zero third-party dependencies.
  - **`GFxUI.SwfMovie` extraction** (`find_swf_movie`, `extract_swf_movie`, `extract_swf_movie_with_offset`, `extract_swf_movie_textures`): decodes `RawData` byte arrays (verifying element count and `CFX`/`GFX`/`FWS`/`CWS` header signature), `SourceFile`, `ReferencedSwfs`, and `References` (`Texture2D` export indices) plus same-outer sibling `Texture2D` fallback, decoding mip 0 RGBA8 textures via `ow_assets::texture::read_texture`.
  - **Scaleform `GFX`/`CFX` -> `FWS` converter** (`convert_gfx_to_swf`, `convert_package_movie`, `extract_exported_fonts`, `load_localization`):
    - `DefineCompactedFont` (1005) -> `DefineFont3` (75): decodes `ui15`/`si15` bounds and contours, shared edge lists (bit 1), all 16 line/quadratic-curve edge types using exact integer scaling (`EM_SCALE = 80`, no float calls), kerning table filtering, graceful empty fallback + `skipped_glyphs` reporting for unsupported bit-0 glyphs, and `$Alias = Font Name` sample `DefineEditText` detection emitting `ExportAssets` (56) for font aliases (`$WillowBody`, `$WillowCompact`, `$WillowTechNumbers`).
    - `DefineExternalImage2` (1009) & `DefineSubImage` (1008) -> `DefineBitsLossless2` (36, format 5 premultiplied ARGB): ASCII case-insensitive texture lookup by file stem/export name, `[9, 0]` packed-atlas detection and atlas cropping, and transparent placeholder fallback for runtime-supplied `-nopack` slots.
    - `ImportAssets` (57) / `ImportAssets2` (71): backslash-to-slash URL normalization and font-only import inlining (emitting rebound `DefineFont3` + `ExportAssets` so Ruffle preloads nested library exports cleanly).
    - Localization (`load_localization`): reads UTF-16LE/BE and Latin-1 `*.int` files with `Patched*.int` overrides, rewriting `$File.Section.Key` tokens in `DefineEditText` (37) and AVM1 `DoAction` (12) / `DoInitAction` (59) `ConstantPool`/`Push` strings while re-measuring `Jump`/`If`/`DefineFunction(2)`/`With`/`Try` offsets and recursively converting `DefineSprite` (39) tag streams.
    - Drops remaining Scaleform-private tags (`>= 1000`) and reports counts in `ConvertReport`.
  - **High-level HUD bundle loader** (`convert_hud_bundle`, `HudSwfBundle`, `MovieConvertSummary`): converts all 5 BL2 HUD movies directly from `Startup.upk` and `WillowGame.upk` in memory (`gfxfontlib.swf`, `SharedWillowComponents/SharedWillowComponents.swf`, `SharedComponents/ConsoleComponents.swf`, `UI_HUD/HUD.swf`, `UI_HUD_AAIcons/AA-Siren.swf`) and populates `virtual_assets` (including `UI_HUD/gfxfontlib.swf` and `/ package/UI_HUD_AAIcons/AA-Siren`) with `HudSwfBundle::resolve_asset`.
- `crates/ow-assets/src/swf_movie/tests.rs`:
  - 9 synthetic CI-safe unit tests covering compacted fonts (lines, curves, shared contours, kerning, unsupported bit-0 fallback, `$Alias = Font Name` export), external images + packed atlas + sub-images + premultiplied ARGB + missing placeholder, import URL normalization + font-only inlining, `.int` localization (UTF-16LE + Latin-1 + `Patched*` override) + `DefineEditText`/`DoAction`/`DoInitAction`/`DefineSprite` + AVM1 offset re-measurement + misaligned-branch skip, synthetic `PackageBuilder` `SwfMovie` + sibling `Texture2D` extraction, stored/fixed/dynamic Huffman zlib decompression, `HudSwfBundle::resolve_asset`, and corrupt/truncated/bad-magic error handling.
  - 1 `#[ignore]` installed-game test (`installed_bl2_convert_hud_bundle_converts_all_five_movies`) validating all 5 real BL2 HUD movies against the player's installed packages.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, base `origin/main` `03bf15091`):
  - `$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"; $env:CARGO_PROFILE_DEV_DEBUG = '0'`
  - `cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,489 passed / 0 failed / 67 ignored` across 48 test suites (0 warnings; +9 synthetic unit tests and +1 ignored installed-game test over baseline `5,480 / 0 / 66`).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: verified after commit (`0 error(s), 0 warning(s)`).
  - `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified after commit (only literal `NNN` placeholder warning expected before hub numbering).
- Installed-game extraction/conversion check (`cargo test -p ow-assets --locked -j 8 -- --ignored swf_movie --nocapture`, 1 passed / 0 failed in 0.64s against installed Borderlands 2):
  - `gfxfontlib.swf` (`UI_FontsEn.FontsEn`, `Startup.upk`): 67,711 bytes, ver 8, 3 fonts (565 glyphs, 38 bit-0 skipped), 1 dropped tag (`1000`).
  - `SharedWillowComponents/SharedWillowComponents.swf` (`WillowGame.upk`): 3,546,279 bytes, ver 9, 3/3 external images (2 atlases), 65 sub-images, 2 inlined fonts, 1 dropped tag (`1000`).
  - `SharedComponents/ConsoleComponents.swf` (`WillowGame.upk`): 66,324 bytes, ver 9, 2/2 external images (2 atlases), 33 sub-images, 1 dropped tag (`1000`).
  - `UI_HUD/HUD.swf` (`Startup.upk`): 4,262,932 bytes, ver 9, 25 external images (17 found, 8 transparent `-nopack` placeholders, 1 atlas), 164 sub-images, 1 local font (1 glyph, 0 skipped), 5 inlined fonts, 40/40 localized tokens (`0` untranslated, `0` skipped), 1 dropped tag (`1000`).
  - `UI_HUD_AAIcons/AA-Siren.swf` (`Startup.upk`): 11,265 bytes, ver 11, 1/1 external image (`AA-Siren_I1`), 1 dropped tag (`1000`).
- Visual validation: not run on this Wave 1 library lane (Ruffle GPU playback and visual verification belong to downstream Wave 2/3 lanes in `ow-host`).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). Every observed Scaleform tag layout and conversion rule (`DefineCompactedFont` 1005, `DefineSubImage` 1008, `DefineExternalImage2` 1009, `[9, 0]` packed-atlas marker, font alias detection, font-only import inlining, `.int` token substitution) remains **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, `src/`, and `crates/ow-host/` were not modified).
