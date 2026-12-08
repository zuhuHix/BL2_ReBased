## 2026-12-08: Sanctuary chests, 3D loot pickups, and interactive vending machines (I2-SANCTUARY-LOOT-VENDORS)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `I2-SANCTUARY-LOOT-VENDORS` (based on `origin/main` `ec355c99c`, branch `lane/i2-sanctuary-loot-vendors`).

### Scope

Brings Sanctuary's loot containers, 3D world loot pickups with vertical Borderlands rarity light beams, weapon equip/swap into Maya's live 3D Gestalt loadout, and interactive vending machines into windowed `ow-host --play`:
- Aiming within `350 uu` (`ow_mission::interactive::PLAYER_INTERACTION_DISTANCE`, wall-occluded via `CollisionWorld`) shows `[E] Pick up <Item>`, `[E] <Vendor Name>`, or `[E] Open <Container>` without duplicating Ruffle `UI_HUD`'s `p1.tools` prompt.
- Opening chests, safes, lockers, ammo crates, cardboard boxes, laundry machines, dumpsters, and the Golden Chest animates placed meshes via `SceneRenderer::update_placement_transform`, emits `WorldAudioCue::ChestOpen`, rolls deterministic BL2 drops (Cash, Ammo packs matching weapon families, Health Vials, and rolled BL2 weapons via `ow_host::loadout`), and spawns 3D world pickups with glowing vertical rarity beams (`SHAPE_LOOT_BEAM` / `SHAPE_LOOT_GEM` in `vfx.rs`).
- Collecting pickups updates `$` wallet (starting `$250`), refills matching ammo reserve and HUD, restores HP capped at max HP, or equips/replaces into Maya's live 4-slot 3D Gestalt `PlayLoadout` and rebuilds the active 3D Gestalt mesh + `Master_Gun` textures in `PlayDrawer` via `LoadoutVisuals::sync_slots`.
- Opening any of Sanctuary's 8 vending machines (`ow_mission::vendors::MapView::machines`) opens a Borderlands-style vendor overlay (`overlay::rects_vendor_overlay`) with BUY/SELL tabs, `ITEM OF THE DAY`, live `$` wallet, 20-minute `RESTOCK IN MM:SS` countdown (`ow_mission::vendors::tick_shop_reset`), and authentic BL2 `Markup::SANCTUARY_LIVE` pricing (`shop_price`, `sell_price`, `capped_currency_amount`), pausing movement, mouselook, and weapon fire until `Esc` closes it.

Owned files changed/added:
- `crates/ow-host/src/loot.rs`, `crates/ow-host/src/loot/tests.rs`
- `crates/ow-host/src/vendors.rs`, `crates/ow-host/src/vendors/tests.rs`
- `crates/ow-host/src/vfx.rs`, `crates/ow-host/src/vfx/tests.rs`
- `crates/ow-host/src/overlay.rs`
- `crates/ow-host/src/sim.rs`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/sync_tests.rs`
- `crates/ow-host/src/loadout.rs`, `crates/ow-host/src/viewmodel.rs`, `crates/ow-host/src/main.rs`, `crates/ow-host/src/lib.rs`, `crates/ow-host/src/slice_gate/windowed.rs`
- `docs/decisions/2026-12/2026-12-08-13-sanctuary-chests-loot-and-vendors.md` (this record)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `src/`, `crates/ow-container/`, `crates/ow-package/`, `crates/ow-host/src/audio.rs`, or `crates/ow-assets/src/wwise.rs`.

### What changed

1. **Sanctuary loot container discovery, drops, and 3D pickups (`crates/ow-host/src/loot.rs`, `loot/tests.rs`, `loadout.rs`):**
   - Discovers both placed `WillowGame.WillowInteractiveObject` loot containers (strictly excluding vending machines, doors, switches, fast-travel stations, banks, Claptrap's stash, Quick Change, bulletin boards, pianos, and vault symbols) and Sanctuary's `GD_Population_Treasure.*` `WillowPopulationOpportunityPoint` containers via a fast scoped census (`build_scoped_map_census`) over the map's levels plus `Startup.upk` and `WillowGame.upk`.
   - Added `monetary_value: i32` to `LoadoutSlot` (derived from `ow_items::cards::weapon_card` `sale_value` with deterministic fallback) and `loadout::roll_weapon_pool` for single-pass rolled BL2 weapon pools used by weapon chests and Marcus Munitions.
   - Opening a container transitions `Closed -> Opening -> Open`, emits GPU transform updates for placed meshes, rolls 1-3 deterministic pickups (Cash `$5..$45`, Pistol `18` / SMG `24` / AR `18` / Shotgun `8` ammo packs, Health Vial `+25 HP`, and rolled BL2 weapons for Weapon Chests / Safes / Golden Chest; **UNVERIFIED** host drop table weights), and spawns floating 3D pickups with `LootBeamVisual` rarity beams.
   - Wall-occluded `update_aim` within `350 uu` prioritizes live ground pickups ahead of closed containers.

2. **3D Borderlands rarity loot beam shader (`crates/ow-host/src/vfx.rs`, `vfx/tests.rs`):**
   - Added `SHAPE_LOOT_BEAM` (cylindrical camera-facing vertical pillar with bright core, rarity halo, and rising energy shimmer) and `SHAPE_LOOT_GEM` (bobbing pickup core diamond) in `QUAD_SHADER`, driven by `VfxState::set_loot_beams(&[LootBeamVisual])`.

3. **Interactive Sanctuary vending machines & Borderlands vendor overlay (`crates/ow-host/src/vendors.rs`, `vendors/tests.rs`, `overlay.rs`):**
   - Loads Sanctuary's real vending machines from `ow_mission::vendors::MapView::machines()`, reads `MinutesBetweenShopResets` (`20.0 min` = `1200 s`), stocks Weapons (Marcus Munitions), Items (Ammo Dump with BL2 pack sizes `54/72/54/24/18/12` + Grenade Mod IOTD), Health (Dr. Zed's Meds with Health Now! + shields/meds), and Black Market (Crazy Earl Eridium preview rows), and computes buy/sell prices via `ow_mission::vendors::{Markup::SANCTUARY_LIVE, shop_price, sell_price, capped_currency_amount}`.
   - Handles BUY/SELL transactions, validates affordability / full-ammo / full-HP / last-weapon-sell refusal / sold-out refusal, ticks the 20-minute shop restock timer via `tick_shop_reset`, and emits `VendorOverlayView` over `Snapshot::vendor_ui`.
   - Added `overlay::rects_vendor_overlay` (expanding `GPU_MAX_RECTS` to `12_288` and adding `$`, `+`, `%`, `,`, `<`, `>` bitmap glyphs) to render the modal Borderlands vendor panel cleanly over the live viewport.

4. **Play loop, strict `E` priority, and live 3D weapon visual sync (`crates/ow-host/src/sim.rs`, `play.rs`, `viewmodel.rs`, `main.rs`, `slice_gate/windowed.rs`):**
   - Added `WorldAudioCue` (`ChestOpen`, `PickupCash`, `PickupAmmo`, `PickupHealth`, `PickupWeapon`, `VendorOpen`, `VendorBuy`, `VendorSell`, `VendorError`, `VendorClose`) and `world_audio_cues`, `loot_transform_updates`, `loot_beams`, `vendor_ui`, `loadout_revision`, and `loadout_slots_sync` to `Snapshot` (keeping `Snapshot: Send`).
   - Wired vendor keyboard controls (`W`/`S`/`Up`/`Down` navigate, `Tab`/`A`/`D`/`Left`/`Right` toggle BUY/SELL, `Enter`/`E` confirm, `Esc` close) into `InputCollector`, `ActionBridge`, and `PlayActions`.
   - Enforced strict `E` priority in `PlayWorld`: (1) open vendor menu confirm (pauses movement/mouselook/shooting and never falls through) > (2) live `GameplayWorld` pickup/NPC > (3) ground loot pickup > (4) vending machine > (5) closed loot container > (6) Sanctuary door; guarded fallback interact banner against duplicating Ruffle `UI_HUD`'s `p1.tools` prompt.
   - Added `LoadoutVisuals::sync_slots` and `PlayDrawer::with_weapon_builder` so equipping a looted or purchased weapon seamlessly rebuilds and uploads its 3D Gestalt mesh + `Master_Gun` textures on the GPU while reusing unchanged slots.
   - Kept `--walk`, headless `--play-script`, `--slice-gate`, and `ParityMode::Reference` unchanged.

### Verification and status

Pricing formulas (`Markup::SANCTUARY_LIVE`, `shop_price`, `sell_price`, `capped_currency_amount`), `PLAYER_INTERACTION_DISTANCE` (`350 uu`), `MinutesBetweenShopResets` (`20.0 min`), and Sanctuary's `MapView::machines()` / `GD_Population_Treasure.*` placements are read directly from the game packages via `ow-mission`. Container drop weights, opening lid/slide animation curves, 3D beam geometry/colors, starting wallet (`$250`), ammo refill/cap defaults, vendor overlay layout, and audio cue trigger points remain **UNVERIFIED** in the running game (no live `bl-sdk` session was run on this lane; `AGENTS.md` rule 7).

- **Automated workspace shape check (`python tests/crate_edges_test.py`):** `21 passed; 0 failed` (`OK`).
- **Automated unit tests (`cargo test -p ow-host --locked -j 8`, Windows, `$env:CARGO_PROFILE_DEV_DEBUG = '0'`):**
  - `ow-host`: `390 passed; 0 failed; 41 ignored` (including `loot::tests` discovery/exclusion/wall-occluded aim/open/pickup determinism, `vendors::tests` BL2 pricing/countdown/buy/sell/refusals/restock, `vfx::tests` loot beam + gem quad determinism, `overlay::tests` vendor panel rendering, and `play::sync_tests` end-to-end `PlayWorld` chest -> pickup -> weapon equip `loadout_revision` sync -> vendor modal pause/sell/close test).
- **Automated GPU shader test (`cargo test -p ow-host --locked -j 8 --lib vfx::tests::offscreen_wgpu_vfx_renders_tracer_muzzle_sparks_and_phaselock_orb -- --ignored`):**
  - `1 passed; 0 failed` (`0` `wgpu` validation errors with updated `QUAD_SHADER` containing `SHAPE_LOOT_BEAM` and `SHAPE_LOOT_GEM`).
- **Automated real-install Sanctuary loot test (`cargo test -p ow-host --locked -j 8 --lib loot::tests::sanctuary_real_install_loot_containers_discover_open_and_spawn_beams -- --ignored`):**
  - `1 passed; 0 failed` (`97` Sanctuary loot containers discovered across 10 levels: `41` Cardboard Boxes, `22` Safes, `21` Lockers, `7` Laundry Machines, `3` Dumpsters, `1` Ammo Crate, `1` Weapon Chest, `1` Golden Chest; opened Golden Chest, Weapon Chest, Ammo Crate, and Locker, spawned 3D pickups with rarity beams, and collected a rolled BL2 Legendary weapon).
- **Automated real-install Sanctuary vendors test (`cargo test -p ow-host --locked -j 8 --lib vendors::tests::sanctuary_real_install_vendors_discover_stock_price_and_transact -- --ignored`):**
  - `1 passed; 0 failed` (`8` Sanctuary vending machines discovered: `2` Marcus Munitions Weapons, `3` Ammo Dump Items, `2` Dr. Zed's Meds Health, `1` Crazy Earl's Black Market; `1200 s` restock interval; verified BL2 `Markup::SANCTUARY_LIVE` pricing and buy/sell transaction).
- **Leak and decision checks:**
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: clean.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: clean (`0` errors, `0` warnings).
- **Visual and real-game parity:** not verified in the running game (`UNVERIFIED`).

### Sensitive files touched

None.
