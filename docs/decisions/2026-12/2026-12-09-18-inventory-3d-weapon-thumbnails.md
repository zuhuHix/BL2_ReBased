## 2026-12-09: Inventory 3D weapon thumbnails, anti-aliased gear icons, and occlusion-aware cell compositor

AI-assisted (Antigravity / Gemini 4 Neon). Lane `VP-INV2` (`lane/vp-inv2-3d-weapon-and-gear-thumbnails`).

### Scope

Adds a self-contained, zero-overhead-when-closed 3D Borderlands 2 Gestalt weapon thumbnail renderer, 4x4-supersampled anti-aliased gear and fallback weapon icon rasterizer, bounded lazy LRU GPU cache, and occlusion-aware GPU cell compositor in `crates/ow-host/src/inventory_thumbs.rs` (exported via `crates/ow-host/src/lib.rs`) so equipped and backpack cells in `UI_StatusMenu.StatusMenu` can display real shaded 3D renders of rolled weapons alongside crisp rarity-tinted gear icons.

Owned files touched only: `crates/ow-host/src/inventory_thumbs.rs` (new), `crates/ow-host/src/lib.rs` (`pub mod inventory_thumbs;` export only), and this decision file. No edits were made to `ui.rs`, `inventory_movie.rs`, `play.rs`, `play/ui_layer.rs`, `overlay.rs`, `viewmodel.rs`, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, or any existing decision file.

### What Changed

1. **Offscreen 3D BL2 Weapon Thumbnail Renderer (`WeaponThumbRenderer`, `compute_weapon_thumb_framing`, `studio_weapon_lighting`):**
   - Reuses `crate::viewmodel::assemble_weapon_slot_visual` (`ow_assets::gestalt_mesh`) and `crate::anim::gpu::SkinnedMesh::new_with_specs` (`Master_Gun` multi-region paint shading, tangent-space normal maps, emissive masks, comic ink contours) without editing `viewmodel.rs`.
   - Computes exact bind-pose skinned vertices on CPU, aligns BL2 weapon axes (`-Y` barrel forward -> `+X` right, `+Z` up via `native_weapon_bone_alignment()`) with a `+6°` nose-up pitch tilt and side-3/4 telephoto perspective camera (`26°` vertical FOV, `-102°` yaw, `-8°` pitch), solves exact perspective distance over every vertex to fit inside `±0.90` NDC (~10% margin) with 3 iterations of optical NDC recentering so pistols, SMGs, shotguns, assault rifles, snipers, and rocket launchers fill `256x112` cells cleanly with zero clipping (`UNVERIFIED` host presentation framing).
   - Renders into a single reusable `512x224` 2x-supersampled `Rgba8UnormSrgb` + `Depth32Float` reverse-Z scratch target (`Clear(TRANSPARENT)`, `Clear(0.0)`) and resolves down to `256x112` via an alpha-weighted 2x2 WGSL downsample shader (`SSAA_RESOLVE_SHADER`) so silhouette edges are anti-aliased with zero dark-halo fringing (`UNVERIFIED`).
   - Applies a studio `Lighting` preset (warm upper-front-left key, cool ECHO sky rim, lifted underside fill) and caches decoded base Gestalt `NativeSkeletalMesh`es across renders (`UNVERIFIED`).

2. **Pure-Rust 4x4-Supersampled Anti-Aliased Gear & Fallback Weapon Icons (`render_gear_icon_rgba`, `render_weapon_fallback_rgba`):**
   - Pure-Rust 4x4 stratified SDF/polygon rasterizer (zero external crates, zero `unsafe`, zero `mul_add`, deterministic `ow_core::num` math) producing `160x120` sRGB RGBA8 icons for `Shield`, `GrenadeMod`, `ClassMod`, and `Relic`, and `256x112` right-facing fallback silhouettes for all 6 `WeaponFamily` archetypes derived from the original placeholder shapes in `tools/hud_overlay/inventory.js` with metallic bevel shading, comic ink outlines, and rarity-colored rim accents (`UNVERIFIED` placeholder art).

3. **Bounded Lazy LRU Thumbnail Cache (`InventoryThumbCache`, `ThumbKey`, `CachedThumb`):**
   - Zero GPU allocations on construction / while inventory is closed.
   - Deterministic `BTreeMap<ThumbKey, CachedThumb>` (`O(log N)` hit lookup, `0.0 ms` GPU render cost on cached frames) covering item id, Gestalt assembly fingerprint, skin material, part vector override hash, kind, and quantized rarity RGB.
   - Bounded capacity (default `64` textures, ~7 MiB VRAM cap) with deterministic LRU eviction and per-frame miss render throttling (`begin_frame(max_renders_per_frame)`).

4. **Occlusion-Aware GPU Cell Compositor (`InventoryThumbCompositor`, `ThumbDrawItem`, `contain_fit_rect`):**
   - Single lightweight `wgpu::RenderPipeline` (`LoadOp::Load`, straight alpha blending, no depth, handling both sRGB and linear target formats matching `UiCompositor` conventions).
   - Preserves intrinsic thumbnail aspect ratio via `contain_fit_rect`, clips each cell to its optional `clip_rect_px` (scroll viewport), and passes up to `2` screen-space `card_occluders_px` (`mainCard.bkgd`, `compareCard.bkgd`) in a 64-byte uniform buffer so the WGSL fragment shader discards any pixel inside an overlapping ItemCard or outside `clip_rect_px` after sampling in uniform control flow (`UNVERIFIED`).

### Verification and status

All camera framing, studio lighting, 2x SSAA resolve, 4x4 SDF placeholder icon shapes, cache sizing, and compositor occlusion approximations are clean-room host choices and remain **UNVERIFIED** in the running game (`AGENTS.md` rule 7; no live `bl-sdk` session was run on this lane).

- **Automated workspace shape check (`python tests/crate_edges_test.py`):** `21 passed; 0 failed` (`OK`).
- **Automated unit tests (`cargo test -p ow-host --locked -j 8`, Windows, Temurin JDK 21, `$env:CARGO_PROFILE_DEV_DEBUG = '0'`):** `484 passed; 0 failed; 63 ignored` (`0` warnings), including 5 new synthetic tests in `inventory_thumbs::tests`.
- **Automated GPU + real-install proof & visual inspection (`cargo test -p ow-host --locked -j 8 --lib inventory_thumbs::tests -- --ignored --test-threads=1 --nocapture`, `OW_BL2_ROOT="C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"`):** `2 passed; 0 failed`, `0` wgpu validation errors. Rendered all 7 starter weapons (Vladof Resolute Dart pistol, Dahl Smooth SMG, Jakobs Filled Scarab AR, Tediore Top-notch Octo shotgun, Hyperion Operational Fremington's Edge sniper, Tediore Rocket Speed Bunny launcher, Maliwan Inflammatory Aegis elemental pistol) in live 3D `Master_Gun` + comic ink, all 4 anti-aliased gear icons, 1 fallback sniper silhouette, and a half-overlapping ItemCard occluder onto a 1280x720 dark ECHO contact sheet in scratch storage. Visual inspection confirmed all 7 3D weapons are upright, right-facing, tightly framed, textured, and cleanly occluded, and caught an initial horizontal mirror bug on the 2D fallback weapon silhouettes plus minor Shield crest / Grenade lever polish — fixed and re-verified on a fresh render.
- **Leak and decision checks:** `python tools/decisions_index.py --check --baseline origin/main --at HEAD` (`OK`) and `python tools/leak_gate.py --range origin/main..HEAD` (`0 errors, 0 warnings`) run on the final commit before push.
- **Real-game live parity:** not run (`UNVERIFIED`).

### Sensitive files touched

None.
