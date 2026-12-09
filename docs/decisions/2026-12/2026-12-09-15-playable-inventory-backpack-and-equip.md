## 2026-12-09: Playable inventory, equipped gear, backpack state, and loot/vendor integration (INV2)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `INV2` (`lane/inv2-inventory-backpack-state`, based on `origin/main` `b81d4bdc7`).

### Scope

Builds Maya's complete, authoritative playable inventory and expandable backpack backend for `ow-host --play`, publishing a plain-data `InventoryOverlayView` across `Snapshot::inventory_ui` for sibling Lane `INV3`'s native Scaleform `UI_StatusMenu` and ECHO UI renderer:
- Equipped 4 weapon slots + 4 non-weapon gear slots (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`) + expandable backpack (`12` starter slots, upgradeable up to `39` via Crazy Earl's Backpack SDU).
- Direct weapon/gear equip and two-step weapon swap when all 4 weapon slots are occupied (`pending_equip_source_id` / `pending_equip_target_slot`), syncing immediately into Maya's live 3D Gestalt loadout via `Snapshot::loadout_revision` and `Snapshot::loadout_slots_sync`.
- All 5 stock BL2 backpack sort modes in `PageDown` order (`ALL`, `TYPES`, `BRANDS`, `ITEMS`, `VALUE`), BL2 item-card presentation rounding (`Damage` ceil, `Magazine Size` floor, `Accuracy`/`Fire Rate`/`Reload Speed` single-precision `half_up` to 1 decimal, multi-pellet `NxM` comparison on `damage * pellets`), side-by-side comparison (`C`), Favorite (`V`) / Junk (`X`) marks, and drop-to-world (`G`/`Backspace`/`Delete`) spawning 3D ground pickups with Borderlands rarity light beams.
- Full loot pickup & vending machine integration: picked-up and purchased weapons route to an open weapon slot or the backpack (refusing cleanly when full without taking money or destroying ground pickups), Vendor SELL lists both backpack items and equipped weapons, and Crazy Earl's Black Market `"Backpack SDU"` upgrades backpack capacity using Eridium (`8` starter Eridium).

Owned files added/changed:
- `crates/ow-host/src/inventory.rs` (NEW), `crates/ow-host/src/inventory/tests.rs` (NEW)
- `crates/ow-host/src/lib.rs`
- `crates/ow-host/src/sim.rs`, `crates/ow-host/src/slice_gate/windowed.rs` (1-line `inventory_ui: None` struct initializer required by `Snapshot` field addition)
- `crates/ow-host/src/audio/cues.rs`, `crates/ow-host/src/audio/cues/tests.rs`
- `crates/ow-host/src/loot.rs`, `crates/ow-host/src/loot/tests.rs`
- `crates/ow-host/src/vendors.rs`, `crates/ow-host/src/vendors/tests.rs`
- `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/tests.rs`, `crates/ow-host/src/play/sync_tests.rs`
- `crates/ow-host/src/main.rs`
- `docs/decisions/2026-12/2026-12-09-15-playable-inventory-backpack-and-equip.md` (this record)

No edits were made to `crates/ow-assets/`, `crates/ow-host/src/overlay.rs`, `crates/ow-host/src/play/ui_layer.rs`, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, or `src/`.

### What changed

1. **Inventory & backpack state machine (`crates/ow-host/src/inventory.rs`, `inventory/tests.rs`, `lib.rs`):**
   - Defined strictly `Send` data model (`GearSlotKind`, `GearStatRow`, `GearItem`, `ItemMark`, `BackpackItem`, `InventorySortMode`, `InventoryPanelFocus`, `CompareArrow`, `InventoryStatRowView`, `InventoryItemCardView`, `InventoryAmmoView`, `InventoryOverlayView`, `InventoryAddResult`, `DroppedInventoryItem`, `InventoryActionOutcome`, and `InventoryState`).
   - Implemented all 5 BL2 sort modes (`All`, `Types`, `Brands`, `Items`, `Value`), filters (`IFT_NoFilter`, `IFT_FilterNonWeapons`, `IFT_FilterWeapons`), sub-headers (`WEAPONS`, `ASSAULT RIFLES`, `BANDIT MADE`, `SHIELDS`, `RELICS`, headerless `VALUE`), level `>= 51` tie-breaks, and stable pickup-order tie preservation (`docs/verification/NATIVE_INVENTORY_SORT.md`, `tools/hud_overlay/inventory.js`).
   - Implemented BL2 card stat rounding (`card_round_ceil`, `card_round_floor`, `card_round_half_up`) and per-stat `CompareArrow` evaluation on rounded values and `damage * pellets` (`tools/hud_overlay/item_card.js`).
   - Implemented `starter_siren_gear(level)` and `InventoryState::with_starter_items(level, extra_weapons)` seeding Level 8 Siren Shield, Grenade Mod, Class Mod, and Relic plus backup gear and rolled starter backpack weapons.

2. **Snapshot boundary and verified Wwise audio cues (`sim.rs`, `slice_gate/windowed.rs`, `audio/cues.rs`, `audio/cues/tests.rs`):**
   - Added `Snapshot::inventory_ui: Option<InventoryOverlayView>` (`None` when closed for zero normal-play overhead; compile-time `Send` check updated).
   - Added inventory `PlayActions` (`ui_inventory_toggle`, `ui_panel_switch`, `ui_compare`, `ui_sort`, `ui_drop`, `ui_mark_fav`, `ui_mark_junk`) and `WorldAudioCue` / `PlayAudioCue` variants (`InventoryOpen`, `InventoryClose`, `InventoryEquip`, `InventoryDrop`) backed by verified BL2 Wwise events (`Ak_Play_UI_BackMenu_Open_Main`, `Ak_Play_UI_BackMenu_Close_Main`, `Ak_Play_Obj_Pickup_Equip_Pistol`, `Ak_Play_Obj_Drop_Ammo`).

3. **3D floor-drop & vendor backpack/SDU integration (`loot.rs`, `loot/tests.rs`, `vendors.rs`, `vendors/tests.rs`):**
   - Added `LootPickupKind::Gear`, `LootWorldState::peek_aimed_pickup`, `spawn_dropped_weapon`, and `spawn_dropped_gear` projecting dropped items ~`95 uu` ahead of Maya onto collision floor geometry with wall-pullback clamping and Borderlands rarity light beams.
   - Extended `VendorTransactionContext` with `player_eridium` and `inventory`: weapon and gear purchases route into open weapon slots or backpack (refusing `"BACKPACK FULL"` without deducting funds), SELL lists backpack items (`[BP]`) ahead of equipped weapons (`[1]`–`[4]`), and Crazy Earl's `"Backpack SDU"` upgrades backpack capacity (`+3` slots up to `39`) for `4` Eridium.

4. **Play loop & starter backpack seeding (`play.rs`, `play/tests.rs`, `play/sync_tests.rs`, `main.rs`):**
   - Wired `I` / `Tab` (mutually exclusive with Vendor), `W`/`S`/`Up`/`Down`, `A`/`D`/`Left`/`Right`, `Enter`/`E`, `C`, `Q`/`PageDown`/`PageUp`, `G`/`Backspace`/`Delete`, `V`, `X`, and `Esc` into `InputCollector`, `ActionBridge`, and `PlayWorld`, pausing movement, mouselook, firing, reload, Phaselock, and world interact prompts while Inventory is open.
   - Seeded `main.rs` windowed `--play` with 3 extra deterministic rolled starter backpack weapons (`SniperRifle`, `Launcher`, `Pistol`) and Level 8 Siren gear, logging `inventory: <equipped> equipped, <used>/<cap> backpack (<eridium> eridium)` at startup.
   - Left `--walk` (`fd6551c9598c8ec7`) and `--slice-gate` untouched.

### Verification and status

All new inventory UI state machine transitions, starter Level 8 Siren gear, starter Eridium (`8`), backpack capacity (`12` -> `39`), accuracy presentation remap from `spread_degrees`, drop-to-world placement offset (`95 uu`), and audio cue triggers are clean-room host gameplay stand-ins and remain **UNVERIFIED** in the running game (`AGENTS.md` rule 7; no live `bl-sdk` session was run on this lane). The 5 backpack sort modes and item-card rounding formulas follow `docs/verification/NATIVE_INVENTORY_SORT.md`, `tools/hud_overlay/inventory.js`, and `tools/hud_overlay/item_card.js` (also **UNVERIFIED** beyond previously recorded static captures).

- **Automated workspace shape check (`python tests/crate_edges_test.py`):** `21 passed; 0 failed` (`OK`).
- **Automated unit tests (`cargo test -p ow-host --locked -j 8`, Windows, JDK 21, `$env:CARGO_PROFILE_DEV_DEBUG = '0'`):** `472 passed; 0 failed; 60 ignored` (0 warnings), including new `inventory::tests` (5 tests), `loot::tests::spawn_dropped_weapon_projects_to_floor_and_clamps_before_wall`, `vendors::tests::vendor_buy_routes_to_backpack_when_loadout_full_and_sell_tab_lists_backpack_plus_equipped`, `vendors::tests::vendor_buy_weapon_with_none_loadout_goes_to_backpack_and_refuses_when_full`, `play::tests::input_collector_maps_all_inventory_keybinds_via_action_bridge`, `play::sync_tests::play_world_inventory_open_swap_drop_and_reloot_end_to_end`, and expanded `audio::cues::tests::sync_snapshot_routes_all_world_audio_cues_exhaustively`.
- **Automated real-install audio verification (`cargo test -p ow-host --locked -j 8 --lib audio::cues::tests::real_install_verifies_every_play_audio_cue_decodes_cleanly -- --ignored --nocapture`):** verified all 32 `PlayAudioCue` variants (including `InventoryOpen`, `InventoryClose`, `InventoryEquip`, `InventoryDrop`) resolve and decode cleanly from the installed Borderlands 2 Wwise archives (`1 passed; 0 failed`).
- **Leak and decision checks:** `python tools/decisions_index.py --check --baseline origin/main --at HEAD` and `python tools/leak_gate.py --strict --range origin/main..HEAD` run before push.
- **Visual and real-game parity:** not run (`UNVERIFIED`).

### Sensitive files touched

None.
