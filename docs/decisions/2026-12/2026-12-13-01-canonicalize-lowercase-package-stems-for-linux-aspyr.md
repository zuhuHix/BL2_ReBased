## 2026-12-13: Canonicalize lowercase package stems for Linux Aspyr installs

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ASPYR-CASE` (`lane/linux-aspyr-canonical-package-casing`).

### Problem and scope

On Aspyr's native Linux Borderlands 2 install (`steamassets/willowgame/cookedpcconsole/`), cooked `.upk` filenames are all lowercase (`core.upk`, `engine.upk`, `willowgame.upk`, `sanctuary_p.upk`, `menumap.upk`, etc.). `Package::load` previously set `Package::name` directly from `path.file_stem()`, producing lowercase package stems such as `"engine"` and `"willowgame"`. Downstream reflection builds class paths from `pkg.name`, producing `"engine.Texture2D"`, `"engine.Settings.ESettingsDataType"`, and similar lowercase-prefixed class paths that failed case-sensitive checks in scene texture registration/decoding, material cooked-texture resolution, and datastore enum validation.

### What changed

1. **`crates/ow-package/src/package.rs`** (sensitive file per `AGENTS.md`):
   - Added `pub fn canonicalize_package_name(stem: &str, names: &[String]) -> String` and applied it to `pkg.name` in `Package::load` immediately after `Package::from_bytes`. `Package::from_bytes` and `Package::from_decoded` preserve explicit caller-supplied names unchanged.
   - If `stem` is empty or already contains any ASCII uppercase letter (Windows installs such as `"Engine"`, `"Sanctuary_P"`), it is returned unchanged.
   - If `stem` is all lowercase, `canonicalize_package_name` first searches `names` (the package's NameTable) for the first entry matching `stem` ignoring ASCII case that contains at least one ASCII uppercase letter; if none exists, it checks a 10-entry fallback table of well-known UE3/BL2 core script packages (`Core`, `Engine`, `WillowGame`, `GearboxFramework`, `GameFramework`, `GFxUI`, `AkAudio`, `IpDrv`, `OnlineSubsystemSteamworks`, `OnlineSubsystemPC`); otherwise it returns `stem` unchanged so synthetic lowercase fixtures keep their stem.
   - No container decoding, header parsing, table bounds, or `Reader` limits were modified or loosened.
2. **`crates/ow-world/src/world/datastore.rs`**:
   - Changed `int_data_type`'s check of `layout.path()` against `DATA_TYPE_ENUM` to ASCII case-insensitive (`eq_ignore_ascii_case`).
3. **`crates/ow-assets/src/scene.rs`**:
   - Added `pub fn is_texture_class(cls: &str) -> bool` (ASCII case-insensitive match over `TEXTURE_CLASSES`) and updated `Scene::decode_texture`, `Loader::cooked_material_textures`, and `Loader::texture` to match texture classes ASCII case-insensitively.
4. **`crates/ow-host/src/material.rs`**:
   - Updated all `scene::TEXTURE_CLASSES`, `Engine.Texture2D`, and `Engine.TextureCube` comparisons to use `scene::is_texture_class` / `eq_ignore_ascii_case`.

### Verification and status

- **Automated synthetic tests (Windows, `CARGO_PROFILE_DEV_DEBUG=0`, Temurin JDK `21.0.13+9`):**
  - `cargo test -p ow-package -p ow-assets -p ow-world`: `ow-assets` `194 passed; 0 failed; 20 ignored`, `ow-package` `86 passed; 0 failed; 1 ignored`, `ow-world` `1090 passed; 0 failed; 7 ignored` (including new synthetic unit tests for `canonicalize_package_name`, `Package::load` lowercase stem recovery, and `is_texture_class`).
  - `cargo test -p ow-host --lib material`: `36 passed; 0 failed; 2 ignored` (including a new synthetic unit test verifying lowercase `engine.Texture2D` cooked diffuse/normal/emissive/specular resolution).
  - `cargo check --workspace --all-targets`: passed with `0` warnings.
  - `python tests/crate_edges_test.py`: `21 passed; 0 failed` (`OK`).
- **Installed-package differential check (Windows BL2 install, Rust `ow-package` reader):**
  - `python tools/verify_packages.py --reader target/debug/ow-package.exe`: `9/9` code packages match decoded bytes, counts, and export fields; `3,339/3,339` class bodies exact.
- **Linux Aspyr runtime and live real-game parity:** **UNVERIFIED** from this Windows worktree (no Linux Aspyr host run or live `bl-sdk` session was executed here; NameTable self-entry recovery and core fallback rules are checked on synthetic lowercase fixtures only).

### Sensitive files touched

- `crates/ow-package/src/package.rs`: added post-parse `canonicalize_package_name` call in `Package::load` only; bounds, offsets, and container validation are untouched.
