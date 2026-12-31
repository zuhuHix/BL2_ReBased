## 2026-12-31: Wave 10 — Floating World Weapon Card wiring, Ammo Dump 3D thumbnail budget & clean titles, New-U bottom-to-top digistruct sweep, and open Golden Chest prompt guard

AI-assisted (Antigravity / Gemini 4 Neon).

### Why

Live GPU audits across Sanctuary, Glacial, Southern Shelf, and Three Horns Divide (`local/scratch/wave10_audit/`) compared against real BL2 references (`04_real_vendor_ammo_buy.png`, `14_real_rerez_at_station.png`, `14b_real_rerez_late.png`) revealed four visual/UX parity gaps:

1. **Ammo Dump vendor trailing shelf row stuck on 2D white diamond + non-BL2 `(+amount)` title suffix:** `encode_vendor_3d_thumbs` used `DEFAULT_MAX_THUMBS_PER_FRAME = 1`, leaving row 6 (`Rocket Ammo`) on its fallback 2D Relic diamond when the menu settled; additionally, `vendors.rs` appended ` (+54)` / ` (+3)` to ammo titles whereas real BL2 (`04_real_vendor_ammo_buy.png`) shows clean titles (`Assault Rifle Ammo`, `Pistol Ammo`) with the round count in the body bullet.
2. **3rd-person New-U `ReMaterializing` rendered Maya as a uniform flat-cyan hologram silhouette:** `RerezMayaRenderer::prepare()` loaded Maya in `hologram = true` mode and ignored `vis.progress`, whereas live BL2 (`14_real_rerez_at_station.png`, `14b_real_rerez_late.png`) materializes Maya bottom-to-top with real textured body/head emerging beneath a glowing cyan digistruct scanline.
3. **In-world floating Ground Loot Weapon Card (`_root.__ow_weapon_card`) was never wired from `PlayUiLayer`:** `Bl2HudDriver::set_ground_loot_card` was implemented and unit-tested in `hud_movie` but `play/ui_layer.rs` only called `sync_ground_loot_card` (`p1.outerequip.equipcard`), omitting the full rarity-colored world item card.
4. **Already-open Sanctuary Golden Chest kept emitting `[E] OPEN GOLDEN CHEST (1 KEY)` over its popped loot tray:** `sanctuary_living_world_interact_prompt()` did not check whether the Golden Chest container had transitioned out of `LootContainerOpenState::Closed`.

### What changed

- `crates/ow-host/src/play/ui_layer.rs`: Added `WindowedUiLayer::ground_loot_card_snapshot_from_view` converting `HudGroundLootCardView` into `GroundLootCardSnapshot` (preserving BL2 rarity tier `0..=6`, level, cash value, stat compare deltas, element, and prompt) and wired `driver.set_ground_loot_card(...)` in both `set_hud_ground_loot_card` and frame-sync, plus synthetic test `ground_loot_card_snapshot_from_view_preserves_rarity_tier_and_compare_deltas`.
- `crates/ow-host/src/play/vendor_cards.rs`: Raised the per-frame vendor 3D thumbnail budget to `VENDOR_MAX_THUMBS_PER_FRAME = 8` in `encode_vendor_3d_thumbs` so all visible stock rows and Item of the Day render real 3D meshes immediately without fallback icons.
- `crates/ow-host/src/vendors.rs` & `crates/ow-host/src/vendors/tests.rs`: Removed the redundant ` (+amount)` title suffix on Ammo Dump stock items (`Pistol Ammo`, `SMG Ammo`, `Assault Rifle Ammo`, `Shotgun Shells`, `Sniper Ammo`, `Rocket Ammo`, `Grenade Ammo`).
- `crates/ow-host/src/anim/gpu.rs` & `crates/ow-host/src/play/rerez_maya.rs`: Added optional `SkinnedMesh::set_rerez_digistruct(Option<(f32, f32)>)` packed into reserved `fog_parity_extra.yz` (`0.0` disabled / bit-identical when `None`) with a bottom-to-top WGSL clip plane and cyan scanline band, updated `RerezMayaRenderer::prepare()` to load real textured Maya (`hologram = false`) driven by `rerez_digistruct_shader_params(feet_z, hero_height_uu, vis.progress)`, and added synthetic test `rerez_digistruct_shader_params_sweeps_bottom_to_top_and_clears_at_completion`.
- `crates/ow-host/src/play/world_impl_b.rs`: Guarded `[E] OPEN GOLDEN CHEST` in `sanctuary_living_world_interact_prompt()` so it suppresses cleanly once the Golden Chest container is opening or open.

### Verification status

- **Confirmed visually against real BL2 captures (`local/realgame/full_parity_ref/`):**
  - Ammo Dump (`01_ammo_vendor_end.png` vs `04_real_vendor_ammo_buy.png`): All 6 ammo rows + IOTD render real 3D meshes (zero white diamond fallback) and clean `"Pistol Ammo"` card title.
  - 3rd-person New-U `ReMaterializing` (`02_rerez_station_end.png` vs `14_real_rerez_at_station.png` / `14b_real_rerez_late.png`): Real textured Maya materializes bottom-to-top with a glowing cyan digistruct scanline and blue Fresnel halo in front of the Sanctuary Fast Travel station.
- **UNVERIFIED:** Exact scanline band height, Fresnel curve, and voxel emitter density during live `Player_ReRez` in `Borderlands2.exe`, and live floating world item card pixel offset relative to `ItemCard.swf`.
