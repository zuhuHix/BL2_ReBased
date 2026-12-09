## 2026-12-09: Wire live 3D weapon and gear thumbnails into PlayDrawer inventory

AI-assisted (Antigravity / Gemini 4 Neon). Lane `VP-INV3` (`lane/vp-inv3-wire-live-inventory-thumbs`).

### Scope

Wires `crates/ow-host/src/inventory_thumbs.rs` (`WeaponThumbRenderer`, `InventoryThumbCache`, `InventoryThumbCompositor`, and a new lazy `InventoryThumbLayer`) directly into `PlayDrawer::encode` and `PlayDrawer::shoot` (`crates/ow-host/src/play.rs`, `crates/ow-host/src/main.rs`) so every occupied Equipped and Backpack cell in live `--play` native `UI_StatusMenu.StatusMenu` renders its real comic-inked 3D Borderlands 2 Gestalt weapon thumbnail or 4x4-supersampled rarity-tinted gear icon inside the 11-degree ECHO-tilted Scaleform cell frames, pixel-perfectly occluded behind `mainCard` and `compareCard`, with zero startup or closed-inventory overhead.

Owned files touched only:
- `crates/ow-host/src/inventory.rs`
- `crates/ow-host/src/inventory_movie.rs`
- `crates/ow-host/src/inventory_thumbs.rs`
- `crates/ow-host/src/play.rs`
- `crates/ow-host/src/play/tests.rs`
- `crates/ow-host/src/main.rs`
- `docs/decisions/2026-12/2026-12-09-19-wire-inventory-3d-thumbnails.md` (new)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `README.md`, `AGENTS.md`, or any existing decision file.

### What Changed

1. **Open-inventory `LoadoutSlot` exposure (`crates/ow-host/src/inventory.rs`):**
   - Added `pub weapon_slots: BTreeMap<u64, LoadoutSlot>` and `InventoryOverlayView::weapon_slot(&self, item_id: u64)` populated only inside `InventoryState::build_overlay_view` (which returns `None` while closed, keeping `0.0 ms` closed-inventory cost), keyed by `InventoryItemCardView::id` for all equipped (`1..=4`) and backpack weapons so `PlayDrawer` can lazily assemble each weapon's exact 3D Gestalt mesh and `Master_Gun` material.

2. **Lazy `InventoryThumbLayer`, runtime RGBA upload guard, and `PlayDrawer` / `main.rs` wiring (`inventory_thumbs.rs`, `play.rs`, `main.rs`):**
   - Added runtime dimension and byte-length validation in `upload_rgba_thumb_texture` (`Result<wgpu::Texture, String>` guarding `width == 0 || height == 0 || expected != Some(rgba.len())` cleanly without panicking in release builds), `InventoryThumbCache::peek`, and `InventoryThumbCache::get_or_render_weapon_with`.
   - Added `InventoryThumbLayer`, `scale_stage_rect`, and `inset_cell_rect` (clearing the left rarity bar, right Favorite/Junk mark, and frame bevels).
   - Passed `cooked: Option<PathBuf>` via `PlayDrawer::with_cooked` from `main.rs` (`None` in headless/synthetic tests). `PlayDrawer::inventory_thumbs` stays completely `None` until the first frame `Snapshot::inventory_ui.is_some()` AND `WindowedUiLayer::is_bl2_inventory_ready()`, avoiding GPU allocations at startup and skipping all CPU/GPU work when inventory is closed.
   - Reuses `PlayDrawer`'s existing `weapon_builder` (sharing the already-loaded Sanctuary `DefStore`, `ObjectSpace`, `Scene`, `MaterialLibrary`, and base-mesh cache so first-open rendering never re-opens `WillowGame.upk` per weapon), falling back to a single lazily-opened `ThumbPackageContext` when only `cooked` is supplied, and to `render_weapon_fallback_rgba` when packages/Gestalt parts are absent.
   - Composites all visible cell thumbnails in one `InventoryThumbCompositor::encode` pass immediately after `WindowedUiLayer::encode_with_bl2_ui` in both `PlayDrawer::encode` and `PlayDrawer::shoot` (`--screenshot`), applying scaled `backpack_clip_rect` to backpack cells and scaled `card_occluders` across all cells so `mainCard` and `compareCard` stay unobstructed.

3. **Native `StatusMenu` projection alignment, level parity, and VP-INV1 review polish (`inventory_movie.rs`, `play.rs`):**
   - Discovered during live Sanctuary visual inspection that `UI_StatusMenu/StatusMenu.swf` has a native SWF stage rect of `990x665` (`19800x13300` twips), which Ruffle stretches to `1280x720` under `UiScaleMode::ExactFit` before `UiCompositor` applies `Menu3dTilt`. Added `project_status_menu_bounds` (`990x665 -> 1280x720 -> Menu3dTilt`) and `project_card_occluder_to_stage` (trimming ~4.5% outer glow horizontally and expanding `y` by `14 px` to cover the top level banner and bottom price plate), and refreshed backpack cell bounds in `refresh_visual_layout` so thumbnails and occluders align to the pixel across Equipped, Backpack, and Compare layouts (`UNVERIFIED` host approximation).
   - Clamped effective inventory `player_level` in `PlayWorld` to `.max(DEFAULT_LOADOUT_LEVEL)` (`8`) so Maya's own Level 8 starter weapons and gear display in BL2 blue rather than red over-level warning when `GameplayWorld` starts at `ExpLevel = 1` (`UNVERIFIED` host stand-in).
   - Updated `Bl2InventoryDriver::update_tooltips` to match `play.rs`'s real keybinds (`[E/Enter] Equip`, `[C] Compare`, `[G] Drop`, `[Q/PgDn] Sort` / `[Q/PgUp/PgDn] Sort`, `[V] Fav  [X] Junk`, `[Esc] Close` / `[Esc] Cancel`) and clamped `extra = (text_height - FUN_STATS_OVERLAP).max(0.0)` in `fit_fun_stats`.

### Verification and status

All thumbnail framing, cell insets, card occluder glow trims, `990x665 -> 1280x720` projection mapping, tooltips text, and Level 8 starter level clamping are host presentation approximations and remain **UNVERIFIED** in the running game (`AGENTS.md` rule 7; no live `bl-sdk` session was run on this lane).

- **Automated workspace shape check (`python tests/crate_edges_test.py`):** `21 passed; 0 failed` (`OK`).
- **Automated unit tests (`cargo test -p ow-host --locked -j 8`, Windows, Temurin JDK 21, `CARGO_PROFILE_DEV_DEBUG=0`):** `489 passed; 0 failed; 63 ignored` (`0` warnings), including new unit tests for open-only `weapon_slots`, lazy `PlayDrawer` startup, `scale_stage_rect`/`inset_cell_rect`, `project_status_menu_bounds`/`project_card_occluder_to_stage`, and `upload_rgba_thumb_texture` runtime bounds refusal.
- **Automated GPU ignored tests (with `OW_BL2_ROOT` set):** `inventory_thumbs::tests` `2 passed; 0 failed` and `inventory_movie::tests` `1 passed; 0 failed` (`0` wgpu validation errors).
- **Live Sanctuary `--play` visual inspection (`target/release/ow-host.exe --map Sanctuary --play --size 1280x720`, NVIDIA GeForce RTX 5070 Ti Vulkan, `0` wgpu validation errors across all 3 runs, `stops 0`):** Visually inspected `vp_inv3_equipped_end.png`, `vp_inv3_backpack_end.png`, and `vp_inv3_compare_end.png` in scratch storage. The initial capture exposed the `990x665 -> 1280x720` stage-scale offset and `player_level = 1` red card tint; after fixing both and re-capturing, visual inspection confirmed all 4 equipped 3D weapons, 4 equipped gear icons, 3 backpack 3D weapons, and 2 backpack gear icons sit cleanly inside their tilted cell frames, `mainCard` and `compareCard` are crisp BL2 blue with zero thumbnail bleed-through, and bottom tooltips match `play.rs` keybinds.
- **Leak and decision checks:** `python tools/decisions_index.py --check --baseline origin/main --at HEAD` and `python tools/leak_gate.py --range origin/main..HEAD` run on the final commit before push.
- **Real-game live parity:** not run (`UNVERIFIED`).

### Sensitive files touched

None.
