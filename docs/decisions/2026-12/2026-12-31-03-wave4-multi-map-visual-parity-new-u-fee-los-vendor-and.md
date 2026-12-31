## 2026-12-31: Wave 4 multi-map visual parity (New-U fee sync, enemy LOS, vending faceplates, Golden Chest prompt) and ORACLE-LIVE-3 post-process shader audit

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Following the Wave 3 `Glacial_P` / `Menumap` / HUD parity fixes, a live GPU 1280×720 visual audit across
`Sanctuary_P`, `SouthernShelf_P`, `Ice_P`, and `Glacial_P` (11 scripted captures) plus an executable/shader
verification of the `ORACLE-LIVE-3` `Glacial_P` `final` vs `nopost` post-process discrepancy identified four
concrete host defects and confirmed that the existing post-process shader formulas match the game binary.

### Changes

1. **New-U Reconstruction dialog fee synchronization (`crates/ow-host/src/down.rs`, `crates/ow-host/src/play/simulation.rs`):**
   - `HostPlayDownRuntime::take_respawn_cost_notice()` formatted `RespawnCostNotice::body` with the half-up
     fee (`$88` on `$1250`), after which `PlayWorld` charged the floored 7% fee (`$87`), updated
     `notice.fee = 87`, and pushed the notice without re-formatting `notice.body`. The left `Reconstruction`
     panel therefore read `Fee: $88` while the right red currency popup read `-$87`.
   - Added `HostPlayDownRuntime::respawn_dialog_strings(&self)` and re-formatted `notice.body` from the exact
     charged `floored_fee` so both UI readouts always agree to the dollar (`UNVERIFIED` whether the live game
     uses floor vs half-up on odd `.5` balances; internal host UI consistency is verified).

2. **Line-of-sight guard for `early_campaign` enemy target/boss HUD bars (`crates/ow-host/src/play/world_impl_a.rs`):**
   - `PlayWorld::select_early_campaign_enemy_hud_bars` previously checked only crosshair cone angle and distance,
     unlike `select_enemy_hud_bars` in `combat.rs`.
   - Routed `early_campaign` crosshair targeting through `enemy_aim_dot_and_los` and added
     `has_clear_los_to_point` for uninjured boss-bar discovery so solid walls/cliffs block target nameplates
     (`UNVERIFIED` host stand-in LOS rule).

3. **Sanctuary Golden Chest prompt grammar, facing/LOS cone, and cooked anchor (`crates/ow-host/src/play/world_impl_b.rs`):**
   - Fixed singular/plural formatting (`[E] OPEN GOLDEN CHEST (1 KEY)` vs `(N KEYS)`).
   - Anchored `golden_chest_pos` to the cooked `LootContainerKind::GoldenChest` position when present in
     `loot_containers` (retaining the Fast Travel station offset fallback for synthetic scenes).
   - Added a forward-facing cone (`dot >= 0.45` beyond `48 uu`) and world LOS check to
     `sanctuary_living_world_interact_prompt` so spawning at Sanctuary Fast Travel facing away down the hallway
     does not leak an off-screen Golden Chest prompt (`UNVERIFIED` host interaction tuning).

4. **Vending machine faceplate textured self-illumination (`crates/ow-host/src/vendors.rs`):**
   - `VendorsState::append_to_draw_plan` previously set `emissive_color = [0.16, 0.16, 0.16]` with empty
     `emissive_candidates`, causing the renderer to sample white fallback emissive and add uniform flat grey
     haze across dark pixels of `VendFaceplate_MarcusWeap_Dif` / Ammo / Zed screens.
   - Bound `face_tex_key` to `emissive_candidates` when present (and zeroed `emissive_color` when absent) so
     dark poster borders remain deep black while lit artwork retains subtle screen glow (`UNVERIFIED` host
     material calibration).

5. **ORACLE-LIVE-3 `Glacial_P` post-process shader audit (no code change; preserved exact formulas):**
   - Own-words verification against `Borderlands2.exe` and `GlobalShaderCache-PC-D3D-SM3.bin` confirmed that
     `crates/ow-host/src/postprocess.rs` and `crates/ow-host/src/global_sm3.rs` already implement the game's
     customizable tonemapper, 16³ color-grading LUT blender, and one-layer height-fog equations verbatim.
   - The recorded `local/realgame/oracle_v3_passes/` `ref_01`/`ref_03` `final` vs `nopost` telemetry behaves
     like gamma-only output (only edge-detection outlines changed when toggling post-process in that capture),
     which remains `UNVERIFIED` pending a live D3D9 / RenderDoc pass capture. Kept `ow-host`'s exact equations
     intact rather than introducing an unverified hack.

### Verification

- **Synthetic unit tests (automated):**
  - `wave4_respawn_cost_notice_body_matches_floored_fee_exactly`
  - `wave4_early_campaign_enemy_hud_bar_blocks_wallhack_through_solid_rock`
  - `wave4_sanctuary_golden_chest_prompt_grammar_and_facing_cone`
  - Strengthened `append_to_draw_plan_assigns_per_kind_mics_faceplates_and_skips_black_market`
- **Live GPU 1280×720 visual re-verification (real install, host run — not live-game parity):**
  - `Sanctuary_P` Marcus vending faceplate (`02_sanctuary_vendor_3d`): dark contrast restored, zero grey washout.
  - `Sanctuary_P` ReRez (`04_sanctuary_rerez` at `0.15 s`): cyan Maya digistruct at Fast Travel station, zero stray Golden Chest prompt.
  - `Sanctuary_P` Respawn cost (`05_sanctuary_respawn_cost`): Left `Fee: $87` matches Right `-$87` / `$1,163`, zero stray prompt.
  - `Sanctuary_P` Weapon Chest (`08_sanctuary_chest_loot` at `2.6 s`): opened Hyperion chest emits vertical golden-orange Legendary loot beam.
- **Unverified items:** live-game parity for floored vs half-up New-U fee rounding, host LOS ray radius, Sanctuary Golden Chest interact cone angle, vending faceplate emissive scale, and the `ORACLE-LIVE-3` live D3D9 post-process pass order remain `UNVERIFIED`.
