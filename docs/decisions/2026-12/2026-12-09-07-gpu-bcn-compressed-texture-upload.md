## 2026-12-09: GPU-native BC1/BC3 compressed texture upload for `ow-host`

AI-assisted (Antigravity / Gemini 4 Neon). Lane `P3` (`lane/p3-gpu-bcn-texture-upload`).

### Scope

Uploads Borderlands 2 `PF_DXT1` and `PF_DXT5` resident mip chains (including `Texture2D`, `LightMapTexture2D`, and
`ShadowMapTexture2D` exports) directly to the GPU as native `Bc1RgbaUnorm` / `Bc1RgbaUnormSrgb` and `Bc3RgbaUnorm` /
`Bc3RgbaUnormSrgb` block-compressed textures when the adapter offers `wgpu::Features::TEXTURE_COMPRESSION_BC`, skipping
CPU DXT decompression while preserving exact RGBA8 fallback for non-BC adapters, non-4x4-aligned base mips, and
uncompressed `PF_A8R8G8B8` / `PF_G8` textures.

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `src/`, `crates/ow-host/src/app.rs`, `crates/ow-host/src/draw.rs`,
`crates/ow-host/src/play/ui_layer.rs`, `crates/ow-host/src/sanctuary_pillar.rs`, `SceneRenderer::encode_with`,
`GpuBatch`, `TextureAsset`, `TextureMip`, `read_texture`, `read_lighting_texture`, or `ParityMode::Reference`.

### Motivation

Before this lane, `ow-host` decoded every `PF_DXT1` / `PF_DXT5` texture export in `Sanctuary_P` to uncompressed RGBA8
on the CPU and uploaded `495` textures totalling `2,246,805,996` bytes (`2.25 GB` of VRAM) in `2,828–3,126 ms`, causing
slow map startup and early `~90–113 ms` GPU residency/paging spikes.

### What Changed

- **Additive GPU-native BC1/BC3 reader in `crates/ow-assets/src/texture.rs`:**
  - Kept `TextureAsset`, `TextureMip`, `read_texture`, and `read_lighting_texture` 100% unchanged for C++ parity and
    existing callers.
  - Added `CompressedFormat` (`Bc1`, `Bc3`), `CompressedMip`, `CompressedTextureAsset` (with `to_rgba()` CPU fallback),
    `GpuTexture` (`Rgba(TextureAsset)` | `Compressed(CompressedTextureAsset)`), `read_texture_for_gpu`, and
    `read_lighting_texture_for_gpu`.
  - Shared header/record parsing and payload reading so `read_texture_for_gpu` and `read_lighting_texture_for_gpu`
    enforce the exact same bounds, bulk flags, LZO decode, `DecodedSize`, `CompressedLimit`, `TextureDimensions`,
    `DxtSize`, `DecodedLimit`, trailer, and `NoResidentMip` checks as `read_texture` / `read_lighting_texture` without
    loosening any check.
  - Added allocation-free alpha checks `bc1_has_alpha_below_255` and `bc3_has_alpha_below_255` matching CPU `dxt()`
    pixel-for-pixel (including partial edge blocks and BC3's 6-value/8-value alpha palette rules) so translucent
    material screening (`translucent_without_alpha`) runs directly on compressed blocks with zero RGBA allocation.
- **Adapter feature opt-in in `crates/ow-host/src/gpu.rs`:**
  - `Gpu::new` requests `wgpu::Features::TEXTURE_COMPRESSION_BC` whenever `adapter.features()` advertises it; adapters
    without BC support request `wgpu::Features::empty()` and fall back cleanly to RGBA8.
- **Direct BC1/BC3 upload in `crates/ow-host/src/render.rs` (and additive `with_gpu_textures` wiring in `play.rs` and `main.rs`):**
  - Kept `TextureSource` and `SceneRenderer::new` signatures unchanged.
  - Added `GpuTextureSource`, `bc_mip_chain` (requiring 4x4-aligned base mip `width >= 4`, `height >= 4`, both
    multiples of `4`, exact halving down to `1x1`, and exact per-mip block byte count), `upload_bc` (mapping diffuse
    and emissive maps to `Bc1RgbaUnormSrgb` / `Bc3RgbaUnormSrgb` and normal/cloud/lightmap/shadowmap textures to linear
    `Bc1RgbaUnorm` / `Bc3RgbaUnorm`, writing physical block-aligned copy extents `blocks_x * 4` by `blocks_y * 4` with
    `bytes_per_row = blocks_x * block_bytes` and `rows_per_image = blocks_y`), and `SceneRenderer::new_with_gpu_textures`.
  - Added optional `.with_gpu_textures(...)` builder methods on `SceneDrawer` and `PlayDrawer` so both `--map` and
    `--play` upload native BC1/BC3 textures into `SceneRenderer`, while `TerrainRenderer` and `BspRenderer` continue
    using `TextureSource` untouched.
  - Added `texture_or_lighting_for_gpu` in `crates/ow-host/src/main.rs` (serving baked `sanctuary_pillar` textures as
    `GpuTexture::Rgba` and package/TFC textures via `read_texture_for_gpu` / `read_lighting_texture_for_gpu`).

### Verification

- **Static & record checks:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Automated unit & GPU tests (Rust, Temurin JDK 21, 0 compiler warnings):**
  - `cargo test -p ow-assets -p ow-host --locked -j 8`: `ow-assets` `150 passed; 0 failed; 6 ignored`; `ow-host`
    `427 passed; 0 failed; 47 ignored` (including synthetic `PF_DXT1` / `PF_DXT5` `read_texture_for_gpu` vs
    `read_texture` round-trip parity, `bc1_has_alpha_below_255` / `bc3_has_alpha_below_255` vs CPU `dxt()` parity, and
    `bc_mip_chain` alignment/halving/truncation clamping).
  - `cargo test -p ow-host --locked -j 8 --lib render::tests -- --ignored --test-threads=1`: `9 passed; 0 failed` on
    NVIDIA GeForce RTX 5070 Ti (Vulkan, `0` `wgpu` validation errors), verifying native BC1/BC3 mip-chain upload
    (`56` bytes compressed vs `340` bytes RGBA8 for `8x8..1x1` BC1), pixel match against CPU RGBA8, compressed
    translucent alpha screening, and non-BC device RGBA8 fallback.
- **Installed-game runtime benchmarks & gates (release build under `tools/ue_lock.ps1`, RTX 5070 Ti Vulkan):**
  - `ow-host --map Sanctuary_P --frames 30 --size 1280x720`:
    - **Before:** `upload in 3,126 ms` (`2,828 ms` warm), `495 textures (2,246,805,996 bytes)` (`2.25 GB`).
    - **After:** `upload in 879.339 ms` (**3.22x–3.56x faster**), `495 textures (378,285,996 bytes)` (**378 MB**,
      **5.94x VRAM reduction / -83.2% / 1.87 GB saved**), `0` candidate textures failed, `0` lighting textures failed,
      `0` `wgpu` validation errors, `1` translucent slot skipped without alpha (unchanged), `30` frames presented (`0`
      skipped), median `16.715 ms`, p95 `17.231 ms`, max `21.995 ms` (early `~90–113 ms` residency spikes eliminated).
  - `ow-host --slice-gate --windowed`: `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`,
    `1,085` frames presented (`0` skipped), `1,880` draw calls, `ui_wgpu=true`, `618` UI compositor frames, `0` `wgpu`
    validation errors.
- **Visual sanity check:**
  - Captured ignored `local/p3_sanctuary_bc_check.png` (`Sanctuary_P`, `1280x720`, `378,285,996` texture bytes,
    `923.655 ms` upload): confirmed diffuse, emissive signs, masked chain-link fence alpha, normal maps, sky/clouds,
    baked lightmaps, and comic ink outlines render cleanly without BCn artifacts.
- **Real-game parity:** Not run in the original game on this lane (no `bl-sdk` session).

### UNVERIFIED Items

- Hardware BC1/BC3 sRGB vs. linear sampling and `LightMapTexture2D` / `ShadowMapTexture2D` channel encoding against the
  running Borderlands 2 D3D9 renderer remain **UNVERIFIED** (confirmed only for host GPU consistency against the
  previous CPU-decoded `dxt()` path).
- Terrain (`terrain_draw.rs`), BSP (`bsp_draw.rs`), and skinned viewmodel/pawn (`anim/gpu.rs`) texture uploads still
  use the existing RGBA8 `TextureAsset` path and are outside this lane's file scope.
