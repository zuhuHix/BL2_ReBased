## 2026-12-31: Wave 8 Pause Menu flat full-screen backdrop and SM3 shadow fogsheet retention

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

During the Wave 8 live GPU visual audit of the first hour of Borderlands 2 against real-game reference captures:

1. **Pause Menu bottom-left diagonal undimmed wedge (`local/realgame/full_parity_ref/03_real_pause_menu.png`):**
   - `TitleMenusClik.swf` draws `menu.pauseMenuDeco` (the full-screen semi-transparent dark backdrop) inside the same offscreen texture as `menu.inner`.
   - `PlayUiLayer::encode_pause` composites the left 45% column (`0..576` px on `1280x720`) through 3D Y-axis perspective tilt (`4.0°` header / `15.0°` list) while keeping the right 55% column flat (`0.0°`).
   - Tilting `menu.pauseMenuDeco` inside the `15.0°` scissor band lifted the backdrop's bottom edge diagonally from `y = 718` at `x = 114` up to `y = 678` at `x = 575` (and exposed a 2 px undimmed strip at `y = 0`), producing a visible undimmed light-grey triangle at the bottom-left of the Pause Menu that is absent in the real game.
2. **Untextured SM3 shadow fogsheets (`Common_Meshes.FogSheets.Mat_Fogsheet`):**
   - `Mati_FogsheetShadowThick`, `Mati_FogsheetShadowMedium`, and `Mati_FogsheetShadowThicker` carry `Blend::Translucent`, `DiffuseSource::None`, `Color = (0, 0, 0)`, `Opacity > 0.0`, and compiled SM3 shaders (`FMaterialResource` GUIDs).
   - `SceneRenderer` already routes untextured `Blend::Translucent` slots into `untextured_twa` -> `TwaBatchAction::KeepSm3Only` (`Sm3PassKind::Translucent` with `ALPHA_BLENDING` and `SceneDepthTexture`, pruning cleanly if SM3 fails to bind), but `DrawPlan::build_lit_excluding` skipped all untextured `Blend::Translucent` slots via `blended_skipped` before they reached `Sm3RuntimeScene`.

### Decision

1. **Separate `menu.pauseMenuDeco` into a flat cached backdrop layer for `encode_pause` (`crates/ow-host/src/pause_movie.rs`, `crates/ow-host/src/play/ui_layer.rs`):**
   - Expose `Bl2PauseMovieDriver::has_pause_deco(&self) -> bool` backed by `optional_clips.has_pause_deco` (probed via `_name`/`_x` during boot, since Flash `MovieClip` references return `Undefined` directly across `get_variable`).
   - In `PlayUiLayer::render_pause`, when `has_pause_deco` is true and the cached backdrop is absent/resized (or settling), snapshot `menu.pauseMenuDeco` alone (`menu.inner._visible = false`) into `cached_pause_backdrop` via GPU `copy_texture_to_texture`, then hide `menu.pauseMenuDeco._visible` only for the foreground `menu.inner` render and restore it immediately afterward.
   - In `PlayUiLayer::encode_pause`, composite `cached_pause_backdrop` flat across the full viewport before the 3-band tilted `menu.inner` composite (leaving `encode_front_end` / `Menumap` untouched).
2. **Retain SM3-backed `Mat_Fogsheet` shadow slots in `DrawPlan` (`crates/ow-host/src/draw.rs`):**
   - Add `is_sm3_translucent_fogsheet_slot(slot: &MaterialSlot) -> bool` returning `true` only for `Blend::Translucent` slots referencing `Common_Meshes.FogSheets.Mat_Fogsheet` with a live SM3 shader GUID (`sm3_material_id` or `sm3_base_material_id`) and positive/finite `Opacity`.
   - Exempt matching slots from `DrawPlan`'s untextured `blended_skipped` drop so `SceneRenderer` binds them via `untextured_twa` -> `TwaBatchAction::KeepSm3Only` (and prunes them if SM3 fails to bind, preventing any solid opaque fallback quad).

### Verification

- **Verified against real-game reference:** Pause Menu flat full-viewport dimming matches `03_real_pause_menu.png`; live GPU `Sanctuary_P` Pause Menu (`01_pause_menu_end.png`) shows uniform `(50, 50, 50)` shading across `x = 560..600, y = 680..719` and `(22, 34, 44)` at `y = 0` (eliminating the `(104, 107, 105)` bottom-left undimmed triangle and `(44, 68, 89)` top sliver), and live GPU `Menumap` (`03_menumap_end.png`) shows zero Front-End regression.
- **Host / SM3 check (`UNVERIFIED` live shadow-density parity):** Live GPU `Glacial_P` (`01_glacial_ref03.log`) binds both `Mati_FogsheetShadowThick` and `Mati_FogsheetShadowMedium` via SM3 (`209/217 -> 211/217`, `blended_skipped 14 -> 11`, `37 -> 40` blended instances), and `Sanctuary_P` `ref_05` renders shadow alcoves cleanly with zero hard quad artifacts.
- **Synthetic unit tests:** Added `draw::l6_7_tests::sm3_translucent_shadow_fogsheet_is_retained_while_uncompiled_or_zero_opacity_stays_skipped` verifying SM3-backed shadow fogsheets are retained while uncompiled and zero-opacity fogsheets stay skipped.
