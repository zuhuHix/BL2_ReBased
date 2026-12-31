## 2026-12-31: Wave 6 — Skills rank badge `12/12` fix, Equipped-focus Inventory Compare, and Vendor Sell title parity

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

Live GPU visual audits across the first-hour UI and world scenes (`Menumap`, `Glacial_P`, `SouthernShelf_P`,
`Sanctuary_P` — comparing side-by-side against recorded real-game captures in `local/realgame/`) confirmed
that Front-End `Menumap` (at rest), `SouthernShelf_P` (`ref_04` + Hammerlock spawn), `Sanctuary_P` (`ref_05`,
Vladof scoped ADS, 3D Weapon Inspect, Vendor Buy Back, Marcus Firing Range), and `Glacial_P` opening beats
(Maya wake-up hand + Claptrap, Gun Cabinet, Power Switch) match real Borderlands 2 closely, while uncovering
three concrete UI parity defects:

1. **Skills Tree Tier-1 rank badges stuck at Flash placeholder `"12/12"`** (`crates/ow-host/src/skills_movie.rs`):
   - On `StatusMenu.swf`, locked skill cells (`Cell.SetState("disabled")`) are on frame 1 where the `points`
     `TextField` does not exist yet.
   - `Bl2SkillsDriver::render_ranks` previously wrote `self.set_string(player, "{cell}.points.htmlText", "")`
     on disabled cells, which in Ruffle AVM1 auto-created a dummy own-property AS2 `Object` named `points` on
     every locked cell. When the player later unlocked Phaselock (`1/1`) and `Cell.SetState("enabled")` switched
     Tier-1 cells to frame 2, the dummy `Object` permanently shadowed the newly materialized Flash `points`
     `TextField`, leaving Flash's authoring `"12/12"` visible on every unlocked Tier-1 icon instead of `"0/5"`.
2. **Inventory Compare initiated from Equipped focus left `compareCard` empty** (`crates/ow-host/src/inventory.rs`):
   - Pressing Compare (`inv_compare`) while `focus == InventoryPanelFocus::Equipped` set `compare_active = true`
     (activating Compare chrome and `BACKPACK [COMPARE]`), but `InventoryState::build_view` unconditionally
     returned `compare_card = None` for `Equipped` focus, leaving the right comparison card blank and causing
     `mainCard` to fall back to `CARD_FIT_SINGLE` overlapping `equippedPanel`.
3. **Vendor Sell ItemCard displayed raw internal row prefix `[BP]` / `[1]`** (`crates/ow-host/src/vendor_movie.rs`):
   - `Bl2VendorDriver` passed raw `VendorRowView::title` (which carries `[BP] `, `[BP/JUNK] `, `[BP/FAV] `,
     `[1] `..`[4] ` tags for internal sell-list bookkeeping) straight into `mainCard.SetTitle`, visibly prefixing
     Sell-tab weapon card headers with `[BP] ` unlike real Borderlands 2.

## Decision

1. **`skills_movie.rs`:**
   - Guard empty-badge clears on `!matches!(player.get_variable(self.movie, &format!("{path}.points"))?, AsValue::Undefined)`
     for both skill cells and `ActiveAbility.BackgroundState`, preventing Ruffle AVM1 from auto-creating a
     shadowing dummy `points` object on `"disabled"` frames while preserving stale-badge clearing after a respec.
   - Also enqueue recently state-transitioned cells into `pending_badge_repush` across the next 2 settle ticks
     so any deferred timeline frame materialization after `Cell.SetState` cleanly receives the live `"N/5"` badge.
2. **`inventory.rs`:**
   - In `InventoryState::build_view`, when `focus == InventoryPanelFocus::Equipped` and `compare_active` is `true`,
     pair `compare_card` with the matching compatible backpack item (current `backpack_cursor` if same kind, else
     first compatible backpack item, else `backpack_cursor`), enabling full dual-card side-by-side Compare from
     Equipped focus without overlapping `equippedPanel`.
3. **`vendor_movie.rs`:**
   - Add pure helper `strip_vendor_sell_row_prefix(&str) -> &str` and apply it in `SetTitle` so Vendor Sell
     ItemCards display clean BL2 weapon/gear titles while preserving `VendorRowView::title` for existing row tests.

## Verification

- **Verified against real `StatusMenu.swf` + live GPU:**
  - `skills_movie::tests::real_install_bl2_skills_default_initial_open_layout` (real `StatusMenu.swf` in headless
    Ruffle) confirms `skills.Tree2.SkillRow1.Cell1.points.text == "0/5"` and `ActiveAbility` `"1/1"` after
    spending 1 skill point on Phaselock.
  - Live GPU captures in `local/scratch/wave6_after/` verify dual-card Equipped-focus Inventory Compare
    (`01_inv_compare_end.png`), clean Vendor Sell ItemCard title (`02_vendor_sell_end.png`), and live `"0/5"`
    Tier-1 skill badges after unlocking Phaselock (`03_skill_spend_v2_end.png`).
- **Synthetic unit tests:**
  - `skills_movie::tests::wave6_set_state_repush_overwrites_flash_placeholder_12_of_12_after_advance`
  - `inventory::tests::wave6_equipped_focus_compare_populates_matching_backpack_compare_card`
  - `vendor_movie::tests::wave6_strip_vendor_sell_row_prefix_cleans_bp_and_slot_tags`
- **UNVERIFIED:** `pending_badge_repush` settle pass count (`2` frames) and Equipped-focus Compare fallback
  ordering when backpack cursor points to a different gear slot are host policies not probed frame-by-frame
  in live `Borderlands2.exe`.
