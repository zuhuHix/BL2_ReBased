//! Owner: lane VP-INV1 (`lane/vp-inv1-native-statusmenu-parity`). Native Borderlands 2 Scaleform
//! `UI_StatusMenu.StatusMenu` movie driver for `ow-host --play` over embedded Ruffle 0.7.1
//! (`crate::ui::RuffleMoviePlayer`) using `ow_assets::swf_movie::StatusMenuSwfBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room Rust port built from:
//! - `docs/verification/INVENTORY_MOVIE_PROTOTYPE.md` (library import deferral, `StatusMenu` frame &
//!   clip hierarchy, placeholder suppression)
//! - `tools/hud_overlay/inventory.js`, `tools/hud_overlay/item_card.js`, and
//!   `tools/hud_overlay/menu3d.js` (clean-room movie boot, `1.09` composition scale, `11 deg` ECHO
//!   perspective tilt, dynamic Equipped/Backpack/Compare panel placement, native `owRows` backpack
//!   cells & sub-headers, gold selection band, lime pending-swap tile frame, `$WillowBody` item
//!   cards with projectile counts & fun-stats height fit, and card occlusion bounds)
//!
//! **Verification status (AGENTS.md rule 7):**
//! - **Observed in live `Borderlands2.exe`** (`bl-sdk`, Maya Level 8 `Save0008.sav` in `Sanctuary_P`,
//!   2026-12-11 / 2026-12-12 `tabs_live.json` & `08_real_status_inventory.png`):
//!   - `inventory` clip rests on frame `9` at `_xscale = 100.0, _yscale = 100.0, _yrotation = 5.8222 deg`.
//!   - Equipped panel carries 4 vertical weapon slots (`1..4`, `cell1..cell4`) above a 2x2 gear grid
//!     (top-left Shield `cell5`, top-right Class Mod `cell7`, bottom-left Grenade Mod `cell6`,
//!     bottom-right Relic `cell8`).
//!   - Backpack header displays square-bracketed sort tag (`BACKPACK [ALL]`).
//!   - Standard non-unique weapon trait bullets on `ItemCard` render in white (not red), equipped
//!     items display the green top-left checkmark, `LEVEL REQUIREMENT: N` sits in the top bar, and
//!     the active weapon's ammo pool highlights in gold inside `AMMO`.
//!   - Footer `tooltips.tooltips.htmlText` renders `[E] Select/Compare   [Q] Drop   [Escape] Close   [F] Inspect`
//!     in `$WillowBody` `SIZE="15"` `COLOR="#A4E8F3"` `LEADING="-2"`.
//! - All remaining Scaleform clip paths, alphas, layout coordinates, font sizes, palette tints, 3D
//!   tilt focal length (`1229.0`), `N / MAX` full-capacity tinting, and Ruffle 0.7.1 presentation
//!   rules in this module are **UNVERIFIED** in the running game (derived from static captures,
//!   converted movie probes, and our clean-room JS prototype).

use std::collections::{BTreeMap, BTreeSet};

use ow_core::OrderedMap;
use ow_core::num::pow_f64;
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory::{
    CompareArrow, GearSlotKind, InventoryAmmoView, InventoryItemCardView, InventoryOverlayView,
    InventoryPanelFocus, InventorySortMode as StockInventorySortMode, InventoryStatRowView,
    ItemMark,
};
pub use crate::inventory::{
    BackpackFilterCategory, EquipLevelLockBadge, can_equip_at_level, equip_level_lock_badge,
    filter_backpack_cards, total_backpack_value_from_cards, total_trash_sell_value_from_cards,
};
use crate::loadout::WeaponFamily;
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};

pub mod status_tabs;

pub use status_tabs::{
    ACTION_SKILL_TREE_INDEX, BadassRankTabView, BadassStatBonusView, MAYA_TREE_COUNT,
    MapLandmarkView, MapTabView, MayaSkillTreeState, MissionEntryView, MissionLogTabView,
    MissionObjectiveView, POINTS_PER_TIER, SKILL_TRAINING_LEVEL, SkillBranchDesc, SkillNodeDesc,
    SkillSpendError, StatusMenuTab, StatusMenuTabState, StatusMenuTabSwitch,
};

/// Clean-room verification records cited by this module.
pub const INVENTORY_RECORD: &str = "docs/verification/INVENTORY_MOVIE_PROTOTYPE.md; tools/hud_overlay/inventory.js; tools/hud_overlay/item_card.js; tools/hud_overlay/menu3d.js";

/// Reference stage width in pixels (`UI_StatusMenu.StatusMenu` composited `UiCompositor` space).
pub const STATUS_MENU_STAGE_WIDTH: f64 = 1280.0;

/// Reference stage height in pixels (`UI_StatusMenu.StatusMenu` composited `UiCompositor` space).
pub const STATUS_MENU_STAGE_HEIGHT: f64 = 720.0;

/// Original un-rewritten SWF header stage width of BL2's `UI_StatusMenu.StatusMenu`
/// (`19800` twips = `990.0` px). Before loading into `RuffleMoviePlayer`, `ui::rewrite_swf_stage_rect`
/// rewrites the header RECT to `1280x720` (`0..25600, 0..14400` twips) so `_root` runs at `1:1`
/// square pixels matching `tools/hud_harness_swf.py:157-169`.
pub const STATUS_MENU_SWF_STAGE_WIDTH: f64 = 990.0;

/// Original un-rewritten SWF header stage height of BL2's `UI_StatusMenu.StatusMenu`
/// (`13300` twips = `665.0` px).
pub const STATUS_MENU_SWF_STAGE_HEIGHT: f64 = 665.0;

/// Opacity (`_alpha`) applied to `ring` so the live 3D Sanctuary scene stays subtly visible behind
/// the curved ECHO glass (`tools/hud_overlay/inventory.js`; UNVERIFIED host choice).
pub const STATUS_MENU_RING_ALPHA: f64 = 32.0;

/// Opacity (`_alpha`) applied to `scanlines` (`tools/hud_overlay/inventory.js`; UNVERIFIED host choice).
pub const STATUS_MENU_SCANLINES_ALPHA: f64 = 9.0;

/// Maximum Credits value pushed into `inventory.currencyPanel.credits` (`digit1..digit8`; UNVERIFIED).
pub const MAX_DISPLAY_CREDITS: u32 = 99_999_999;

/// Maximum Eridium value formatted in `CurrencyAndSduReadout` (`UNVERIFIED` host display cap).
pub const MAX_DISPLAY_ERIDIUM: u32 = 999;

/// Base starter backpack capacity before Crazy Earl SDU upgrades (`UNVERIFIED`).
pub const SDU_BASE_BACKPACK_SLOTS: usize = 12;

/// Slots granted per Crazy Earl Backpack SDU upgrade tier (`UNVERIFIED`).
pub const SDU_SLOTS_PER_UPGRADE: usize = 3;

/// Maximum Crazy Earl Backpack SDU upgrade tiers (`12 + 9 * 3 = 39`; `UNVERIFIED`).
pub const SDU_MAX_UPGRADE_TIERS: u8 = 9;

/// Maximum expanded backpack slot capacity (`39`; `UNVERIFIED`).
pub const SDU_MAX_BACKPACK_SLOTS: usize =
    SDU_BASE_BACKPACK_SLOTS + (SDU_MAX_UPGRADE_TIERS as usize) * SDU_SLOTS_PER_UPGRADE;

/// Compare delta green color (`Better` stat arrow; `UNVERIFIED` host palette).
pub const COMPARE_BETTER_HEX: u32 = 0x58E058;
/// Compare delta red color (`Worse` stat arrow; `UNVERIFIED` host palette).
pub const COMPARE_WORSE_HEX: u32 = 0xE84848;
/// Compare delta neutral color (`Equal` / incomparable; `UNVERIFIED` host palette).
pub const COMPARE_EQUAL_HEX: u32 = 0xB8C8D8;
/// Favorite star badge color (`UNVERIFIED` host palette).
pub const FAVORITE_STAR_HEX: u32 = 0xFFD100;
/// Trash cross (`X`) badge color (`UNVERIFIED` host palette).
pub const TRASH_CROSS_HEX: u32 = 0xE84848;
/// Credits readout gold tint (`UNVERIFIED` host palette).
pub const CREDITS_TEXT_HEX: u32 = 0xF0C040;
/// Eridium readout violet tint (`UNVERIFIED` host palette).
pub const ERIDIUM_TEXT_HEX: u32 = 0xC878F8;

/// Maximum pre-warm frames stepped at 30 fps during lazy first-open load so `StatusMenu.swf` enters
/// `"inventory"`, finishes its opening tween, applies composition scale, and renders the first
/// settled frame cleanly (UNVERIFIED host choice).
pub const INVENTORY_PREWARM_FRAMES: u32 = 28;

// ------------------------------------------------------------------------------------------------ layout & presentation constants (UNVERIFIED)

const COMPOSITION_SCALE: f64 = 1.09;
const HEADER_SHRINK: f64 = 0.93;
const HEADER_SHIFT_X: f64 = 15.0;
const HINT_LIFT: f64 = 2.0;
const HINT_SHIFT_X: f64 = -10.0;
/// Maximum unturned movie-space `y_max` for `tooltips` so the single-line hint text sits cleanly below
/// `AMMO` and `currencyPanel` (whose `tooltips.tooltips` box carries internal trailing height below its
/// single line of text) while keeping visible glyphs well above `y = 710` inside `720p` under the 11-degree
/// ECHO tilt (`docs/verification/INVENTORY_MOVIE_PROTOTYPE.md:1248`; UNVERIFIED host calibration).
const HINT_MAX_MOVIE_BOTTOM: f64 = 714.0;
/// Minimum vertical gap in movie-space pixels between `inventory.currencyPanel.y_max` and `tooltips.tooltips.y_min`
/// so the bottom hint line never grazes the `$250 | E8` currency panel outline (UNVERIFIED).
const HINT_CURRENCY_MIN_GAP: f64 = 14.0;
const PLATE_LIFT: f64 = 3.0;
const STORAGE_PLATE_SIZE: u32 = 24;

const PANEL_SCALE: f64 = 0.62;
const PANEL_SCALE_Y: f64 = 0.70;
const PANEL_LEFT: f64 = 754.0;
const PANEL_TOP: f64 = 122.0;

const FOCUS_PANEL_SCALE: f64 = 0.931;
const FOCUS_PANEL_SCALE_Y: f64 = 0.949;
const FOCUS_PANEL_LEFT: f64 = 496.0;
const FOCUS_PANEL_TOP: f64 = 70.0;

const FOCUS_EQUIPPED_SCALE: f64 = 0.645;
const FOCUS_EQUIPPED_CENTRE_X: f64 = 387.0;
const FOCUS_EQUIPPED_CENTRE_Y: f64 = 346.0;

const COMPARE_BACKPACK_SCALE: f64 = 0.72;
const COMPARE_BACKPACK_SCALE_Y: f64 = 0.79;
const COMPARE_BACKPACK_LEFT: f64 = 844.0;
const COMPARE_BACKPACK_TOP: f64 = 122.0;

const COMPARE_EQUIPPED_SCALE: f64 = 0.62;
const COMPARE_EQUIPPED_SCALE_Y: f64 = 0.88;
const COMPARE_EQUIPPED_CENTRE_X: f64 = 472.0;
const COMPARE_EQUIPPED_CELL1_TOP: f64 = 158.0;
const COMPARE_BAD_CELL_HEIGHT_RATIO: f64 = 59.0 / 47.0;

const VISIBLE_ROWS: f64 = 7.0;
const VISIBLE_ROWS_FOCUS: f64 = 7.6;
const RENDERED_ROWS: usize = 8;
const PEEK_HEIGHT: f64 = 16.0;
const ROW_SCALE: f64 = 0.94;
const ROW_WIDTH_FOCUS: f64 = 173.0 / 158.0;
const ROW_CENTRE_FIX: f64 = -3.4;
const ROW_PITCH: f64 = 61.0;
const ROW_PITCH_FOCUS: f64 = 63.2;
const HEADER_PITCH: f64 = 23.0;
const LIST_TOP: f64 = 47.0;
const LIST_TOP_COMPARE: f64 = 40.0;
const LIST_TOP_FOCUS: f64 = 38.0;
const LIST_TOP_NO_HEADERS: f64 = 10.0;
const SCROLLED_LIST_ORIGIN: f64 = 28.0;

const LIST_HEADER_TEXT_SIZE: u32 = 16;
const HEADER_NUDGE: f64 = 4.0;
const BAND_INSET_LEFT: f64 = 12.0;
const BAND_INSET_RIGHT: f64 = 12.0;
const BAND_HEIGHT: f64 = 78.0;
const BAND_FRAME_PAD: f64 = 22.0;

const CARD_TEXT_SIZE: u32 = 16;
const PROJECTILE_COUNT_SIZE: u32 = 10;
const FUN_STATS_OVERLAP: f64 = 6.0;
/// Extra vertical padding (card-local px) added to `funstats._height` above `funstats.textHeight`
/// so Flash/Ruffle's `TextField` box never clips descenders or wrapped bottom lines (2 px top +
/// 2 px bottom gutter + descender clearance; UNVERIFIED host layout guard).
const FUN_STATS_FIELD_HEIGHT_PAD: f64 = 10.0;
/// Minimum vertical clearance (card-local px) preserved between `funstats` text bottom and the
/// top pixel of the bottom-row icons (`manufacturer`, `typeIcon`, `elementalIcon`) so single-line
/// and multi-line fun stats never overlap or clip into the manufacturer logo row (UNVERIFIED).
const FUN_STATS_BOTTOM_CLEARANCE: f64 = 12.0;
/// Subtle negative leading (px) applied to host-formatted multi-line `fun_stats` HTML so
/// multi-line trait blocks stay compact above the manufacturer logo row (UNVERIFIED).
const FUN_STATS_LEADING: i32 = -2;
const ARROW_VALUE_GAP: f64 = 2.0;
const FRAME_INSET: f64 = 0.896;

/// Live `inventory._yrotation` observed on `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 8
/// (`tabs_live.json`, 2026-12-11: `5.8222 deg`).
pub const DEFAULT_INVENTORY_Y_ROTATION_DEG: f64 = 5.8222;

/// Live footer tooltip colour (`#A4E8F3`) and leading (`-2`) observed on `Borderlands2.exe`
/// `StatusMenuExGFxMovie` (`08_real_status_inventory.png` & `tabs_live.json`, 2026-12-11 / 2026-12-12).
pub const TOOLTIP_TEXT_COLOUR: u32 = 0xA4E8F3;
const TOOLTIP_LEADING: i32 = -2;

/// Host presentation colors for Scaleform Flash markup & vector fills (UNVERIFIED host palette).
const BAND_COLOUR: u32 = 0xD8A828;
const TILE_FILL_LIME: u32 = 0xB8E030;
const TILE_FILL_ALPHA: f64 = 62.0;
const TILE_FRAME_GREEN: u32 = 0x70E038;
const CARD_TEXT_COLOUR: u32 = 0xE6F2FA;
const CARD_PLAIN_TEXT_COLOUR: u32 = 0xF0F4F8;
const CARD_PROJECTILE_COLOUR: u32 = 0xF0C040;
const CARD_RED_TEXT_COLOUR: u32 = 0xE84848;
const HINT_DISABLED_COLOUR: u32 = 0x788896;
const LIST_HEADER_TEXT_COLOUR: u32 = 0xF0F6FC;

/// Slot category inside Borderlands 2's 8-cell `EQUIPPED` panel (`08_real_status_inventory.png`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EquippedCellKind {
    /// Weapon slots `1..=4` (`cell1..cell4`, 0-based slot index `0..4`).
    Weapon(usize),
    /// Non-weapon gear slots (`cell5` = Shield, `cell6` = Grenade Mod, `cell7` = Class Mod, `cell8` = Relic).
    Gear(GearSlotKind),
}

/// Exact `inventory.equippedPanel.cell1..cell8` layout descriptor matching live `Borderlands2.exe`
/// (`08_real_status_inventory.png`: 4 vertical weapon slots above a 2x2 Shield/Class Mod +
/// Grenade Mod/Relic grid).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EquippedCellSpec {
    pub cell_index: usize,
    pub clip_name: &'static str,
    pub kind: EquippedCellKind,
    pub row: u8,
    pub col: u8,
    pub label: &'static str,
}

/// Canonical 8-cell `EQUIPPED` panel layout matching `08_real_status_inventory.png`:
/// - `cell1..cell4` (`0..4`): Weapon 1..4 stacked vertically (rows `0..4`, col `0`)
/// - `cell5` (`4`): Shield (top-left of 2x2 gear grid, row `4`, col `0`)
/// - `cell6` (`5`): Grenade Mod (bottom-left of 2x2 gear grid, row `5`, col `0`)
/// - `cell7` (`6`): Class Mod (top-right of 2x2 gear grid, row `4`, col `1`)
/// - `cell8` (`7`): Relic (bottom-right of 2x2 gear grid, row `5`, col `1`)
pub const EQUIPPED_CELL_LAYOUT: [EquippedCellSpec; 8] = [
    EquippedCellSpec {
        cell_index: 0,
        clip_name: "cell1",
        kind: EquippedCellKind::Weapon(0),
        row: 0,
        col: 0,
        label: "Weapon Slot 1",
    },
    EquippedCellSpec {
        cell_index: 1,
        clip_name: "cell2",
        kind: EquippedCellKind::Weapon(1),
        row: 1,
        col: 0,
        label: "Weapon Slot 2",
    },
    EquippedCellSpec {
        cell_index: 2,
        clip_name: "cell3",
        kind: EquippedCellKind::Weapon(2),
        row: 2,
        col: 0,
        label: "Weapon Slot 3",
    },
    EquippedCellSpec {
        cell_index: 3,
        clip_name: "cell4",
        kind: EquippedCellKind::Weapon(3),
        row: 3,
        col: 0,
        label: "Weapon Slot 4",
    },
    EquippedCellSpec {
        cell_index: 4,
        clip_name: "cell5",
        kind: EquippedCellKind::Gear(GearSlotKind::Shield),
        row: 4,
        col: 0,
        label: "Shield",
    },
    EquippedCellSpec {
        cell_index: 5,
        clip_name: "cell6",
        kind: EquippedCellKind::Gear(GearSlotKind::GrenadeMod),
        row: 5,
        col: 0,
        label: "Grenade Mod",
    },
    EquippedCellSpec {
        cell_index: 6,
        clip_name: "cell7",
        kind: EquippedCellKind::Gear(GearSlotKind::ClassMod),
        row: 4,
        col: 1,
        label: "Class Mod",
    },
    EquippedCellSpec {
        cell_index: 7,
        clip_name: "cell8",
        kind: EquippedCellKind::Gear(GearSlotKind::Relic),
        row: 5,
        col: 1,
        label: "Relic",
    },
];

/// Returns the [`EquippedCellSpec`] for equipped slot index `0..8`.
pub const fn equipped_cell_spec(slot_index: usize) -> Option<EquippedCellSpec> {
    if slot_index < EQUIPPED_CELL_LAYOUT.len() {
        Some(EQUIPPED_CELL_LAYOUT[slot_index])
    } else {
        None
    }
}

/// Returns the [`GearSlotKind`] assigned to equipped cell `slot_index` (`4..8`), or `None` for
/// weapon cells (`0..4`) and out-of-range indices.
pub const fn gear_slot_for_equipped_cell(slot_index: usize) -> Option<GearSlotKind> {
    match equipped_cell_spec(slot_index) {
        Some(EquippedCellSpec {
            kind: EquippedCellKind::Gear(kind),
            ..
        }) => Some(kind),
        _ => None,
    }
}

/// Formats `inventory.storagePanel.SetSortLabel` matching live `Borderlands2.exe`
/// (`08_real_status_inventory.png`: square-bracketed `BACKPACK [ALL]`, `[TYPES]`, `[BRANDS]`,
/// `[ITEMS]`, `[VALUE]`, or `[COMPARE]` during Compare/Transfer mode).
pub fn format_backpack_sort_label(sort_mode: StockInventorySortMode, compare_mode: bool) -> String {
    let tag = if compare_mode {
        "COMPARE"
    } else {
        sort_mode.label()
    };
    format!("BACKPACK <font size=\"16\">[{}]</font>", escape_flash_html(tag))
}

/// Formats backpack slot occupancy as `"{used} / {capacity}"` (or `"{used}"` when `capacity == 0`;
/// `UNVERIFIED` host spacing).
pub fn format_backpack_count_spaced(used: usize, capacity: usize) -> String {
    if capacity > 0 {
        format!("{used} / {capacity}")
    } else {
        used.to_string()
    }
}

/// Formats the full backpack capacity header surfaced on full inventory headers and ground-loot
/// cards (`"Backpack 12/12 — FULL"` when at or above capacity, `"Backpack 5/12"` when open;
/// Wave 8A #5, **UNVERIFIED** live in-game).
pub fn format_backpack_capacity_header(used: usize, capacity: usize) -> String {
    if capacity > 0 && used >= capacity {
        format!("Backpack {used}/{capacity} — FULL")
    } else if capacity > 0 {
        format!("Backpack {used}/{capacity}")
    } else {
        format!("Backpack {used}")
    }
}

/// Formats the compact storage capacity plate string (`"12/12 — FULL"` when full, otherwise
/// `"{used} / {capacity}"` via [`format_backpack_count_spaced`]; **UNVERIFIED** live).
pub fn format_backpack_plate_text(used: usize, capacity: usize) -> String {
    if capacity > 0 && used >= capacity {
        format!("{used}/{capacity} — FULL")
    } else {
        format_backpack_count_spaced(used, capacity)
    }
}

/// Projects the inventory backpack capacity header stage rectangle into target viewport pixels
/// across `1280x720`, `1920x1080`, `2560x1440`, `3840x2160` and degenerate `0x0`/`1x1`/non-finite
/// viewports with zero panics and strictly ordered finite bounds (**UNVERIFIED** host layout).
pub fn compute_inventory_header_viewport_bounds(viewport_w: f64, viewport_h: f64) -> [f64; 4] {
    // Stage rect `[x_min, y_min, x_max, y_max]` for the right-hand backpack header/plate on the
    // `1280x720` StatusMenu reference canvas (`UNVERIFIED` host layout).
    const HEADER_STAGE_RECT: [f64; 4] = [760.0, 84.0, 1188.0, 134.0];
    let w = if viewport_w.is_finite() && viewport_w > 0.0 {
        viewport_w
    } else {
        STATUS_MENU_STAGE_WIDTH
    };
    let h = if viewport_h.is_finite() && viewport_h > 0.0 {
        viewport_h
    } else {
        STATUS_MENU_STAGE_HEIGHT
    };
    let scale = (w / STATUS_MENU_STAGE_WIDTH).min(h / STATUS_MENU_STAGE_HEIGHT);
    let scaled_w = STATUS_MENU_STAGE_WIDTH * scale;
    let scaled_h = STATUS_MENU_STAGE_HEIGHT * scale;
    let ox = (w - scaled_w) * 0.5;
    let oy = (h - scaled_h) * 0.5;
    let x0 = (ox + HEADER_STAGE_RECT[0] * scale).clamp(0.0, w);
    let y0 = (oy + HEADER_STAGE_RECT[1] * scale).clamp(0.0, h);
    let x1 = (ox + HEADER_STAGE_RECT[2] * scale).clamp(x0, w);
    let y1 = (oy + HEADER_STAGE_RECT[3] * scale).clamp(y0, h);
    [x0, y0, x1, y1]
}

/// Maps a [`WeaponFamily`] to its `inventory.ammo.highlight` frame label.
pub const fn ammo_highlight_frame_for_weapon_family(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::Pistol => "pistol",
        WeaponFamily::Smg => "smg",
        WeaponFamily::AssaultRifle => "ar",
        WeaponFamily::Shotgun => "shotgun",
        WeaponFamily::SniperRifle => "sniper",
        WeaponFamily::Launcher => "rocket",
    }
}

/// Resolves the `inventory.ammo.highlight` frame matching `view.selected_card` (weapon -> its ammo
/// family, Grenade Mod -> `"grenade"`, Shield/Class Mod/Relic -> `"none"`, empty selection ->
/// active ammo pool or `"none"`), matching `08_real_status_inventory.png` and
/// `AmmoPanelGFxObject.SetHighlight`.
pub fn ammo_highlight_frame_for_view(view: &InventoryOverlayView) -> &'static str {
    if let Some(card) = view.selected_card.as_ref() {
        if let Some(family) = card.weapon_family {
            return ammo_highlight_frame_for_weapon_family(family);
        }
        return match card.gear_slot {
            Some(GearSlotKind::GrenadeMod) => "grenade",
            Some(_) => "none",
            None => "none",
        };
    }
    for pool in &view.ammo_pools {
        if pool.active
            && let Some((_, frame)) = ammo_clip_and_frame(&pool.key)
        {
            return frame;
        }
    }
    "none"
}

/// True when a plain-text weapon trait line is a standard white modifier bullet (rather than a
/// red-text unique/legendary quote), matching `08_real_status_inventory.png` where standard
/// manufacturer/part traits render in white.
fn is_standard_white_trait_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    let first = trimmed.as_bytes()[0];
    if matches!(first, b'+' | b'-' | b'0'..=b'9') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("fires ")
        || lower.starts_with("consumes ")
        || lower.starts_with("deals ")
        || lower.starts_with("highly effective")
        || lower.starts_with("weapon ")
        || lower.starts_with("burst ")
        || lower.starts_with("improved ")
        || lower.starts_with("increased ")
        || lower.starts_with("reduced ")
        || lower.starts_with("grants ")
        || lower.starts_with("absorbs ")
        || lower.starts_with("chance ")
        || lower.starts_with("when ")
}

/// Formats `ItemCard.SetFunStats` Flash HTML for `item`, preserving explicit `extras_markup`
/// verbatim when supplied, rendering ordinary weapon traits in crisp white matching live
/// `Borderlands2.exe` (`08_real_status_inventory.png`), and coloring explicit `[RED]` tags or
/// high-rarity unique quote lines in red (`CARD_RED_TEXT_COLOUR`).
pub fn format_card_fun_stats_html(
    item: &InventoryItemCardView,
    extras_markup: Option<&str>,
) -> (String, bool) {
    if let Some(markup) = extras_markup.filter(|m| !m.is_empty()) {
        return (markup.to_string(), true);
    }
    let fun_lines: Vec<&str> = item
        .flavor
        .as_deref()
        .map(|raw| raw.split(';').map(str::trim).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    if fun_lines.is_empty() {
        return (String::new(), false);
    }
    let unique_rarity = rarity_sort_rank(&item.rarity_name) >= 5;
    let mut rendered_lines: Vec<String> = Vec::with_capacity(fun_lines.len());
    for (i, raw_line) in fun_lines.iter().enumerate() {
        let (explicit_red, line) = if let Some(stripped) = raw_line.strip_prefix("[RED]") {
            (true, stripped.trim())
        } else {
            (false, *raw_line)
        };
        if line.is_empty() {
            continue;
        }
        let is_red = explicit_red
            || (item.is_weapon && unique_rarity && i == 0 && !is_standard_white_trait_line(line));
        let col = if is_red {
            CARD_RED_TEXT_COLOUR
        } else {
            CARD_PLAIN_TEXT_COLOUR
        };
        rendered_lines.push(format!(
            "• <font color=\"#{col:06x}\">{}</font>",
            escape_flash_html(line)
        ));
    }
    if rendered_lines.is_empty() {
        return (String::new(), false);
    }
    let joined = rendered_lines.join("\n");
    let out_html = format!("<textformat leading=\"{FUN_STATS_LEADING}\">{joined}</textformat>");
    (out_html, true)
}

/// Computes `(needed_field_height, bottom_row_shift)` in card-local pixels so `ItemCard.funstats`
/// never clips its bottom line inside its `TextField` box and never overlaps the visual top of
/// `manufacturer`, `typeIcon`, or `elementalIcon` (`UNVERIFIED` host layout guard).
pub fn compute_fun_stats_layout_shift(
    text_height: f64,
    fun_y: Option<f64>,
    min_bottom_child_top: Option<f64>,
) -> (f64, f64) {
    if !(text_height.is_finite() && text_height > 0.0) {
        return (0.0, 0.0);
    }
    let needed_field_h = text_height + FUN_STATS_FIELD_HEIGHT_PAD;
    let mut extra = (text_height - FUN_STATS_OVERLAP).max(0.0);
    if let (Some(fy), Some(child_top)) = (fun_y, min_bottom_child_top)
        && fy.is_finite()
        && child_top.is_finite()
    {
        let fun_bottom = fy + text_height + FUN_STATS_BOTTOM_CLEARANCE;
        let needed = (fun_bottom - child_top).max(0.0);
        if needed > extra {
            extra = needed;
        }
    }
    (needed_field_h, extra)
}

/// Recorded stock compare card tween arguments (`tools/hud_overlay/inventory.js` `compareTween`; UNVERIFIED).
const COMPARE_TWEEN: [f64; 17] = [
    0.2, -355.0, -150.0, 500.0, -30.0, -145.0, 500.0, -30.0, -145.0, 500.0, -355.0, -150.0, 500.0,
    75.0, 81.0, 81.0, 75.0,
];

const COMPARE_PANEL_TWEENS: [(&str, [f64; 10]); 2] = [
    (
        "Equipped",
        [0.2, 53.0, -25.0, 0.0, -176.0, -25.0, -10000.0, -30.0, -25.0, -2650.0],
    ),
    (
        "Backpack",
        [0.2, 64.0, -45.0, -300.0, 385.0, -70.0, -4950.0, 390.0, -43.0, -2650.0],
    ),
];

/// Maximum ticks waited for opening-tween bounds to hold still before applying composition scale.
const MAX_OPEN_SETTLE_TICKS: u32 = 16;
/// Consecutive identical layout ticks required to declare the opening tween settled.
const REQUIRED_SETTLE_STREAK: u32 = 2;

/// Host-side boot frame budget for `StatusMenu.swf` `"inventory"` diagnostics (`UNVERIFIED`
/// threshold used for boot-stalled telemetry; does not reject slow mocks prematurely).
pub const INVENTORY_BOOT_TIMEOUT_FRAMES: u32 = 64;

/// Diagnostic summary of clips and boot stages observed during [`Bl2InventoryDriver::try_boot`]
/// (`UNVERIFIED` host-side telemetry).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InventoryBootReport {
    pub has_storage_panel: bool,
    pub has_equipped_panel: bool,
    pub has_main_card: bool,
    pub has_compare_card: bool,
    pub has_ammo: bool,
    pub has_storage_count: bool,
    pub has_currency_panel: bool,
    pub has_real_layout: bool,
    pub entered_inventory: bool,
    pub movie_configured: bool,
    pub composition_applied: bool,
}

impl InventoryBootReport {
    /// True when any critical inventory panel required for non-blank rendering is absent.
    pub const fn has_missing_critical_clips(&self) -> bool {
        !self.has_storage_panel
            || !self.has_equipped_panel
            || !self.has_main_card
            || !self.has_compare_card
    }

    /// Names of missing expected Scaleform clips observed during boot.
    pub fn missing_clip_names(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if !self.has_storage_panel {
            missing.push("inventory.storagePanel");
        }
        if !self.has_equipped_panel {
            missing.push("inventory.equippedPanel.cell1");
        }
        if !self.has_main_card {
            missing.push("inventory.mainCard");
        }
        if !self.has_compare_card {
            missing.push("inventory.compareCard");
        }
        if !self.has_ammo {
            missing.push("inventory.ammo");
        }
        if !self.has_storage_count {
            missing.push("inventory.storageCount");
        }
        if !self.has_currency_panel {
            missing.push("inventory.currencyPanel");
        }
        missing
    }

    /// Human-readable diagnostic summary describing missing clips or `"ok"` when complete.
    pub fn fallback_summary(&self) -> String {
        let missing = self.missing_clip_names();
        if missing.is_empty() {
            "ok".to_string()
        } else {
            format!("missing clips: {}", missing.join(", "))
        }
    }
}

/// Strictly additive boot and fallback telemetry snapshot for [`Bl2InventoryDriver`]
/// (`UNVERIFIED` host-side budget thresholds and diagnostics).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InventoryBootDiagnostics {
    pub boot_ticks: u32,
    pub boot_budget_frames: u32,
    pub boot_budget_exceeded: bool,
    pub settle_ticks: u32,
    pub settle_streak: u32,
    pub settle_budget_ticks: u32,
    pub hit_settle_cap: bool,
    pub settle_frames_remaining: u8,
    pub avm_calls_total: u64,
    pub boot_report: InventoryBootReport,
}

impl InventoryBootDiagnostics {
    /// True when the boot budget elapsed before completing or any critical clip is missing.
    pub const fn has_missing_critical_clips(&self) -> bool {
        self.boot_budget_exceeded || self.boot_report.has_missing_critical_clips()
    }

    /// Human-readable boot/fallback diagnostic line (`"ok"` when booted cleanly with all clips).
    pub fn fallback_summary(&self) -> String {
        let mut notes = Vec::new();
        if self.boot_budget_exceeded {
            notes.push(format!(
                "boot budget exceeded ({}/{})",
                self.boot_ticks, self.boot_budget_frames
            ));
        }
        if self.hit_settle_cap {
            notes.push(format!(
                "settle cap reached ({}/{})",
                self.settle_ticks, self.settle_budget_ticks
            ));
        }
        let missing = self.boot_report.missing_clip_names();
        if !missing.is_empty() {
            notes.push(format!("missing clips: {}", missing.join(", ")));
        }
        if notes.is_empty() {
            "ok".to_string()
        } else {
            notes.join("; ")
        }
    }
}

/// Controls whether native Scaleform interior sub-panels (cells, cards, ammo, currency, tooltips)
/// are driven directly or hidden for chrome-only diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusMenuPresentation {
    /// Drive all native Scaleform clips (`equippedPanel`, `storagePanel` + `owRows`, `ammo`,
    /// `currencyPanel`, `storageCount`, `mainCard`, `compareCard`, `tooltips`, and 11-degree ECHO
    /// 3D tilt) directly for full visual parity with Borderlands 2 (`tools/hud_overlay/inventory.js`).
    #[default]
    NativeFullPanels,
    /// Keep native BL2 ECHO curved glass (`ring`), `scanlines`, and top ECHO tab bar (`header`),
    /// while hiding interior Scaleform cells/cards/placeholders (diagnostic / fallback mode).
    EchoChromeWithOverlay,
}

// ------------------------------------------------------------------------------------------------ visual layout export

/// Screen-space (`1280x720`) cell bounds and item metadata exported by [`Bl2InventoryDriver::visual_layout`]
/// so downstream compositors (Lane VP-INV2) and mouse hit-testing can render thumbnails and handle clicks.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CellVisualSlot {
    /// Projected `1280x720` screen-space AABB `[x0, y0, x1, y1]` of `cell.hitTestClip`.
    pub screen_rect: [f32; 4],
    /// Stable item ID when the cell is occupied.
    pub item_id: Option<u64>,
    /// True when occupied by a weapon (false for gear or empty cells).
    pub is_weapon: bool,
    /// Weapon family when occupied by a weapon.
    pub weapon_family: Option<WeaponFamily>,
    /// Gear slot kind when occupied by gear.
    pub gear_slot: Option<GearSlotKind>,
    /// Rarity linear RGB color (`[0.0; 3]` when empty).
    pub rarity_color: [f32; 3],
    /// Whether this cell is currently selected.
    pub selected: bool,
    /// Whether this cell is empty.
    pub empty: bool,
    /// Whether this equipped weapon slot is padlocked (`slot >= slots_unlocked`).
    pub locked: bool,
    /// Projected `1280x720` screen-space hitbox of `{cell}.favorite` when occupied.
    pub favorite_rect: Option<[f32; 4]>,
    /// Projected `1280x720` screen-space hitbox of `{cell}.trash` when occupied.
    pub trash_rect: Option<[f32; 4]>,
}

/// Alias matching interactive hitbox consumers expecting `InventoryCellRect`.
pub type InventoryCellRect = CellVisualSlot;

/// Complete `1280x720` projected visual layout of the active native `UI_StatusMenu.StatusMenu` frame.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryVisualLayout {
    /// Exact stage-space 3D ECHO perspective tilt applied when compositing `StatusMenu.swf`.
    pub tilt: Menu3dTilt,
    /// Projected `1280x720` rects for equipped cells `cell1..cell8` (`0..4` weapons, `4..8` gear).
    pub equipped_cells: [Option<CellVisualSlot>; 8],
    /// Projected `1280x720` rects for every visible non-empty `owRow` cell in the backpack list.
    pub backpack_cells: Vec<CellVisualSlot>,
    /// Projected `1280x720` clip bounds `[x0, y0, x1, y1]` of the `storagePanel` scroll viewport.
    pub backpack_clip_rect: Option<[f32; 4]>,
    /// Projected `1280x720` rects of visible `mainCard.bkgd` and `compareCard.bkgd` so thumbnails
    /// underneath cards are occluded cleanly (`tools/hud_overlay/inventory.js` `applyCardOcclusion`).
    pub card_occluders: Vec<[f32; 4]>,
    /// Projected `1280x720` hitbox of `inventory.storagePanel.moreUp` when scrollable upward.
    pub scroll_up_rect: Option<[f32; 4]>,
    /// Projected `1280x720` hitbox of `inventory.storagePanel.moreDown` when scrollable downward.
    pub scroll_down_rect: Option<[f32; 4]>,
    /// Projected `1280x720` hitbox of `inventory.storagePanel.pcSortButton`.
    pub sort_button_rect: Option<[f32; 4]>,
    /// Projected `1280x720` hitbox of `header.pcCloseButton`.
    pub close_button_rect: Option<[f32; 4]>,
    /// Projected `1280x720` hitboxes of `header.nav1..nav5` (Missions, Map, Inventory, Skills, Challenges).
    pub nav_tab_rects: [Option<[f32; 4]>; 5],
    /// True when Compare/Transfer or Inspect mode is active (disables the `0.73..0.77` right-edge fade mask).
    pub is_compare_or_inspect: bool,
}

impl Default for InventoryVisualLayout {
    fn default() -> Self {
        Self {
            tilt: Menu3dTilt::identity(),
            equipped_cells: Default::default(),
            backpack_cells: Vec::new(),
            backpack_clip_rect: None,
            card_occluders: Vec::new(),
            scroll_up_rect: None,
            scroll_down_rect: None,
            sort_button_rect: None,
            close_button_rect: None,
            nav_tab_rects: [None; 5],
            is_compare_or_inspect: false,
        }
    }
}

/// Optional Wave-2 item-card presentation fields (element icon + pre-formatted Flash HTML fun-stats
/// markup) accepted by [`Bl2InventoryDriver::populate_item_card`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CardPresentationExtras<'a> {
    /// Element icon name (`"fire"`, `"shock"`, `"corrosive"`, `"slag"`, `"explosive"`, or `None` / `"none"`).
    pub element: Option<&'a str>,
    /// Pre-formatted Flash `TextField.htmlText` passed directly to `SetFunStats` when `Some` and non-empty.
    pub fun_stats_markup: Option<&'a str>,
}

// ------------------------------------------------------------------------------------------------ pure helpers

/// Maps an [`InventoryAmmoView::key`] to its `inventory.ammo` text-field stem and `highlight`
/// frame label (`tools/hud_overlay/inventory.js` `ammoTypes`; UNVERIFIED).
pub fn ammo_clip_and_frame(key: &str) -> Option<(&'static str, &'static str)> {
    match key {
        "pistol" => Some(("ammo_repeater", "pistol")),
        "smg" => Some(("ammo_smg", "smg")),
        "ar" => Some(("ammo_ar", "ar")),
        "shotgun" => Some(("ammo_shotgun", "shotgun")),
        "sniper" => Some(("ammo_sniper", "sniper")),
        "launcher" => Some(("ammo_rocket", "rocket")),
        "grenade" => Some(("ammo_grenade", "grenade")),
        _ => None,
    }
}

/// Converts a linear RGB `[0.0..=1.0; 3]` rarity tint to a 24-bit sRGB `0xRRGGBB` integer for
/// Scaleform `SetRarityColor` / `SetCellInfo` / `SetTitle`.
pub fn linear_rgb_to_hex_u32(rgb: [f32; 3]) -> u32 {
    let ch = |v: f32| -> u32 {
        if !v.is_finite() || v <= 0.0 {
            return 0;
        }
        let c = f64::from(v.clamp(0.0, 1.0));
        let s = if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * pow_f64(c, 1.0 / 2.4) - 0.055
        };
        (s.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u32
    };
    (ch(rgb[0]) << 16) | (ch(rgb[1]) << 8) | ch(rgb[2])
}

/// Maps [`ItemMark`] to Scaleform `SetTrashFavoriteMark` (`0` = none, `1` = trash/junk, `2` = favorite;
/// `tools/hud_overlay/inventory.js`).
pub const fn item_mark_code(mark: ItemMark) -> i32 {
    match mark {
        ItemMark::None => 0,
        ItemMark::Junk => 1,
        ItemMark::Favorite => 2,
    }
}

/// Public alias exposing [`CompareArrow`] as `StatDeltaKind` (`Better`, `Worse`, `Equal`,
/// `None`) for side-by-side stat comparison UI callers (`UNVERIFIED`).
pub type StatDeltaKind = CompareArrow;

/// Returns `(is_favorite, is_trash)` confirming that Favorite and Trash badges are strictly
/// mutually exclusive (`UNVERIFIED` host integrity check).
pub const fn validate_mark_badge_integrity(mark: ItemMarkBadge) -> (bool, bool) {
    match mark {
        ItemMarkBadge::FavoriteStar => (true, false),
        ItemMarkBadge::TrashCross => (false, true),
        ItemMarkBadge::None => (false, false),
    }
}

/// Maps [`CompareArrow`] to Scaleform `ItemCard.SetTopStat` arrow label (`"up"`, `"down"`, `"blank"`).
pub const fn compare_arrow_label(arrow: CompareArrow) -> &'static str {
    match arrow {
        CompareArrow::Better => "up",
        CompareArrow::Worse => "down",
        CompareArrow::Equal | CompareArrow::None => "blank",
    }
}

/// Maps a [`CompareArrow`] to its crisp readable delta glyph (`"▲"` green upgrade, `"▼"` red
/// downgrade, `"="` equal, `""` none; **UNVERIFIED** host presentation).
pub const fn compare_arrow_glyph(arrow: CompareArrow) -> &'static str {
    match arrow {
        CompareArrow::Better => "▲",
        CompareArrow::Worse => "▼",
        CompareArrow::Equal => "=",
        CompareArrow::None => "",
    }
}

// ------------------------------------------------------------------------------------------------ Wave-2 Favorite/Trash, Eridium/SDU & Compare Delta helpers (UNVERIFIED)

/// Presentation badge for Favorite (`Star`) / Trash (`X`) item tagging (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemMarkBadge {
    #[default]
    None,
    /// Star favorite tag (`ItemMark::Favorite`, Scaleform code `2`).
    FavoriteStar,
    /// Cross trash/junk tag (`ItemMark::Junk`, Scaleform code `1`).
    TrashCross,
}

impl ItemMarkBadge {
    /// Converts an [`ItemMark`] to its presentation badge.
    pub const fn from_mark(mark: ItemMark) -> Self {
        match mark {
            ItemMark::None => ItemMarkBadge::None,
            ItemMark::Favorite => ItemMarkBadge::FavoriteStar,
            ItemMark::Junk => ItemMarkBadge::TrashCross,
        }
    }

    /// Converts this presentation badge back into [`ItemMark`].
    pub const fn to_mark(self) -> ItemMark {
        match self {
            ItemMarkBadge::None => ItemMark::None,
            ItemMarkBadge::FavoriteStar => ItemMark::Favorite,
            ItemMarkBadge::TrashCross => ItemMark::Junk,
        }
    }

    /// Scaleform `SetTrashFavoriteMark` numeric code (`0` = none, `1` = trash, `2` = favorite).
    pub const fn scaleform_code(self) -> i32 {
        item_mark_code(self.to_mark())
    }

    /// Toggles the Favorite (`Star`) tag on/off (replacing Trash if currently marked Trash).
    pub const fn toggle_favorite(self) -> Self {
        match self {
            ItemMarkBadge::FavoriteStar => ItemMarkBadge::None,
            ItemMarkBadge::None | ItemMarkBadge::TrashCross => ItemMarkBadge::FavoriteStar,
        }
    }

    /// Toggles the Trash (`X`) tag on/off (replacing Favorite if currently marked Favorite).
    pub const fn toggle_trash(self) -> Self {
        match self {
            ItemMarkBadge::TrashCross => ItemMarkBadge::None,
            ItemMarkBadge::None | ItemMarkBadge::FavoriteStar => ItemMarkBadge::TrashCross,
        }
    }

    /// Compact ASCII/symbol glyph for host overlays (`""`, `"*"`, `"X"`; `UNVERIFIED`).
    pub const fn symbol(self) -> &'static str {
        match self {
            ItemMarkBadge::None => "",
            ItemMarkBadge::FavoriteStar => "*",
            ItemMarkBadge::TrashCross => "X",
        }
    }

    /// Human-readable short badge label (`"None"`, `"Favorite"`, `"Trash"`).
    pub const fn short_label(self) -> &'static str {
        match self {
            ItemMarkBadge::None => "None",
            ItemMarkBadge::FavoriteStar => "Favorite",
            ItemMarkBadge::TrashCross => "Trash",
        }
    }

    /// Display tint color (`0xRRGGBB`; `UNVERIFIED` host palette).
    pub const fn color_hex(self) -> u32 {
        match self {
            ItemMarkBadge::None => COMPARE_EQUAL_HEX,
            ItemMarkBadge::FavoriteStar => FAVORITE_STAR_HEX,
            ItemMarkBadge::TrashCross => TRASH_CROSS_HEX,
        }
    }
}

/// Toggles Favorite (`target_favorite = true`) or Trash (`target_favorite = false`) on `current`,
/// clearing the mark if it was already set (`UNVERIFIED`).
pub const fn toggle_item_mark(current: ItemMark, target_favorite: bool) -> ItemMark {
    current.toggled(target_favorite)
}

/// Visual & toast feedback payload emitted when an item's Favorite (`star`) / Trash (`X`) mark
/// changes (`UNVERIFIED` host UI feedback).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkBadgeFeedback {
    pub item_id: u64,
    pub badge: ItemMarkBadge,
    pub scaleform_code: i32,
    pub toast_text: String,
    pub color_hex: u32,
}

/// Formats deterministic Favorite (`star`) / Trash (`X`) visual badge & toast feedback for an item
/// (`UNVERIFIED` host UI wording).
pub fn format_item_mark_feedback(item_id: u64, title: &str, new_mark: ItemMark) -> MarkBadgeFeedback {
    let badge = ItemMarkBadge::from_mark(new_mark);
    let clean_title = title.trim();
    let item_label = if clean_title.is_empty() {
        "Item"
    } else {
        clean_title
    };
    let toast_text = match badge {
        ItemMarkBadge::FavoriteStar => format!("Marked {item_label} as Favorite (*)"),
        ItemMarkBadge::TrashCross => format!("Marked {item_label} as Trash (X)"),
        ItemMarkBadge::None => format!("Cleared mark on {item_label}"),
    };
    MarkBadgeFeedback {
        item_id,
        badge,
        scaleform_code: badge.scaleform_code(),
        toast_text,
        color_hex: badge.color_hex(),
    }
}

/// Maps a gear card (Shield, Grenade Mod, Class Mod, Relic) directly to its canonical equipped
/// panel slot index (`cell5`=`4`, `cell6`=`5`, `cell7`=`6`, `cell8`=`7`), returning `None` for
/// weapons (`0..4` chosen by player active/target slot) so compare UX always targets the matching
/// gear slot (`08_real_status_inventory.png`; `UNVERIFIED` helper).
pub fn resolve_compare_equipped_cell_index(card: &InventoryItemCardView) -> Option<usize> {
    match card.gear_slot {
        Some(GearSlotKind::Shield) => Some(4),
        Some(GearSlotKind::GrenadeMod) => Some(5),
        Some(GearSlotKind::ClassMod) => Some(6),
        Some(GearSlotKind::Relic) => Some(7),
        None => None,
    }
}

/// Guard result & toast feedback for `[Q] Drop` interactions inside Inventory (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryDropFeedback {
    pub item_id: u64,
    pub allowed: bool,
    pub blocked_reason: Option<&'static str>,
    pub toast_text: String,
}

/// Validates whether `item` may be dropped from Inventory, protecting Favorite-starred items and
/// signaling clean feedback for dropped guns/shields/grenade mods (`UNVERIFIED` host guard).
pub fn format_drop_feedback(
    item_id: u64,
    title: &str,
    mark: ItemMark,
    is_equipped: bool,
) -> InventoryDropFeedback {
    let clean = title.trim();
    let label = if clean.is_empty() { "Item" } else { clean };
    if matches!(mark, ItemMark::Favorite) {
        return InventoryDropFeedback {
            item_id,
            allowed: false,
            blocked_reason: Some("FAVORITE_PROTECTED"),
            toast_text: format!("Unmark {label} as Favorite before dropping"),
        };
    }
    let toast_text = if is_equipped {
        format!("Dropped equipped {label}")
    } else {
        format!("Dropped {label}")
    };
    InventoryDropFeedback {
        item_id,
        allowed: true,
        blocked_reason: None,
        toast_text,
    }
}

/// Deterministic backpack sort mode for the Inventory movie (`Type`, `Rarity`, `Value`, `Level`,
/// `Manufacturer`, cycling via `PgUp` / `PgDn`; `UNVERIFIED` host sort ordering).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InventorySortMode {
    #[default]
    Type,
    Rarity,
    Value,
    Level,
    Manufacturer,
}

/// Explicit alias for [`InventorySortMode`] when imported alongside [`crate::inventory::InventorySortMode`].
pub type BackpackSortMode = InventorySortMode;

impl InventorySortMode {
    /// All 5 deterministic sort modes in `PgDn` cycle order.
    pub const ALL: [InventorySortMode; 5] = [
        InventorySortMode::Type,
        InventorySortMode::Rarity,
        InventorySortMode::Value,
        InventorySortMode::Level,
        InventorySortMode::Manufacturer,
    ];

    /// Zero-based index (`0..5`) inside [`Self::ALL`].
    pub const fn index(self) -> usize {
        match self {
            InventorySortMode::Type => 0,
            InventorySortMode::Rarity => 1,
            InventorySortMode::Value => 2,
            InventorySortMode::Level => 3,
            InventorySortMode::Manufacturer => 4,
        }
    }

    /// Maps an index modulo 5 back to [`InventorySortMode`].
    pub const fn from_index(idx: usize) -> Self {
        match idx % 5 {
            0 => InventorySortMode::Type,
            1 => InventorySortMode::Rarity,
            2 => InventorySortMode::Value,
            3 => InventorySortMode::Level,
            _ => InventorySortMode::Manufacturer,
        }
    }

    /// Cycles forward (`PgDn`: `Type -> Rarity -> Value -> Level -> Manufacturer -> Type`).
    pub const fn next(self) -> Self {
        Self::from_index((self.index() + 1) % 5)
    }

    /// Cycles backward (`PgUp`: `Type -> Manufacturer -> Level -> Value -> Rarity -> Type`).
    pub const fn prev(self) -> Self {
        Self::from_index((self.index() + 4) % 5)
    }

    /// Steps by any signed `delta` (`+1` = `PgDn`, `-1` = `PgUp`) with Euclidean wrap-around.
    pub fn step(self, delta: i32) -> Self {
        let idx = (self.index() as i64 + i64::from(delta)).rem_euclid(5) as usize;
        Self::from_index(idx)
    }

    /// Concise uppercase header label for `storagePanel.SetSortLabel` (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            InventorySortMode::Type => "TYPE",
            InventorySortMode::Rarity => "RARITY",
            InventorySortMode::Value => "VALUE",
            InventorySortMode::Level => "LEVEL",
            InventorySortMode::Manufacturer => "MANUFACTURER",
        }
    }

    /// Maps this movie sort mode to the closest stock [`crate::inventory::InventorySortMode`].
    pub const fn to_stock_sort_mode(self) -> StockInventorySortMode {
        match self {
            InventorySortMode::Type => StockInventorySortMode::Types,
            InventorySortMode::Rarity | InventorySortMode::Level => StockInventorySortMode::All,
            InventorySortMode::Value => StockInventorySortMode::Value,
            InventorySortMode::Manufacturer => StockInventorySortMode::Brands,
        }
    }

    /// Converts a stock [`crate::inventory::InventorySortMode`] into a corresponding movie sort mode.
    pub const fn from_stock_sort_mode(mode: StockInventorySortMode) -> Self {
        match mode {
            StockInventorySortMode::All => InventorySortMode::Rarity,
            StockInventorySortMode::Types | StockInventorySortMode::Items => InventorySortMode::Type,
            StockInventorySortMode::Brands => InventorySortMode::Manufacturer,
            StockInventorySortMode::Value => InventorySortMode::Value,
        }
    }
}

/// Deterministic backpack filter preset for the Inventory movie (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InventoryFilterMode {
    #[default]
    All,
    Weapons,
    Gear,
    Favorites,
    Trash,
}

impl InventoryFilterMode {
    pub const ALL: [InventoryFilterMode; 5] = [
        InventoryFilterMode::All,
        InventoryFilterMode::Weapons,
        InventoryFilterMode::Gear,
        InventoryFilterMode::Favorites,
        InventoryFilterMode::Trash,
    ];

    pub const fn index(self) -> usize {
        match self {
            InventoryFilterMode::All => 0,
            InventoryFilterMode::Weapons => 1,
            InventoryFilterMode::Gear => 2,
            InventoryFilterMode::Favorites => 3,
            InventoryFilterMode::Trash => 4,
        }
    }

    pub const fn from_index(idx: usize) -> Self {
        match idx % 5 {
            0 => InventoryFilterMode::All,
            1 => InventoryFilterMode::Weapons,
            2 => InventoryFilterMode::Gear,
            3 => InventoryFilterMode::Favorites,
            _ => InventoryFilterMode::Trash,
        }
    }

    pub const fn next(self) -> Self {
        Self::from_index((self.index() + 1) % 5)
    }

    pub const fn prev(self) -> Self {
        Self::from_index((self.index() + 4) % 5)
    }

    pub const fn label(self) -> &'static str {
        match self {
            InventoryFilterMode::All => "ALL",
            InventoryFilterMode::Weapons => "WEAPONS",
            InventoryFilterMode::Gear => "GEAR",
            InventoryFilterMode::Favorites => "FAVORITES",
            InventoryFilterMode::Trash => "TRASH",
        }
    }

    /// Returns `true` when `card` matches this filter preset.
    pub const fn matches(self, card: &InventoryItemCardView) -> bool {
        match self {
            InventoryFilterMode::All => true,
            InventoryFilterMode::Weapons => card.is_weapon,
            InventoryFilterMode::Gear => !card.is_weapon,
            InventoryFilterMode::Favorites => matches!(card.mark, ItemMark::Favorite),
            InventoryFilterMode::Trash => matches!(card.mark, ItemMark::Junk),
        }
    }
}

/// Deterministic numeric quality rank for rarity names (higher = rarer; `UNVERIFIED`).
pub fn rarity_sort_rank(rarity_name: &str) -> u8 {
    match rarity_name.trim().to_ascii_lowercase().as_str() {
        "pearlescent" | "pearl" | "cyan" | "effervescent" | "rainbow" => 7,
        "seraph" | "pink" => 6,
        "legendary" | "orange" => 5,
        "e-tech" | "etech" | "magenta" => 4,
        "epic" | "very rare" | "purple" => 3,
        "rare" | "blue" => 2,
        "uncommon" | "green" => 1,
        _ => 0,
    }
}

/// Deterministic type bucket rank for [`InventorySortMode::Type`] (weapons by family, then gear
/// slots in BL2 character-sheet order; `UNVERIFIED`).
pub const fn item_type_sort_rank(card: &InventoryItemCardView) -> u8 {
    if card.is_weapon {
        match card.weapon_family {
            Some(WeaponFamily::Pistol) => 0,
            Some(WeaponFamily::Smg) => 1,
            Some(WeaponFamily::AssaultRifle) => 2,
            Some(WeaponFamily::Shotgun) => 3,
            Some(WeaponFamily::SniperRifle) => 4,
            Some(WeaponFamily::Launcher) => 5,
            None => 6,
        }
    } else {
        match card.gear_slot {
            Some(GearSlotKind::Shield) => 10,
            Some(GearSlotKind::GrenadeMod) => 11,
            Some(GearSlotKind::ClassMod) => 12,
            Some(GearSlotKind::Relic) => 13,
            None => 14,
        }
    }
}

/// Strict total-order comparator for [`InventoryItemCardView`] across all 5 [`InventorySortMode`]
/// variants (`Type`, `Rarity`, `Value`, `Level`, `Manufacturer`) with deterministic tie-breaking
/// terminating on `(title_lowercase, id)` (`UNVERIFIED`).
pub fn compare_item_cards(
    a: &InventoryItemCardView,
    b: &InventoryItemCardView,
    mode: InventorySortMode,
) -> std::cmp::Ordering {
    let type_cmp = || item_type_sort_rank(a).cmp(&item_type_sort_rank(b));
    let rarity_desc = || rarity_sort_rank(&b.rarity_name).cmp(&rarity_sort_rank(&a.rarity_name));
    let level_desc = || b.level.cmp(&a.level);
    let value_desc = || b.monetary_value.cmp(&a.monetary_value);
    let mfr_asc = || {
        a.manufacturer
            .trim()
            .to_ascii_lowercase()
            .cmp(&b.manufacturer.trim().to_ascii_lowercase())
    };
    let title_asc = || {
        a.title
            .trim()
            .to_ascii_lowercase()
            .cmp(&b.title.trim().to_ascii_lowercase())
    };
    let id_asc = || a.id.cmp(&b.id);

    match mode {
        InventorySortMode::Type => type_cmp()
            .then_with(rarity_desc)
            .then_with(level_desc)
            .then_with(value_desc)
            .then_with(title_asc)
            .then_with(id_asc),
        InventorySortMode::Rarity => rarity_desc()
            .then_with(level_desc)
            .then_with(value_desc)
            .then_with(type_cmp)
            .then_with(title_asc)
            .then_with(id_asc),
        InventorySortMode::Value => value_desc()
            .then_with(rarity_desc)
            .then_with(level_desc)
            .then_with(type_cmp)
            .then_with(title_asc)
            .then_with(id_asc),
        InventorySortMode::Level => level_desc()
            .then_with(rarity_desc)
            .then_with(value_desc)
            .then_with(type_cmp)
            .then_with(title_asc)
            .then_with(id_asc),
        InventorySortMode::Manufacturer => mfr_asc()
            .then_with(type_cmp)
            .then_with(rarity_desc)
            .then_with(level_desc)
            .then_with(value_desc)
            .then_with(title_asc)
            .then_with(id_asc),
    }
}

/// Returns deterministic indices into `cards` sorted by `mode` (`UNVERIFIED`).
pub fn sort_backpack_card_indices(
    cards: &[InventoryItemCardView],
    mode: InventorySortMode,
) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..cards.len()).collect();
    indices.sort_by(|&a, &b| {
        compare_item_cards(&cards[a], &cards[b], mode).then_with(|| a.cmp(&b))
    });
    indices
}

/// Returns deterministic indices into `cards` sorted by `mode`, placing any item whose `id` is in
/// `equipped_ids` ahead of backpack entries (`UNVERIFIED` host sort option).
pub fn sort_backpack_with_equipped_first(
    cards: &[InventoryItemCardView],
    equipped_ids: &[u64],
    mode: InventorySortMode,
) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..cards.len()).collect();
    indices.sort_by(|&a, &b| {
        let a_eq = equipped_ids.contains(&cards[a].id);
        let b_eq = equipped_ids.contains(&cards[b].id);
        b_eq.cmp(&a_eq)
            .then_with(|| compare_item_cards(&cards[a], &cards[b], mode))
            .then_with(|| a.cmp(&b))
    });
    indices
}

/// Filters `cards` by `filter` and sorts the surviving indices deterministically by `sort`
/// (`UNVERIFIED`).
pub fn filter_and_sort_backpack_indices(
    cards: &[InventoryItemCardView],
    filter: InventoryFilterMode,
    sort: InventorySortMode,
) -> Vec<usize> {
    let mut indices: Vec<usize> = cards
        .iter()
        .enumerate()
        .filter_map(|(idx, card)| filter.matches(card).then_some(idx))
        .collect();
    indices.sort_by(|&a, &b| {
        compare_item_cards(&cards[a], &cards[b], sort).then_with(|| a.cmp(&b))
    });
    indices
}

/// Resolution result for one-click / quick-equip from the Backpack into an Equipped slot
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickEquipTarget {
    /// Equip weapon into unlocked weapon slot `slot_index` (`0..4`), optionally replacing an item.
    WeaponSlot {
        slot_index: usize,
        replaces_item_id: Option<u64>,
    },
    /// Equip non-weapon gear into its matching [`GearSlotKind`], optionally replacing an item.
    GearSlot {
        slot: GearSlotKind,
        replaces_item_id: Option<u64>,
    },
    /// Item's required level exceeds `player_level`.
    LevelTooLow {
        required_level: u32,
        player_level: u32,
    },
    /// Item is already equipped.
    AlreadyEquipped,
}

/// Determines the deterministic target slot for quick-equipping `card` given the current
/// [`InventoryOverlayView`] (`UNVERIFIED`):
/// - Enforces `card.level <= view.player_level`.
/// - Gear maps directly to its matching [`GearSlotKind`].
/// - Weapons prefer the first empty unlocked weapon slot (`0..slots_unlocked`), otherwise replace
///   the currently active weapon (or `equipped_cursor` if it points to an unlocked weapon slot,
///   falling back to slot `0`).
pub fn resolve_quick_equip_target(
    view: &InventoryOverlayView,
    card: &InventoryItemCardView,
) -> QuickEquipTarget {
    if card.equipped {
        return QuickEquipTarget::AlreadyEquipped;
    }
    if card.level > view.player_level {
        return QuickEquipTarget::LevelTooLow {
            required_level: card.level,
            player_level: view.player_level,
        };
    }
    if let Some(gear_slot) = card.gear_slot {
        let replaces_item_id = view.equipped_gear[gear_slot.index()]
            .as_ref()
            .map(|existing| existing.id);
        return QuickEquipTarget::GearSlot {
            slot: gear_slot,
            replaces_item_id,
        };
    }
    let unlocked = view.slots_unlocked.clamp(1, 4);
    for slot_index in 0..unlocked {
        if view.equipped_weapons[slot_index].is_none() {
            return QuickEquipTarget::WeaponSlot {
                slot_index,
                replaces_item_id: None,
            };
        }
    }
    let fallback_slot = view
        .equipped_weapons
        .iter()
        .take(unlocked)
        .position(|w| w.as_ref().is_some_and(|c| c.active_weapon))
        .or_else(|| (view.equipped_cursor < unlocked).then_some(view.equipped_cursor))
        .unwrap_or(0);
    let replaces_item_id = view.equipped_weapons[fallback_slot]
        .as_ref()
        .map(|existing| existing.id);
    QuickEquipTarget::WeaponSlot {
        slot_index: fallback_slot,
        replaces_item_id,
    }
}

/// Result of querying sellable trash-tagged backpack items for one-click vendor bulk sell
/// (`UNVERIFIED` host helper; never includes equipped items or favorite-tagged items).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BulkSellTrashSummary {
    /// Stable IDs of unequipped backpack items currently tagged [`ItemMark::Junk`].
    pub item_ids: Vec<u64>,
    /// Number of trash items ready to sell.
    pub item_count: usize,
    /// Saturating total monetary value of all sellable trash items.
    pub total_sell_value: u64,
}

impl BulkSellTrashSummary {
    /// True when at least one unequipped trash item is available to sell.
    pub const fn has_trash(&self) -> bool {
        self.item_count > 0
    }
}

/// Collects all unequipped items tagged [`ItemMark::Junk`] from a slice of [`InventoryItemCardView`]
/// cards (`UNVERIFIED` bulk-sell-trash query helper; excludes equipped and favorite items).
pub fn collect_trash_item_ids_from_cards(cards: &[InventoryItemCardView]) -> BulkSellTrashSummary {
    let mut item_ids = Vec::new();
    let mut total_sell_value = 0u64;
    for card in cards {
        if !card.equipped && card.mark == ItemMark::Junk {
            item_ids.push(card.id);
            let val = u64::try_from(card.monetary_value.max(0)).unwrap_or(0);
            total_sell_value = total_sell_value.saturating_add(val);
        }
    }
    let item_count = item_ids.len();
    BulkSellTrashSummary {
        item_ids,
        item_count,
        total_sell_value,
    }
}

/// Collects all unequipped backpack items tagged [`ItemMark::Junk`] from `view` (`UNVERIFIED`).
pub fn collect_bulk_sell_trash(view: &InventoryOverlayView) -> BulkSellTrashSummary {
    collect_trash_item_ids_from_cards(&view.backpack_rows)
}

/// Summary of total backpack value and sellable trash value for quick-filter footers
/// (`UNVERIFIED` host helper; saturating `u64` totals).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BackpackValueSummary {
    pub total_count: usize,
    pub trash_count: usize,
    pub total_value: u64,
    pub trash_value: u64,
}

/// Computes saturating backpack total value and trash sell value for `cards` (`UNVERIFIED`).
pub fn summarize_backpack_values(cards: &[InventoryItemCardView]) -> BackpackValueSummary {
    let total_count = cards.len();
    let mut trash_count = 0usize;
    for card in cards {
        if !card.equipped && card.mark == ItemMark::Junk {
            trash_count += 1;
        }
    }
    BackpackValueSummary {
        total_count,
        trash_count,
        total_value: total_backpack_value_from_cards(cards),
        trash_value: total_trash_sell_value_from_cards(cards),
    }
}

/// Formats a `u64` credit amount with thousands commas and leading `$` without truncating
/// values above `u32::MAX` (`UNVERIFIED` host footer helper).
pub fn format_credits_u64_with_commas(credits: u64) -> String {
    let digits = credits.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3 + 1);
    out.push('$');
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats the backpack quick-filter category tag (`"FILTER [ALL]"`, `"FILTER [SHIELDS]"`, etc.;
/// `UNVERIFIED` host UI label).
pub fn format_backpack_quick_filter_tag(category: BackpackFilterCategory) -> String {
    format!("FILTER [{}]", category.label())
}

/// Formats a concise backpack value & trash sell-value footer line (`UNVERIFIED` host UI label).
pub fn format_backpack_value_footer(cards: &[InventoryItemCardView]) -> String {
    let s = summarize_backpack_values(cards);
    format!(
        "Value {} | Trash ({}) {}",
        format_credits_u64_with_commas(s.total_value),
        s.trash_count,
        format_credits_u64_with_commas(s.trash_value),
    )
}

/// Returns the [`EquipLevelLockBadge`] for `card` evaluated at `player_level` (`UNVERIFIED`).
pub fn card_level_lock_badge(
    card: &InventoryItemCardView,
    player_level: u32,
) -> EquipLevelLockBadge {
    equip_level_lock_badge(card.level, player_level)
}

/// Formats a lock badge tag (`"LOCKED · requires Lv X"`) when `item_level > player_level`,
/// or `None` when equippable (`UNVERIFIED` host UI helper; never bypasses equip locks).
pub fn format_level_lock_card_tag(item_level: u32, player_level: u32) -> Option<String> {
    let badge = equip_level_lock_badge(item_level, player_level);
    badge.label.map(|label| format!("LOCKED · {label}"))
}

/// Computes dynamic backpack slot capacity for a Crazy Earl Backpack SDU upgrade tier (`0..=9`),
/// scaling linearly from `12` up to `39` (`12 + tier * 3`; `UNVERIFIED`).
pub const fn sdu_backpack_capacity_for_tier(sdu_tier: u8) -> usize {
    let clamped = if sdu_tier > SDU_MAX_UPGRADE_TIERS {
        SDU_MAX_UPGRADE_TIERS
    } else {
        sdu_tier
    };
    SDU_BASE_BACKPACK_SLOTS + (clamped as usize) * SDU_SLOTS_PER_UPGRADE
}

/// Derives the Crazy Earl Backpack SDU upgrade tier (`0..=9`) corresponding to `capacity` (`UNVERIFIED`).
pub const fn sdu_tier_for_backpack_capacity(capacity: usize) -> u8 {
    if capacity <= SDU_BASE_BACKPACK_SLOTS {
        return 0;
    }
    let extra = capacity - SDU_BASE_BACKPACK_SLOTS;
    let tier = extra / SDU_SLOTS_PER_UPGRADE;
    if tier >= SDU_MAX_UPGRADE_TIERS as usize {
        SDU_MAX_UPGRADE_TIERS
    } else {
        tier as u8
    }
}

/// Formats integer credits with thousands commas and a leading `$` (`1250` -> `"$1,250"`).
pub fn format_credits_with_commas(credits: u32) -> String {
    let clamped = credits.min(MAX_DISPLAY_CREDITS);
    let digits = clamped.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3 + 1);
    out.push('$');
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Combined Cash, Eridium, and dynamic SDU backpack capacity readout (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrencyAndSduReadout {
    pub cash: u32,
    pub eridium: u32,
    pub backpack_used: usize,
    pub backpack_max_slots: usize,
    pub sdu_tier: u8,
    pub backpack_full: bool,
    pub cash_display: String,
    pub eridium_display: String,
    pub capacity_display: String,
    /// Spaced capacity string (`"N / MAX"`, e.g. `"15 / 21"`).
    pub spaced_capacity_display: String,
}

impl CurrencyAndSduReadout {
    /// Builds a readout from raw counts, clamping Cash to [`MAX_DISPLAY_CREDITS`] and Eridium to
    /// [`MAX_DISPLAY_ERIDIUM`], and resolving dynamic SDU tier (`12..=39`; `UNVERIFIED`).
    pub fn from_counts(cash: u32, eridium: u32, used: usize, max_slots: usize) -> Self {
        let cash = cash.min(MAX_DISPLAY_CREDITS);
        let eridium = eridium.min(MAX_DISPLAY_ERIDIUM);
        let effective_max = if max_slots == 0 {
            SDU_BASE_BACKPACK_SLOTS
        } else {
            max_slots.clamp(SDU_BASE_BACKPACK_SLOTS, SDU_MAX_BACKPACK_SLOTS)
        };
        let sdu_tier = sdu_tier_for_backpack_capacity(effective_max);
        let backpack_full = used >= effective_max;
        let cash_display = format_credits_with_commas(cash);
        let eridium_display = format!("E {eridium}");
        let capacity_display = format!("{used}/{effective_max}");
        let spaced_capacity_display = format_backpack_count_spaced(used, effective_max);
        Self {
            cash,
            eridium,
            backpack_used: used,
            backpack_max_slots: effective_max,
            sdu_tier,
            backpack_full,
            cash_display,
            eridium_display,
            capacity_display,
            spaced_capacity_display,
        }
    }

    /// Builds a readout directly from an [`InventoryOverlayView`].
    pub fn from_view(view: &InventoryOverlayView) -> Self {
        Self::from_counts(
            view.money,
            view.eridium,
            view.backpack_used,
            view.backpack_capacity,
        )
    }

    /// Formats the backpack slot counter header (`"Backpack 12/12 — FULL"` when full, else
    /// `"Backpack N/MAX"`; **UNVERIFIED**).
    pub fn backpack_header(&self) -> String {
        format_backpack_capacity_header(self.backpack_used, self.backpack_max_slots)
    }

    /// Formats a compact `$WillowBody` Flash HTML readout combining Cash, Eridium, and Backpack
    /// SDU slot usage (highlighting `— FULL` in red when at capacity; `UNVERIFIED`).
    pub fn format_flash_html(&self) -> String {
        let cap_col = if self.backpack_full {
            COMPARE_WORSE_HEX
        } else {
            CARD_TEXT_COLOUR
        };
        let cap_label = if self.backpack_full {
            format!("{} — FULL", self.capacity_display)
        } else {
            self.capacity_display.clone()
        };
        format!(
            "<font face=\"$WillowBody\" size=\"15\"><font color=\"#{CREDITS_TEXT_HEX:06x}\">{}</font>   <font color=\"#{ERIDIUM_TEXT_HEX:06x}\">{}</font>   <font color=\"#{cap_col:06x}\">BACKPACK {}</font></font>",
            escape_flash_html(&self.cash_display),
            escape_flash_html(&self.eridium_display),
            escape_flash_html(&cap_label),
        )
    }
}

fn compact_compare_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Canonical stat categories for side-by-side item compare delta formatting (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareStatKind {
    Damage,
    Accuracy,
    FireRate,
    ReloadSpeed,
    MagazineSize,
    ShieldCapacity,
    ShieldRechargeRate,
    ShieldRechargeDelay,
    FuseTime,
    BlastRadius,
    ClassModBonus,
    Other { higher_is_better: Option<bool> },
}

impl CompareStatKind {
    /// Classifies a stat row key (or label fallback) into a [`CompareStatKind`] across ALL weapon,
    /// shield, grenade, and class mod stats, preserving explicit `higher_is_better` polarity for
    /// unrecognized keys and strictly treating `ReloadTime`/`ReloadSpeed`, `RechargeDelay`, and
    /// `FuseTime` as lower-is-better (`UNVERIFIED`).
    pub fn from_stat_key(key: &str, higher_is_better_fallback: Option<bool>) -> Self {
        let compact = compact_compare_key(key);
        match compact.as_str() {
            "damage"
            | "dmg"
            | "weapondamage"
            | "grenadedamage"
            | "burndamage"
            | "shockdamage"
            | "corrosivedamage"
            | "explosivedamage"
            | "ampdamage"
            | "novadamage"
            | "roiddamage"
            | "spikedamage" => CompareStatKind::Damage,
            "accuracy" | "acc" => CompareStatKind::Accuracy,
            "firerate" | "rateoffire" => CompareStatKind::FireRate,
            "reloadspeed" | "reloadtime" | "reload" => CompareStatKind::ReloadSpeed,
            "magazinesize" | "magsize" | "magazine" | "clipsize" | "clip" => {
                CompareStatKind::MagazineSize
            }
            "capacity" | "shieldcapacity" => CompareStatKind::ShieldCapacity,
            "rechargerate" | "shieldrechargerate" => CompareStatKind::ShieldRechargeRate,
            "rechargedelay" | "shieldrechargedelay" | "delay" => {
                CompareStatKind::ShieldRechargeDelay
            }
            "fusetime" | "grenadefusetime" | "fuse" => CompareStatKind::FuseTime,
            "blastradius" | "grenadeblastradius" | "radius" => CompareStatKind::BlastRadius,
            "smgdamage"
            | "gundamage"
            | "pistoldamage"
            | "shotgundamage"
            | "sniperdamage"
            | "assaultrifledamage"
            | "launcherdamage"
            | "meleedamage"
            | "critdamage"
            | "criticaldamage"
            | "criticalhitdamage"
            | "cooldownrate"
            | "actionskillcooldown"
            | "actionskillcooldownrate"
            | "maxhealth"
            | "healthregen"
            | "teamhealthregen"
            | "elementalchance"
            | "effectchance"
            | "ignitechance"
            | "electrocutechance"
            | "corrodechance"
            | "slagchance"
            | "absorbchance"
            | "elementalresistance"
            | "reloadspeedbonus"
            | "shieldcapacitybonus" => CompareStatKind::ClassModBonus,
            _ => {
                if compact.contains("delay")
                    || compact.contains("fusetime")
                    || compact.contains("reloadtime")
                {
                    CompareStatKind::Other {
                        higher_is_better: Some(false),
                    }
                } else {
                    CompareStatKind::Other {
                        higher_is_better: higher_is_better_fallback,
                    }
                }
            }
        }
    }

    /// True when a numerically larger value is better (`false` for Reload Speed / `ReloadTime`,
    /// Shield `RechargeDelay`, and Grenade `FuseTime` where fewer seconds is better; `UNVERIFIED`).
    pub const fn higher_is_better(self) -> Option<bool> {
        match self {
            CompareStatKind::Damage
            | CompareStatKind::Accuracy
            | CompareStatKind::FireRate
            | CompareStatKind::MagazineSize
            | CompareStatKind::ShieldCapacity
            | CompareStatKind::ShieldRechargeRate
            | CompareStatKind::BlastRadius
            | CompareStatKind::ClassModBonus => Some(true),
            CompareStatKind::ReloadSpeed
            | CompareStatKind::ShieldRechargeDelay
            | CompareStatKind::FuseTime => Some(false),
            CompareStatKind::Other { higher_is_better } => higher_is_better,
        }
    }
}

/// Formatted side-by-side item compare delta for one stat row (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct StatCompareDelta {
    pub key: String,
    pub label: String,
    pub kind: CompareStatKind,
    pub arrow: CompareArrow,
    pub raw_delta: f64,
    /// Numeric delta string (`"+12"`, `"-0.4"`, `"0"`, or `""` when incomparable).
    pub formatted_delta: String,
    /// Quality indicator (`"+"` for Better, `"-"` for Worse, `"="` for Equal, `""` for None).
    pub quality_sign: &'static str,
    /// Tint color (`COMPARE_BETTER_HEX` green, `COMPARE_WORSE_HEX` red, `COMPARE_EQUAL_HEX` neutral).
    pub color_hex: u32,
    /// Escaped Flash HTML snippet (`<font color="#58e058">▲ (+12)</font>` etc.).
    pub flash_html: String,
}

impl StatCompareDelta {
    /// Returns the typed [`StatDeltaKind`] (`Better`, `Worse`, `Equal`, or `None`; `UNVERIFIED`).
    pub const fn delta_kind(&self) -> StatDeltaKind {
        self.arrow
    }

    /// Crisp Unicode delta glyph (`"▲"` green upgrade, `"▼"` red downgrade, `"="` equal, `""` none;
    /// **UNVERIFIED**).
    pub const fn arrow_glyph(&self) -> &'static str {
        compare_arrow_glyph(self.arrow)
    }

    /// Plain-text delta string pairing [`Self::arrow_glyph`] with [`Self::formatted_delta`]
    /// (e.g. `"▲ +24"`, `"▼ -2.5"`, `"= 0.0"`, `""` when incomparable; **UNVERIFIED**).
    pub fn format_arrow_delta_text(&self) -> String {
        let glyph = self.arrow_glyph();
        if glyph.is_empty() || self.formatted_delta.is_empty() {
            String::new()
        } else {
            format!("{glyph} {}", self.formatted_delta)
        }
    }
}

fn is_non_finite_card_token(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "nan" | "inf" | "infinity" | "nans" | "infs" | "qnan" | "snan"
    ) {
        return true;
    }
    if let Some((left, right)) = lower.split_once('x')
        && (!left.is_empty() || !right.is_empty())
        && (matches!(left, "nan" | "inf" | "infinity" | "qnan" | "snan")
            || matches!(right, "nan" | "inf" | "infinity" | "qnan" | "snan"))
    {
        return true;
    }
    false
}

/// Formats an unsigned/signed finite value using pure integer math (N6 clean, zero Rust float
/// format specs) for card fallback display (**UNVERIFIED**).
fn format_unsigned_or_signed_fixed(value: f64, decimals: u8) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    let dec = decimals.min(2);
    let scale: u64 = match dec {
        0 => 1,
        1 => 10,
        _ => 100,
    };
    let clamped = value.clamp(-1.0e12, 1.0e12);
    let scaled_f = (clamped * scale as f64).round();
    if !scaled_f.is_finite() {
        return None;
    }
    let signed = scaled_f as i64;
    let sign = if signed < 0 { "-" } else { "" };
    let mag = signed.unsigned_abs();
    let whole = mag / scale;
    let frac = mag % scale;
    Some(match dec {
        0 => format!("{sign}{whole}"),
        1 => format!("{sign}{whole}.{frac}"),
        _ => format!("{sign}{whole}.{frac:02}"),
    })
}

/// Scrubs non-finite float tokens (`"NaN"`, `"inf"`, `"-inf"`, `"Infinity"`, `"NaNx6"`, etc.)
/// out of item card stat display strings before formatting into Flash/Ruffle so cards NEVER print
/// `"NaN"` or `"inf"`. Falls back to formatting finite `fallback_value` (with optional `pellets`),
/// or `"--"` if no finite fallback exists (**UNVERIFIED** host guard).
pub fn scrub_card_stat_value_text(
    raw: &str,
    fallback_value: Option<f64>,
    pellets: Option<u32>,
    decimals: u8,
) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let has_legacy_msvc = lower.contains("#ind")
        || lower.contains("#inf")
        || lower.contains("#qnan")
        || lower.contains("#snan");
    let has_bad_token = has_legacy_msvc
        || trimmed
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|tok| !tok.is_empty())
            .any(is_non_finite_card_token);
    if !trimmed.is_empty() && !has_bad_token {
        return trimmed.to_string();
    }
    if let Some(val) = fallback_value.filter(|v| v.is_finite())
        && let Some(mut formatted) = format_unsigned_or_signed_fixed(val, decimals)
    {
        if let Some(p) = pellets.filter(|&p| p > 1) {
            formatted.push_str(&format!("x{p}"));
        }
        return formatted;
    }
    "--".to_string()
}

fn find_matching_compare_stat<'a>(
    stat: &InventoryStatRowView,
    other_stats: &'a [InventoryStatRowView],
) -> Option<&'a InventoryStatRowView> {
    if let Some(exact) = other_stats.iter().find(|c| c.key == stat.key) {
        return Some(exact);
    }
    let compact_key = compact_compare_key(&stat.key);
    if !compact_key.is_empty()
        && let Some(norm) = other_stats
            .iter()
            .find(|c| compact_compare_key(&c.key) == compact_key)
    {
        return Some(norm);
    }
    let trimmed_label = stat.label.trim();
    if !trimmed_label.is_empty() {
        return other_stats
            .iter()
            .find(|c| c.label.trim().eq_ignore_ascii_case(trimmed_label));
    }
    None
}

fn resolve_compare_stat_kind(stat: &InventoryStatRowView) -> CompareStatKind {
    let by_key = CompareStatKind::from_stat_key(&stat.key, stat.higher_is_better);
    if !matches!(by_key, CompareStatKind::Other { higher_is_better: None }) {
        return by_key;
    }
    CompareStatKind::from_stat_key(&stat.label, stat.higher_is_better)
}

/// Formats a finite signed number with `0..=2` decimal places using pure integer math (no Rust
/// float format specs, `crate_edges_test.py` N6 clean). Returns `None` on `NaN`/`Inf` (`UNVERIFIED`).
pub fn format_signed_fixed(value: f64, decimals: u8) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    let dec = decimals.min(2);
    let scale: i64 = match dec {
        0 => 1,
        1 => 10,
        _ => 100,
    };
    let scaled_f = (value * scale as f64).round();
    if !scaled_f.is_finite() {
        return None;
    }
    let clamped = scaled_f.clamp(-1.0e12, 1.0e12) as i64;
    if clamped == 0 {
        return Some(match dec {
            0 => "0".to_string(),
            1 => "0.0".to_string(),
            _ => "0.00".to_string(),
        });
    }
    let sign = if clamped > 0 { "+" } else { "-" };
    let mag = clamped.unsigned_abs();
    let whole = mag / (scale as u64);
    let frac = mag % (scale as u64);
    Some(match dec {
        0 => format!("{sign}{whole}"),
        1 => format!("{sign}{whole}.{frac}"),
        _ => format!("{sign}{whole}.{frac:02}"),
    })
}

/// Computes a formatted side-by-side stat compare delta for `stat` against `other_stats` with full
/// NaN/Inf guards and strict lower-is-better handling for `ReloadTime`, `RechargeDelay`, and
/// `FuseTime` (`UNVERIFIED`).
pub fn format_stat_compare_delta(
    stat: &InventoryStatRowView,
    other_stats: &[InventoryStatRowView],
) -> StatCompareDelta {
    let kind = resolve_compare_stat_kind(stat);
    let Some(other) = find_matching_compare_stat(stat, other_stats) else {
        return StatCompareDelta {
            key: stat.key.clone(),
            label: stat.label.clone(),
            kind,
            arrow: CompareArrow::None,
            raw_delta: 0.0,
            formatted_delta: String::new(),
            quality_sign: "",
            color_hex: COMPARE_EQUAL_HEX,
            flash_html: String::new(),
        };
    };

    let v = f64::from(stat.value) * f64::from(stat.pellets.unwrap_or(1).max(1));
    let ov = f64::from(other.value) * f64::from(other.pellets.unwrap_or(1).max(1));
    let raw_delta = v - ov;
    if !v.is_finite() || !ov.is_finite() || !raw_delta.is_finite() {
        return StatCompareDelta {
            key: stat.key.clone(),
            label: stat.label.clone(),
            kind,
            arrow: CompareArrow::None,
            raw_delta: 0.0,
            formatted_delta: String::new(),
            quality_sign: "",
            color_hex: COMPARE_EQUAL_HEX,
            flash_html: String::new(),
        };
    }

    // Known stat categories enforce canonical polarity (strictly lower-is-better for ReloadTime,
    // RechargeDelay, and FuseTime), falling back to `stat.higher_is_better` for custom stats.
    let polarity = kind.higher_is_better().or(stat.higher_is_better);
    let arrow = match polarity {
        None => CompareArrow::Equal,
        Some(higher_is_better) => {
            if raw_delta.abs() < 1.0e-6 {
                CompareArrow::Equal
            } else if (higher_is_better && raw_delta > 0.0)
                || (!higher_is_better && raw_delta < 0.0)
            {
                CompareArrow::Better
            } else {
                CompareArrow::Worse
            }
        }
    };
    let (quality_sign, color_hex) = match arrow {
        CompareArrow::Better => ("+", COMPARE_BETTER_HEX),
        CompareArrow::Worse => ("-", COMPARE_WORSE_HEX),
        CompareArrow::Equal => ("=", COMPARE_EQUAL_HEX),
        CompareArrow::None => ("", COMPARE_EQUAL_HEX),
    };
    let arrow_glyph = compare_arrow_glyph(arrow);
    let formatted_delta = format_signed_fixed(raw_delta, stat.decimals).unwrap_or_default();
    let flash_html = if formatted_delta.is_empty() {
        String::new()
    } else {
        format!(
            "<font face=\"$WillowBody\" size=\"{CARD_TEXT_SIZE}\" color=\"#{color_hex:06x}\">{} ({})</font>",
            escape_flash_html(arrow_glyph),
            escape_flash_html(&formatted_delta),
        )
    };
    StatCompareDelta {
        key: stat.key.clone(),
        label: stat.label.clone(),
        kind,
        arrow,
        raw_delta,
        formatted_delta,
        quality_sign,
        color_hex,
        flash_html,
    }
}

/// Computes formatted side-by-side compare deltas for every stat row on `selected` relative to
/// `compare_against` (`UNVERIFIED`).
pub fn build_side_by_side_compare_deltas(
    selected: &InventoryItemCardView,
    compare_against: &InventoryItemCardView,
) -> Vec<StatCompareDelta> {
    selected
        .stats
        .iter()
        .map(|stat| format_stat_compare_delta(stat, &compare_against.stats))
        .collect()
}

/// Escapes `&`, `<`, `>`, and `"` for Flash `TextField.htmlText` / `SetTitle`.
pub fn escape_flash_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn format_flash_font(html_body: &str, size: u32, tint: u32, align: Option<&str>) -> String {
    let inner = format!(
        "<font face=\"$WillowBody\" size=\"{size}\" color=\"#{tint:06x}\">{html_body}</font>"
    );
    match align {
        Some(a) if !a.is_empty() => format!("<p align=\"{a}\">{inner}</p>"),
        _ => inner,
    }
}

/// Formats a stat value for `ItemCard.statN.mainField`, scrubbing non-finite `"NaN"`/`"inf"`
/// tokens first and rendering multi-pellet suffixes like `21x7` with a smaller gold `x7`
/// matching `tools/hud_overlay/item_card.js:194-197`.
fn format_stat_main_html(stat: &InventoryStatRowView) -> String {
    let clean_display = scrub_card_stat_value_text(
        &stat.display,
        Some(f64::from(stat.value)),
        stat.pellets,
        stat.decimals,
    );
    if let Some(pellets) = stat.pellets.filter(|&p| p > 1) {
        let suffix = format!("x{pellets}");
        if let Some(prefix) = clean_display.strip_suffix(&suffix) {
            return format!(
                "{}<font size=\"{PROJECTILE_COUNT_SIZE}\" color=\"#{CARD_PROJECTILE_COLOUR:06x}\">{suffix}</font>",
                escape_flash_html(prefix),
            );
        }
    }
    if let Some((left, right)) = clean_display.split_once('x')
        && !left.is_empty()
        && !right.is_empty()
        && left.chars().all(|c| c.is_ascii_digit() || c == '.')
        && right.chars().all(|c| c.is_ascii_digit())
    {
        return format!(
            "{}<font size=\"{PROJECTILE_COUNT_SIZE}\" color=\"#{CARD_PROJECTILE_COLOUR:06x}\">x{right}</font>",
            escape_flash_html(left),
        );
    }
    escape_flash_html(&clean_display)
}

/// Computes a compare arrow for `stat` against `other_stats` (`tools/hud_overlay/item_card.js:134-143`),
/// strictly enforcing lower-is-better polarity for `ReloadTime`, `RechargeDelay`, and `FuseTime`
/// and guarding against `NaN`/`Inf` inputs.
fn compute_compare_arrow(
    stat: &InventoryStatRowView,
    other_stats: &[InventoryStatRowView],
) -> CompareArrow {
    let Some(other) = find_matching_compare_stat(stat, other_stats) else {
        return CompareArrow::None;
    };
    let kind = resolve_compare_stat_kind(stat);
    let Some(higher_is_better) = kind.higher_is_better().or(stat.higher_is_better) else {
        return CompareArrow::Equal;
    };
    let v = f64::from(stat.value) * f64::from(stat.pellets.unwrap_or(1).max(1));
    let ov = f64::from(other.value) * f64::from(other.pellets.unwrap_or(1).max(1));
    if !v.is_finite() || !ov.is_finite() {
        return CompareArrow::None;
    }
    let delta = v - ov;
    if delta.abs() < 1.0e-6 {
        return CompareArrow::Equal;
    }
    let better = if higher_is_better { delta > 0.0 } else { delta < 0.0 };
    if better {
        CompareArrow::Better
    } else {
        CompareArrow::Worse
    }
}

/// Returns true when equipped slot `index` (`0..8`) cannot accept `selected_card` during Compare /
/// Pending-Swap mode (`tools/hud_overlay/inventory.js:1639-1644`).
fn compare_refuses_cell(view: &InventoryOverlayView, index: usize) -> bool {
    if !is_compare_mode(view) {
        return false;
    }
    let Some(source) = view.selected_card.as_ref() else {
        return false;
    };
    match source.gear_slot {
        Some(gear) => index != 4 + gear.index(),
        None => index >= 4,
    }
}

fn is_compare_mode(view: &InventoryOverlayView) -> bool {
    view.compare_active || view.pending_swap_label.is_some()
}

fn is_backpack_origin_transfer(view: &InventoryOverlayView) -> bool {
    view.pending_swap_label.is_some()
        && !view.transfer_from_equipped
        && view.focus == InventoryPanelFocus::Equipped
}

fn is_equipped_origin_transfer(view: &InventoryOverlayView) -> bool {
    view.transfer_from_equipped
        || (view.pending_swap_label.is_some() && view.focus == InventoryPanelFocus::Backpack)
}

fn is_backpack_focused(view: &InventoryOverlayView) -> bool {
    view.focus == InventoryPanelFocus::Backpack && !is_compare_mode(view)
}

fn selected_empty_backpack_index(view: &InventoryOverlayView) -> Option<usize> {
    if view.focus != InventoryPanelFocus::Backpack || is_compare_mode(view) {
        return None;
    }
    if view.selected_empty_backpack_slot || view.backpack_cursor >= view.backpack_rows.len() {
        Some(view.backpack_cursor.saturating_sub(view.backpack_rows.len()))
    } else {
        None
    }
}

fn list_peek_height(view: &InventoryOverlayView) -> f64 {
    if selected_empty_backpack_index(view).is_some() {
        if is_backpack_focused(view) { 42.0 } else { 24.0 }
    } else {
        PEEK_HEIGHT
    }
}

fn infer_card_element(item: &InventoryItemCardView) -> &'static str {
    for stat in &item.stats {
        match stat.icon.as_str() {
            "elementFire" => return "fire",
            "elementShock" => return "shock",
            "elementCorrosive" => return "corrosive",
            "elementSlag" => return "slag",
            "elementExplosive" => return "explosive",
            _ => {}
        }
    }
    "none"
}

/// Projects `_root` SWF movie bounds from the `1280x720` stage-rewritten `StatusMenu.swf`
/// (`sx = 1.0, sy = 1.0`, zero aspect distortion) into tilted `1280x720` screen AABB coordinates
/// matching `UiCompositor`'s `vs_tilted` (`UNVERIFIED` host approximation).
pub fn project_status_menu_bounds(tilt: Menu3dTilt, bounds: ClipBounds) -> [f32; 4] {
    tilt.project_rect_f32(bounds)
}

/// Projects an `ItemCard.bkgd` rect to its opaque screen-space occluder AABB in `1280x720` stage
/// coordinates: trims the outer translucent glow (~4.5% each side, matching `FRAME_INSET = 0.896`)
/// so adjacent cells stay unclipped, and expands `y` slightly to cover the top `LEVEL REQUIREMENT`
/// banner and bottom `$VALUE` plate (`UNVERIFIED` host tuning).
pub fn project_card_occluder_to_stage(tilt: Menu3dTilt, bkgd: ClipBounds) -> [f32; 4] {
    let rect = project_status_menu_bounds(tilt, bkgd);
    let w = (rect[2] - rect[0]).max(0.0);
    let glow_trim = w * 0.045;
    [
        rect[0] + glow_trim,
        (rect[1] - 14.0).max(0.0),
        (rect[2] - glow_trim).max(rect[0] + glow_trim),
        (rect[3] + 14.0).min(STATUS_MENU_STAGE_HEIGHT as f32),
    ]
}

// ------------------------------------------------------------------------------------------------ layout geometry structs

#[derive(Debug, Clone, Copy)]
struct PanelPose {
    scale: f64,
    scale_y: f64,
    left: f64,
    top: f64,
}

#[derive(Debug, Clone, Copy)]
struct ClipHome {
    x: f64,
    y: f64,
    xs: f64,
    ys: f64,
}

#[derive(Debug, Clone, Copy)]
struct GearCellHome {
    y: f64,
    yscale: f64,
    y_min: f64,
    y_max: f64,
}

#[derive(Debug, Clone, Copy)]
struct ChromeTarget {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

#[derive(Debug, Clone, Copy)]
struct CardFitTarget {
    width: f64,
    x: f64,
    y: f64,
    height_scale: f64,
}

const fn card_fit_target(visible: f64, left: f64, top: f64, height_scale: f64) -> CardFitTarget {
    let width = visible / FRAME_INSET;
    CardFitTarget {
        width,
        x: left - (width - visible) * 0.5,
        y: top,
        height_scale,
    }
}

const CARD_FIT_SINGLE: CardFitTarget = card_fit_target(309.0, 214.0, 86.0, 1.06);
const CARD_FIT_LEFT: CardFitTarget = card_fit_target(266.0, 108.0, 88.0, 1.04);
const CARD_FIT_LEFT_FROM_EQUIPPED: CardFitTarget = card_fit_target(266.0, 108.0, 78.0, 1.05);
const CARD_FIT_RIGHT: CardFitTarget = card_fit_target(258.0, 574.0, 96.0, 1.05);
const CARD_FIT_INSPECT: CardFitTarget = card_fit_target(303.0, 52.0, 41.0, 1.0);
const INSPECT_HINT_DX: f64 = 62.0;
const INSPECT_HINT_EXTRA_WIDTH: f64 = 240.0;

const COMPARE_AMMO_TARGET: ChromeTarget = ChromeTarget {
    left: 108.0,
    top: 490.0,
    width: 266.0,
    height: 140.0,
};

const FOCUS_CHROME_TARGETS: [(&str, ChromeTarget); 2] = [
    (
        "inventory.storageCount",
        ChromeTarget {
            left: 770.0,
            top: 538.0,
            width: 176.0,
            height: 81.0,
        },
    ),
    (
        "inventory.ammo",
        ChromeTarget {
            left: 210.0,
            top: 493.0,
            width: 296.0,
            height: 146.0,
        },
    ),
];

#[derive(Debug, Clone)]
enum BackpackEntry<'a> {
    Header(&'a str),
    Item {
        row_index: usize,
        item: &'a InventoryItemCardView,
    },
    Empty {
        empty_index: usize,
    },
}

struct RenderedListHeader {
    path: String,
    y: f64,
    bounds: ClipBounds,
    centre_y: f64,
}

struct RenderedBackpackCell<'a> {
    path: String,
    item: &'a InventoryItemCardView,
    selected: bool,
}

#[derive(Debug, Clone)]
struct ActiveRowSlot {
    path: String,
    y: f64,
    item_id: Option<u64>,
    empty_index: Option<usize>,
    selected: bool,
    has_green_frame: bool,
}

// ------------------------------------------------------------------------------------------------ diff cache

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedSlotKey {
    occupied: bool,
    locked: bool,
    color_hex: u32,
    mark_code: i32,
    selected: bool,
    refused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedBackpackWindowKey {
    rows: Vec<(u64, u32, Option<String>)>,
    focus: InventoryPanelFocus,
    compare_mode: bool,
    backpack_origin_transfer: bool,
    sort_mode: StockInventorySortMode,
    first_entry: usize,
    backpack_capacity: usize,
    peek_height_tenths: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedBackpackKey {
    window: AppliedBackpackWindowKey,
    row_marks: Vec<(u64, i32)>,
    selected_id: Option<u64>,
    selected_empty_index: Option<usize>,
}

#[derive(Debug, Clone, Default)]
struct AppliedInventoryCache {
    presentation: Option<StatusMenuPresentation>,
    focus: Option<InventoryPanelFocus>,
    compare_mode: Option<bool>,
    sort_mode: Option<StockInventorySortMode>,
    backpack_used: Option<usize>,
    backpack_capacity: Option<usize>,
    money: Option<u32>,
    eridium: Option<u32>,
    ammo: Option<Vec<InventoryAmmoView>>,
    ammo_highlight: Option<&'static str>,
    slots: Option<[AppliedSlotKey; 8]>,
    backpack: Option<AppliedBackpackKey>,
    selected_card: Option<Option<InventoryItemCardView>>,
    compare_card: Option<Option<InventoryItemCardView>>,
    compare_active: Option<bool>,
    pending_swap_label: Option<Option<String>>,
    player_level: Option<u32>,
    tooltip_html: Option<String>,
    visibility_key: Option<(bool, bool, bool)>,
}

/// Clips inside `inventory` hidden in [`StatusMenuPresentation::EchoChromeWithOverlay`].
const CHROME_HIDDEN_INVENTORY_CLIPS: &[&str] = &[
    "equippedPanel",
    "storagePanel",
    "ammo",
    "currencyPanel",
    "storageCount",
    "mainCard",
    "compareCard",
    "arrowLeft",
    "arrowRight",
];

const CHROME_HIDDEN_ROOT_CLIPS: &[&str] = &["tooltips"];

// ------------------------------------------------------------------------------------------------ Bl2InventoryDriver

/// Stateful diff-pushing driver for Borderlands 2's native `UI_StatusMenu.StatusMenu` Scaleform
/// movie running inside [`RuffleMoviePlayer`].
///
/// Direct `load_with_virtual_assets` loads `StatusMenu.swf` at `_root` (`""`), so clip paths are
/// `ring`, `scanlines`, `header`, `tooltips`, and `inventory.*`.
pub struct Bl2InventoryDriver {
    movie: MovieHandle,
    presentation: StatusMenuPresentation,
    active_tab: StatusMenuTab,
    applied_tab: Option<StatusMenuTab>,
    applied_tab_revision: Option<(u64, u64)>,
    tab_panel_visible: bool,
    cached_skill_hit_rects: Vec<(usize, usize, [f32; 4])>,
    booted: bool,
    boot_ticks: u32,
    boot_budget_exceeded: bool,
    boot_report: InventoryBootReport,
    entered_inventory: bool,
    movie_configured: bool,
    composition_applied: bool,
    has_real_layout: bool,
    open_settle_ticks: u32,
    open_settle_streak: u32,
    last_open_bounds_sig: String,
    last_synced_bounds_sig: String,
    last_frames_stepped: u64,
    root_keys: BTreeSet<String>,
    inv_keys: BTreeSet<String>,
    last: AppliedInventoryCache,
    compare_layout_active: bool,
    compare_started_from_left: bool,
    slots_unlocked: usize,
    last_view_slots_unlocked: Option<usize>,
    inspect_mode: bool,
    last_view_inspect_open: Option<bool>,
    inspect_applied: bool,
    inspect_tooltips_home: Option<(f64, f64, f64)>,
    settle_frames_remaining: u8,
    reassert_frames_remaining: u8,
    hovered_cell_path: Option<String>,
    hovered_nav_tab: Option<usize>,
    more_up_visible: bool,
    more_down_visible: bool,
    equipped_home: Option<ClipHome>,
    focus_chrome_homes: BTreeMap<String, ClipHome>,
    compare_gear_cell_home: BTreeMap<usize, GearCellHome>,
    stat_main_x: BTreeMap<String, f64>,
    stat_visibility: BTreeMap<String, bool>,
    card_y_correction: BTreeMap<String, f64>,
    card_y_left: BTreeMap<String, f64>,
    band_serial: u32,
    band_names: Vec<String>,
    list_header_serial: u32,
    list_header_names: Vec<String>,
    row_generation: u32,
    active_row_names: Vec<String>,
    active_visible_rows: Vec<ActiveRowSlot>,
    active_backpack_cell_paths: Vec<String>,
    displayed_cell_marks: BTreeMap<String, i32>,
    last_local_panel_bounds: Option<ClipBounds>,
    last_row_width: f64,
    last_row_pitch: f64,
    last_panel_pose: Option<PanelPose>,
    last_backpack_list_top: f64,
    last_backpack_clip_span: f64,
    list_overhang: f64,
    visual_layout: InventoryVisualLayout,
    avm_calls_total: u64,
    ow_row_rebuilds_total: u64,
}

impl Bl2InventoryDriver {
    /// Creates a new driver bound to a loaded `UI_StatusMenu/StatusMenu.swf` [`MovieHandle`]
    /// defaulting to full native BL2 Scaleform panels ([`StatusMenuPresentation::NativeFullPanels`]).
    pub fn new(movie: MovieHandle) -> Self {
        Self::with_presentation(movie, StatusMenuPresentation::NativeFullPanels)
    }

    /// Creates a new driver with an explicit [`StatusMenuPresentation`] mode.
    pub fn with_presentation(movie: MovieHandle, presentation: StatusMenuPresentation) -> Self {
        Self {
            movie,
            presentation,
            active_tab: StatusMenuTab::Inventory,
            applied_tab: None,
            applied_tab_revision: None,
            tab_panel_visible: false,
            cached_skill_hit_rects: Vec::new(),
            booted: false,
            boot_ticks: 0,
            boot_budget_exceeded: false,
            boot_report: InventoryBootReport::default(),
            entered_inventory: false,
            movie_configured: false,
            composition_applied: false,
            has_real_layout: false,
            open_settle_ticks: 0,
            open_settle_streak: 0,
            last_open_bounds_sig: String::new(),
            last_synced_bounds_sig: String::new(),
            last_frames_stepped: 0,
            root_keys: BTreeSet::new(),
            inv_keys: BTreeSet::new(),
            last: AppliedInventoryCache::default(),
            compare_layout_active: false,
            compare_started_from_left: false,
            slots_unlocked: 4,
            last_view_slots_unlocked: None,
            inspect_mode: false,
            last_view_inspect_open: None,
            inspect_applied: false,
            inspect_tooltips_home: None,
            settle_frames_remaining: 0,
            reassert_frames_remaining: 0,
            hovered_cell_path: None,
            hovered_nav_tab: None,
            more_up_visible: false,
            more_down_visible: false,
            equipped_home: None,
            focus_chrome_homes: BTreeMap::new(),
            compare_gear_cell_home: BTreeMap::new(),
            stat_main_x: BTreeMap::new(),
            stat_visibility: BTreeMap::new(),
            card_y_correction: BTreeMap::new(),
            card_y_left: BTreeMap::new(),
            band_serial: 0,
            band_names: Vec::new(),
            list_header_serial: 0,
            list_header_names: Vec::new(),
            row_generation: 0,
            active_row_names: Vec::new(),
            active_visible_rows: Vec::new(),
            active_backpack_cell_paths: Vec::new(),
            displayed_cell_marks: BTreeMap::new(),
            last_local_panel_bounds: None,
            last_row_width: 0.0,
            last_row_pitch: ROW_PITCH,
            last_panel_pose: None,
            last_backpack_list_top: LIST_TOP,
            last_backpack_clip_span: VISIBLE_ROWS * ROW_PITCH + PEEK_HEIGHT,
            list_overhang: 0.0,
            visual_layout: InventoryVisualLayout::default(),
            avm_calls_total: 0,
            ow_row_rebuilds_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] driven by this inventory driver.
    pub fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// Active presentation mode.
    pub fn presentation(&self) -> StatusMenuPresentation {
        self.presentation
    }

    /// Currently active `UI_StatusMenu.StatusMenu` top-bar tab (`Inventory` by default).
    pub const fn active_tab(&self) -> StatusMenuTab {
        self.active_tab
    }

    /// Selects `tab` as the active StatusMenu tab. Returns `true` when the active tab changed.
    pub fn set_active_tab(&mut self, tab: StatusMenuTab) -> bool {
        if self.active_tab == tab {
            return false;
        }
        self.active_tab = tab;
        if self.hovered_nav_tab == Some(tab.index()) {
            self.hovered_nav_tab = None;
        }
        if tab.is_inventory() {
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        }
        true
    }

    /// Cycles the active StatusMenu tab by `delta` with wrap-around across all 5 tabs.
    pub fn cycle_tab(&mut self, delta: isize) -> StatusMenuTab {
        let next = self.active_tab.cycle(delta);
        let _ = self.set_active_tab(next);
        next
    }

    /// True when the active tab is `Inventory` and downstream 3D weapon thumbnails / Maya backdrop
    /// should composite over `StatusMenu.swf` (`false` on `Skills`, `MissionLog`, `Map`, `BadassRank`).
    pub const fn wants_inventory_3d_overlay(&self) -> bool {
        self.active_tab.is_inventory()
    }

    /// Hit-tests `1280x720` stage coordinates `(stage_x, stage_y)` against the 5 top-bar tabs
    /// (`header.nav1..nav5`, falling back to deterministic stage rects when live bounds are absent;
    /// **UNVERIFIED** fallback geometry).
    pub fn hit_test_tab_bar(&self, stage_x: f32, stage_y: f32) -> Option<StatusMenuTab> {
        if !stage_x.is_finite() || !stage_y.is_finite() {
            return None;
        }
        for tab in StatusMenuTab::ALL {
            let rect = self.visual_layout.nav_tab_rects[tab.index()]
                .unwrap_or_else(|| status_tabs::default_nav_tab_rect(tab));
            if status_tabs::point_in_rect(stage_x, stage_y, rect) {
                return Some(tab);
            }
        }
        None
    }

    /// Hit-tests `1280x720` stage coordinates `(stage_x, stage_y)` against the Maya Skills Tree
    /// nodes (`Some((tree_idx, node_idx))` where `tree_idx` is `0..3` for Motion/Harmony/Cataclysm
    /// or [`ACTION_SKILL_TREE_INDEX`] for Phaselock). Returns `None` outside the `Skills` tab.
    pub fn hit_test_skill_node(&self, stage_x: f32, stage_y: f32) -> Option<(usize, usize)> {
        self.hit_test_skill_node_for(&MayaSkillTreeState::default(), stage_x, stage_y)
    }

    /// Hit-tests `1280x720` stage coordinates `(stage_x, stage_y)` against the active Maya Skills
    /// Tree, using `cached_skill_hit_rects` once synced or falling back to `skills` projected
    /// through the driver's live 3D ECHO tilt when hit rects have not been cached yet.
    pub fn hit_test_skill_node_for(
        &self,
        skills: &MayaSkillTreeState,
        stage_x: f32,
        stage_y: f32,
    ) -> Option<(usize, usize)> {
        if self.active_tab != StatusMenuTab::Skills || !stage_x.is_finite() || !stage_y.is_finite() {
            return None;
        }
        if !self.cached_skill_hit_rects.is_empty() {
            for &(tree_idx, node_idx, rect) in &self.cached_skill_hit_rects {
                if status_tabs::point_in_rect(stage_x, stage_y, rect) {
                    return Some((tree_idx, node_idx));
                }
            }
            return None;
        }
        skills.hit_test_skill_node_with_tilt(stage_x, stage_y, self.visual_layout.tilt)
    }

    /// True once `_framesloaded >= _totalframes`, `_root` has entered `"inventory"`, the
    /// `inventory` sub-clips have initialized, and composition scale has been applied.
    pub fn is_booted(&self) -> bool {
        self.booted
    }

    /// Snapshot of inventory clip availability observed during [`Self::try_boot`].
    pub const fn boot_report(&self) -> InventoryBootReport {
        self.boot_report
    }

    /// Strictly additive boot and fallback telemetry snapshot (`UNVERIFIED` host thresholds).
    pub const fn boot_diagnostics(&self) -> InventoryBootDiagnostics {
        InventoryBootDiagnostics {
            boot_ticks: self.boot_ticks,
            boot_budget_frames: INVENTORY_BOOT_TIMEOUT_FRAMES,
            boot_budget_exceeded: self.boot_budget_exceeded,
            settle_ticks: self.open_settle_ticks,
            settle_streak: self.open_settle_streak,
            settle_budget_ticks: MAX_OPEN_SETTLE_TICKS,
            hit_settle_cap: self.open_settle_ticks >= MAX_OPEN_SETTLE_TICKS
                && self.open_settle_streak < REQUIRED_SETTLE_STREAK,
            settle_frames_remaining: self.settle_frames_remaining,
            avm_calls_total: self.avm_calls_total,
            boot_report: self.boot_report,
        }
    }

    /// Human-readable boot/fallback diagnostic summary (`"ok"` when booted cleanly with all clips).
    pub fn boot_fallback_summary(&self) -> String {
        self.boot_diagnostics().fallback_summary()
    }

    /// Current `1280x720` projected visual layout (3D tilt, equipped/backpack cell rects, scroll
    /// viewport clip rect, and visible card occlusion rects) for downstream thumbnail compositing.
    pub fn visual_layout(&self) -> &InventoryVisualLayout {
        &self.visual_layout
    }

    /// Current stage-space 3D ECHO perspective tilt read from `inventory._yrotation`, `_x`, `_y`.
    pub fn menu_tilt(&self) -> Menu3dTilt {
        self.visual_layout.tilt
    }

    /// Cumulative count of AVM1 bridge calls issued by this driver (for diagnostics and diff-skip tests).
    pub fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// Cumulative count of full `owRows` MovieClip tear-down/re-attach rebuilds (for in-place cursor tests).
    pub fn ow_row_rebuilds_total(&self) -> u64 {
        self.ow_row_rebuilds_total
    }

    /// True while the movie is still booting or settling internal Flash tweens (`1..=2` frames after a
    /// state change). Once `false`, `WindowedUiLayer` reuses the cached GPU texture indefinitely on idle frames.
    pub fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// True when Compare/Transfer or Inspect mode is currently active (used to disable the `0.73..0.77`
    /// right-edge fade mask in `UiCompositor`).
    pub fn is_compare_or_inspect(&self) -> bool {
        self.visual_layout.is_compare_or_inspect
    }

    /// Configures how many equipped weapon slots (`1..=4`) are unlocked; locked slots show BL2's padlock frame.
    pub fn set_slots_unlocked(&mut self, count: usize) {
        let clamped = count.clamp(1, 4);
        if self.slots_unlocked != clamped {
            self.slots_unlocked = clamped;
            self.last.slots = None;
        }
    }

    /// Current unlocked equipped weapon slot count (`1..=4`).
    pub fn slots_unlocked(&self) -> usize {
        self.slots_unlocked
    }

    /// Updates Inspect-mode flag (disables the `0.73..0.77` right-edge fade mask when active).
    pub fn set_inspect_mode(&mut self, inspect: bool) {
        if self.inspect_mode != inspect {
            self.inspect_mode = inspect;
            self.visual_layout.is_compare_or_inspect =
                inspect || self.last.compare_mode.unwrap_or(false);
        }
    }

    /// Returns the AVM1 clip path for equipped cell `slot` (`0..8` -> `inventory.equippedPanel.cell1..8`).
    pub fn equipped_cell_path(slot: usize) -> Option<String> {
        (slot < 8).then(|| format!("inventory.equippedPanel.cell{}", slot + 1))
    }

    /// Returns the live AVM1 clip path for visible backpack cell `visible_index`.
    pub fn backpack_cell_path(&self, visible_index: usize) -> Option<&str> {
        self.active_backpack_cell_paths.get(visible_index).map(String::as_str)
    }

    /// Forces at least `frames` additional settle renders (e.g. after Flash hover roll-over/roll-out).
    pub fn bump_settle_frames(&mut self, frames: u8) {
        self.settle_frames_remaining = self.settle_frames_remaining.max(frames);
    }

    /// Currently hovered AVM1 cell path, if any.
    pub fn hovered_cell_path(&self) -> Option<&str> {
        self.hovered_cell_path.as_deref()
    }

    /// Currently hovered header navigation tab index (`0..5`), if any.
    pub fn hovered_nav_tab(&self) -> Option<usize> {
        self.hovered_nav_tab
    }

    /// Computes the combined Cash, Eridium, and dynamic SDU backpack capacity readout for `view`
    /// (`UNVERIFIED`).
    pub fn currency_and_sdu_readout(view: &InventoryOverlayView) -> CurrencyAndSduReadout {
        CurrencyAndSduReadout::from_view(view)
    }

    /// Queries unequipped backpack items marked Trash (`X`) for vendor bulk-sell (`UNVERIFIED`).
    pub fn bulk_sell_trash_summary(view: &InventoryOverlayView) -> BulkSellTrashSummary {
        collect_bulk_sell_trash(view)
    }

    /// Computes side-by-side formatted stat compare deltas for `view.selected_card` against
    /// `view.compare_card` when both cards are present (`UNVERIFIED`).
    pub fn compare_card_deltas(view: &InventoryOverlayView) -> Vec<StatCompareDelta> {
        match (view.selected_card.as_ref(), view.compare_card.as_ref()) {
            (Some(sel), Some(cmp)) => build_side_by_side_compare_deltas(sel, cmp),
            _ => Vec::new(),
        }
    }

    /// Diff-pushes a Favorite (`star`) / Trash (`X`) / Clear visual mark badge onto a Scaleform
    /// cell clip (`SetTrashFavoriteMark` + `bTrashFavoritesEnabled = true`).
    ///
    /// Issues **0 AVM1 calls** when the cell already displays `mark` (`UNVERIFIED`).
    pub fn sync_cell_mark_badge(
        &mut self,
        player: &mut RuffleMoviePlayer,
        cell_path: &str,
        mark: ItemMark,
    ) -> Result<bool, MovieError> {
        if !self.booted || cell_path.is_empty() {
            return Ok(false);
        }
        let code = item_mark_code(mark);
        if self.displayed_cell_marks.get(cell_path).copied() == Some(code) {
            return Ok(false);
        }
        self.set_bool(player, &format!("{cell_path}.bTrashFavoritesEnabled"), true)?;
        self.invoke_raw(
            player,
            &format!("{cell_path}.SetTrashFavoriteMark"),
            &[AsValue::Number(f64::from(code))],
        )?;
        self.displayed_cell_marks
            .insert(cell_path.to_string(), code);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        Ok(true)
    }

    /// Diff-pushes a Favorite (`star`) / Trash (`X`) visual mark badge onto equipped slot `slot`
    /// (`0..8`), issuing **0 AVM1 calls** when unchanged (`UNVERIFIED`).
    pub fn sync_equipped_mark_badge(
        &mut self,
        player: &mut RuffleMoviePlayer,
        slot: usize,
        mark: ItemMark,
    ) -> Result<bool, MovieError> {
        let Some(cell_path) = Self::equipped_cell_path(slot) else {
            return Ok(false);
        };
        let changed = self.sync_cell_mark_badge(player, &cell_path, mark)?;
        if changed
            && let Some(ref mut cached_slots) = self.last.slots
            && let Some(entry) = cached_slots.get_mut(slot)
        {
            entry.mark_code = item_mark_code(mark);
        }
        Ok(changed)
    }

    /// Diff-pushes a Favorite (`star`) / Trash (`X`) visual mark badge in-place onto the currently
    /// visible backpack row carrying `item_id` (zero `owRows` teardown; **0 AVM1 calls** when
    /// unchanged or scrolled off-screen; `UNVERIFIED`).
    pub fn sync_backpack_item_mark_badge(
        &mut self,
        player: &mut RuffleMoviePlayer,
        item_id: u64,
        mark: ItemMark,
    ) -> Result<bool, MovieError> {
        let Some(cell_path) = self
            .active_visible_rows
            .iter()
            .find(|r| r.item_id == Some(item_id))
            .map(|r| r.path.clone())
        else {
            return Ok(false);
        };
        let changed = self.sync_cell_mark_badge(player, &cell_path, mark)?;
        if changed
            && let Some(ref mut cached_bp) = self.last.backpack
        {
            let code = item_mark_code(mark);
            for (id, cached_code) in &mut cached_bp.row_marks {
                if *id == item_id {
                    *cached_code = code;
                }
            }
        }
        Ok(changed)
    }

    /// Drives Flash `onRollOver` / `onRollOut` hover transitions on equipped or backpack cells so
    /// Favorite / Trash hover icons reveal cleanly (`tools/hud_overlay/inventory.js:750-758`).
    pub fn set_hovered_cell(
        &mut self,
        player: &mut RuffleMoviePlayer,
        cell_path: Option<&str>,
    ) -> Result<(), MovieError> {
        if !self.booted {
            return Ok(());
        }
        let next = cell_path.filter(|p| !p.is_empty());
        if self.hovered_cell_path.as_deref() == next {
            return Ok(());
        }
        if let Some(prev) = self.hovered_cell_path.take() {
            let _ = self.invoke_raw(player, &format!("{prev}.onRollOut"), &[]);
        }
        if let Some(path) = next {
            let _ = self.invoke_raw(player, &format!("{path}.onRollOver"), &[]);
            self.hovered_cell_path = Some(path.to_string());
        }
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        Ok(())
    }

    /// Drives header tab hover frames (`header.nav1..nav5`, skipping the currently active tab;
    /// `tools/hud_overlay/inventory.js:620-621`).
    pub fn set_hovered_nav_tab(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tab_index: Option<usize>,
    ) -> Result<(), MovieError> {
        if !self.booted {
            return Ok(());
        }
        let next = tab_index.filter(|&i| i < 5 && i != self.active_tab.index());
        if self.hovered_nav_tab == next {
            return Ok(());
        }
        if let Some(prev) = self.hovered_nav_tab.take() {
            let _ = self.goto_and_stop_label(player, Some(&format!("header.nav{}", prev + 1)), "up");
        }
        if let Some(idx) = next {
            let _ = self.goto_and_stop_label(player, Some(&format!("header.nav{}", idx + 1)), "over");
            self.hovered_nav_tab = Some(idx);
        }
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        Ok(())
    }

    /// Advances the `StatusMenu` movie by `delta_seconds`, completes boot if needed, and
    /// diff-pushes `view`. Returns `Ok(true)` once booted and synced.
    pub fn tick(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let _ = player.advance(self.movie, delta_seconds)?;
        self.sync_after_advance(player, view)
    }

    /// Completes boot if needed and diff-pushes `view` after the caller has already advanced the
    /// movie once (used by [`crate::play::ui_layer::WindowedUiLayer`]).
    pub fn sync_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.try_boot(player)?;
        }
        if !self.booted {
            return Ok(false);
        }
        let stepped = player.frames_stepped(self.movie).unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        let (changed, needs_odometer_settle) = self.sync_view_inner(player, view)?;
        let bounds_moved = if self.presentation == StatusMenuPresentation::NativeFullPanels
            && self.has_real_layout
            && (changed
                || (frame_advanced
                    && (self.reassert_frames_remaining > 0 || self.settle_frames_remaining > 0)))
        {
            let sig = self.open_bounds_signature(player)?;
            !sig.is_empty() && sig != self.last_synced_bounds_sig
        } else {
            false
        };
        if changed || bounds_moved {
            self.reassert_frames_remaining = self.reassert_frames_remaining.max(2);
            let target_settle = if needs_odometer_settle { 8 } else { 2 };
            self.settle_frames_remaining = self.settle_frames_remaining.max(target_settle);
        }
        let run_reassert = self.presentation == StatusMenuPresentation::NativeFullPanels
            && self.has_real_layout
            && (changed || bounds_moved || (frame_advanced && self.reassert_frames_remaining > 0));
        if run_reassert {
            self.reassert_after_advance(player, view)?;
            self.last_synced_bounds_sig = self.open_bounds_signature(player)?;
        }
        if !changed && !bounds_moved && frame_advanced {
            self.reassert_frames_remaining = self.reassert_frames_remaining.saturating_sub(1);
            self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
        }
        Ok(true)
    }

    /// Runs the boot & opening-tween settle sequence:
    /// 1. Waits for `_framesloaded >= _totalframes`, jumps `_root` to `"inventory"`.
    /// 2. Configures `ring`, `scanlines`, compare tweens, player 0, background, arrows, tabs, and PC slot numbers.
    /// 3. Waits for real `StatusMenu.swf` layout bounds to settle (synthetic mocks settle immediately).
    /// 4. Applies `COMPOSITION_SCALE = 1.09`, `HEADER_SHRINK = 0.93` + `HEADER_SHIFT_X = 15`,
    ///    `tooltips` and `storageCount` nudges, and captures the live [`Menu3dTilt`].
    pub fn try_boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<bool, MovieError> {
        if self.booted {
            return Ok(true);
        }
        self.boot_ticks = self.boot_ticks.saturating_add(1);
        if self.boot_ticks >= INVENTORY_BOOT_TIMEOUT_FRAMES {
            self.boot_budget_exceeded = true;
        }
        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if !total.is_finite() || total <= 0.0 || !loaded.is_finite() || loaded < total {
            return Ok(false);
        }

        if !self.entered_inventory {
            let _ = self.set_bool(player, "bMissionLogEnabled", true);
            self.goto_and_stop_label(player, None, "inventory")?;
            self.entered_inventory = true;
            self.boot_report.entered_inventory = true;
        }

        if !self.movie_configured {
            let inv_cf = self.get_number(player, "inventory._currentframe")?;
            let inv_tf = self.get_number(player, "inventory._totalframes")?;
            let multi_frame_inv = inv_tf.is_finite() && inv_tf > 1.0;
            if multi_frame_inv && (!inv_cf.is_finite() || inv_cf < inv_tf) {
                return Ok(false);
            }
            let has_storage_panel = self.clip_ready(player, "inventory.storagePanel")?;
            let has_equipped_panel = self.clip_ready(player, "inventory.equippedPanel.cell1")?;
            let has_main_card = self.clip_ready(player, "inventory.mainCard")?;
            let has_compare_card = self.clip_ready(player, "inventory.compareCard")?;
            self.boot_report.has_storage_panel = has_storage_panel;
            self.boot_report.has_equipped_panel = has_equipped_panel;
            self.boot_report.has_main_card = has_main_card;
            self.boot_report.has_compare_card = has_compare_card;
            if !has_storage_panel || !has_equipped_panel || !has_main_card || !has_compare_card {
                return Ok(false);
            }
            // On real multi-frame StatusMenu.swf, wait until `ammo`, `storageCount`, and
            // `currencyPanel` MovieClips are placed on the stage (frame 9/9) BEFORE setting any
            // properties on them, so AVM1 `do_set` can never shadow a not-yet-placed MovieClip with `{}`.
            let has_ammo = self.clip_ready(player, "inventory.ammo")?;
            let has_storage_count = self.clip_ready(player, "inventory.storageCount")?;
            let has_currency_panel = self.clip_ready(player, "inventory.currencyPanel")?;
            self.boot_report.has_ammo = has_ammo;
            self.boot_report.has_storage_count = has_storage_count;
            self.boot_report.has_currency_panel = has_currency_panel;
            if multi_frame_inv && (!has_ammo || !has_storage_count || !has_currency_panel) {
                return Ok(false);
            }
            self.configure_movie_once(player)?;
            self.movie_configured = true;
            self.boot_report.movie_configured = true;
        }

        // Check whether this movie reports real stage bounds (real StatusMenu.swf vs synthetic mock).
        let sig = self.open_bounds_signature(player)?;
        if sig.is_empty() {
            // Synthetic mock without getBounds geometry: settle immediately on the first tick.
            self.has_real_layout = false;
        } else {
            self.has_real_layout = true;
            // Finish any running opening tweens (`inventory._yrotation` -> 11 deg, `equippedPanel`
            // and `storagePanel` slide-ins) deterministically via `tweenEnd(true)` (`jumpToEnd = true`
            // in Scaleform CLIK Tween) instead of waiting on wall-clock `getTimer()`.
            self.finish_all_panel_tweens(player);
            self.open_settle_ticks = self.open_settle_ticks.saturating_add(1);
            if sig == self.last_open_bounds_sig {
                self.open_settle_streak = self.open_settle_streak.saturating_add(1);
            } else {
                self.last_open_bounds_sig = sig;
                self.open_settle_streak = 0;
            }
            if self.open_settle_streak < REQUIRED_SETTLE_STREAK
                && self.open_settle_ticks < MAX_OPEN_SETTLE_TICKS
            {
                return Ok(false);
            }
        }

        if !self.composition_applied {
            if self.has_real_layout {
                self.apply_composition_scale(player)?;
                self.update_3d_tilt(player)?;
            }
            self.composition_applied = true;
            self.boot_report.composition_applied = true;
            self.boot_report.has_real_layout = self.has_real_layout;
        }

        if self.presentation == StatusMenuPresentation::EchoChromeWithOverlay {
            self.apply_chrome_visibility(player)?;
        }
        self.last.presentation = Some(self.presentation);
        self.applied_tab = Some(StatusMenuTab::Inventory);
        self.last_frames_stepped = player.frames_stepped(self.movie).unwrap_or(0);
        self.booted = true;
        Ok(true)
    }

    /// Diff-pushes `view` into the booted `UI_StatusMenu.StatusMenu` movie. No-op until [`is_booted`]
    /// is true; an identical `view` issues zero AVM1 calls.
    pub fn sync_view(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(), MovieError> {
        let _ = self.sync_view_inner(player, view)?;
        Ok(())
    }

    /// Completes boot if needed and drives whichever [`StatusMenuTab`] is active in `tabs`:
    /// - On [`StatusMenuTab::Inventory`]: preserves 100% of [`Self::sync_after_advance`] behavior
    ///   with zero extra AVM1 calls once already on Inventory.
    /// - On `Skills`, `MissionLog`, `Map`, and `BadassRank`: hides Inventory panels cleanly, updates
    ///   `header.nav1..nav5` + `_root.activeTab`, and pushes the active tab projection & variables
    ///   only when `(active_tab, tabs.combined_revision())` changes (**UNVERIFIED** host projection).
    pub fn sync_after_advance_with_tabs(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
        tabs: &StatusMenuTabState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.try_boot(player)?;
        }
        if !self.booted {
            return Ok(false);
        }
        if tabs.active_tab().is_inventory() {
            if self.applied_tab != Some(StatusMenuTab::Inventory) || self.tab_panel_visible {
                let _ = self.sync_tab_view(player, tabs)?;
            } else {
                self.active_tab = StatusMenuTab::Inventory;
            }
            return self.sync_after_advance(player, view);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        self.last_frames_stepped = stepped;

        let _changed = self.sync_tab_view(player, tabs)?;
        // Non-Inventory tab projections (`_root.owTabPanel` + `header.nav1..5`) apply synchronously
        // before rasterization, so zero extra settle frames are needed: 1 render on change, then
        // 0 Ruffle renders/frame while idle.
        self.settle_frames_remaining = 0;
        self.reassert_frames_remaining = 0;
        Ok(true)
    }

    /// Synchronizes `UI_StatusMenu.StatusMenu` header highlight, panel visibility, and Scaleform
    /// projection for `tabs.active_tab()` (**UNVERIFIED** host projection for non-Inventory tabs).
    ///
    /// Returns `Ok(true)` when AVM1 state was updated, or `Ok(false)` when already up-to-date
    /// (zero AVM1 calls on idle frames).
    pub fn sync_tab_view(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tabs: &StatusMenuTabState,
    ) -> Result<bool, MovieError> {
        let tab = tabs.active_tab();
        self.active_tab = tab;
        if !self.booted {
            return Ok(false);
        }
        let rev = tabs.combined_revision();
        if self.applied_tab == Some(tab)
            && (tab.is_inventory() || self.applied_tab_revision == Some(rev))
        {
            return Ok(false);
        }

        // Update top-bar `header.nav1..nav5` active highlight and `_root.activeTab`.
        self.apply_header_tab_selection(player, tab)?;

        if tab.is_inventory() {
            if self.tab_panel_visible {
                let _ = self.set_bool(player, "owTabPanel._visible", false);
                self.tab_panel_visible = false;
            }
            self.cached_skill_hit_rects.clear();
            // Force the next Inventory sync to restore `inventory.*` visibility, cards, and tooltips cleanly.
            self.last.presentation = None;
            self.last.selected_card = None;
            self.last.tooltip_html = None;
            self.last.visibility_key = None;
            self.last.ammo_highlight = None;
            self.applied_tab = Some(StatusMenuTab::Inventory);
            self.applied_tab_revision = Some(rev);
            return Ok(true);
        }

        // Hide Inventory panels cleanly so equipped/backpack/cards/ammo never bleed behind other tabs.
        self.hide_inventory_panels_for_tab(player)?;

        // Restore ECHO chrome visibility (and any Inspect tooltip/sway offsets) in case Inspect
        // mode previously hid header/ring/scanlines or shifted the footer tooltip bar.
        self.set_bool(player, "header._visible", true)?;
        self.set_bool(player, "ring._visible", true)?;
        self.set_bool(player, "scanlines._visible", true)?;
        self.set_bool(player, "tooltips._visible", true)?;
        if self.inspect_applied {
            self.inspect_applied = false;
            self.set_bool(player, "tooltips.scanlines._visible", true)?;
            if self.root_keys.contains("sway") {
                self.set_bool(player, "sway._visible", true)?;
            }
            if let Some((tx, fx, fw)) = self.inspect_tooltips_home.take() {
                self.set_number(player, "tooltips._x", tx)?;
                self.set_number(player, "tooltips.tooltips._x", fx)?;
                self.set_number(player, "tooltips.tooltips._width", fw)?;
            }
        }

        // Push structured `ow_status_tab.*` AVM1 variables and draw the ECHO tab panel projection.
        self.set_string(player, "ow_status_tab.active_tab", tab.frame_label())?;
        self.set_string(player, "ow_status_tab.title", tab.title())?;
        self.set_number(player, "ow_status_tab.tab_index", tab.index() as f64)?;

        match tab {
            StatusMenuTab::Inventory => {}
            StatusMenuTab::Skills => {
                self.sync_skills_tab_projection(player, &tabs.skills)?;
            }
            StatusMenuTab::MissionLog => {
                self.cached_skill_hit_rects.clear();
                self.sync_mission_log_tab_projection(player, tabs.mission_log())?;
            }
            StatusMenuTab::Map => {
                self.cached_skill_hit_rects.clear();
                self.sync_map_tab_projection(player, tabs.map())?;
            }
            StatusMenuTab::BadassRank => {
                self.cached_skill_hit_rects.clear();
                self.sync_badass_rank_tab_projection(player, tabs.badass_rank())?;
            }
        }

        if self.has_real_layout {
            self.visual_layout.close_button_rect = self
                .read_bounds_root(player, "header.pcCloseButton")?
                .map(|b| self.project_movie_bounds_to_stage(b));
            for idx in 0..5 {
                self.visual_layout.nav_tab_rects[idx] = self
                    .read_bounds_root(player, &format!("header.nav{}", idx + 1))?
                    .map(|b| self.project_movie_bounds_to_stage(b));
            }
        }

        self.applied_tab = Some(tab);
        self.applied_tab_revision = Some(rev);
        Ok(true)
    }

    fn apply_header_tab_selection(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tab: StatusMenuTab,
    ) -> Result<(), MovieError> {
        if self.hovered_nav_tab == Some(tab.index()) {
            self.hovered_nav_tab = None;
        }
        // Keep Mission Log icon (`header.icon4`) enabled on all 5 StatusMenu tabs (`StatusMenu.swf`
        // `Sprite 638` dims `icon4` to `"gray"` whenever `_root.bMissionLogEnabled` is falsy).
        let _ = self.set_bool(player, "bMissionLogEnabled", true);
        let header_frame = match tab {
            StatusMenuTab::MissionLog => "logs",
            StatusMenuTab::Map => "map",
            StatusMenuTab::Inventory => "inventory",
            StatusMenuTab::Skills => "skills",
            StatusMenuTab::BadassRank => "challenges",
        };
        let _ = self.goto_and_stop_label(player, Some("header"), header_frame);
        for candidate in StatusMenuTab::ALL {
            let frame = if candidate == tab {
                "selected"
            } else if self.hovered_nav_tab == Some(candidate.index()) {
                "over"
            } else {
                "up"
            };
            let clip = format!("header.{}", candidate.nav_clip_name());
            let _ = self.goto_and_stop_label(player, Some(&clip), frame);
        }
        self.set_string(player, "activeTab", tab.frame_label())?;
        Ok(())
    }

    fn hide_inventory_panels_for_tab(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<(), MovieError> {
        self.set_bool(player, "inventory._visible", false)?;
        for clip in CHROME_HIDDEN_INVENTORY_CLIPS {
            if self.inv_keys.is_empty() || self.inv_keys.contains(*clip) {
                self.set_bool(player, &format!("inventory.{clip}._visible"), false)?;
            }
        }
        self.invoke_raw(player, "inventory.mainCard.SetVisible_", &[AsValue::Bool(false)])?;
        self.invoke_raw(player, "inventory.compareCard.SetVisible_", &[AsValue::Bool(false)])?;
        Ok(())
    }

    /// Rebuilds the clean Scaleform `_root.owTabPanel` container (`UNVERIFIED` host projection).
    fn reset_tab_panel_clip(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        if self.tab_panel_visible {
            let _ = self.invoke_raw(player, "owTabPanel.removeMovieClip", &[]);
        }
        self.invoke_raw(
            player,
            "createEmptyMovieClip",
            &[AsValue::String("owTabPanel".to_string()), AsValue::Number(5500.0)],
        )?;
        self.set_bool(player, "owTabPanel._visible", true)?;
        self.tab_panel_visible = true;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_panel_box(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_name: &str,
        depth: u32,
        rect: [f32; 4],
        fill_rgb: u32,
        fill_alpha: f64,
        border_rgb: u32,
        border_thickness: f64,
    ) -> Result<(), MovieError> {
        let path = format!("owTabPanel.{clip_name}");
        self.invoke_raw(
            player,
            "owTabPanel.createEmptyMovieClip",
            &[
                AsValue::String(clip_name.to_string()),
                AsValue::Number(f64::from(depth)),
            ],
        )?;
        let (x0, y0, x1, y1) = (
            f64::from(rect[0]),
            f64::from(rect[1]),
            f64::from(rect[2]),
            f64::from(rect[3]),
        );
        self.invoke_raw(
            player,
            &format!("{path}.lineStyle"),
            &[
                AsValue::Number(border_thickness),
                AsValue::Number(f64::from(border_rgb)),
                AsValue::Number(92.0),
            ],
        )?;
        self.invoke_raw(
            player,
            &format!("{path}.beginFill"),
            &[AsValue::Number(f64::from(fill_rgb)), AsValue::Number(fill_alpha)],
        )?;
        self.invoke_raw(player, &format!("{path}.moveTo"), &[AsValue::Number(x0), AsValue::Number(y0)])?;
        self.invoke_raw(player, &format!("{path}.lineTo"), &[AsValue::Number(x1), AsValue::Number(y0)])?;
        self.invoke_raw(player, &format!("{path}.lineTo"), &[AsValue::Number(x1), AsValue::Number(y1)])?;
        self.invoke_raw(player, &format!("{path}.lineTo"), &[AsValue::Number(x0), AsValue::Number(y1)])?;
        self.invoke_raw(player, &format!("{path}.lineTo"), &[AsValue::Number(x0), AsValue::Number(y0)])?;
        self.invoke_raw(player, &format!("{path}.endFill"), &[])?;
        Ok(())
    }

    fn draw_panel_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        field_name: &str,
        depth: u32,
        rect: [f32; 4],
        html: &str,
    ) -> Result<(), MovieError> {
        let path = format!("owTabPanel.{field_name}");
        self.invoke_raw(
            player,
            "owTabPanel.createTextField",
            &[
                AsValue::String(field_name.to_string()),
                AsValue::Number(f64::from(depth)),
                AsValue::Number(f64::from(rect[0])),
                AsValue::Number(f64::from(rect[1])),
                AsValue::Number(f64::from((rect[2] - rect[0]).max(1.0))),
                AsValue::Number(f64::from((rect[3] - rect[1]).max(1.0))),
            ],
        )?;
        self.set_bool(player, &format!("{path}.embedFonts"), true)?;
        self.set_bool(player, &format!("{path}.html"), true)?;
        self.set_bool(player, &format!("{path}.multiline"), true)?;
        self.set_bool(player, &format!("{path}.wordWrap"), true)?;
        self.set_bool(player, &format!("{path}.selectable"), false)?;
        self.set_string(player, &format!("{path}.htmlText"), html)?;
        Ok(())
    }

    fn set_tab_footer_hints(
        &mut self,
        player: &mut RuffleMoviePlayer,
        hints: &[&str],
    ) -> Result<(), MovieError> {
        let mut markup = String::new();
        for (idx, label) in hints.iter().enumerate() {
            if idx > 0 {
                markup.push_str("   ");
            }
            markup.push_str(&format!(
                "<font color=\"#{TOOLTIP_TEXT_COLOUR:06x}\">{}</font>",
                escape_flash_html(label)
            ));
        }
        let html = format!(
            "<textformat leading=\"{TOOLTIP_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"15\">{markup}</font></p></textformat>"
        );
        self.set_bool(player, "tooltips._visible", true)?;
        self.set_string(player, "tooltips.tooltips.htmlText", &html)?;
        self.last.tooltip_html = Some(html);
        Ok(())
    }

    /// Drives the interactive Maya Skills Tree projection (`Motion`, `Harmony`, `Cataclysm` +
    /// `Phaselock`) inside `_root.owTabPanel` and exports `ow_status_tab.skills.*` + projected
    /// skill node hitboxes (`UNVERIFIED` host projection).
    fn sync_skills_tab_projection(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
    ) -> Result<(), MovieError> {
        // Export deterministic AVM1 variables for runtime observers and headless tests.
        self.set_number(
            player,
            "ow_status_tab.skills.available_points",
            f64::from(skills.available_points()),
        )?;
        self.set_number(
            player,
            "ow_status_tab.skills.total_spent",
            f64::from(skills.total_points_spent()),
        )?;
        self.set_number(
            player,
            "ow_status_tab.skills.player_level",
            f64::from(skills.player_level()),
        )?;
        self.set_number(
            player,
            "ow_status_tab.skills.action_skill_rank",
            f64::from(skills.action_skill().rank),
        )?;
        self.set_bool(
            player,
            "ow_status_tab.skills.action_skill_unlocked",
            skills.action_skill_unlocked(),
        )?;
        self.set_number(
            player,
            "ow_status_tab.skills.selected_tree",
            skills.selected_tree() as f64,
        )?;
        self.set_number(
            player,
            "ow_status_tab.skills.cursor_index",
            skills.cursor_index() as f64,
        )?;
        self.set_bool(
            player,
            "ow_status_tab.skills.action_skill_selected",
            skills.is_action_skill_selected(),
        )?;
        self.set_bool(
            player,
            "ow_status_tab.skills.overview_mode",
            skills.overview_mode(),
        )?;
        self.set_number(
            player,
            "ow_status_tab.skills.revision",
            skills.revision() as f64,
        )?;
        for (idx, branch) in skills.branches().iter().enumerate() {
            self.set_string(
                player,
                &format!("ow_status_tab.skills.branch{idx}_name"),
                &branch.name,
            )?;
            self.set_number(
                player,
                &format!("ow_status_tab.skills.branch{idx}_points"),
                f64::from(branch.points_spent()),
            )?;
        }
        if let Some(sel) = skills.selected_skill_desc() {
            self.set_string(player, "ow_status_tab.skills.selected_name", &sel.name)?;
            self.set_number(
                player,
                "ow_status_tab.skills.selected_rank",
                f64::from(sel.rank),
            )?;
            self.set_number(
                player,
                "ow_status_tab.skills.selected_max_rank",
                f64::from(sel.max_rank),
            )?;
        }

        // Rebuild projected hitboxes (even on synthetic mocks without getBounds geometry).
        let tilt = self.visual_layout.tilt;
        self.cached_skill_hit_rects.clear();
        let action_movie = status_tabs::action_skill_movie_rect();
        self.cached_skill_hit_rects.push((
            ACTION_SKILL_TREE_INDEX,
            0,
            status_tabs::project_movie_rect(tilt, action_movie),
        ));
        for (tree_idx, branch) in skills.branches().iter().enumerate() {
            for (node_idx, node) in branch.nodes.iter().enumerate() {
                let movie_rect =
                    status_tabs::skill_node_movie_rect(tree_idx, node.tier, node.column);
                self.cached_skill_hit_rects.push((
                    tree_idx,
                    node_idx,
                    status_tabs::project_movie_rect(tilt, movie_rect),
                ));
            }
        }

        // Draw clean ECHO Scaleform projection clips inside `_root.owTabPanel` (UNVERIFIED).
        self.reset_tab_panel_clip(player)?;
        let mut depth = 10u32;

        // 1. Top Phaselock Action Skill plate.
        let action = skills.action_skill();
        let action_border = if skills.is_action_skill_selected() {
            BAND_COLOUR
        } else if skills.action_skill_unlocked() {
            0x4ED47A
        } else if skills.available_points() > 0 {
            0x48B8E8
        } else {
            0x445668
        };
        let action_fill = if skills.action_skill_unlocked() {
            0x183850
        } else {
            0x101C28
        };
        self.draw_panel_box(
            player,
            "actionBg",
            depth,
            action_movie,
            action_fill,
            84.0,
            action_border,
            if skills.is_action_skill_selected() { 3.0 } else { 1.5 },
        )?;
        depth += 1;
        let action_html = format_flash_font(
            &format!(
                "<b>{}</b>  ({}/{})",
                escape_flash_html(&action.name),
                action.rank,
                action.max_rank
            ),
            18,
            if skills.action_skill_unlocked() {
                0x8EF0B0
            } else {
                CARD_TEXT_COLOUR
            },
            Some("center"),
        );
        self.draw_panel_text(
            player,
            "actionLbl",
            depth,
            [
                action_movie[0] + 8.0,
                action_movie[1] + 12.0,
                action_movie[2] - 8.0,
                action_movie[3] - 6.0,
            ],
            &action_html,
        )?;
        depth += 1;

        // 2. Left Skill Info Box (selected skill, lock status, available points).
        let info_rect = status_tabs::skill_info_box_movie_rect();
        self.draw_panel_box(player, "infoBg", depth, info_rect, 0x0D1A28, 86.0, 0x3A88B8, 2.0)?;
        depth += 1;
        let info_body = if let Some(sel) = skills.selected_skill_desc() {
            let status_line = if !sel.is_action_skill && !skills.action_skill_unlocked() {
                format!(
                    "<font color=\"#e84848\">Unlock {} first (1 pt)</font>",
                    escape_flash_html(&skills.action_skill().name)
                )
            } else if let Some((cur, req)) = skills.selected_tier_lock() {
                let needed = req.saturating_sub(cur);
                let unit = if needed == 1 { "point" } else { "points" };
                let tree_name = skills.selected_branch_name().unwrap_or("this tree");
                format!(
                    "<font color=\"#e84848\">Need {needed} more {unit} in {} to unlock ({cur}/{req})</font>",
                    escape_flash_html(tree_name)
                )
            } else if sel.rank >= sel.max_rank {
                "<font color=\"#d8a828\">MAX RANK</font>".to_string()
            } else if skills.available_points() > 0 {
                "<font color=\"#70e038\">Ready to allocate (+1 pt)</font>".to_string()
            } else {
                "<font color=\"#788896\">No skill points available</font>".to_string()
            };
            format!(
                "<b>SIREN — LV {}</b>\nSKILL POINTS: <b>{}</b>  (SPENT: {})\n\n<b>{}</b>\nRank: {}/{}\n{}\n\n{}",
                skills.player_level(),
                skills.available_points(),
                skills.total_points_spent(),
                escape_flash_html(&sel.name),
                sel.rank,
                sel.max_rank,
                status_line,
                escape_flash_html(&sel.summary),
            )
        } else {
            format!(
                "<b>SIREN — LV {}</b>\nSKILL POINTS: <b>{}</b>",
                skills.player_level(),
                skills.available_points(),
            )
        };
        let info_html = format_flash_font(&info_body, 15, CARD_TEXT_COLOUR, Some("left"));
        self.draw_panel_text(
            player,
            "infoTxt",
            depth,
            [
                info_rect[0] + 14.0,
                info_rect[1] + 14.0,
                info_rect[2] - 14.0,
                info_rect[3] - 14.0,
            ],
            &info_html,
        )?;
        depth += 1;

        // 3. Three Maya skill trees (`Motion`, `Harmony`, `Cataclysm`).
        for (tree_idx, branch) in skills.branches().iter().enumerate() {
            let panel = status_tabs::skill_tree_panel_movie_rect(tree_idx);
            let is_active_tree =
                !skills.is_action_skill_selected() && skills.selected_tree() == tree_idx;
            self.draw_panel_box(
                player,
                &format!("treeBg{tree_idx}"),
                depth,
                panel,
                0x0C1724,
                if is_active_tree || skills.overview_mode() {
                    84.0
                } else {
                    68.0
                },
                if is_active_tree {
                    branch.accent_rgb
                } else {
                    0x2D4B66
                },
                if is_active_tree { 2.5 } else { 1.2 },
            )?;
            depth += 1;

            let hdr_html = format_flash_font(
                &format!(
                    "<b>{}</b>  ({})",
                    escape_flash_html(&branch.name.to_uppercase()),
                    branch.points_spent()
                ),
                16,
                branch.accent_rgb,
                Some("center"),
            );
            self.draw_panel_text(
                player,
                &format!("treeHdr{tree_idx}"),
                depth,
                [panel[0] + 6.0, panel[1] + 8.0, panel[2] - 6.0, panel[1] + 36.0],
                &hdr_html,
            )?;
            depth += 1;

            for (node_idx, node) in branch.nodes.iter().enumerate() {
                let rect = status_tabs::skill_node_movie_rect(tree_idx, node.tier, node.column);
                let unlocked = skills.is_tier_unlocked(tree_idx, node.tier);
                let selected = is_active_tree && skills.cursor_index() == node_idx;
                let maxed = node.rank >= node.max_rank;
                let (fill, border, text_col) = if selected {
                    (0x284A68, BAND_COLOUR, 0xFFFFFF)
                } else if maxed {
                    (0x2A3B1E, 0xD8A828, 0xF8E898)
                } else if node.rank > 0 {
                    (0x193B4E, branch.accent_rgb, 0xE6F6FF)
                } else if unlocked {
                    (0x142636, 0x4E7898, CARD_TEXT_COLOUR)
                } else {
                    (0x0B121A, 0x283542, HINT_DISABLED_COLOUR)
                };
                self.draw_panel_box(
                    player,
                    &format!("n_{tree_idx}_{node_idx}"),
                    depth,
                    rect,
                    fill,
                    if unlocked { 86.0 } else { 58.0 },
                    border,
                    if selected { 2.5 } else { 1.2 },
                )?;
                depth += 1;

                let cell_html = format_flash_font(
                    &format!("{}/{}", node.rank, node.max_rank),
                    13,
                    text_col,
                    Some("center"),
                );
                self.draw_panel_text(
                    player,
                    &format!("t_{tree_idx}_{node_idx}"),
                    depth,
                    [rect[0] + 2.0, rect[1] + 18.0, rect[2] - 2.0, rect[3] - 4.0],
                    &cell_html,
                )?;
                depth += 1;
            }
        }

        self.set_tab_footer_hints(
            player,
            &[
                "[Click / Enter] Spend Point",
                "[Arrows] Navigate",
                "[Q] Overview",
                "[R] Respec",
                "[Escape] Close",
            ],
        )?;
        Ok(())
    }

    fn sync_mission_log_tab_projection(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &MissionLogTabView,
    ) -> Result<(), MovieError> {
        let completed_obj = view.objectives.iter().filter(|o| o.completed).count();
        self.set_string(
            player,
            "ow_status_tab.mission_log.title",
            &view.active_mission_title,
        )?;
        self.set_number(
            player,
            "ow_status_tab.mission_log.level",
            f64::from(view.active_mission_level),
        )?;
        self.set_number(
            player,
            "ow_status_tab.mission_log.objective_count",
            view.objectives.len() as f64,
        )?;
        self.set_number(
            player,
            "ow_status_tab.mission_log.completed_objectives",
            completed_obj as f64,
        )?;
        self.set_number(
            player,
            "ow_status_tab.mission_log.player_level",
            f64::from(view.player_level),
        )?;
        self.set_number(
            player,
            "ow_status_tab.mission_log.xp_percent",
            f64::from(view.xp_percent),
        )?;

        self.reset_tab_panel_clip(player)?;
        let panel = [140.0f32, 118.0, 1140.0, 616.0];
        self.draw_panel_box(player, "missionBg", 10, panel, 0x0C1826, 86.0, 0x3A88B8, 2.0)?;

        let title = if view.active_mission_title.is_empty() {
            "No Active Mission"
        } else {
            &view.active_mission_title
        };
        let mut body = format!(
            "<b>MISSION LOG</b>   (LV {} — XP {}%)\n\n<b>{}</b>",
            view.player_level.max(1),
            view.xp_percent.min(100),
            escape_flash_html(title),
        );
        if view.active_mission_level > 0 {
            body.push_str(&format!("  [Mission Lv {}]", view.active_mission_level));
        }
        if !view.active_mission_summary.is_empty() {
            body.push_str(&format!("\n{}\n", escape_flash_html(&view.active_mission_summary)));
        }
        if !view.objectives.is_empty() {
            body.push_str("\n<b>OBJECTIVES</b>\n");
            for obj in &view.objectives {
                let mark = if obj.completed { "[x]" } else { "[ ]" };
                let prog = match obj.progress {
                    Some((cur, max)) if max > 0 => format!(" ({cur}/{max})"),
                    _ => String::new(),
                };
                let opt = if obj.optional { " [Optional]" } else { "" };
                body.push_str(&format!(
                    "  {mark} {}{prog}{opt}\n",
                    escape_flash_html(&obj.label)
                ));
            }
        }
        let html = format_flash_font(&body, 16, CARD_TEXT_COLOUR, Some("left"));
        self.draw_panel_text(
            player,
            "missionTxt",
            11,
            [panel[0] + 22.0, panel[1] + 20.0, panel[2] - 22.0, panel[3] - 20.0],
            &html,
        )?;
        self.set_tab_footer_hints(player, &["[1-5 / , .] Switch Tab", "[Escape] Close"])?;
        Ok(())
    }

    fn sync_map_tab_projection(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &MapTabView,
    ) -> Result<(), MovieError> {
        let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let px = finite_or(view.player_position[0], 0.0);
        let py = finite_or(view.player_position[1], 0.0);
        let pz = finite_or(view.player_position[2], 0.0);
        let heading = finite_or(view.compass_heading_deg, 0.0);
        let zoom = finite_or(view.zoom_percent, 135.0);
        let cardinal = status_tabs::compass_cardinal(heading);
        self.set_string(player, "ow_status_tab.map.map_name", &view.map_name)?;
        self.set_number(player, "ow_status_tab.map.player_x", f64::from(px))?;
        self.set_number(player, "ow_status_tab.map.player_y", f64::from(py))?;
        self.set_number(player, "ow_status_tab.map.player_z", f64::from(pz))?;
        self.set_number(
            player,
            "ow_status_tab.map.compass_heading_deg",
            f64::from(heading),
        )?;
        self.set_string(player, "ow_status_tab.map.compass_cardinal", cardinal)?;
        self.set_number(player, "ow_status_tab.map.zoom_percent", f64::from(zoom))?;
        self.set_number(
            player,
            "ow_status_tab.map.landmark_count",
            view.landmarks.len() as f64,
        )?;

        self.reset_tab_panel_clip(player)?;
        let panel = [140.0f32, 118.0, 1140.0, 616.0];
        self.draw_panel_box(player, "mapBg", 10, panel, 0x0B1A26, 86.0, 0x3AA8D8, 2.0)?;

        let map_label = if view.map_name.is_empty() {
            "Unknown Zone"
        } else {
            &view.map_name
        };
        let round_i64 = |v: f32| -> i64 {
            if v.is_finite() {
                v.round() as i64
            } else {
                0
            }
        };
        let mut body = format!(
            "<b>TACTICAL MAP — {}</b>\n\nPosition: X={}  Y={}  Z={}\nHeading: {} deg ({cardinal})   Zoom: {}%\n",
            escape_flash_html(map_label),
            round_i64(view.player_position[0]),
            round_i64(view.player_position[1]),
            round_i64(view.player_position[2]),
            round_i64(view.compass_heading_deg.rem_euclid(360.0)),
            round_i64(view.zoom_percent),
        );
        if !view.landmarks.is_empty() {
            body.push_str("\n<b>LANDMARKS</b>\n");
            for lm in view.landmarks.iter().take(10) {
                body.push_str(&format!(
                    "  • {} [{}] ({}, {})\n",
                    escape_flash_html(&lm.label),
                    escape_flash_html(&lm.kind),
                    round_i64(lm.position[0]),
                    round_i64(lm.position[1]),
                ));
            }
        }
        let html = format_flash_font(&body, 16, CARD_TEXT_COLOUR, Some("left"));
        self.draw_panel_text(
            player,
            "mapTxt",
            11,
            [panel[0] + 22.0, panel[1] + 20.0, panel[2] - 22.0, panel[3] - 20.0],
            &html,
        )?;
        self.set_tab_footer_hints(player, &["[1-5 / , .] Switch Tab", "[Escape] Close"])?;
        Ok(())
    }

    fn sync_badass_rank_tab_projection(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &BadassRankTabView,
    ) -> Result<(), MovieError> {
        self.set_number(
            player,
            "ow_status_tab.badass_rank.rank",
            f64::from(view.badass_rank),
        )?;
        self.set_number(
            player,
            "ow_status_tab.badass_rank.tokens",
            f64::from(view.badass_tokens),
        )?;
        self.set_bool(
            player,
            "ow_status_tab.badass_rank.bonus_stats_enabled",
            view.bonus_stats_enabled,
        )?;
        self.set_number(
            player,
            "ow_status_tab.badass_rank.stat_bonus_count",
            view.stat_bonuses.len() as f64,
        )?;
        self.set_number(
            player,
            "ow_status_tab.badass_rank.challenges_completed",
            f64::from(view.challenges_completed),
        )?;
        self.set_number(
            player,
            "ow_status_tab.badass_rank.challenges_total",
            f64::from(view.challenges_total),
        )?;

        self.reset_tab_panel_clip(player)?;
        let panel = [140.0f32, 118.0, 1140.0, 616.0];
        self.draw_panel_box(player, "badassBg", 10, panel, 0x121826, 86.0, 0xD8A828, 2.0)?;

        let status_lbl = if view.bonus_stats_enabled {
            "ENABLED"
        } else {
            "DISABLED"
        };
        let mut body = format!(
            "<b>BADASS RANK &amp; CHALLENGES</b>\n\nBadass Rank: <b>{}</b>   Tokens: <b>{}</b>   Bonus Stats: <b>{status_lbl}</b>\nChallenges: {}/{}\n",
            view.badass_rank,
            view.badass_tokens,
            view.challenges_completed,
            view.challenges_total,
        );
        if !view.stat_bonuses.is_empty() {
            body.push_str("\n<b>BONUS STATS</b>\n");
            for stat in &view.stat_bonuses {
                let sign = if stat.bonus_percent_tenths >= 0 { "+" } else { "-" };
                let abs_t = stat.bonus_percent_tenths.unsigned_abs();
                body.push_str(&format!(
                    "  • {}: {sign}{}.{}%\n",
                    escape_flash_html(&stat.stat_name),
                    abs_t / 10,
                    abs_t % 10,
                ));
            }
        }
        let html = format_flash_font(&body, 16, CARD_TEXT_COLOUR, Some("left"));
        self.draw_panel_text(
            player,
            "badassTxt",
            11,
            [panel[0] + 22.0, panel[1] + 20.0, panel[2] - 22.0, panel[3] - 20.0],
            &html,
        )?;
        self.set_tab_footer_hints(player, &["[1-5 / , .] Switch Tab", "[Escape] Close"])?;
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- boot & composition helpers

    fn configure_movie_once(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let rkeys = player.list_keys(self.movie, "_root")?;
        self.avm_calls_total += 1;
        self.root_keys = rkeys.into_iter().collect();

        let ikeys = player.list_keys(self.movie, "inventory")?;
        self.avm_calls_total += 1;
        self.inv_keys = ikeys.into_iter().collect();

        // Jump `ring` to its final open frame so the curved ECHO glass spans the full viewport
        // immediately, and apply translucent alphas matching tools/hud_overlay/inventory.js.
        let ring_total = self.get_number(player, "ring._totalframes")?;
        if ring_total.is_finite() && ring_total >= 1.0 {
            let _ = self.invoke_raw(
                player,
                "ring.gotoAndStop",
                &[AsValue::Number(ring_total.floor())],
            );
        }
        self.set_number(player, "ring._alpha", STATUS_MENU_RING_ALPHA)?;
        self.set_number(player, "scanlines._alpha", STATUS_MENU_SCANLINES_ALPHA)?;

        // Configure native compare card & panel tween parameters (`inventory.js:2085-2089`).
        let tween_args: Vec<AsValue> = COMPARE_TWEEN.iter().copied().map(AsValue::Number).collect();
        self.invoke_raw(player, "inventory.SetComparingTweenInfo", &tween_args)?;
        for (panel_name, vals) in COMPARE_PANEL_TWEENS {
            let mut args = Vec::with_capacity(11);
            args.push(AsValue::String(panel_name.to_string()));
            args.extend(vals.iter().copied().map(AsValue::Number));
            self.invoke_raw(
                player,
                "inventory.SetFocusUnfocusedCompareTweenPositions",
                &args,
            )?;
        }

        self.invoke_raw(player, "inventory.ConfigureForPlayer", &[AsValue::Number(0.0)])?;
        // Maya portrait path (`tools/hud_overlay/inventory.js:2102`); no-op if absent on mocks.
        // Also invoke `loadMovie` directly on `portraitBox.portrait.container` (matching
        // `skills_movie.rs` `InformationBox.portrait.container.loadMovie`) so embedded Ruffle
        // displays Maya's Siren portrait beside `EQUIPPED` even when AVM1 `SetPortrait` uses
        // Scaleform's `MovieClipLoader` / `img://` loader path.
        let _ = self.invoke_raw(
            player,
            "inventory.SetPortrait",
            &[AsValue::String("/ package/UI_CharacterPortraits/Siren".to_string())],
        );
        let _ = self.invoke_raw(
            player,
            "inventory.equippedPanel.portraitBox.portrait.container.loadMovie",
            &[AsValue::String("/ package/UI_CharacterPortraits/Siren".to_string())],
        );
        self.invoke_raw(
            player,
            "inventory.storagePanel.SetBackground",
            &[AsValue::String("inventory".to_string())],
        )?;
        self.invoke_raw(
            player,
            "inventory.storagePanel.SetSortLabel",
            &[AsValue::String("BACKPACK".to_string())],
        )?;
        self.invoke_raw(
            player,
            "inventory.SetLeftRightArrowVisibility",
            &[AsValue::Bool(false), AsValue::Bool(false)],
        )?;
        self.invoke_raw(
            player,
            "inventory.TweenCards",
            &[AsValue::Bool(false), AsValue::Bool(false)],
        )?;
        self.invoke_raw(player, "inventory.mainCard.SetVisible_", &[AsValue::Bool(false)])?;
        self.invoke_raw(player, "inventory.compareCard.SetVisible_", &[AsValue::Bool(false)])?;

        // Hide placeholder 9999/999 ammo/currency counters and Gunzerker-only link brackets immediately.
        self.set_bool(player, "inventory.ammo._visible", false)?;
        self.set_bool(player, "inventory.currencyPanel._visible", false)?;
        self.set_bool(player, "inventory.storageCount._visible", false)?;
        self.set_bool(player, "inventory.equippedPanel.gunzerker1._visible", false)?;
        self.set_bool(player, "inventory.equippedPanel.gunzerker2._visible", false)?;

        // Enable `header.icon4` (Missions diamond) and highlight the Inventory tab (`header.nav3`).
        let _ = self.set_bool(player, "bMissionLogEnabled", true);
        let _ = self.goto_and_stop_label(player, Some("header"), "inventory");
        for (idx, nav) in ["nav1", "nav2", "nav3", "nav4", "nav5"].iter().enumerate() {
            let frame = if idx == 2 { "selected" } else { "up" };
            let _ = self.goto_and_stop_label(player, Some(&format!("header.{nav}")), frame);
        }

        self.apply_slot_numbers(player)?;
        self.finish_all_panel_tweens(player);
        Ok(())
    }

    /// Snaps all Scaleform CLIK opening/panel/card tweens to their final resting transforms immediately
    /// so release builds do not capture mid-tween panel coordinates before `getTimer()` elapses.
    fn finish_all_panel_tweens(&mut self, player: &mut RuffleMoviePlayer) {
        for clip in [
            "inventory",
            "inventory.equippedPanel",
            "inventory.storagePanel",
            "inventory.mainCard",
            "inventory.compareCard",
            "inventory.ammo",
            "inventory.currencyPanel",
            "inventory.storageCount",
            "header",
            "tooltips",
        ] {
            let _ = self.invoke_raw(player, &format!("{clip}.tweenEnd"), &[AsValue::Bool(true)]);
        }
    }

    fn apply_slot_numbers(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        for (idx, dir) in ["Up", "Down", "Left", "Right"].iter().enumerate() {
            let icon = format!("inventory.equippedPanel.icons.dpad{dir}");
            let _ = self.goto_and_stop_label(player, Some(&icon), "pc");
            let _ = self.set_string(
                player,
                &format!("{icon}.equipNumber.text"),
                &(idx + 1).to_string(),
            );
        }
        Ok(())
    }

    fn open_bounds_signature(&mut self, player: &mut RuffleMoviePlayer) -> Result<String, MovieError> {
        let paths = [
            "inventory.storagePanel.bkgd",
            "inventory.equippedPanel.cell1.hitTestClip",
            "inventory.equippedPanel.cell8.hitTestClip",
        ];
        let mut out = String::new();
        for path in paths {
            let Some(b) = self.read_bounds_root(player, path)? else {
                return Ok(String::new());
            };
            if b.width() <= 0.0 || b.height() <= 0.0 {
                return Ok(String::new());
            }
            let q = |v: f64| if v.is_finite() { (v * 10.0).round() as i64 } else { 0 };
            out.push_str(&format!(
                "{},{},{},{};",
                q(b.x_min),
                q(b.y_min),
                q(b.x_max),
                q(b.y_max),
            ));
        }
        Ok(out)
    }

    fn apply_composition_scale(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        for path in ["inventory", "header", "tooltips"] {
            let x = self.get_number(player, &format!("{path}._x"))?;
            let y = self.get_number(player, &format!("{path}._y"))?;
            let xs = self.get_number(player, &format!("{path}._xscale"))?;
            let ys = self.get_number(player, &format!("{path}._yscale"))?;
            if x.is_finite() {
                self.set_number(player, &format!("{path}._x"), x * COMPOSITION_SCALE + 100.0)?;
            }
            if y.is_finite() {
                self.set_number(player, &format!("{path}._y"), y * COMPOSITION_SCALE)?;
            }
            if xs.is_finite() {
                self.set_number(player, &format!("{path}._xscale"), xs * COMPOSITION_SCALE)?;
            }
            if ys.is_finite() {
                self.set_number(player, &format!("{path}._yscale"), ys * COMPOSITION_SCALE)?;
            }
        }

        // Shrink `header` about its left edge and shift right by HEADER_SHIFT_X (`inventory.js:2198-2203`).
        let header_before = self.read_bounds_root(player, "header")?;
        let h_xs = self.get_number(player, "header._xscale")?;
        let h_ys = self.get_number(player, "header._yscale")?;
        if h_xs.is_finite() {
            self.set_number(player, "header._xscale", h_xs * HEADER_SHRINK)?;
        }
        if h_ys.is_finite() {
            self.set_number(player, "header._yscale", h_ys * HEADER_SHRINK)?;
        }
        let header_after = self.read_bounds_root(player, "header")?;
        if let (Some(before), Some(after)) = (header_before, header_after) {
            let hx = self.get_number(player, "header._x")?;
            if hx.is_finite() {
                self.set_number(
                    player,
                    "header._x",
                    hx + (before.x_min - after.x_min) + HEADER_SHIFT_X,
                )?;
            }
        }

        // Nudge `tooltips` and `storageCount` (`inventory.js:2204-2206`), positioning the bottom
        // `tooltips.tooltips` text field cleanly below `currencyPanel` (`+HINT_CURRENCY_MIN_GAP`) while
        // keeping its box inside `HINT_MAX_MOVIE_BOTTOM` (`714.0` in `1280x720` space, keeping visible
        // single-line glyphs cleanly above `y = 710` under the 11-degree ECHO tilt; UNVERIFIED).
        let ty = self.get_number(player, "tooltips._y")?;
        if ty.is_finite() {
            let text_bounds = self
                .read_bounds_root(player, "tooltips.tooltips")?
                .or(self.read_bounds_root(player, "tooltips")?);
            let currency_bounds = self.read_bounds_root(player, "inventory.currencyPanel")?;
            let next_ty = compute_tooltips_y(ty, text_bounds, currency_bounds);
            self.set_number(player, "tooltips._y", next_ty)?;
        }
        let tx = self.get_number(player, "tooltips._x")?;
        if tx.is_finite() {
            self.set_number(player, "tooltips._x", tx + HINT_SHIFT_X)?;
        }
        let sy = self.get_number(player, "inventory.storageCount._y")?;
        if sy.is_finite() {
            self.set_number(player, "inventory.storageCount._y", sy - PLATE_LIFT)?;
        }
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let deg = self.get_number(player, "inventory._yrotation")?;
        let ox = self.get_number(player, "inventory._x")?;
        let oy = self.get_number(player, "inventory._y")?;
        let deg_val = if deg.is_finite() { deg } else { 0.0 };
        self.visual_layout.tilt = Menu3dTilt::from_movie_pose(deg_val, ox, oy);
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- view diff-sync

    fn sync_view_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(bool, bool), MovieError> {
        if !self.booted {
            return Ok((false, false));
        }

        if self.presentation == StatusMenuPresentation::EchoChromeWithOverlay {
            if self.last.presentation != Some(self.presentation) {
                self.apply_chrome_visibility(player)?;
                self.last.presentation = Some(self.presentation);
                return Ok((true, false));
            }
            return Ok((false, false));
        }

        let mut any_change = false;
        let mut odometer_changed = false;
        if self.last_view_slots_unlocked != Some(view.slots_unlocked) {
            self.last_view_slots_unlocked = Some(view.slots_unlocked);
            self.set_slots_unlocked(view.slots_unlocked);
        }
        if self.last_view_inspect_open != Some(view.inspect_open) {
            self.last_view_inspect_open = Some(view.inspect_open);
            self.set_inspect_mode(view.inspect_open);
        }
        let inspect_active = self.inspect_mode && view.selected_card.is_some();
        let inspect_changed = self.inspect_applied != inspect_active;
        let compare_mode = is_compare_mode(view);
        let bp_focus = is_backpack_focused(view);

        if self.last.presentation != Some(self.presentation) {
            self.set_bool(player, "inventory._visible", true)?;
            for clip in CHROME_HIDDEN_INVENTORY_CLIPS {
                if self.inv_keys.is_empty() || self.inv_keys.contains(*clip) {
                    self.set_bool(player, &format!("inventory.{clip}._visible"), true)?;
                }
            }
            for clip in CHROME_HIDDEN_ROOT_CLIPS {
                if self.root_keys.is_empty() || self.root_keys.contains(*clip) {
                    self.set_bool(player, &format!("{clip}._visible"), true)?;
                }
            }
            self.last.presentation = Some(self.presentation);
            any_change = true;
        }

        // 1. Focus & Compare mode layout transitions.
        let mode_changed = self.last.focus != Some(view.focus)
            || self.last.compare_mode != Some(compare_mode);
        if mode_changed {
            self.last.focus = Some(view.focus);
            self.last.compare_mode = Some(compare_mode);
            any_change = true;
        }

        // 2. Backpack sort header & capacity counter (`BACKPACK [ALL]` & `N / MAX`).
        if self.last.sort_mode != Some(view.sort_mode) || mode_changed {
            let label = format_backpack_sort_label(view.sort_mode, compare_mode);
            self.invoke_raw(
                player,
                "inventory.storagePanel.SetSortLabel",
                &[AsValue::String(label)],
            )?;
            self.last.sort_mode = Some(view.sort_mode);
            any_change = true;
        }

        if self.last.backpack_used != Some(view.backpack_used)
            || self.last.backpack_capacity != Some(view.backpack_capacity)
            || mode_changed
        {
            let cap_text = format_backpack_plate_text(view.backpack_used, view.backpack_capacity);
            let backpack_full =
                view.backpack_capacity > 0 && view.backpack_used >= view.backpack_capacity;
            let header_title = if backpack_full {
                format_backpack_capacity_header(view.backpack_used, view.backpack_capacity)
            } else {
                "BACKPACK".to_string()
            };
            self.invoke_raw(
                player,
                "inventory.SetStorageInfoCardTitle",
                &[AsValue::String(header_title)],
            )?;
            self.invoke_raw(
                player,
                "inventory.SetStorageInfoCardData",
                &[AsValue::String(cap_text.clone())],
            )?;
            // The plate's built-in digits font lacks `/`, so re-write via `$WillowBody` (`inventory.js:1929-1933`).
            let plate = "inventory.storageCount.capacity";
            let tint = if backpack_full {
                COMPARE_WORSE_HEX
            } else {
                let plate_col = self.get_number(player, &format!("{plate}.textColor"))?;
                if plate_col.is_finite() && plate_col > 0.0 {
                    plate_col as u32
                } else {
                    LIST_HEADER_TEXT_COLOUR
                }
            };
            self.set_bool(player, &format!("{plate}.html"), true)?;
            self.set_string(
                player,
                &format!("{plate}.htmlText"),
                &format_flash_font(&escape_flash_html(&cap_text), STORAGE_PLATE_SIZE, tint, None),
            )?;
            self.last.backpack_used = Some(view.backpack_used);
            self.last.backpack_capacity = Some(view.backpack_capacity);
            any_change = true;
        }

        // 3. Currency bar (Credits & Eridium).
        if self.last.money != Some(view.money) {
            let capped = view.money.min(MAX_DISPLAY_CREDITS);
            self.invoke_raw(
                player,
                "inventory.currencyPanel.credits.SetLanguageExt",
                &[AsValue::String("INT".to_string())],
            )?;
            self.invoke_raw(
                player,
                "inventory.currencyPanel.credits.SetValue",
                &[AsValue::Number(f64::from(capped))],
            )?;
            self.last.money = Some(view.money);
            any_change = true;
            odometer_changed = true;
        }
        if self.last.eridium != Some(view.eridium) {
            self.set_string(
                player,
                "inventory.currencyPanel.eridiumCounter.digits.eridiumText.text",
                &view.eridium.to_string(),
            )?;
            self.last.eridium = Some(view.eridium);
            any_change = true;
        }

        // 4. Ammo pools & selected-item highlight frame (diff-cached independently for 0 idle churn).
        if self.last.ammo.as_ref() != Some(&view.ammo_pools) {
            let has_ammo = !view.ammo_pools.is_empty();
            self.set_bool(player, "inventory.ammo._visible", has_ammo)?;
            for pool in &view.ammo_pools {
                if let Some((clip_stem, _)) = ammo_clip_and_frame(&pool.key) {
                    self.set_bool(player, &format!("inventory.ammo.{clip_stem}._visible"), true)?;
                    self.set_string(
                        player,
                        &format!("inventory.ammo.{clip_stem}.text"),
                        &pool.current.to_string(),
                    )?;
                    self.set_bool(
                        player,
                        &format!("inventory.ammo.{clip_stem}_max._visible"),
                        true,
                    )?;
                    self.set_string(
                        player,
                        &format!("inventory.ammo.{clip_stem}_max.text"),
                        &pool.max.to_string(),
                    )?;
                }
            }
            self.last.ammo = Some(view.ammo_pools.clone());
            any_change = true;
        }
        let want_ammo_highlight = ammo_highlight_frame_for_view(view);
        if self.last.ammo_highlight != Some(want_ammo_highlight) {
            self.goto_and_stop_label(player, Some("inventory.ammo.highlight"), want_ammo_highlight)?;
            self.last.ammo_highlight = Some(want_ammo_highlight);
            any_change = true;
        }

        // 5. Dynamic panel placement (storagePanel, equippedPanel, storageCount/ammo focus chrome)
        //    BEFORE cell and card bounds are read.
        if self.has_real_layout && mode_changed {
            self.finish_all_panel_tweens(player);
            self.update_3d_tilt(player)?;
            self.place_storage_and_equipped_panels(player, view)?;
            self.fit_focus_chrome(player, bp_focus, compare_mode)?;
            self.apply_slot_numbers(player)?;
        }

        // 6. Equipped cells 1..8 (4 weapons + 4 gear slots) with Compare `bad` outlines,
        //    `slotsUnlocked` padlocks (`locked`/`lockedbad`), and `bTrashFavoritesEnabled`.
        let slot_keys = build_slot_keys(view, self.slots_unlocked);
        if self.last.slots.as_ref() != Some(&slot_keys) {
            let cell_colors: Vec<AsValue> = slot_keys
                .iter()
                .map(|s| {
                    AsValue::Number(if s.locked {
                        0.0
                    } else {
                        f64::from(s.color_hex)
                    })
                })
                .collect();
            self.invoke_raw(player, "inventory.equippedPanel.SetCellInfo", &cell_colors)?;
            for (idx, slot) in slot_keys.iter().enumerate() {
                let cell = format!("inventory.equippedPanel.cell{}", idx + 1);
                let shown_occupied = slot.occupied && !slot.locked;
                self.invoke_raw(player, &format!("{cell}.SetSoldOut"), &[AsValue::Bool(false)])?;
                self.invoke_raw(
                    player,
                    &format!("{cell}.SetEmptyCell"),
                    &[AsValue::Bool(!shown_occupied)],
                )?;
                if self.has_real_layout {
                    self.place_compare_gear_cell(player, idx, slot.refused)?;
                }
                let state_str = if slot.locked {
                    if slot.refused { "lockedbad" } else { "locked" }
                } else if slot.refused {
                    "bad"
                } else {
                    "normal"
                };
                self.invoke_raw(
                    player,
                    &format!("{cell}.SetCellState"),
                    &[AsValue::String(state_str.to_string())],
                )?;
                if idx < 4 {
                    self.set_bool(
                        player,
                        &format!("{cell}.emptyLabel._visible"),
                        !slot.locked && !shown_occupied,
                    )?;
                }
                if shown_occupied {
                    self.set_bool(player, &format!("{cell}.bTrashFavoritesEnabled"), true)?;
                }
                let mark_code = if shown_occupied { slot.mark_code } else { 0 };
                self.invoke_raw(
                    player,
                    &format!("{cell}.SetTrashFavoriteMark"),
                    &[AsValue::Number(f64::from(mark_code))],
                )?;
                self.displayed_cell_marks.insert(cell.clone(), mark_code);
                self.invoke_raw(
                    player,
                    &format!("{cell}.SetSelected"),
                    &[AsValue::Bool(!slot.locked && slot.selected)],
                )?;
            }
            self.last.slots = Some(slot_keys);
            any_change = true;
        }

        // 7. Native backpack rows (`inventory.storagePanel.owRows`), sub-headers, selection band, scrollRect.
        //    When the visible window is unchanged and only cursor selection moved, update `SetSelected` +
        //    gold band in-place instead of tearing down and re-attaching all row MovieClips.
        let bp_key = build_backpack_key(view);
        let backpack_changed = self.last.backpack.as_ref() != Some(&bp_key);
        if backpack_changed {
            let window_unchanged = self
                .last
                .backpack
                .as_ref()
                .is_some_and(|prev| prev.window == bp_key.window)
                && !self.active_visible_rows.is_empty();
            let marks_changed = self
                .last
                .backpack
                .as_ref()
                .is_none_or(|prev| prev.row_marks != bp_key.row_marks);
            if self.has_real_layout {
                if window_unchanged {
                    if marks_changed {
                        for &(item_id, code) in &bp_key.row_marks {
                            let mark = match code {
                                1 => ItemMark::Junk,
                                2 => ItemMark::Favorite,
                                _ => ItemMark::None,
                            };
                            let _ = self.sync_backpack_item_mark_badge(player, item_id, mark)?;
                        }
                    }
                    self.update_backpack_selection_in_place(
                        player,
                        view,
                        bp_key.selected_id,
                        bp_key.selected_empty_index,
                    )?;
                } else {
                    self.render_backpack_rows(player, view)?;
                }
            }
            self.last.backpack = Some(bp_key);
            any_change = true;
        }

        // 8. Native ItemCard sync (`mainCard` + optional `compareCard`) & tooltips strip.
        let cards_changed = self.last.selected_card.as_ref() != Some(&view.selected_card)
            || self.last.compare_card.as_ref() != Some(&view.compare_card)
            || self.last.compare_active != Some(view.compare_active)
            || self.last.pending_swap_label.as_ref() != Some(&view.pending_swap_label)
            || self.last.player_level != Some(view.player_level)
            || mode_changed
            || inspect_changed;
        if cards_changed {
            fn card_extras(card: Option<&InventoryItemCardView>) -> CardPresentationExtras<'_> {
                match card {
                    Some(c) => CardPresentationExtras {
                        element: c.element.as_deref(),
                        fun_stats_markup: c.fun_stats_markup.as_deref(),
                    },
                    None => CardPresentationExtras::default(),
                }
            }
            if inspect_active {
                let main_item = view.selected_card.as_ref();
                self.populate_item_card(
                    player,
                    "inventory.mainCard",
                    main_item,
                    None,
                    "highlight",
                    view.player_level,
                    card_extras(main_item),
                )?;
                // BL2 Inspect mode shows the plain blue ItemCard frame (frame 1 of `bkgd`; `inventory.js:881`).
                let _ = self.invoke_raw(
                    player,
                    "inventory.mainCard.bkgd.gotoAndStop",
                    &[AsValue::Number(1.0)],
                );
                self.populate_item_card(
                    player,
                    "inventory.compareCard",
                    None,
                    None,
                    "compare",
                    view.player_level,
                    CardPresentationExtras::default(),
                )?;
                self.set_compare_layout(player, false, false)?;
            } else {
                let cmp = compare_mode
                    .then_some(view.compare_card.as_ref())
                    .flatten();
                let in_transfer = view.pending_swap_label.is_some();
                let from_left = is_equipped_origin_transfer(view) && cmp.is_some();
                // `tools/hud_overlay/inventory.js:875-878`: in a transfer, moved item gets green
                // ("compare") and compared partner gets yellow ("highlight"); in non-transfer compare,
                // main card is yellow ("highlight") and compared card is green ("compare").
                let (moved_style, other_style) = if in_transfer {
                    ("compare", "highlight")
                } else {
                    ("highlight", "compare")
                };
                let (main_item, main_against, other_item, other_against) = if from_left {
                    (cmp, view.selected_card.as_ref(), view.selected_card.as_ref(), cmp)
                } else {
                    (view.selected_card.as_ref(), None, cmp, view.selected_card.as_ref())
                };
                self.populate_item_card(
                    player,
                    "inventory.mainCard",
                    main_item,
                    main_against,
                    moved_style,
                    view.player_level,
                    card_extras(main_item),
                )?;
                self.populate_item_card(
                    player,
                    "inventory.compareCard",
                    other_item,
                    other_against,
                    other_style,
                    view.player_level,
                    card_extras(other_item),
                )?;
                self.set_compare_layout(player, cmp.is_some() || in_transfer, from_left)?;
            }
            if self.has_real_layout {
                self.fit_cards(player, view)?;
            }
            self.update_tooltips(player, view)?;
            self.last.selected_card = Some(view.selected_card.clone());
            self.last.compare_card = Some(view.compare_card.clone());
            self.last.compare_active = Some(view.compare_active);
            self.last.pending_swap_label = Some(view.pending_swap_label.clone());
            self.last.player_level = Some(view.player_level);
            any_change = true;
            odometer_changed = true;
        }

        if any_change || inspect_changed {
            self.visual_layout.is_compare_or_inspect = compare_mode || inspect_active;
            self.apply_movie_visibility(player, view, false)?;
            if self.has_real_layout {
                self.refresh_visual_layout(player, view)?;
            }
            any_change = true;
        }

        Ok((any_change, odometer_changed))
    }

    /// Re-asserts visibility, panel/card positions, and visual layout after Ruffle advances a frame
    /// so internal Flash tweens (`TweenCards`, opening/panel tweens) can never hide stats or
    /// re-expose `9999/999` placeholders (`tools/hud_overlay/inventory.js:1475-1497, 2135-2152`).
    fn reassert_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(), MovieError> {
        self.finish_all_panel_tweens(player);
        self.apply_movie_visibility(player, view, true)?;
        self.update_3d_tilt(player)?;
        if !(self.inspect_mode && view.selected_card.is_some()) {
            self.place_storage_and_equipped_panels(player, view)?;
            self.fit_focus_chrome(player, is_backpack_focused(view), is_compare_mode(view))?;
        }
        self.fit_cards(player, view)?;
        self.refresh_visual_layout(player, view)?;
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- visibility & tooltips

    fn apply_movie_visibility(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
        force: bool,
    ) -> Result<(), MovieError> {
        let inspect_active = self.inspect_mode && view.selected_card.is_some();
        let has_ammo = !view.ammo_pools.is_empty();
        let bp_focus = is_backpack_focused(view);
        let vis_key = (inspect_active, has_ammo, bp_focus);
        if !force && !self.inspect_applied && self.last.visibility_key == Some(vis_key) {
            return Ok(());
        }
        let stat_entries: Vec<(String, bool)> = self
            .stat_visibility
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        for (path, visible) in stat_entries {
            let cur = player.get_variable(self.movie, &format!("{path}._visible"))?;
            self.avm_calls_total += 1;
            if cur != AsValue::Bool(visible) {
                self.set_bool(player, &format!("{path}._visible"), visible)?;
            }
        }
        if inspect_active {
            for clip in [
                "inventory.equippedPanel",
                "inventory.storagePanel",
                "inventory.ammo",
                "inventory.currencyPanel",
                "inventory.storageCount",
                "inventory.arrowLeft",
                "inventory.arrowRight",
                "header",
                "ring",
                "scanlines",
                "tooltips.scanlines",
            ] {
                self.set_bool(player, &format!("{clip}._visible"), false)?;
            }
            if self.root_keys.contains("sway") {
                self.set_bool(player, "sway._visible", false)?;
            }
            let _ = self.invoke_raw(
                player,
                "inventory.mainCard.bkgd.gotoAndStop",
                &[AsValue::Number(1.0)],
            );
            if !self.inspect_applied {
                self.inspect_applied = true;
                if self.inspect_tooltips_home.is_none() {
                    let tx = self.get_number(player, "tooltips._x")?;
                    let fx = self.get_number(player, "tooltips.tooltips._x")?;
                    let fw = self.get_number(player, "tooltips.tooltips._width")?;
                    if tx.is_finite() && fx.is_finite() && fw.is_finite() {
                        self.inspect_tooltips_home = Some((tx, fx, fw));
                        self.set_number(player, "tooltips._x", tx + INSPECT_HINT_DX)?;
                        self.set_number(
                            player,
                            "tooltips.tooltips._x",
                            fx - INSPECT_HINT_EXTRA_WIDTH * 0.5,
                        )?;
                        self.set_number(
                            player,
                            "tooltips.tooltips._width",
                            fw + INSPECT_HINT_EXTRA_WIDTH,
                        )?;
                    }
                }
            }
            self.last.visibility_key = Some(vis_key);
            return Ok(());
        }
        if self.inspect_applied {
            self.inspect_applied = false;
            for clip in [
                "inventory.equippedPanel",
                "inventory.storagePanel",
                "header",
                "ring",
                "scanlines",
                "tooltips.scanlines",
            ] {
                self.set_bool(player, &format!("{clip}._visible"), true)?;
            }
            if self.root_keys.contains("sway") {
                self.set_bool(player, "sway._visible", true)?;
            }
            if let Some((tx, fx, fw)) = self.inspect_tooltips_home.take() {
                self.set_number(player, "tooltips._x", tx)?;
                self.set_number(player, "tooltips.tooltips._x", fx)?;
                self.set_number(player, "tooltips.tooltips._width", fw)?;
            }
        }
        self.set_bool(player, "inventory.ammo._visible", has_ammo)?;
        self.set_bool(player, "inventory.currencyPanel._visible", !bp_focus)?;
        self.set_bool(player, "inventory.currencyPanel.credits._visible", true)?;
        self.set_bool(player, "inventory.currencyPanel.eridiumCounter._visible", true)?;
        self.set_bool(player, "inventory.storageCount._visible", bp_focus)?;
        self.set_bool(player, "inventory.arrowLeft._visible", bp_focus)?;
        self.set_bool(player, "inventory.arrowRight._visible", !bp_focus)?;
        self.set_bool(player, "inventory.equippedPanel.gunzerker1._visible", false)?;
        self.set_bool(player, "inventory.equippedPanel.gunzerker2._visible", false)?;
        self.last.visibility_key = Some(vis_key);
        Ok(())
    }

    fn update_tooltips(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(), MovieError> {
        let html = if self.inspect_mode && view.selected_card.is_some() {
            let inspect_hints = [
                ("[Mouse-1 / WASD] Rotate", true),
                ("[Wheel / +/-] Zoom", true),
                ("[F / Escape] Close", true),
            ];
            let mut markup = String::new();
            for (idx, (label, enabled)) in inspect_hints.into_iter().enumerate() {
                if idx > 0 {
                    markup.push_str("   ");
                }
                let colour = if enabled {
                    TOOLTIP_TEXT_COLOUR
                } else {
                    HINT_DISABLED_COLOUR
                };
                markup.push_str(&format!(
                    "<font color=\"#{colour:06x}\">{}</font>",
                    escape_flash_html(label)
                ));
            }
            format!(
                "<textformat leading=\"{TOOLTIP_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"14\">{markup}</font></p></textformat>"
            )
        } else {
            // Live BL2 Inventory tooltip bar matching `08_real_status_inventory.png` and `tabs_live.json`
            // (`[E] Select/Compare   [Q] Drop   [Escape] Close   [F] Inspect`, `#A4E8F3`, size 15, leading -2).
            let has_item = view.selected_card.is_some();
            let in_transfer = view.pending_swap_label.is_some();
            let from_left = is_equipped_origin_transfer(view);
            let empty_selected = selected_empty_backpack_index(view).is_some();
            let should_show_sort = (!in_transfer
                && (view.focus == InventoryPanelFocus::Backpack || empty_selected))
                || (in_transfer && from_left);

            let mut hints: Vec<(&str, bool)> = Vec::with_capacity(5);
            let confirm_label = if in_transfer {
                if view.compare_card.is_some() {
                    "[E] Swap"
                } else {
                    "[E] Equip"
                }
            } else {
                "[E] Select/Compare"
            };
            hints.push((confirm_label, has_item));
            hints.push(("[Q] Drop", has_item && !in_transfer));
            if should_show_sort {
                hints.push(("[PgUp/PgDn] Sort", !in_transfer));
            }
            hints.push((
                if in_transfer || (view.compare_active && view.compare_card.is_some()) {
                    "[Escape] Cancel"
                } else {
                    "[Escape] Close"
                },
                true,
            ));
            hints.push(("[F] Inspect", has_item));

            let mut markup = String::new();
            for (idx, (label, enabled)) in hints.into_iter().enumerate() {
                if idx > 0 {
                    markup.push_str("   ");
                }
                let colour = if enabled {
                    TOOLTIP_TEXT_COLOUR
                } else {
                    HINT_DISABLED_COLOUR
                };
                markup.push_str(&format!(
                    "<font color=\"#{colour:06x}\">{}</font>",
                    escape_flash_html(label)
                ));
            }
            format!(
                "<textformat leading=\"{TOOLTIP_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"15\">{markup}</font></p></textformat>"
            )
        };
        if self.last.tooltip_html.as_deref() == Some(html.as_str()) {
            return Ok(());
        }
        self.set_bool(player, "tooltips._visible", true)?;
        self.set_string(player, "tooltips.tooltips.htmlText", &html)?;
        self.last.tooltip_html = Some(html);
        Ok(())
    }

    fn apply_chrome_visibility(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.set_bool(player, "inventory._visible", false)?;
        for clip in CHROME_HIDDEN_INVENTORY_CLIPS {
            if self.inv_keys.is_empty() || self.inv_keys.contains(*clip) {
                self.set_bool(player, &format!("inventory.{clip}._visible"), false)?;
            }
        }
        for clip in CHROME_HIDDEN_ROOT_CLIPS {
            if self.root_keys.is_empty() || self.root_keys.contains(*clip) {
                self.set_bool(player, &format!("{clip}._visible"), false)?;
            }
        }
        self.invoke_raw(player, "inventory.mainCard.SetVisible_", &[AsValue::Bool(false)])?;
        self.invoke_raw(player, "inventory.compareCard.SetVisible_", &[AsValue::Bool(false)])?;
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- panel & chrome placement

    fn panel_pose(view: &InventoryOverlayView) -> PanelPose {
        if is_backpack_focused(view) {
            PanelPose {
                scale: FOCUS_PANEL_SCALE,
                scale_y: FOCUS_PANEL_SCALE_Y,
                left: FOCUS_PANEL_LEFT,
                top: FOCUS_PANEL_TOP,
            }
        } else if is_compare_mode(view) {
            PanelPose {
                scale: COMPARE_BACKPACK_SCALE,
                scale_y: COMPARE_BACKPACK_SCALE_Y,
                left: COMPARE_BACKPACK_LEFT,
                top: COMPARE_BACKPACK_TOP,
            }
        } else {
            PanelPose {
                scale: PANEL_SCALE,
                scale_y: PANEL_SCALE_Y,
                left: PANEL_LEFT,
                top: PANEL_TOP,
            }
        }
    }

    fn place_storage_and_equipped_panels(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(), MovieError> {
        let panel = "inventory.storagePanel";
        let pose = Self::panel_pose(view);
        let cur_xs = self.get_number(player, &format!("{panel}._xscale"))?;
        let cur_ys = self.get_number(player, &format!("{panel}._yscale"))?;
        if !cur_xs.is_finite()
            || (cur_xs - pose.scale * 100.0).abs() > 0.5
            || !cur_ys.is_finite()
            || (cur_ys - pose.scale_y * 100.0).abs() > 0.5
        {
            self.set_number(player, &format!("{panel}._xscale"), pose.scale * 100.0)?;
            self.set_number(player, &format!("{panel}._yscale"), pose.scale_y * 100.0)?;
        }
        if let Some(bounds) = self.read_bounds_root(player, "inventory.storagePanel.bkgd")? {
            let (tx, ty) = self.visual_layout.tilt.to_movie(pose.left, pose.top);
            let dx = tx - bounds.x_min;
            let dy = ty - bounds.y_min;
            if dx.abs() > 0.5 {
                let x = self.get_number(player, &format!("{panel}._x"))?;
                if x.is_finite() {
                    self.set_number(player, &format!("{panel}._x"), x + dx / COMPOSITION_SCALE)?;
                }
            }
            if dy.abs() > 0.5 {
                let y = self.get_number(player, &format!("{panel}._y"))?;
                if y.is_finite() {
                    self.set_number(player, &format!("{panel}._y"), y + dy / COMPOSITION_SCALE)?;
                }
            }
        }
        self.place_equipped_panel(player, view)?;
        Ok(())
    }

    fn place_equipped_panel(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(), MovieError> {
        let panel = "inventory.equippedPanel";
        let focus = is_backpack_focused(view);
        let compare = is_compare_mode(view);
        self.set_bool(
            player,
            "inventory.equippedPanel.equippedLabel._visible",
            !focus || view.selected_card.is_none(),
        )?;

        if focus || compare {
            let home = match self.equipped_home {
                Some(h) => h,
                None => {
                    let x = self.get_number(player, &format!("{panel}._x"))?;
                    let y = self.get_number(player, &format!("{panel}._y"))?;
                    let xs = self.get_number(player, &format!("{panel}._xscale"))?;
                    let ys = self.get_number(player, &format!("{panel}._yscale"))?;
                    if ![x, y, xs, ys].into_iter().all(f64::is_finite) {
                        return Ok(());
                    }
                    let h = ClipHome { x, y, xs, ys };
                    self.equipped_home = Some(h);
                    h
                }
            };
            let xs = home.xs * if compare { COMPARE_EQUIPPED_SCALE } else { FOCUS_EQUIPPED_SCALE };
            let ys = home.ys * if compare { COMPARE_EQUIPPED_SCALE_Y } else { FOCUS_EQUIPPED_SCALE };
            let cur_xs = self.get_number(player, &format!("{panel}._xscale"))?;
            let cur_ys = self.get_number(player, &format!("{panel}._yscale"))?;
            if (cur_xs - xs).abs() > 0.5 || (cur_ys - ys).abs() > 0.5 {
                self.set_number(player, &format!("{panel}._xscale"), xs)?;
                self.set_number(player, &format!("{panel}._yscale"), ys)?;
            }
            let bounds = if compare {
                self.read_bounds_root(player, "inventory.equippedPanel.cell1.hitTestClip")?
            } else {
                self.read_bounds_root(player, panel)?
            };
            let Some(bounds) = bounds else {
                return Ok(());
            };
            let (tx, ty) = if compare {
                self.visual_layout
                    .tilt
                    .to_movie(COMPARE_EQUIPPED_CENTRE_X, COMPARE_EQUIPPED_CELL1_TOP)
            } else {
                self.visual_layout
                    .tilt
                    .to_movie(FOCUS_EQUIPPED_CENTRE_X, FOCUS_EQUIPPED_CENTRE_Y)
            };
            let dx = tx - (bounds.x_min + bounds.x_max) * 0.5;
            let dy = ty - if compare {
                bounds.y_min
            } else {
                (bounds.y_min + bounds.y_max) * 0.5
            };
            if dx.abs() > 0.5 {
                let x = self.get_number(player, &format!("{panel}._x"))?;
                if x.is_finite() {
                    self.set_number(player, &format!("{panel}._x"), x + dx / COMPOSITION_SCALE)?;
                }
            }
            if dy.abs() > 0.5 {
                let y = self.get_number(player, &format!("{panel}._y"))?;
                if y.is_finite() {
                    self.set_number(player, &format!("{panel}._y"), y + dy / COMPOSITION_SCALE)?;
                }
            }
        } else if let Some(home) = self.equipped_home.take() {
            self.set_number(player, &format!("{panel}._xscale"), home.xs)?;
            self.set_number(player, &format!("{panel}._yscale"), home.ys)?;
            self.set_number(player, &format!("{panel}._x"), home.x)?;
            self.set_number(player, &format!("{panel}._y"), home.y)?;
        }
        Ok(())
    }

    fn fit_focus_chrome(
        &mut self,
        player: &mut RuffleMoviePlayer,
        bp_focus: bool,
        compare_mode: bool,
    ) -> Result<(), MovieError> {
        if !bp_focus && !compare_mode {
            if !self.focus_chrome_homes.is_empty() {
                let homes: Vec<(String, ClipHome)> =
                    std::mem::take(&mut self.focus_chrome_homes).into_iter().collect();
                for (path, home) in homes {
                    self.set_number(player, &format!("{path}._x"), home.x)?;
                    self.set_number(player, &format!("{path}._y"), home.y)?;
                    self.set_number(player, &format!("{path}._xscale"), home.xs)?;
                    self.set_number(player, &format!("{path}._yscale"), home.ys)?;
                }
            }
            return Ok(());
        }

        // In Compare mode, restore `storageCount` to home if previously moved, and tuck `ammo`
        // neatly under the left Compare card (`x=108..374`) so it never overlaps `equippedPanel`'s
        // bottom-left Grenade Mod cell.
        let targets: Vec<(&str, ChromeTarget)> = if compare_mode {
            if let Some(home) = self.focus_chrome_homes.remove("inventory.storageCount") {
                self.set_number(player, "inventory.storageCount._x", home.x)?;
                self.set_number(player, "inventory.storageCount._y", home.y)?;
                self.set_number(player, "inventory.storageCount._xscale", home.xs)?;
                self.set_number(player, "inventory.storageCount._yscale", home.ys)?;
            }
            vec![("inventory.ammo", COMPARE_AMMO_TARGET)]
        } else {
            FOCUS_CHROME_TARGETS.to_vec()
        };

        let parent_x = {
            let v = self.get_number(player, "inventory._xscale")? / 100.0;
            if v.is_finite() && v.abs() > 1.0e-4 { v } else { 1.0 }
        };
        let parent_y = {
            let v = self.get_number(player, "inventory._yscale")? / 100.0;
            if v.is_finite() && v.abs() > 1.0e-4 { v } else { 1.0 }
        };

        for (path, target) in targets {
            if !self.focus_chrome_homes.contains_key(path) {
                let x = self.get_number(player, &format!("{path}._x"))?;
                let y = self.get_number(player, &format!("{path}._y"))?;
                let xs = self.get_number(player, &format!("{path}._xscale"))?;
                let ys = self.get_number(player, &format!("{path}._yscale"))?;
                if [x, y, xs, ys].into_iter().all(f64::is_finite) {
                    self.focus_chrome_homes
                        .insert(path.to_string(), ClipHome { x, y, xs, ys });
                }
            }
            for _ in 0..2 {
                let Some(bounds) = self.read_bounds_root(player, path)? else {
                    break;
                };
                let proj = self.visual_layout.tilt.project_bounds(bounds);
                let w = proj.width();
                let h = proj.height();
                if !(w > 1.0 && h > 1.0) {
                    break;
                }
                let sx = {
                    let v = self.get_number(player, &format!("{path}._xscale"))?;
                    if v.is_finite() && v.abs() > 1.0e-4 { v } else { 100.0 }
                };
                let sy = {
                    let v = self.get_number(player, &format!("{path}._yscale"))?;
                    if v.is_finite() && v.abs() > 1.0e-4 { v } else { 100.0 }
                };
                let xf = target.width / w;
                let yf = target.height / h;
                if xf.is_finite() && (xf - 1.0).abs() > 0.001 {
                    self.set_number(player, &format!("{path}._xscale"), sx * xf)?;
                }
                if yf.is_finite() && (yf - 1.0).abs() > 0.001 {
                    self.set_number(player, &format!("{path}._yscale"), sy * yf)?;
                }
            }
            if let Some(bounds) = self.read_bounds_root(player, path)? {
                let proj = self.visual_layout.tilt.project_bounds(bounds);
                let screen_x = (proj.x_min + proj.x_max) * 0.5;
                let screen_y = (proj.y_min + proj.y_max) * 0.5;
                let (from_x, from_y) = self.visual_layout.tilt.to_movie(screen_x, screen_y);
                let (to_x, to_y) = self.visual_layout.tilt.to_movie(
                    target.left + target.width * 0.5,
                    target.top + target.height * 0.5,
                );
                let dx = to_x - from_x;
                let dy = to_y - from_y;
                if dx.abs() > 0.1 {
                    let x = self.get_number(player, &format!("{path}._x"))?;
                    if x.is_finite() {
                        self.set_number(player, &format!("{path}._x"), x + dx / parent_x)?;
                    }
                }
                if dy.abs() > 0.1 {
                    let y = self.get_number(player, &format!("{path}._y"))?;
                    if y.is_finite() {
                        self.set_number(player, &format!("{path}._y"), y + dy / parent_y)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn place_compare_gear_cell(
        &mut self,
        player: &mut RuffleMoviePlayer,
        index: usize,
        expanded: bool,
    ) -> Result<(), MovieError> {
        if index < 4 {
            return Ok(());
        }
        let panel = "inventory.equippedPanel";
        let cell = format!("{panel}.cell{}", index + 1);
        let hit_clip = format!("{cell}.hitTestClip");
        let home = match self.compare_gear_cell_home.get(&index).copied() {
            Some(h) => h,
            None => {
                let Some(bounds) = self.read_bounds_in(player, &hit_clip, panel)? else {
                    return Ok(());
                };
                let y = self.get_number(player, &format!("{cell}._y"))?;
                let yscale = self.get_number(player, &format!("{cell}._yscale"))?;
                if !y.is_finite() || !yscale.is_finite() || yscale == 0.0 {
                    return Ok(());
                }
                let h = GearCellHome {
                    y,
                    yscale,
                    y_min: bounds.y_min,
                    y_max: bounds.y_max,
                };
                self.compare_gear_cell_home.insert(index, h);
                h
            }
        };
        self.set_number(player, &format!("{cell}._y"), home.y)?;
        let target_ys = if expanded {
            home.yscale * COMPARE_BAD_CELL_HEIGHT_RATIO
        } else {
            home.yscale
        };
        self.set_number(player, &format!("{cell}._yscale"), target_ys)?;
        if !expanded {
            return Ok(());
        }
        if let Some(bounds) = self.read_bounds_in(player, &hit_clip, panel)? {
            let mut added = (home.y_max - home.y_min) * (COMPARE_BAD_CELL_HEIGHT_RATIO - 1.0);
            // Clamp upward expansion so the upper gear row (Shield / Class Mod) never collides
            // with Weapon Slot 4's lower edge (`cell4.hitTestClip.y_max`).
            if let Some(cell4_b) =
                self.read_bounds_in(player, "inventory.equippedPanel.cell4.hitTestClip", panel)?
            {
                let max_upward = (home.y_min - cell4_b.y_max - 4.0).max(0.0);
                if added * 2.0 > max_upward {
                    let clamped_ratio = 1.0 + (max_upward * 0.5) / (home.y_max - home.y_min).max(1.0);
                    self.set_number(player, &format!("{cell}._yscale"), home.yscale * clamped_ratio)?;
                    added = (home.y_max - home.y_min) * (clamped_ratio - 1.0);
                }
            }
            if let Some(rebound) = self.read_bounds_in(player, &hit_clip, panel)? {
                let upper_row = index == 4 || index == 6;
                let target_bottom = home.y_max - if upper_row { added } else { 0.0 };
                self.set_number(player, &format!("{cell}._y"), home.y + target_bottom - rebound.y_max)?;
            } else {
                let upper_row = index == 4 || index == 6;
                let target_bottom = home.y_max - if upper_row { added } else { 0.0 };
                self.set_number(player, &format!("{cell}._y"), home.y + target_bottom - bounds.y_max)?;
            }
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- native backpack rows

    /// Fast-path selection update when moving the cursor within the same visible `owRows` window:
    /// updates `SetSelected`, optional lime `owFrame`, and the gold selection band in-place without
    /// tearing down and re-attaching row MovieClips or sub-headers.
    fn update_backpack_selection_in_place(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
        selected_id: Option<u64>,
        selected_empty_index: Option<usize>,
    ) -> Result<(), MovieError> {
        let row_group = "inventory.storagePanel.owRows";
        let bp_focus = is_backpack_focused(view);
        let bp_origin_transfer = is_backpack_origin_transfer(view);

        let mut bands: Vec<f64> = Vec::new();
        let mut updates: Vec<(usize, String, bool, bool, bool, bool)> = Vec::new();
        for (idx, slot) in self.active_visible_rows.iter().enumerate() {
            let new_selected = match (slot.item_id, slot.empty_index) {
                (Some(id), _) => selected_id == Some(id),
                (None, Some(ei)) => selected_empty_index == Some(ei),
                _ => false,
            };
            let new_green_frame = new_selected && bp_origin_transfer && slot.item_id.is_some();
            if new_selected && bp_focus {
                bands.push(slot.y);
            }
            if new_selected != slot.selected || new_green_frame != slot.has_green_frame {
                updates.push((
                    idx,
                    slot.path.clone(),
                    new_selected,
                    new_green_frame,
                    slot.has_green_frame,
                    slot.item_id.is_some(),
                ));
            }
        }

        for (idx, path, new_selected, new_green_frame, had_green_frame, _) in updates {
            self.invoke_raw(
                player,
                &format!("{path}.SetSelected"),
                &[AsValue::Bool(new_selected && !new_green_frame)],
            )?;
            if had_green_frame && !new_green_frame {
                let _ = self.invoke_raw(player, &format!("{path}.owFrame.removeMovieClip"), &[]);
            } else if new_green_frame && !had_green_frame {
                self.draw_tile_frame(player, &path)?;
            }
            if let Some(slot) = self.active_visible_rows.get_mut(idx) {
                slot.selected = new_selected;
                slot.has_green_frame = new_green_frame;
            }
        }

        // Redraw gold focus band for the newly selected row.
        let prev_bands = std::mem::take(&mut self.band_names);
        for name in prev_bands {
            let _ = self.invoke_raw(player, &format!("{row_group}.{name}.removeMovieClip"), &[]);
        }
        if let (Some(local_panel_bounds), Some(pose)) =
            (self.last_local_panel_bounds, self.last_panel_pose)
        {
            self.draw_selection_bands(
                player,
                row_group,
                &bands,
                local_panel_bounds,
                self.last_row_width,
                pose,
                self.last_row_pitch,
            )?;
        }

        // Keep `visual_layout.backpack_cells` selection flags synchronized in-place.
        for cell in &mut self.visual_layout.backpack_cells {
            cell.selected = cell.item_id.is_some() && cell.item_id == selected_id;
        }
        Ok(())
    }

    fn render_backpack_rows(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(), MovieError> {
        self.ow_row_rebuilds_total = self.ow_row_rebuilds_total.saturating_add(1);
        let panel = "inventory.storagePanel";
        let row_group = "inventory.storagePanel.owRows";
        if !self.clip_ready(player, row_group)? {
            self.invoke_raw(
                player,
                &format!("{panel}.createEmptyMovieClip"),
                &[AsValue::String("owRows".to_string()), AsValue::Number(2000.0)],
            )?;
        }

        // Remove previous dynamically attached row cells, headers, and selection bands.
        // Clear any stale hover path pointing into the rebuilt `owRows` container (Review P1 Low #2).
        if self
            .hovered_cell_path
            .as_deref()
            .is_some_and(|p| p.starts_with("inventory.storagePanel.owRows."))
        {
            self.hovered_cell_path = None;
        }
        let prev_rows = std::mem::take(&mut self.active_row_names);
        for name in prev_rows {
            let _ = self.invoke_raw(player, &format!("{row_group}.{name}.removeMovieClip"), &[]);
        }
        self.active_visible_rows.clear();
        self.displayed_cell_marks
            .retain(|k, _| !k.starts_with("inventory.storagePanel.owRows."));
        let prev_headers = std::mem::take(&mut self.list_header_names);
        for name in prev_headers {
            let _ = self.invoke_raw(player, &format!("{row_group}.{name}.removeMovieClip"), &[]);
        }
        let prev_bands = std::mem::take(&mut self.band_names);
        for name in prev_bands {
            let _ = self.invoke_raw(player, &format!("{row_group}.{name}.removeMovieClip"), &[]);
        }

        let Some(local_panel_bounds) =
            self.read_bounds_in(player, "inventory.storagePanel.bkgd", panel)?
        else {
            self.visual_layout.backpack_cells.clear();
            self.visual_layout.backpack_clip_rect = None;
            return Ok(());
        };

        let bp_focus = is_backpack_focused(view);
        let compare_mode = is_compare_mode(view);
        let bp_origin_transfer = is_backpack_origin_transfer(view);
        let pose = Self::panel_pose(view);
        let row_pitch = if bp_focus { ROW_PITCH_FOCUS } else { ROW_PITCH };
        let view_height =
            if bp_focus || compare_mode { VISIBLE_ROWS_FOCUS } else { VISIBLE_ROWS } * ROW_PITCH;
        let peek_height = list_peek_height(view);
        let selected_empty = selected_empty_backpack_index(view);

        let entries = build_backpack_entries(view);
        let max_start = max_first_entry(&entries, view_height, row_pitch);
        let first_entry = compute_first_entry(
            &entries,
            view.backpack_scroll,
            view.backpack_cursor,
            view.focus == InventoryPanelFocus::Backpack,
            selected_empty,
            view_height,
            row_pitch,
            max_start,
        );

        let selected_id = view.selected_card.as_ref().map(|c| c.id);
        let has_headers = view.sort_mode != StockInventorySortMode::Value
            && view.backpack_rows.iter().any(|r| r.category_header.is_some());
        let list_top = if bp_focus {
            LIST_TOP_FOCUS + if has_headers { 0.0 } else { LIST_TOP_NO_HEADERS }
        } else if compare_mode {
            LIST_TOP_COMPARE
        } else {
            LIST_TOP
        };

        self.row_generation = self.row_generation.wrapping_add(1);
        let row_depth_base = 2000 + ((self.row_generation % 2) * 32);

        let mut y = if bp_focus && first_entry > 0 {
            -SCROLLED_LIST_ORIGIN
        } else {
            0.0
        };
        let mut row_slot = 0usize;
        let mut row_width = 0.0f64;
        let mut first_cell_y: Option<f64> = None;
        let mut headers: Vec<RenderedListHeader> = Vec::new();
        let mut bands: Vec<f64> = Vec::new();
        let mut rendered_cells: Vec<RenderedBackpackCell<'_>> = Vec::new();

        for entry in entries.iter().skip(first_entry) {
            if y >= view_height + peek_height || row_slot >= RENDERED_ROWS + 1 {
                break;
            }
            match entry {
                BackpackEntry::Header(label) => {
                    if let Some(hdr) = self.draw_list_header(player, row_group, label, y)? {
                        headers.push(hdr);
                    }
                    y += HEADER_PITCH;
                }
                BackpackEntry::Item { item, .. } => {
                    let cell_name = format!("owRow{}_{}", self.row_generation % 4, row_slot);
                    let cell_path = format!("{row_group}.{cell_name}");
                    let depth = (row_depth_base + row_slot as u32) as f64;
                    self.active_row_names.push(cell_name.clone());
                    self.invoke_raw(
                        player,
                        &format!("{row_group}.attachMovie"),
                        &[
                            AsValue::String("inventory - cell".to_string()),
                            AsValue::String(cell_name),
                            AsValue::Number(depth),
                        ],
                    )?;
                    let local_cell = self.read_bounds_in(player, &cell_path, &cell_path)?;
                    let row_scale_x = if bp_focus {
                        ROW_SCALE * ROW_WIDTH_FOCUS
                    } else {
                        ROW_SCALE
                    };
                    self.set_number(player, &format!("{cell_path}._xscale"), row_scale_x * 100.0)?;
                    self.set_number(player, &format!("{cell_path}._yscale"), ROW_SCALE * 100.0)?;
                    if let Some(lc) = local_cell {
                        row_width = lc.width() * row_scale_x;
                        self.list_overhang = if bp_focus {
                            ((local_panel_bounds.width() - row_width) * 0.5 - 6.0).max(0.0)
                        } else {
                            0.0
                        };
                        let group_x = (local_panel_bounds.x_min + local_panel_bounds.x_max - row_width)
                            * 0.5
                            - self.list_overhang
                            + ROW_CENTRE_FIX * row_scale_x;
                        self.set_number(player, &format!("{row_group}._x"), group_x)?;
                        self.set_number(
                            player,
                            &format!("{row_group}._y"),
                            local_panel_bounds.y_min + list_top,
                        )?;
                        self.set_number(
                            player,
                            &format!("{cell_path}._x"),
                            self.list_overhang - lc.x_min * row_scale_x,
                        )?;
                        self.set_number(
                            player,
                            &format!("{cell_path}._y"),
                            -lc.y_min * ROW_SCALE + y,
                        )?;
                    }
                    if first_cell_y.is_none() {
                        first_cell_y = Some(y);
                    }
                    let color_hex = linear_rgb_to_hex_u32(item.rarity_color);
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetSoldOut"),
                        &[AsValue::Bool(false)],
                    )?;
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetEmptyCell"),
                        &[AsValue::Bool(false)],
                    )?;
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetRarityColor"),
                        &[AsValue::Number(f64::from(color_hex))],
                    )?;
                    self.set_bool(player, &format!("{cell_path}.bTrashFavoritesEnabled"), true)?;
                    let row_mark_code = item_mark_code(item.mark);
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetTrashFavoriteMark"),
                        &[AsValue::Number(f64::from(row_mark_code))],
                    )?;
                    self.displayed_cell_marks
                        .insert(cell_path.clone(), row_mark_code);
                    let row_selected = selected_id == Some(item.id);
                    // Lime `owFrame` ONLY on Backpack-origin transfer (`inventory.js:1880`).
                    let green_frame = row_selected && bp_origin_transfer;
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetSelected"),
                        &[AsValue::Bool(row_selected && !green_frame)],
                    )?;
                    if green_frame {
                        self.draw_tile_frame(player, &cell_path)?;
                    }
                    if row_selected && bp_focus {
                        bands.push(y);
                    }
                    self.active_visible_rows.push(ActiveRowSlot {
                        path: cell_path.clone(),
                        y,
                        item_id: Some(item.id),
                        empty_index: None,
                        selected: row_selected,
                        has_green_frame: green_frame,
                    });
                    rendered_cells.push(RenderedBackpackCell {
                        path: cell_path,
                        item,
                        selected: row_selected,
                    });
                    y += row_pitch;
                    row_slot += 1;
                }
                BackpackEntry::Empty { empty_index } => {
                    let cell_name = format!("owRow{}_{}", self.row_generation % 4, row_slot);
                    let cell_path = format!("{row_group}.{cell_name}");
                    let depth = (row_depth_base + row_slot as u32) as f64;
                    self.active_row_names.push(cell_name.clone());
                    self.invoke_raw(
                        player,
                        &format!("{row_group}.attachMovie"),
                        &[
                            AsValue::String("inventory - cell".to_string()),
                            AsValue::String(cell_name),
                            AsValue::Number(depth),
                        ],
                    )?;
                    let local_cell = self.read_bounds_in(player, &cell_path, &cell_path)?;
                    let row_scale_x = if bp_focus {
                        ROW_SCALE * ROW_WIDTH_FOCUS
                    } else {
                        ROW_SCALE
                    };
                    self.set_number(player, &format!("{cell_path}._xscale"), row_scale_x * 100.0)?;
                    self.set_number(player, &format!("{cell_path}._yscale"), ROW_SCALE * 100.0)?;
                    if let Some(lc) = local_cell {
                        row_width = lc.width() * row_scale_x;
                        self.list_overhang = if bp_focus {
                            ((local_panel_bounds.width() - row_width) * 0.5 - 6.0).max(0.0)
                        } else {
                            0.0
                        };
                        let group_x = (local_panel_bounds.x_min + local_panel_bounds.x_max - row_width)
                            * 0.5
                            - self.list_overhang
                            + ROW_CENTRE_FIX * row_scale_x;
                        self.set_number(player, &format!("{row_group}._x"), group_x)?;
                        self.set_number(
                            player,
                            &format!("{row_group}._y"),
                            local_panel_bounds.y_min + list_top,
                        )?;
                        self.set_number(
                            player,
                            &format!("{cell_path}._x"),
                            self.list_overhang - lc.x_min * row_scale_x,
                        )?;
                        self.set_number(
                            player,
                            &format!("{cell_path}._y"),
                            -lc.y_min * ROW_SCALE + y,
                        )?;
                    }
                    if first_cell_y.is_none() {
                        first_cell_y = Some(y);
                    }
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetSoldOut"),
                        &[AsValue::Bool(false)],
                    )?;
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetEmptyCell"),
                        &[AsValue::Bool(true)],
                    )?;
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetRarityColor"),
                        &[AsValue::Number(0.0)],
                    )?;
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetTrashFavoriteMark"),
                        &[AsValue::Number(0.0)],
                    )?;
                    let empty_selected = selected_empty == Some(*empty_index);
                    self.invoke_raw(
                        player,
                        &format!("{cell_path}.SetSelected"),
                        &[AsValue::Bool(empty_selected)],
                    )?;
                    if empty_selected && bp_focus {
                        bands.push(y);
                    }
                    self.active_visible_rows.push(ActiveRowSlot {
                        path: cell_path,
                        y,
                        item_id: None,
                        empty_index: Some(*empty_index),
                        selected: empty_selected,
                        has_green_frame: false,
                    });
                    y += row_pitch;
                    row_slot += 1;
                }
            }
        }

        self.place_list_headers(player, &headers, row_width)?;
        self.draw_selection_bands(player, row_group, &bands, local_panel_bounds, row_width, pose, row_pitch)?;
        self.last_local_panel_bounds = Some(local_panel_bounds);
        self.last_row_width = row_width;
        self.last_row_pitch = row_pitch;
        self.last_panel_pose = Some(pose);

        if row_width > 0.0 {
            let clip_h = view_height + peek_height;
            let mut scroll_rect = OrderedMap::new();
            scroll_rect.insert("x".to_string(), AsValue::Number(0.0));
            scroll_rect.insert("y".to_string(), AsValue::Number(0.0));
            scroll_rect.insert(
                "width".to_string(),
                AsValue::Number(row_width + 2.0 * self.list_overhang),
            );
            scroll_rect.insert("height".to_string(), AsValue::Number(clip_h));
            player.set_variable(
                self.movie,
                &format!("{row_group}.scrollRect"),
                AsValue::Record(scroll_rect),
            )?;
            self.avm_calls_total += 1;
        }

        // Scroll chevron visibility (`inventory.js:1939-1942`).
        let more_up = first_entry > 0;
        let more_down = first_entry < max_start;
        self.more_up_visible = more_up;
        self.more_down_visible = more_down;
        self.set_bool(player, "inventory.storagePanel.moreUp._visible", more_up)?;
        self.set_bool(player, "inventory.storagePanel.moreDown._visible", more_down)?;

        // Record projected backpack cell rects & clip rect for Lane VP-INV2 thumbnail compositing.
        self.visual_layout.backpack_cells.clear();
        self.active_backpack_cell_paths.clear();
        self.last_backpack_list_top = list_top;
        self.last_backpack_clip_span = view_height + peek_height;
        for rc in &rendered_cells {
            if let Some(b) = self.read_bounds_root(player, &format!("{}.hitTestClip", rc.path))? {
                let favorite_rect = self
                    .read_bounds_root(player, &format!("{}.favorite", rc.path))?
                    .map(|fb| self.project_movie_bounds_to_stage(fb));
                let trash_rect = self
                    .read_bounds_root(player, &format!("{}.trash", rc.path))?
                    .map(|tb| self.project_movie_bounds_to_stage(tb));
                self.active_backpack_cell_paths.push(rc.path.clone());
                self.visual_layout.backpack_cells.push(CellVisualSlot {
                    screen_rect: self.project_movie_bounds_to_stage(b),
                    item_id: Some(rc.item.id),
                    is_weapon: rc.item.is_weapon,
                    weapon_family: rc.item.weapon_family,
                    gear_slot: rc.item.gear_slot,
                    rarity_color: rc.item.rarity_color,
                    selected: rc.selected,
                    empty: false,
                    locked: false,
                    favorite_rect,
                    trash_rect,
                });
            }
        }
        if let Some(panel_root) = self.read_bounds_root(player, "inventory.storagePanel.bkgd")? {
            let scale_y = pose.scale_y * COMPOSITION_SCALE;
            let clip_top = panel_root.y_min + list_top * scale_y;
            let clip_bottom = clip_top + (view_height + peek_height) * scale_y;
            let clip_bounds = ClipBounds {
                x_min: panel_root.x_min,
                y_min: clip_top,
                x_max: panel_root.x_max,
                y_max: clip_bottom.min(panel_root.y_max),
            };
            self.visual_layout.backpack_clip_rect =
                Some(self.project_movie_bounds_to_stage(clip_bounds));
        } else {
            self.visual_layout.backpack_clip_rect = None;
        }

        Ok(())
    }

    fn draw_list_header(
        &mut self,
        player: &mut RuffleMoviePlayer,
        row_group: &str,
        label: &str,
        y: f64,
    ) -> Result<Option<RenderedListHeader>, MovieError> {
        self.list_header_serial = self.list_header_serial.wrapping_add(1);
        let name = format!("owHdr{}", self.list_header_serial);
        let path = format!("{row_group}.{name}");
        self.list_header_names.push(name.clone());
        let depth = 3000.0 + f64::from(self.list_header_serial % 500);
        self.invoke_raw(
            player,
            &format!("{row_group}.attachMovie"),
            &[
                AsValue::String("inventory - storage panel - header".to_string()),
                AsValue::String(name),
                AsValue::Number(depth),
            ],
        )?;
        let Some(bounds) = self.read_bounds_in(player, &path, &path)? else {
            let _ = self.invoke_raw(player, &format!("{path}.removeMovieClip"), &[]);
            return Ok(None);
        };
        self.set_number(player, &format!("{path}._xscale"), ROW_SCALE * 100.0)?;
        self.set_number(player, &format!("{path}._yscale"), ROW_SCALE * 100.0)?;
        self.set_string(
            player,
            &format!("{path}.textField.htmlText"),
            &format_flash_font(
                &escape_flash_html(label),
                LIST_HEADER_TEXT_SIZE,
                LIST_HEADER_TEXT_COLOUR,
                Some("center"),
            ),
        )?;
        let field_y = self.get_number(player, &format!("{path}.textField._y"))?;
        let field_h = self.get_number(player, &format!("{path}.textField._height"))?;
        let text_centre = if field_y.is_finite() && field_h.is_finite() && field_h > 0.0 {
            field_y + field_h * 0.5
        } else {
            bounds.y_min + 8.0
        };
        Ok(Some(RenderedListHeader {
            path,
            y,
            bounds,
            centre_y: text_centre * ROW_SCALE,
        }))
    }

    fn place_list_headers(
        &mut self,
        player: &mut RuffleMoviePlayer,
        headers: &[RenderedListHeader],
        row_width: f64,
    ) -> Result<(), MovieError> {
        for hdr in headers {
            let width = hdr.bounds.width() * ROW_SCALE;
            let span = if row_width > 0.0 { row_width } else { width };
            self.set_number(
                player,
                &format!("{}._x", hdr.path),
                self.list_overhang + (span - width) * 0.5 - hdr.bounds.x_min * ROW_SCALE,
            )?;
            self.set_number(
                player,
                &format!("{}._y", hdr.path),
                hdr.y + HEADER_PITCH * 0.5 - hdr.centre_y + HEADER_NUDGE,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_selection_bands(
        &mut self,
        player: &mut RuffleMoviePlayer,
        row_group: &str,
        ys: &[f64],
        local_panel_bounds: ClipBounds,
        row_width: f64,
        pose: PanelPose,
        row_pitch: f64,
    ) -> Result<(), MovieError> {
        if ys.is_empty() || row_width <= 0.0 {
            return Ok(());
        }
        self.band_serial = self.band_serial.wrapping_add(1);
        let name = format!("owBand{}", self.band_serial);
        let path = format!("{row_group}.{name}");
        self.band_names.push(name.clone());
        let depth = 1500.0 + f64::from(self.band_serial % 100);
        self.invoke_raw(
            player,
            &format!("{row_group}.createEmptyMovieClip"),
            &[AsValue::String(name), AsValue::Number(depth)],
        )?;
        let scale = pose.scale * COMPOSITION_SCALE;
        let pad = BAND_FRAME_PAD / scale;
        let group_x =
            (local_panel_bounds.x_min + local_panel_bounds.x_max - row_width) * 0.5 - self.list_overhang;
        let x0 = local_panel_bounds.x_min + pad + BAND_INSET_LEFT / scale - group_x;
        let x1 = local_panel_bounds.x_max - pad - BAND_INSET_RIGHT / scale - group_x;
        let cy = ys[0] + row_pitch * 0.5;
        let half = (BAND_HEIGHT / pose.scale_y / COMPOSITION_SCALE) * 0.5;

        self.invoke_raw(
            player,
            &format!("{path}.beginFill"),
            &[AsValue::Number(f64::from(BAND_COLOUR)), AsValue::Number(100.0)],
        )?;
        self.invoke_raw(
            player,
            &format!("{path}.moveTo"),
            &[AsValue::Number(x0), AsValue::Number(cy - half)],
        )?;
        self.invoke_raw(
            player,
            &format!("{path}.lineTo"),
            &[AsValue::Number(x1), AsValue::Number(cy - half)],
        )?;
        self.invoke_raw(
            player,
            &format!("{path}.lineTo"),
            &[AsValue::Number(x1), AsValue::Number(cy + half)],
        )?;
        self.invoke_raw(
            player,
            &format!("{path}.lineTo"),
            &[AsValue::Number(x0), AsValue::Number(cy + half)],
        )?;
        self.invoke_raw(
            player,
            &format!("{path}.lineTo"),
            &[AsValue::Number(x0), AsValue::Number(cy - half)],
        )?;
        self.invoke_raw(player, &format!("{path}.endFill"), &[])?;
        Ok(())
    }

    fn draw_tile_frame(
        &mut self,
        player: &mut RuffleMoviePlayer,
        cell_path: &str,
    ) -> Result<(), MovieError> {
        let Some(b) = self.read_bounds_in(player, &format!("{cell_path}.hitTestClip"), cell_path)?
        else {
            return Ok(());
        };
        if !(b.x_max > b.x_min) {
            return Ok(());
        }
        let frame = format!("{cell_path}.owFrame");
        self.invoke_raw(
            player,
            &format!("{cell_path}.createEmptyMovieClip"),
            &[AsValue::String("owFrame".to_string()), AsValue::Number(4000.0)],
        )?;
        self.invoke_raw(
            player,
            &format!("{frame}.beginFill"),
            &[
                AsValue::Number(f64::from(TILE_FILL_LIME)),
                AsValue::Number(TILE_FILL_ALPHA),
            ],
        )?;
        self.invoke_raw(
            player,
            &format!("{frame}.lineStyle"),
            &[
                AsValue::Number(4.0),
                AsValue::Number(f64::from(TILE_FRAME_GREEN)),
                AsValue::Number(100.0),
            ],
        )?;
        self.invoke_raw(
            player,
            &format!("{frame}.moveTo"),
            &[AsValue::Number(b.x_min), AsValue::Number(b.y_min)],
        )?;
        self.invoke_raw(
            player,
            &format!("{frame}.lineTo"),
            &[AsValue::Number(b.x_max), AsValue::Number(b.y_min)],
        )?;
        self.invoke_raw(
            player,
            &format!("{frame}.lineTo"),
            &[AsValue::Number(b.x_max), AsValue::Number(b.y_max)],
        )?;
        self.invoke_raw(
            player,
            &format!("{frame}.lineTo"),
            &[AsValue::Number(b.x_min), AsValue::Number(b.y_max)],
        )?;
        self.invoke_raw(
            player,
            &format!("{frame}.lineTo"),
            &[AsValue::Number(b.x_min), AsValue::Number(b.y_min)],
        )?;
        self.invoke_raw(player, &format!("{frame}.endFill"), &[])?;
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- item cards (item_card.js port)

    /// Populates a Scaleform `ItemCard` clip (`inventory.mainCard` or `inventory.compareCard`) with
    /// optional Wave-2 [`CardPresentationExtras`] (`element` icon + `funStatsMarkup` Flash HTML passthrough).
    #[allow(clippy::too_many_arguments)]
    pub fn populate_item_card(
        &mut self,
        player: &mut RuffleMoviePlayer,
        card: &str,
        item: Option<&InventoryItemCardView>,
        compare_against: Option<&InventoryItemCardView>,
        style: &str,
        player_level: u32,
        extras: CardPresentationExtras<'_>,
    ) -> Result<(), MovieError> {
        self.invoke_raw(
            player,
            &format!("{card}.SetVisible_"),
            &[AsValue::Bool(item.is_some())],
        )?;
        let Some(item) = item else {
            return Ok(());
        };

        self.invoke_raw(
            player,
            &format!("{card}.SetBackgroundStyle"),
            &[AsValue::String(style.to_string())],
        )?;
        let color_hex = linear_rgb_to_hex_u32(item.rarity_color);
        let element_icon = extras
            .element
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e != "none")
            .unwrap_or_else(|| infer_card_element(item).to_string());
        self.invoke_raw(
            player,
            &format!("{card}.SetTitle"),
            &[
                AsValue::String(item.manufacturer.to_ascii_lowercase()),
                AsValue::String(escape_flash_html(&item.title)),
                AsValue::Number(f64::from(color_hex)),
                AsValue::String(item.movie_type_icon.clone()),
                AsValue::String(element_icon),
                AsValue::Bool(item.equipped),
            ],
        )?;

        // `item_card.js:176-177`: Ruffle lacks Scaleform's `getLineLength`, so read `titleLine.bottomScroll`
        // and feed `SetRequiredTitleLines` so 1-line names don't leave a blank line gap.
        let title_lines = self.get_number(player, &format!("{card}.titleLine.bottomScroll"))?;
        if title_lines.is_finite() && (1.0..=2.0).contains(&title_lines) {
            self.invoke_raw(
                player,
                &format!("{card}.SetRequiredTitleLines"),
                &[AsValue::Number(title_lines.round())],
            )?;
        }

        self.invoke_raw(player, &format!("{card}.TurnOffAllTopStats"), &[])?;
        for idx in 0..7 {
            let row = format!("{card}.stat{}", idx + 1);
            for field in ["mainField", "auxField", "arrow"] {
                self.stat_visibility.insert(format!("{row}.{field}"), false);
            }
            self.set_bool(player, &format!("{row}.arrow._visible"), false)?;
            self.set_bool(player, &format!("{row}.auxField._visible"), false)?;
        }

        for (idx, stat) in item.stats.iter().take(7).enumerate() {
            let arrow_kind = if let Some(other) = compare_against {
                compute_compare_arrow(stat, &other.stats)
            } else {
                stat.compare
            };
            let arrow = compare_arrow_label(arrow_kind);
            let icon = if stat.icon.is_empty() {
                "none".to_string()
            } else {
                stat.icon.clone()
            };
            let clean_display = scrub_card_stat_value_text(
                &stat.display,
                Some(f64::from(stat.value)),
                stat.pellets,
                stat.decimals,
            );
            self.invoke_raw(
                player,
                &format!("{card}.SetTopStat"),
                &[
                    AsValue::Number(idx as f64),
                    AsValue::String(stat.label.clone()),
                    AsValue::String(clean_display),
                    AsValue::String(arrow.to_string()),
                    AsValue::String(String::new()),
                    AsValue::String(icon),
                ],
            )?;

            let row = format!("{card}.stat{}", idx + 1);
            self.set_string(
                player,
                &format!("{row}.labelField.htmlText"),
                &format_flash_font(
                    &escape_flash_html(&stat.label),
                    CARD_TEXT_SIZE,
                    CARD_TEXT_COLOUR,
                    None,
                ),
            )?;
            let main_html = format!("<b>{}</b>", format_stat_main_html(stat));
            self.set_string(
                player,
                &format!("{row}.mainField.htmlText"),
                &format_flash_font(&main_html, CARD_TEXT_SIZE, CARD_TEXT_COLOUR, None),
            )?;

            let arrow_shown = matches!(arrow_kind, CompareArrow::Better | CompareArrow::Worse);
            self.stat_visibility.insert(format!("{row}.mainField"), true);
            self.stat_visibility.insert(format!("{row}.auxField"), false);
            self.stat_visibility.insert(format!("{row}.arrow"), arrow_shown);
            if arrow_shown {
                self.set_bool(player, &format!("{row}.arrow._visible"), true)?;
            }

            // Right-align stat values against the arrow column (`item_card.js:206-208`).
            let main_key = format!("{row}.mainField");
            let base_x = match self.stat_main_x.get(&main_key).copied() {
                Some(x) => Some(x),
                None => {
                    let x = self.get_number(player, &format!("{main_key}._x"))?;
                    if x.is_finite() {
                        self.stat_main_x.insert(main_key.clone(), x);
                        Some(x)
                    } else {
                        None
                    }
                }
            };
            if let Some(bx) = base_x {
                let aw = self.get_number(player, &format!("{row}.arrow._width"))?;
                let arrow_w = if aw.is_finite() { aw } else { 0.0 };
                let target_x = bx + arrow_w - if arrow_shown { arrow_w + ARROW_VALUE_GAP } else { 0.0 };
                self.set_number(player, &format!("{main_key}._x"), target_x)?;
            }
        }

        // Format fun stats (preserving optional Flash `funStatsMarkup` passthrough when supplied;
        // standard weapon trait bullets render in white matching `08_real_status_inventory.png`,
        // while explicit `[RED]` tags or high-rarity unique quote lines render in red).
        let (fun_html, has_fun_stats) = format_card_fun_stats_html(item, extras.fun_stats_markup);
        self.invoke_raw(
            player,
            &format!("{card}.SetFunStats"),
            &[AsValue::String(fun_html)],
        )?;

        let show_level = item.level > 1;
        let level_met = item.level <= player_level;
        let level_text = if show_level {
            format!("LEVEL REQUIREMENT: {}", item.level)
        } else {
            String::new()
        };
        self.invoke_raw(
            player,
            &format!("{card}.SetLevelRequirement"),
            &[
                AsValue::Bool(show_level),
                AsValue::Bool(level_met),
                AsValue::Bool(false),
                AsValue::String(level_text),
            ],
        )?;
        let value_known = item.monetary_value > 0;
        self.invoke_raw(
            player,
            &format!("{card}.SetValue"),
            &[AsValue::Number(f64::from(item.monetary_value.max(0)))],
        )?;
        self.invoke_raw(
            player,
            &format!("{card}.SetEridiumValue"),
            &[AsValue::Number(0.0)],
        )?;
        self.set_bool(player, &format!("{card}.valueClip._visible"), value_known)?;
        self.set_bool(player, &format!("{card}.eridiumCounter._visible"), false)?;
        self.invoke_raw(player, &format!("{card}.SetHeight"), &[])?;
        self.fit_fun_stats(player, card, has_fun_stats)?;
        Ok(())
    }

    fn fit_fun_stats(
        &mut self,
        player: &mut RuffleMoviePlayer,
        card: &str,
        has_fun_stats: bool,
    ) -> Result<(), MovieError> {
        if !has_fun_stats {
            return Ok(());
        }
        let text_height = self.get_number(player, &format!("{card}.funstats.textHeight"))?;
        let dyn_height = self.get_number(player, &format!("{card}.dynamicHeight"))?;
        if !(text_height.is_finite() && text_height > 0.0 && dyn_height.is_finite()) {
            return Ok(());
        }

        // Measure `funstats._y` and the true visual top edge (`min(child._y, bounds.y_min)`) of
        // every visible bottom-row clip (`manufacturer`, `typeIcon`, `elementalIcon`) in card-local
        // space so centered/upward-extending logos (e.g. TORGUE logo & Explosive icon) never clip
        // into the bottom line of `funstats` (`UNVERIFIED` host layout guard).
        let raw_fun_y = self.get_number(player, &format!("{card}.funstats._y"))?;
        let fun_y = raw_fun_y.is_finite().then_some(raw_fun_y);
        let mut min_child_top: Option<f64> = None;
        if fun_y.is_some() {
            for child in ["manufacturer", "typeIcon", "elementalIcon"] {
                let vis = self.get_bool_opt(player, &format!("{card}.{child}._visible"))?;
                if vis == Some(false) {
                    continue;
                }
                let cy = self.get_number(player, &format!("{card}.{child}._y"))?;
                let child_top = match self.read_bounds_in(player, &format!("{card}.{child}"), card)? {
                    Some(b) if b.y_min.is_finite() && b.height() > 0.5 => {
                        if cy.is_finite() {
                            cy.min(b.y_min)
                        } else {
                            b.y_min
                        }
                    }
                    _ => cy,
                };
                if child_top.is_finite() {
                    min_child_top = Some(min_child_top.map_or(child_top, |cur| cur.min(child_top)));
                }
            }
        }

        let (needed_field_h, extra) =
            compute_fun_stats_layout_shift(text_height, fun_y, min_child_top);
        let cur_field_h = self.get_number(player, &format!("{card}.funstats._height"))?;
        if !cur_field_h.is_finite() || cur_field_h < needed_field_h {
            self.set_number(player, &format!("{card}.funstats._height"), needed_field_h)?;
        }
        if extra > 0.0 {
            for child in ["manufacturer", "typeIcon", "elementalIcon"] {
                let cy = self.get_number(player, &format!("{card}.{child}._y"))?;
                if cy.is_finite() {
                    self.set_number(player, &format!("{card}.{child}._y"), cy + extra)?;
                }
            }
            self.invoke_raw(
                player,
                &format!("{card}.SetDirectHeight"),
                &[AsValue::Number(dyn_height + extra)],
            )?;
        }
        Ok(())
    }

    fn set_compare_layout(
        &mut self,
        player: &mut RuffleMoviePlayer,
        active: bool,
        from_left: bool,
    ) -> Result<(), MovieError> {
        if self.compare_layout_active == active && self.compare_started_from_left == from_left {
            return Ok(());
        }
        self.compare_layout_active = active;
        self.compare_started_from_left = from_left;
        self.invoke_raw(
            player,
            "inventory.TweenPanel",
            &[
                AsValue::String("Equipped".to_string()),
                AsValue::Bool(true),
                AsValue::Bool(active),
            ],
        )?;
        self.invoke_raw(
            player,
            "inventory.TweenPanel",
            &[
                AsValue::String("Backpack".to_string()),
                AsValue::Bool(true),
                AsValue::Bool(active),
            ],
        )?;
        self.invoke_raw(
            player,
            "inventory.TweenCards",
            &[AsValue::Bool(active), AsValue::Bool(from_left)],
        )?;
        self.finish_all_panel_tweens(player);
        Ok(())
    }

    fn fit_cards(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(), MovieError> {
        if self.inspect_mode && view.selected_card.is_some() {
            self.fit_card(player, "inventory.mainCard", CARD_FIT_INSPECT)?;
            return Ok(());
        }
        let compare_visible = is_compare_mode(view) && view.compare_card.is_some();
        if !compare_visible {
            if view.selected_card.is_some() {
                self.fit_card(player, "inventory.mainCard", CARD_FIT_SINGLE)?;
            }
            return Ok(());
        }
        let main_bounds = self.read_bounds_root(player, "inventory.mainCard.bkgd")?;
        let other_bounds = self.read_bounds_root(player, "inventory.compareCard.bkgd")?;
        let main_is_left = match (main_bounds, other_bounds) {
            (Some(m), Some(o)) if (m.x_min - o.x_min).abs() > 1.0 => m.x_min < o.x_min,
            _ => self.compare_started_from_left,
        };
        let left_target = if self.compare_started_from_left {
            CARD_FIT_LEFT_FROM_EQUIPPED
        } else {
            CARD_FIT_LEFT
        };
        if main_is_left {
            self.fit_card(player, "inventory.mainCard", left_target)?;
            self.fit_card(player, "inventory.compareCard", CARD_FIT_RIGHT)?;
        } else {
            self.fit_card(player, "inventory.mainCard", CARD_FIT_RIGHT)?;
            self.fit_card(player, "inventory.compareCard", left_target)?;
        }
        Ok(())
    }

    fn fit_card(
        &mut self,
        player: &mut RuffleMoviePlayer,
        card: &str,
        target: CardFitTarget,
    ) -> Result<(), MovieError> {
        let cur_ys = self.get_number(player, &format!("{card}._yscale"))?;
        if cur_ys.is_finite() {
            let prev_left = self.card_y_left.get(card).copied().unwrap_or(cur_ys);
            if (cur_ys - prev_left).abs() > 0.01 {
                self.card_y_correction.remove(card);
            }
            let prev_corr = self.card_y_correction.get(card).copied().unwrap_or(1.0);
            if (prev_corr - target.height_scale).abs() > 0.001 {
                self.set_number(
                    player,
                    &format!("{card}._yscale"),
                    cur_ys * target.height_scale / prev_corr,
                )?;
                self.card_y_correction.insert(card.to_string(), target.height_scale);
            }
        }

        let Some(bounds) = self.read_bounds_root(player, &format!("{card}.bkgd"))? else {
            return Ok(());
        };
        let width = bounds.width();
        let (left_m, _) = self.visual_layout.tilt.to_movie(target.x, target.y);
        let (right_m, _) = self
            .visual_layout
            .tilt
            .to_movie(target.x + target.width, target.y);
        let target_w = right_m - left_m;
        if width > 20.0 && (width - target_w).abs() > 1.5 {
            let factor = target_w / width;
            if factor.is_finite() && (0.3..=3.0).contains(&factor) {
                let xs = self.get_number(player, &format!("{card}._xscale"))?;
                let ys = self.get_number(player, &format!("{card}._yscale"))?;
                if xs.is_finite() {
                    self.set_number(player, &format!("{card}._xscale"), xs * factor)?;
                }
                if ys.is_finite() {
                    self.set_number(player, &format!("{card}._yscale"), ys * factor)?;
                }
            }
        }

        if let Some(fitted) = self.read_bounds_root(player, &format!("{card}.bkgd"))? {
            let (top_left_x, top_left_y) = self.visual_layout.tilt.to_movie(target.x, target.y);
            let inv_scale = {
                let v = self.get_number(player, "inventory._xscale")? / 100.0;
                if v.is_finite() && v.abs() > 1.0e-4 { v } else { 1.0 }
            };
            let dx = top_left_x - fitted.x_min;
            let dy = top_left_y - fitted.y_min;
            if dx.abs() > 1.0 {
                let x = self.get_number(player, &format!("{card}._x"))?;
                if x.is_finite() {
                    self.set_number(player, &format!("{card}._x"), x + dx / inv_scale)?;
                }
            }
            if dy.abs() > 1.0 {
                let y = self.get_number(player, &format!("{card}._y"))?;
                if y.is_finite() {
                    self.set_number(player, &format!("{card}._y"), y + dy / inv_scale)?;
                }
            }
        }

        let final_ys = self.get_number(player, &format!("{card}._yscale"))?;
        if final_ys.is_finite() {
            self.card_y_left.insert(card.to_string(), final_ys);
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- visual layout export

    /// Projects `_root` SWF movie bounds from the `1280x720` stage-rewritten `StatusMenu.swf`
    /// into tilted `1280x720` screen AABB coordinates matching `UiCompositor`'s `vs_tilted`.
    fn project_movie_bounds_to_stage(&self, bounds: ClipBounds) -> [f32; 4] {
        project_status_menu_bounds(self.visual_layout.tilt, bounds)
    }

    fn refresh_visual_layout(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &InventoryOverlayView,
    ) -> Result<(), MovieError> {
        let selected_eq = (view.focus == InventoryPanelFocus::Equipped
            || is_equipped_origin_transfer(view))
        .then_some(view.equipped_cursor);
        for idx in 0..8 {
            let cell = format!("inventory.equippedPanel.cell{}", idx + 1);
            let clip = format!("{cell}.hitTestClip");
            let locked = idx < 4 && idx >= self.slots_unlocked;
            let card = if locked {
                None
            } else if idx < 4 {
                view.equipped_weapons[idx].as_ref()
            } else {
                view.equipped_gear[idx - 4].as_ref()
            };
            let favorite_rect = if card.is_some() {
                self.read_bounds_root(player, &format!("{cell}.favorite"))?
                    .map(|fb| self.project_movie_bounds_to_stage(fb))
            } else {
                None
            };
            let trash_rect = if card.is_some() {
                self.read_bounds_root(player, &format!("{cell}.trash"))?
                    .map(|tb| self.project_movie_bounds_to_stage(tb))
            } else {
                None
            };
            self.visual_layout.equipped_cells[idx] =
                self.read_bounds_root(player, &clip)?.map(|b| {
                    let screen_rect = self.project_movie_bounds_to_stage(b);
                    match card {
                        Some(c) => CellVisualSlot {
                            screen_rect,
                            item_id: Some(c.id),
                            is_weapon: c.is_weapon,
                            weapon_family: c.weapon_family,
                            gear_slot: c.gear_slot,
                            rarity_color: c.rarity_color,
                            selected: selected_eq == Some(idx),
                            empty: false,
                            locked: false,
                            favorite_rect,
                            trash_rect,
                        },
                        None => CellVisualSlot {
                            screen_rect,
                            item_id: None,
                            is_weapon: idx < 4,
                            weapon_family: None,
                            gear_slot: (idx >= 4).then(|| GearSlotKind::from_index(idx - 4)).flatten(),
                            rarity_color: [0.0; 3],
                            selected: !locked && selected_eq == Some(idx),
                            empty: true,
                            locked,
                            favorite_rect: None,
                            trash_rect: None,
                        },
                    }
                });
        }

        if self.active_backpack_cell_paths.len() == self.visual_layout.backpack_cells.len() {
            let paths = self.active_backpack_cell_paths.clone();
            for (idx, cell_path) in paths.iter().enumerate() {
                if let Some(b) = self.read_bounds_root(player, &format!("{cell_path}.hitTestClip"))? {
                    self.visual_layout.backpack_cells[idx].screen_rect =
                        self.project_movie_bounds_to_stage(b);
                }
                self.visual_layout.backpack_cells[idx].favorite_rect = self
                    .read_bounds_root(player, &format!("{cell_path}.favorite"))?
                    .map(|fb| self.project_movie_bounds_to_stage(fb));
                self.visual_layout.backpack_cells[idx].trash_rect = self
                    .read_bounds_root(player, &format!("{cell_path}.trash"))?
                    .map(|tb| self.project_movie_bounds_to_stage(tb));
            }
        }
        if let Some(panel_root) = self.read_bounds_root(player, "inventory.storagePanel.bkgd")? {
            let pose = Self::panel_pose(view);
            let scale_y = pose.scale_y * COMPOSITION_SCALE;
            let clip_top = panel_root.y_min + self.last_backpack_list_top * scale_y;
            let clip_bottom = clip_top + self.last_backpack_clip_span * scale_y;
            let clip_bounds = ClipBounds {
                x_min: panel_root.x_min,
                y_min: clip_top,
                x_max: panel_root.x_max,
                y_max: clip_bottom.min(panel_root.y_max),
            };
            self.visual_layout.backpack_clip_rect =
                Some(self.project_movie_bounds_to_stage(clip_bounds));
        }

        // Export interactive chrome hitboxes (`scroll_up`, `scroll_down`, `sort`, `close`, `nav1..5`).
        self.visual_layout.scroll_up_rect = if self.more_up_visible {
            self.read_bounds_root(player, "inventory.storagePanel.moreUp")?
                .map(|b| self.project_movie_bounds_to_stage(b))
        } else {
            None
        };
        self.visual_layout.scroll_down_rect = if self.more_down_visible {
            self.read_bounds_root(player, "inventory.storagePanel.moreDown")?
                .map(|b| self.project_movie_bounds_to_stage(b))
        } else {
            None
        };
        self.visual_layout.sort_button_rect = self
            .read_bounds_root(player, "inventory.storagePanel.pcSortButton")?
            .map(|b| self.project_movie_bounds_to_stage(b));
        self.visual_layout.close_button_rect = self
            .read_bounds_root(player, "header.pcCloseButton")?
            .map(|b| self.project_movie_bounds_to_stage(b));
        for idx in 0..5 {
            self.visual_layout.nav_tab_rects[idx] = self
                .read_bounds_root(player, &format!("header.nav{}", idx + 1))?
                .map(|b| self.project_movie_bounds_to_stage(b));
        }
        self.visual_layout.is_compare_or_inspect = is_compare_mode(view) || self.inspect_mode;

        self.visual_layout.card_occluders.clear();
        if self.inspect_mode {
            return Ok(());
        }
        if view.selected_card.is_some()
            && let Some(b) = self.read_bounds_root(player, "inventory.mainCard.bkgd")?
        {
            self.visual_layout
                .card_occluders
                .push(project_card_occluder_to_stage(self.visual_layout.tilt, b));
        }
        if is_compare_mode(view)
            && view.compare_card.is_some()
            && let Some(b) = self.read_bounds_root(player, "inventory.compareCard.bkgd")?
        {
            self.visual_layout
                .card_occluders
                .push(project_card_occluder_to_stage(self.visual_layout.tilt, b));
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- AVM1 wrappers

    fn read_bounds_root(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        self.read_bounds_in(player, clip_path, "_root")
    }

    fn read_bounds_in(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        target_space: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        let b = player.get_bounds_in(self.movie, clip_path, target_space)?;
        self.avm_calls_total += 1;
        Ok(b)
    }

    fn clip_ready(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
        let total = self.get_number(player, &format!("{path}._totalframes"))?;
        Ok(total.is_finite() && total > 0.0)
    }

    fn goto_and_stop_label(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip: Option<&str>,
        label: &str,
    ) -> Result<(), MovieError> {
        let method = match clip {
            Some(c) => format!("{c}.gotoAndStop"),
            None => "gotoAndStop".to_string(),
        };
        self.invoke_raw(player, &method, &[AsValue::String(label.to_string())])
    }

    fn invoke_raw(
        &mut self,
        player: &mut RuffleMoviePlayer,
        method: &str,
        args: &[AsValue],
    ) -> Result<(), MovieError> {
        let _ = player.invoke(self.movie, method, args)?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_string(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: &str,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::String(value.to_string()))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_bool(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: bool,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Bool(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: f64,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Number(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn get_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<f64, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::Number(n) => n,
            _ => f64::NAN,
        })
    }

    fn get_bool_opt(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<Option<bool>, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::Bool(b) => Some(b),
            _ => None,
        })
    }
}

/// Alias for [`Bl2InventoryDriver`] reflecting multi-tab `UI_StatusMenu.StatusMenu` ownership.
pub type StatusMenuMovieDriver = Bl2InventoryDriver;

/// Alias for [`Bl2InventoryDriver`] matching callers referencing `Bl2InventoryMovieDriver`.
pub type Bl2InventoryMovieDriver = Bl2InventoryDriver;

fn build_backpack_entries<'a>(view: &'a InventoryOverlayView) -> Vec<BackpackEntry<'a>> {
    let mut entries: Vec<BackpackEntry<'a>> = Vec::with_capacity(
        view.backpack_rows.len()
            + view.backpack_capacity.saturating_sub(view.backpack_rows.len())
            + 6,
    );
    let mut last_header: Option<&'a str> = None;
    for (row_index, item) in view.backpack_rows.iter().enumerate() {
        if let Some(hdr) = item.category_header.as_deref()
            && !hdr.is_empty()
            && last_header != Some(hdr)
        {
            entries.push(BackpackEntry::Header(hdr));
            last_header = Some(hdr);
        }
        entries.push(BackpackEntry::Item { row_index, item });
    }
    let empties = if view.backpack_capacity > 0 {
        view.backpack_capacity.saturating_sub(view.backpack_rows.len())
    } else {
        (VISIBLE_ROWS as usize + 1).saturating_sub(view.backpack_rows.len())
    };
    for empty_index in 0..empties {
        entries.push(BackpackEntry::Empty { empty_index });
    }
    entries
}

fn entry_height(entry: &BackpackEntry<'_>, row_pitch: f64) -> f64 {
    match entry {
        BackpackEntry::Header(_) => HEADER_PITCH,
        BackpackEntry::Item { .. } | BackpackEntry::Empty { .. } => row_pitch,
    }
}

fn max_first_entry(entries: &[BackpackEntry<'_>], view_height: f64, row_pitch: f64) -> usize {
    let mut idx = entries.len();
    let mut height = 0.0;
    while idx > 0 {
        let h = entry_height(&entries[idx - 1], row_pitch);
        if height + h > view_height {
            break;
        }
        height += h;
        idx -= 1;
    }
    idx
}

#[allow(clippy::too_many_arguments)]
fn compute_first_entry(
    entries: &[BackpackEntry<'_>],
    backpack_scroll: usize,
    backpack_cursor: usize,
    cursor_in_backpack: bool,
    selected_empty: Option<usize>,
    view_height: f64,
    row_pitch: f64,
    max_start: usize,
) -> usize {
    let mut start = entries
        .iter()
        .position(|e| matches!(e, BackpackEntry::Item { row_index, .. } if *row_index == backpack_scroll))
        .unwrap_or(0);
    if start > 0 && matches!(entries[start - 1], BackpackEntry::Header(_)) {
        start -= 1;
    }
    start = start.min(max_start);
    if !cursor_in_backpack {
        return start;
    }
    let sel_idx = if let Some(ei) = selected_empty {
        entries
            .iter()
            .position(|e| matches!(e, BackpackEntry::Empty { empty_index } if *empty_index == ei))
    } else {
        entries
            .iter()
            .position(|e| matches!(e, BackpackEntry::Item { row_index, .. } if *row_index == backpack_cursor))
    };
    let Some(sel_idx) = sel_idx else {
        return start;
    };
    let top = if sel_idx > 0 && matches!(entries[sel_idx - 1], BackpackEntry::Header(_)) {
        sel_idx - 1
    } else {
        sel_idx
    };
    if top < start {
        return top.min(max_start);
    }
    let orig_start = start;
    let mut height = 0.0;
    for e in entries.get(start..=sel_idx).unwrap_or(&[]) {
        height += entry_height(e, row_pitch);
    }
    while height > view_height && start < sel_idx {
        height -= entry_height(&entries[start], row_pitch);
        start += 1;
    }
    // `tools/hud_overlay/inventory.js:949`: retain one visible row above a newly scrolled empty cell.
    if start > orig_start && selected_empty.is_some() {
        start = start.saturating_sub(1);
    }
    start.min(max_start)
}

fn build_slot_keys(view: &InventoryOverlayView, slots_unlocked: usize) -> [AppliedSlotKey; 8] {
    std::array::from_fn(|idx| {
        let locked = idx < 4 && idx >= slots_unlocked;
        let card = if locked {
            None
        } else if idx < 4 {
            view.equipped_weapons[idx].as_ref()
        } else {
            view.equipped_gear[idx - 4].as_ref()
        };
        let selected = !locked
            && (view.focus == InventoryPanelFocus::Equipped || is_equipped_origin_transfer(view))
            && view.equipped_cursor == idx;
        let refused = compare_refuses_cell(view, idx);
        match card {
            Some(c) => AppliedSlotKey {
                occupied: true,
                locked: false,
                color_hex: linear_rgb_to_hex_u32(c.rarity_color),
                mark_code: item_mark_code(c.mark),
                selected,
                refused,
            },
            None => AppliedSlotKey {
                occupied: false,
                locked,
                color_hex: 0,
                mark_code: 0,
                selected,
                refused,
            },
        }
    })
}

fn build_backpack_key(view: &InventoryOverlayView) -> AppliedBackpackKey {
    let bp_focus = is_backpack_focused(view);
    let compare_mode = is_compare_mode(view);
    let row_pitch = if bp_focus { ROW_PITCH_FOCUS } else { ROW_PITCH };
    let view_height =
        if bp_focus || compare_mode { VISIBLE_ROWS_FOCUS } else { VISIBLE_ROWS } * ROW_PITCH;
    let selected_empty = selected_empty_backpack_index(view);
    let entries = build_backpack_entries(view);
    let max_start = max_first_entry(&entries, view_height, row_pitch);
    let first_entry = compute_first_entry(
        &entries,
        view.backpack_scroll,
        view.backpack_cursor,
        view.focus == InventoryPanelFocus::Backpack,
        selected_empty,
        view_height,
        row_pitch,
        max_start,
    );
    AppliedBackpackKey {
        window: AppliedBackpackWindowKey {
            rows: view
                .backpack_rows
                .iter()
                .map(|r| {
                    (
                        r.id,
                        linear_rgb_to_hex_u32(r.rarity_color),
                        r.category_header.clone(),
                    )
                })
                .collect(),
            focus: view.focus,
            compare_mode,
            backpack_origin_transfer: is_backpack_origin_transfer(view),
            sort_mode: view.sort_mode,
            first_entry,
            backpack_capacity: view.backpack_capacity,
            peek_height_tenths: (list_peek_height(view) * 10.0).round() as i32,
        },
        row_marks: view
            .backpack_rows
            .iter()
            .map(|r| (r.id, item_mark_code(r.mark)))
            .collect(),
        selected_id: view.selected_card.as_ref().map(|c| c.id),
        selected_empty_index: selected_empty,
    }
}

/// Computes the calibrated movie-space `tooltips._y` position that preserves at least
/// [`HINT_CURRENCY_MIN_GAP`] pixels below `inventory.currencyPanel` while keeping the `tooltips.tooltips`
/// text box bottom within [`HINT_MAX_MOVIE_BOTTOM`] (`UNVERIFIED` host layout calibration).
fn compute_tooltips_y(
    ty: f64,
    text_bounds: Option<ClipBounds>,
    currency_bounds: Option<ClipBounds>,
) -> f64 {
    let mut next_ty = ty - HINT_LIFT;
    if let Some(tb) = text_bounds {
        let cur_y_min = tb.y_min - HINT_LIFT;
        let mut cur_y_max = tb.y_max - HINT_LIFT;
        // Keep a clean vertical gap below `currencyPanel` (`$250 / E 8`).
        if let Some(cb) = currency_bounds {
            let min_top = cb.y_max + HINT_CURRENCY_MIN_GAP;
            if cur_y_min < min_top {
                let shift = min_top - cur_y_min;
                next_ty += shift;
                cur_y_max += shift;
            }
        }
        if cur_y_max > HINT_MAX_MOVIE_BOTTOM {
            let clamp_up = cur_y_max - HINT_MAX_MOVIE_BOTTOM;
            next_ty -= clamp_up;
        }
    }
    next_ty
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::InventoryState;
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::weapon::WeaponStats;
    use ow_ui::movie::MovieDescriptor;
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    fn sample_loadout() -> PlayLoadout {
        let mk = |title: &str, maker: &str, fam: WeaponFamily, rarity: &str, dmg: f64, clip: i32| {
            let mut ws = WeaponStats::new(dmg, 0.2, Some(1.0), Some(3000.0));
            ws.clip_size = Some(clip);
            ws.initial_clip = Some(clip);
            ws.reload_time = Some(1.8);
            ws.spread_degrees = 1.4;
            LoadoutSlot::new(title, maker, fam, rarity, 8, ws, GestaltParts::default())
        };
        PlayLoadout::new(vec![
            mk("Resolute Dart", "Vladof", WeaponFamily::Pistol, "Rare", 42.0, 18),
            mk("Plasma Caster", "Maliwan", WeaponFamily::Smg, "Epic", 36.0, 34),
            mk("Coach Gun", "Jakobs", WeaponFamily::Shotgun, "Uncommon", 24.0, 2),
            mk("Rifleman", "Dahl", WeaponFamily::AssaultRifle, "Common", 31.0, 24),
        ])
    }

    fn sample_inventory_view(focus_backpack: bool, compare: bool) -> InventoryOverlayView {
        let lo = sample_loadout();
        let mut extra_ws = WeaponStats::new(58.0, 0.18, Some(1.0), Some(4200.0));
        extra_ws.clip_size = Some(16);
        extra_ws.initial_clip = Some(16);
        extra_ws.reload_time = Some(1.5);
        extra_ws.spread_degrees = 0.8;
        let extra = LoadoutSlot::new(
            "Dastardly Iron",
            "Jakobs",
            WeaponFamily::Pistol,
            "Epic",
            8,
            extra_ws,
            GestaltParts::default(),
        );
        let mut shot_ws = WeaponStats::new(28.0, 0.45, Some(1.0), Some(3000.0));
        shot_ws.clip_size = Some(4);
        shot_ws.initial_clip = Some(4);
        shot_ws.reload_time = Some(2.2);
        shot_ws.spread_degrees = 4.2;
        shot_ws.projectiles = Some(7.0);
        let extra_shot = LoadoutSlot::new(
            "Barbed Striker",
            "Jakobs",
            WeaponFamily::Shotgun,
            "Legendary",
            8,
            shot_ws,
            GestaltParts::default(),
        );
        let mut inv = InventoryState::with_starter_items(8, vec![extra, extra_shot]);
        let _ = inv.open(Some(0));
        if focus_backpack || compare {
            inv.switch_panel();
        }
        if compare {
            inv.toggle_compare();
        }
        inv.build_overlay_view(
            Some(&lo),
            1_420,
            12,
            8,
            &[156, 270, 210, 60, 54, 9],
            &[210, 360, 280, 80, 72, 12],
        )
        .expect("open inventory must build overlay view")
    }

    /// Minimal synthetic 1-frame SWF creating mock `ring`, `scanlines`, `header`, `tooltips`, and
    /// `inventory.*` objects with recording methods so [`Bl2InventoryDriver`] is verified cleanly
    /// without any game SWF bytes (AGENTS.md rule 9).
    fn build_synthetic_mock_status_menu_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct MiniAsm(Vec<u8>);
        impl MiniAsm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent_path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn set_num(&mut self, path: &[&str], field: &str, val: i32) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(field);
                self.push_i32(val);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
                let mut body = MiniAsm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field_name);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = MiniAsm::new();
        for top in ["ring", "scanlines", "header", "tooltips", "inventory"] {
            a.init_child_obj(&[], top);
        }
        a.init_child_obj(&["tooltips"], "tooltips");
        for nav in ["nav1", "nav2", "nav3", "nav4", "nav5"] {
            a.init_child_obj(&["header"], nav);
            a.attach_recorder(&["header", nav], "gotoAndStop", "frame");
        }
        for inv_child in [
            "storagePanel",
            "equippedPanel",
            "ammo",
            "currencyPanel",
            "storageCount",
            "mainCard",
            "compareCard",
            "arrowLeft",
            "arrowRight",
        ] {
            a.init_child_obj(&["inventory"], inv_child);
            a.set_num(&["inventory", inv_child], "_totalframes", 1);
        }
        a.init_child_obj(&["inventory", "storageCount"], "capacity");
        a.attach_recorder(&["inventory"], "ConfigureForPlayer", "playerIndex");
        a.attach_recorder(&["inventory"], "SetPortrait", "portraitPath");
        a.attach_recorder(&["inventory"], "SetComparingTweenInfo", "compareTween");
        a.attach_recorder(&["inventory"], "SetFocusUnfocusedCompareTweenPositions", "panelTween");
        a.attach_recorder(&["inventory"], "TweenPanel", "tweenedPanel");
        a.attach_recorder(&["inventory"], "SetLeftRightArrowVisibility", "arrows");
        a.attach_recorder(&["inventory"], "TweenCards", "tweened");
        a.attach_recorder(&["inventory"], "SetStorageInfoCardTitle", "storageTitle");
        a.attach_recorder(&["inventory"], "SetStorageInfoCardData", "storageData");
        a.attach_recorder(&["inventory", "storagePanel"], "SetBackground", "bg");
        a.attach_recorder(&["inventory", "storagePanel"], "SetSortLabel", "sortLabel");

        a.attach_recorder(&["inventory", "equippedPanel"], "SetCellInfo", "cellInfo");
        a.init_child_obj(&["inventory", "equippedPanel"], "gunzerker1");
        a.init_child_obj(&["inventory", "equippedPanel"], "gunzerker2");
        a.init_child_obj(&["inventory", "equippedPanel"], "equippedLabel");
        a.init_child_obj(&["inventory", "equippedPanel"], "icons");
        for dir in ["Up", "Down", "Left", "Right"] {
            let name = format!("dpad{dir}");
            a.init_child_obj(&["inventory", "equippedPanel", "icons"], &name);
            a.attach_recorder(
                &["inventory", "equippedPanel", "icons", &name],
                "gotoAndStop",
                "frame",
            );
            a.init_child_obj(&["inventory", "equippedPanel", "icons", &name], "equipNumber");
        }
        for i in 1..=8 {
            let cell = format!("cell{i}");
            a.init_child_obj(&["inventory", "equippedPanel"], &cell);
            a.set_num(&["inventory", "equippedPanel", &cell], "_totalframes", 1);
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetSoldOut", "soldOut");
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetEmptyCell", "empty");
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetCellState", "state");
            a.attach_recorder(
                &["inventory", "equippedPanel", &cell],
                "SetTrashFavoriteMark",
                "mark",
            );
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetSelected", "selected");
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "onRollOver", "rolledOver");
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "onRollOut", "rolledOut");
            a.init_child_obj(&["inventory", "equippedPanel", &cell], "emptyLabel");
        }

        a.init_child_obj(&["inventory", "ammo"], "highlight");
        a.attach_recorder(&["inventory", "ammo", "highlight"], "gotoAndStop", "frame");
        for stem in [
            "ammo_repeater",
            "ammo_smg",
            "ammo_ar",
            "ammo_shotgun",
            "ammo_sniper",
            "ammo_rocket",
            "ammo_grenade",
        ] {
            a.init_child_obj(&["inventory", "ammo"], stem);
            let max_name = format!("{stem}_max");
            a.init_child_obj(&["inventory", "ammo"], &max_name);
        }

        a.init_child_obj(&["inventory", "currencyPanel"], "credits");
        a.attach_recorder(&["inventory", "currencyPanel", "credits"], "SetLanguageExt", "lang");
        a.attach_recorder(&["inventory", "currencyPanel", "credits"], "SetValue", "val");
        a.init_child_obj(&["inventory", "currencyPanel"], "eridiumCounter");
        a.init_child_obj(&["inventory", "currencyPanel", "eridiumCounter"], "digits");
        a.init_child_obj(
            &["inventory", "currencyPanel", "eridiumCounter", "digits"],
            "eridiumText",
        );

        for card in ["mainCard", "compareCard"] {
            a.attach_recorder(&["inventory", card], "SetVisible_", "vis");
            a.attach_recorder(&["inventory", card], "SetBackgroundStyle", "bgStyle");
            a.attach_recorder(&["inventory", card], "SetTitle", "titleMaker");
            a.attach_recorder(&["inventory", card], "SetRequiredTitleLines", "titleLines");
            a.attach_recorder(&["inventory", card], "TurnOffAllTopStats", "cleared");
            a.attach_recorder(&["inventory", card], "SetTopStat", "lastStat");
            a.attach_recorder(&["inventory", card], "SetFunStats", "funStats");
            a.attach_recorder(&["inventory", card], "SetLevelRequirement", "lvlReq");
            a.attach_recorder(&["inventory", card], "SetValue", "val");
            a.attach_recorder(&["inventory", card], "SetEridiumValue", "eridVal");
            a.attach_recorder(&["inventory", card], "SetHeight", "sized");
            a.attach_recorder(&["inventory", card], "SetDirectHeight", "directH");
            a.init_child_obj(&["inventory", card], "titleLine");
            a.set_num(&["inventory", card, "titleLine"], "bottomScroll", 1);
            a.init_child_obj(&["inventory", card], "funstats");
            a.init_child_obj(&["inventory", card], "manufacturer");
            a.init_child_obj(&["inventory", card], "typeIcon");
            a.init_child_obj(&["inventory", card], "elementalIcon");
            a.init_child_obj(&["inventory", card], "valueClip");
            a.init_child_obj(&["inventory", card], "eridiumCounter");
            for s in 1..=7 {
                let sname = format!("stat{s}");
                a.init_child_obj(&["inventory", card], &sname);
                a.init_child_obj(&["inventory", card, &sname], "labelField");
                a.init_child_obj(&["inventory", card, &sname], "mainField");
                a.init_child_obj(&["inventory", card, &sname], "auxField");
                a.init_child_obj(&["inventory", card, &sname], "arrow");
            }
        }
        a.op(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(30.0),
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic StatusMenu SWF must serialize");
        out
    }

    #[test]
    fn pure_status_menu_helpers_and_menu3d_tilt_match_contract() {
        assert_eq!(ammo_clip_and_frame("pistol"), Some(("ammo_repeater", "pistol")));
        assert_eq!(ammo_clip_and_frame("launcher"), Some(("ammo_rocket", "rocket")));
        assert_eq!(ammo_clip_and_frame("grenade"), Some(("ammo_grenade", "grenade")));
        assert_eq!(ammo_clip_and_frame("unknown"), None);

        assert_eq!(item_mark_code(ItemMark::None), 0);
        assert_eq!(item_mark_code(ItemMark::Junk), 1);
        assert_eq!(item_mark_code(ItemMark::Favorite), 2);

        assert_eq!(compare_arrow_label(CompareArrow::Better), "up");
        assert_eq!(compare_arrow_label(CompareArrow::Worse), "down");
        assert_eq!(compare_arrow_label(CompareArrow::Equal), "blank");
        assert_eq!(compare_arrow_label(CompareArrow::None), "blank");

        assert_eq!(escape_flash_html("A & <B> \"C\""), "A &amp; &lt;B&gt; &quot;C&quot;");
        assert_eq!(linear_rgb_to_hex_u32([1.0, 0.0, 0.0]), 0xFF0000);
        assert_eq!(linear_rgb_to_hex_u32([0.0, 0.0, 0.0]), 0x000000);

        // Verify Menu3dTilt to_screen <-> to_movie exact roundtrip & menu3d.js height ratio (0.962).
        let tilt = Menu3dTilt::from_movie_pose(11.0, 640.0, 360.0);
        assert!(tilt.is_active());
        let (sx, sy) = tilt.to_screen(820.0, 140.0);
        let (mx, my) = tilt.to_movie(sx, sy);
        assert!((mx - 820.0).abs() < 1.0e-6 && (my - 140.0).abs() < 1.0e-6);

        let left_top = tilt.to_screen(520.0, 80.0);
        let left_bot = tilt.to_screen(520.0, 640.0);
        let right_top = tilt.to_screen(772.0, 80.0);
        let right_bot = tilt.to_screen(772.0, 640.0);
        let ratio = (right_bot.1 - right_top.1) / (left_bot.1 - left_top.1);
        assert!(
            (ratio - 0.962).abs() < 0.005,
            "expected menu3d.js height ratio ~0.962, got {ratio}"
        );

        let proj = tilt.project_bounds(ClipBounds {
            x_min: 520.0,
            y_min: 80.0,
            x_max: 772.0,
            y_max: 640.0,
        });
        assert!(proj.is_valid() && proj.x_max > proj.x_min && proj.y_max > proj.y_min);
    }

    #[test]
    fn get_bounds_in_resolves_target_coordinate_space_in_avm1() {
        // Synthetic SWF with a child MovieClip positioned at (100, 50) inside a parent MovieClip
        // positioned at (200, 80), drawing a 40x20 square so getBounds(_root) != getBounds(parent).
        let swf_bytes = {
            const OP_END: u8 = 0x00;
            const OP_POP: u8 = 0x17;
            const OP_GET_VAR: u8 = 0x1C;
            const OP_GET_MEMBER: u8 = 0x4E;
            const OP_SET_MEMBER: u8 = 0x4F;
            const OP_CALL_METHOD: u8 = 0x52;
            const OP_PUSH: u8 = 0x96;

            struct A(Vec<u8>);
            impl A {
                fn op(&mut self, c: u8) {
                    self.0.push(c);
                }
                fn str(&mut self, s: &str) {
                    let mut p = Vec::with_capacity(s.len() + 2);
                    p.push(0);
                    p.extend_from_slice(s.as_bytes());
                    p.push(0);
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn i32(&mut self, v: i32) {
                    let mut p = [0u8; 5];
                    p[0] = 7;
                    p[1..5].copy_from_slice(&v.to_le_bytes());
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&5u16.to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn push_path(&mut self, segs: &[&str]) {
                    self.str("_root");
                    self.op(OP_GET_VAR);
                    for s in segs {
                        self.str(s);
                        self.op(OP_GET_MEMBER);
                    }
                }
                fn call(&mut self, path: &[&str], method: &str, args_rev: &[(&str, Option<i32>)]) {
                    for (s, num) in args_rev {
                        if let Some(n) = num {
                            self.i32(*n);
                        } else {
                            self.str(s);
                        }
                    }
                    self.i32(args_rev.len() as i32);
                    self.push_path(path);
                    self.str(method);
                    self.op(OP_CALL_METHOD);
                    self.op(OP_POP);
                }
                fn set_i32(&mut self, path: &[&str], field: &str, v: i32) {
                    self.push_path(path);
                    self.str(field);
                    self.i32(v);
                    self.op(OP_SET_MEMBER);
                }
            }

            let mut a = A(Vec::new());
            a.call(&[], "createEmptyMovieClip", &[("", Some(1)), ("boxParent", None)]);
            a.set_i32(&["boxParent"], "_x", 200);
            a.set_i32(&["boxParent"], "_y", 80);
            a.call(
                &["boxParent"],
                "createEmptyMovieClip",
                &[("", Some(2)), ("boxChild", None)],
            );
            a.set_i32(&["boxParent", "boxChild"], "_x", 100);
            a.set_i32(&["boxParent", "boxChild"], "_y", 50);
            a.call(
                &["boxParent", "boxChild"],
                "beginFill",
                &[("", Some(100)), ("", Some(0xFF0000))],
            );
            a.call(&["boxParent", "boxChild"], "moveTo", &[("", Some(0)), ("", Some(0))]);
            a.call(&["boxParent", "boxChild"], "lineTo", &[("", Some(0)), ("", Some(40))]);
            a.call(&["boxParent", "boxChild"], "lineTo", &[("", Some(20)), ("", Some(40))]);
            a.call(&["boxParent", "boxChild"], "lineTo", &[("", Some(20)), ("", Some(0))]);
            a.call(&["boxParent", "boxChild"], "endFill", &[]);
            a.op(OP_END);

            let header = Header {
                compression: Compression::None,
                version: 9,
                stage_size: Rectangle {
                    x_min: Twips::ZERO,
                    x_max: Twips::from_pixels(1280.0),
                    y_min: Twips::ZERO,
                    y_max: Twips::from_pixels(720.0),
                },
                frame_rate: Fixed8::from_f32(30.0),
                num_frames: 1,
            };
            let tags = vec![
                Tag::FileAttributes(FileAttributes::empty()),
                Tag::DoAction(&a.0),
                Tag::ShowFrame,
            ];
            let mut out = Vec::new();
            swf::write_swf(&header, &tags, &mut out).unwrap();
            out
        };

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("bounds_test.swf", swf_bytes))
            .unwrap();

        let in_root = player
            .get_bounds_in(handle, "boxParent.boxChild", "_root")
            .unwrap()
            .expect("bounds in _root");
        assert!((in_root.x_min - 300.0).abs() < 0.5 && (in_root.x_max - 340.0).abs() < 0.5);
        assert!((in_root.y_min - 130.0).abs() < 0.5 && (in_root.y_max - 150.0).abs() < 0.5);

        let in_parent = player
            .get_bounds_in(handle, "boxParent.boxChild", "boxParent")
            .unwrap()
            .expect("bounds in parent");
        assert!((in_parent.x_min - 100.0).abs() < 0.5 && (in_parent.x_max - 140.0).abs() < 0.5);
        assert!((in_parent.y_min - 50.0).abs() < 0.5 && (in_parent.y_max - 70.0).abs() < 0.5);

        let in_self = player
            .get_bounds_in(handle, "boxParent.boxChild", "boxParent.boxChild")
            .unwrap()
            .expect("bounds in self");
        assert!((in_self.x_min - 0.0).abs() < 0.5 && (in_self.x_max - 40.0).abs() < 0.5);
    }

    #[test]
    fn driver_defaults_to_native_full_panels_and_supports_chrome_override() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/StatusMenu.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let default_driver = Bl2InventoryDriver::new(handle);
        assert_eq!(
            default_driver.presentation(),
            StatusMenuPresentation::NativeFullPanels
        );

        let mut chrome_driver = Bl2InventoryDriver::with_presentation(
            handle,
            StatusMenuPresentation::EchoChromeWithOverlay,
        );
        let view = sample_inventory_view(false, false);

        assert!(chrome_driver.tick(&mut player, &view, 1.0 / 30.0).unwrap());
        assert!(chrome_driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "ring._alpha").unwrap(),
            AsValue::Number(STATUS_MENU_RING_ALPHA)
        );
        assert_eq!(
            player.get_variable(handle, "inventory.equippedPanel._visible").unwrap(),
            AsValue::Bool(false)
        );
        let calls_after_boot = chrome_driver.avm_calls_total();
        chrome_driver.sync_view(&mut player, &view).unwrap();
        assert_eq!(chrome_driver.avm_calls_total(), calls_after_boot);
    }

    #[test]
    fn project_status_menu_bounds_operates_in_native_1280x720_stage_space() {
        let full_stage = ClipBounds {
            x_min: 0.0,
            y_min: 0.0,
            x_max: STATUS_MENU_STAGE_WIDTH,
            y_max: STATUS_MENU_STAGE_HEIGHT,
        };
        let flat = project_status_menu_bounds(Menu3dTilt::identity(), full_stage);
        assert!((flat[0] - 0.0).abs() < 1e-3);
        assert!((flat[1] - 0.0).abs() < 1e-3);
        assert!((flat[2] - STATUS_MENU_STAGE_WIDTH as f32).abs() < 1e-2);
        assert!((flat[3] - STATUS_MENU_STAGE_HEIGHT as f32).abs() < 1e-2);

        // Verify 1:1 square pixels (no 1.194x horizontal stretch distortion!).
        let square = ClipBounds {
            x_min: 590.0,
            y_min: 310.0,
            x_max: 690.0,
            y_max: 410.0,
        };
        let flat_sq = project_status_menu_bounds(Menu3dTilt::identity(), square);
        let w = flat_sq[2] - flat_sq[0];
        let h = flat_sq[3] - flat_sq[1];
        assert!((w - 100.0).abs() < 1e-3 && (h - 100.0).abs() < 1e-3, "expected 100x100, got {w}x{h}");

        let tilt = Menu3dTilt::from_movie_pose(11.0, 640.0, 360.0);
        let raw_card = ClipBounds {
            x_min: 214.0,
            y_min: 86.0,
            x_max: 523.0,
            y_max: 414.0,
        };
        let occ = project_card_occluder_to_stage(tilt, raw_card);
        let unclipped = project_status_menu_bounds(tilt, raw_card);
        assert!(occ[0] > unclipped[0], "card occluder must trim outer left glow");
        assert!(occ[2] < unclipped[2], "card occluder must trim outer right glow");
        assert!(occ[1] < unclipped[1], "card occluder must cover top level banner");
        assert!(occ[3] > unclipped[3], "card occluder must cover bottom price plate");
    }

    #[test]
    fn driver_native_full_panels_pushes_slots_ammo_currency_tooltips_and_compare_cards() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/StatusMenu.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver = Bl2InventoryDriver::new(handle);
        let view = sample_inventory_view(true, true);

        assert!(driver.tick(&mut player, &view, 1.0 / 30.0).unwrap());
        assert!(driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "inventory.portraitPath").unwrap(),
            AsValue::String("/ package/UI_CharacterPortraits/Siren".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "header.nav3.frame").unwrap(),
            AsValue::String("selected".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory.currencyPanel.credits.val").unwrap(),
            AsValue::Number(1420.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "inventory.currencyPanel.eridiumCounter.digits.eridiumText.text")
                .unwrap(),
            AsValue::String("12".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory.ammo.ammo_repeater.text").unwrap(),
            AsValue::String("156".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory.mainCard.vis").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "inventory.mainCard.titleLines").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "inventory.compareCard.vis").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "inventory.compareCard.bgStyle").unwrap(),
            AsValue::String("compare".to_string())
        );
        assert!(driver.is_compare_or_inspect());
        // Weapon compare marks gear slots 5..8 as "bad" and enables bTrashFavoritesEnabled on occupied slots.
        assert_eq!(
            player.get_variable(handle, "inventory.equippedPanel.cell5.state").unwrap(),
            AsValue::String("bad".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory.equippedPanel.cell1.state").unwrap(),
            AsValue::String("normal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "inventory.equippedPanel.cell1.bTrashFavoritesEnabled")
                .unwrap(),
            AsValue::Bool(true)
        );
        // Tooltips strip matches live BL2 (`08_real_status_inventory.png` & `tabs_live.json`).
        // Since `view` has `compare_active == true`, `[Escape]` cancels Compare mode first (`[Escape] Cancel`).
        match player.get_variable(handle, "tooltips.tooltips.htmlText").unwrap() {
            AsValue::String(s) => {
                assert!(s.contains("$WillowBody"), "expected $WillowBody font: {s}");
                assert!(s.contains("[E] Select/Compare"), "expected [E] Select/Compare: {s}");
                assert!(s.contains("[Q] Drop"), "expected [Q] Drop: {s}");
                assert!(s.contains("[PgUp/PgDn] Sort"), "expected [PgUp/PgDn] Sort: {s}");
                assert!(s.contains("[F] Inspect"), "expected [F] Inspect: {s}");
                assert!(s.contains("[Escape] Cancel"), "expected [Escape] Cancel in compare mode: {s}");
            }
            other => panic!("expected tooltips htmlText string, got {other:?}"),
        }

        let calls_after_sync = driver.avm_calls_total();
        driver.sync_view(&mut player, &view).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            calls_after_sync,
            "unchanged NativeFullPanels view must issue 0 AVM1 calls"
        );

        // Verify Equipped-origin transfer swaps mainCard/compareCard styles, keeps equipped slot highlighted,
        // and sets concise Swap/Cancel tooltips.
        let mut eq_transfer = view.clone();
        eq_transfer.focus = InventoryPanelFocus::Backpack;
        eq_transfer.equipped_cursor = 1;
        eq_transfer.pending_swap_label = Some("SELECT WEAPON FOR SLOT 2".to_string());
        driver.sync_view(&mut player, &eq_transfer).unwrap();
        assert_eq!(
            player.get_variable(handle, "inventory.mainCard.bgStyle").unwrap(),
            AsValue::String("compare".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory.compareCard.bgStyle").unwrap(),
            AsValue::String("highlight".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory.equippedPanel.cell2.selected").unwrap(),
            AsValue::Bool(true)
        );
        match player.get_variable(handle, "tooltips.tooltips.htmlText").unwrap() {
            AsValue::String(s) => {
                assert!(s.contains("[E] Swap"), "expected [E] Swap: {s}");
                assert!(s.contains("[Escape] Cancel"), "expected [Escape] Cancel: {s}");
            }
            other => panic!("expected tooltips htmlText string, got {other:?}"),
        }

        // Verify slotsUnlocked padlocks lock slots 3..4 cleanly.
        driver.set_slots_unlocked(2);
        driver.sync_view(&mut player, &eq_transfer).unwrap();
        assert_eq!(
            player.get_variable(handle, "inventory.equippedPanel.cell3.state").unwrap(),
            AsValue::String("locked".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory.equippedPanel.cell4.empty").unwrap(),
            AsValue::Bool(true)
        );

        // Verify hover roll-over helpers and CardPresentationExtras passthrough.
        driver
            .set_hovered_cell(&mut player, Some("inventory.equippedPanel.cell1"))
            .unwrap();
        driver.set_hovered_nav_tab(&mut player, Some(3)).unwrap();
        assert_eq!(
            player.get_variable(handle, "header.nav4.frame").unwrap(),
            AsValue::String("over".to_string())
        );
        driver.set_hovered_nav_tab(&mut player, None).unwrap();
        assert_eq!(
            player.get_variable(handle, "header.nav4.frame").unwrap(),
            AsValue::String("up".to_string())
        );

        let sample_item = view.selected_card.as_ref().unwrap();
        let custom_markup = "<font color=\"#ff4444\">Custom Markup</font>";
        driver
            .populate_item_card(
                &mut player,
                "inventory.mainCard",
                Some(sample_item),
                None,
                "highlight",
                8,
                CardPresentationExtras {
                    element: Some("fire"),
                    fun_stats_markup: Some(custom_markup),
                },
            )
            .unwrap();
        assert_eq!(
            player.get_variable(handle, "inventory.mainCard.funStats").unwrap(),
            AsValue::String(custom_markup.to_string())
        );
    }

    // -------------------------------------------------------------------------------------------- real-install GPU proof

    fn resolve_bl2_cooked_dir() -> Option<std::path::PathBuf> {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        crate::find_install(&root).ok().map(|i| i.cooked)
    }

    fn read_texture_rgba(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
    ) -> Vec<u8> {
        let width = texture.width();
        let height = texture.height();
        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("inventory_movie test readback"),
            size: u64::from(padded_bpr) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("inventory_movie test copy"),
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().expect("staging buffer map failed");

        let mapped = slice.get_mapped_range().expect("staging mapped range");
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        for y in 0..height as usize {
            let src = y * padded_bpr as usize;
            let dst = y * unpadded_bpr as usize;
            rgba[dst..dst + unpadded_bpr as usize]
                .copy_from_slice(&mapped[src..src + unpadded_bpr as usize]);
        }
        drop(mapped);
        staging.unmap();
        rgba
    }

    fn render_inventory_frame(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        ui_layer: &mut crate::play::ui_layer::WindowedUiLayer,
        overlay: &crate::overlay::Overlay,
        w: u32,
        h: u32,
        inv_view: Option<&InventoryOverlayView>,
        settle_steps: u32,
    ) -> Vec<u8> {
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("inventory_movie composite target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let bl2_state = crate::hud_movie::Bl2HudState::from_play_snapshots(None, None);
        let steps = settle_steps.max(1);
        for step in 0..steps {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("inventory_movie frame pass"),
            });
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("inventory_movie backdrop clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.08,
                                g: 0.10,
                                b: 0.14,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            let _ = ui_layer
                .encode_with_bl2_ui(
                    device,
                    &mut encoder,
                    &view,
                    (w, h),
                    1.0 / 30.0,
                    None,
                    Some(&bl2_state),
                    inv_view,
                )
                .expect("encode_with_bl2_ui must succeed");
            if step + 1 == steps
                && let Some(iv) = inv_view
            {
                let native_ready = ui_layer.is_bl2_inventory_ready();
                let rects = crate::overlay::rects_inventory_overlay(w, h, iv, native_ready);
                if !rects.is_empty() {
                    overlay.encode(queue, &mut encoder, &view, (w, h), &rects);
                }
            }
            queue.submit([encoder.finish()]);
        }
        read_texture_rgba(device, queue, &target)
    }

    /// Offscreen real-install GPU proof booting `UI_StatusMenu.StatusMenu` from `OW_BL2_ROOT`
    /// through [`crate::play::ui_layer::WindowedUiLayer`] with the 11-degree ECHO `Menu3dTilt`
    /// compositor at 1280x720 across all 3 views:
    /// 1. Equipped Focus view (slot 1 selected, native `mainCard`, `equippedPanel`, `storagePanel`, `ammo`, `currencyPanel`).
    /// 2. Backpack Focus view (enlarged centered `storagePanel` with sub-headers, gold band, `storageCount`, shrunken `equippedPanel`, `ammo`, native `mainCard`).
    /// 3. Side-by-Side Compare view (yellow `mainCard` + green `compareCard` with arrows, narrowed `equippedPanel` with red `bad` gear slots, `(COMPARE)` `storagePanel`).
    #[test]
    #[ignore]
    fn real_bl2_statusmenu_renders_normal_and_compare_views_on_wgpu() {
        use std::sync::{Arc, Mutex};

        let Some(cooked) = resolve_bl2_cooked_dir() else {
            eprintln!("skipping real_bl2_statusmenu_renders_normal_and_compare_views_on_wgpu: BL2 install not found");
            return;
        };

        let hud_bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
            .expect("convert_hud_bundle must succeed on real install");
        let status_bundle = ow_assets::swf_movie::convert_status_menu_bundle(&cooked)
            .expect("convert_status_menu_bundle must succeed on real install");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("no GPU or fallback adapter available");

        let (device, queue) = crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host real statusmenu proof"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("failed to request wgpu device");

        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let overlay = crate::overlay::Overlay::new(&device, format);

        let mut ui_layer = crate::play::ui_layer::WindowedUiLayer::with_bl2_hud(hud_bundle)
            .with_bl2_inventory(status_bundle);
        ui_layer
            .attach(&device, &queue, format, (w, h))
            .expect("WindowedUiLayer::attach must succeed");

        // 1. Dormancy check: while Inventory is closed, StatusMenu MUST NOT be loaded yet!
        assert!(ui_layer.has_bl2_inventory());
        assert!(!ui_layer.is_bl2_inventory_ready(), "StatusMenu must stay dormant before first open");
        assert_eq!(ui_layer.player().unwrap().movie_count(), 1);
        let _closed_frame = render_inventory_frame(&device, &queue, &mut ui_layer, &overlay, w, h, None, 1);
        assert_eq!(ui_layer.player().unwrap().movie_count(), 1);

        // 2. View 1: Equipped Focus view.
        let mut equipped_view = sample_inventory_view(false, false);
        if let Some(first_w) = equipped_view.equipped_weapons[0].as_mut() {
            first_w.mark = ItemMark::Favorite;
        }
        if let Some(first_bp) = equipped_view.backpack_rows.first_mut() {
            first_bp.mark = ItemMark::Junk;
        }
        let equipped_rgba = render_inventory_frame(
            &device,
            &queue,
            &mut ui_layer,
            &overlay,
            w,
            h,
            Some(&equipped_view),
            4,
        );
        assert!(ui_layer.is_bl2_inventory_ready(), "StatusMenu.swf must boot lazily on first open");
        assert_eq!(ui_layer.player().unwrap().movie_count(), 2);

        let inv_handle = ui_layer.bl2_inventory_driver().unwrap().movie();
        assert_eq!(
            ui_layer.player().unwrap().movie_stage_size(inv_handle),
            Some((1280, 720)),
            "StatusMenu.swf must run on native 1280x720 stage with 1:1 square pixels"
        );

        let layout_eq = ui_layer
            .inventory_visual_layout()
            .expect("visual layout must be populated")
            .clone();
        eprintln!(
            "EQUIPPED tilt={:?}, eq_cells={}, eq0={:?}, eq1={:?}, bp_cells={}, bp0={:?}, occluders={:?}, sort={:?}, close={:?}, tabs={:?}, cmp_or_insp={}",
            layout_eq.tilt,
            layout_eq.equipped_cells.iter().filter(|c| c.is_some()).count(),
            layout_eq.equipped_cells[0].as_ref().map(|c| c.screen_rect),
            layout_eq.equipped_cells[1].as_ref().map(|c| c.screen_rect),
            layout_eq.backpack_cells.len(),
            layout_eq.backpack_cells.first().map(|c| c.screen_rect),
            layout_eq.card_occluders,
            layout_eq.sort_button_rect,
            layout_eq.close_button_rect,
            layout_eq.nav_tab_rects,
            layout_eq.is_compare_or_inspect,
        );
        assert!(!layout_eq.is_compare_or_inspect);
        assert!(layout_eq.sort_button_rect.is_some(), "sort_button_rect must be exported");
        assert!(layout_eq.close_button_rect.is_some(), "close_button_rect must be exported");
        assert!(
            layout_eq.nav_tab_rects.iter().all(|r| r.is_some()),
            "all 5 nav_tab_rects must be exported"
        );
        assert!(
            layout_eq.equipped_cells[0]
                .as_ref()
                .is_some_and(|c| c.favorite_rect.is_some() && c.trash_rect.is_some()),
            "occupied equipped cell must export favorite_rect and trash_rect"
        );
        assert!(
            layout_eq.tilt.is_active(),
            "expected ~11 deg ECHO tilt on real StatusMenu.swf, got {:?}",
            layout_eq.tilt
        );
        assert!(
            layout_eq.equipped_cells.iter().all(|c| c.is_some()),
            "all 8 equipped cells must export projected bounds"
        );
        assert!(
            !layout_eq.backpack_cells.is_empty(),
            "visible backpack cells must export projected bounds"
        );
        assert_eq!(layout_eq.card_occluders.len(), 1);

        // Verify event-driven idle caching on real GPU StatusMenu: once settled, idle frames with
        // dt = 50ms (> 16.67ms) MUST issue 0 Ruffle ticks and 0 AVM1 calls!
        let _ = render_inventory_frame(
            &device,
            &queue,
            &mut ui_layer,
            &overlay,
            w,
            h,
            Some(&equipped_view),
            10,
        );
        assert!(
            !ui_layer.bl2_inventory_driver().unwrap().needs_settle_frames(),
            "Equipped view must settle within 10 frames"
        );
        let settled_steps = ui_layer.player().unwrap().frames_stepped(inv_handle).unwrap();
        let settled_avm = ui_layer.bl2_inventory_driver().unwrap().avm_calls_total();
        let idle_rgba = {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("idle cache check"),
            });
            let idle_target = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("idle target"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let idle_view = idle_target.create_view(&wgpu::TextureViewDescriptor::default());
            let bl2_state = crate::hud_movie::Bl2HudState::from_play_snapshots(None, None);
            for _ in 0..5 {
                let _ = ui_layer
                    .encode_with_bl2_ui(
                        &device,
                        &mut encoder,
                        &idle_view,
                        (w, h),
                        0.05,
                        None,
                        Some(&bl2_state),
                        Some(&equipped_view),
                    )
                    .expect("idle encode must succeed");
            }
            queue.submit([encoder.finish()]);
            read_texture_rgba(&device, &queue, &idle_target)
        };
        assert_eq!(
            ui_layer.player().unwrap().frames_stepped(inv_handle).unwrap(),
            settled_steps,
            "idle settled inventory frames must execute 0 Ruffle ticks"
        );
        assert_eq!(
            ui_layer.bl2_inventory_driver().unwrap().avm_calls_total(),
            settled_avm,
            "idle settled inventory frames must execute 0 AVM1 calls"
        );
        assert!(!idle_rgba.is_empty());

        // 3. View 2: Backpack Focus view (step 10 frames so value odometer settles cleanly).
        let backpack_view = sample_inventory_view(true, false);
        let backpack_rgba = render_inventory_frame(
            &device,
            &queue,
            &mut ui_layer,
            &overlay,
            w,
            h,
            Some(&backpack_view),
            10,
        );
        let layout_bp = ui_layer.inventory_visual_layout().unwrap().clone();
        eprintln!(
            "BACKPACK tilt={:?}, bp_cells={}, clip={:?}, occluders={:?}",
            layout_bp.tilt,
            layout_bp.backpack_cells.len(),
            layout_bp.backpack_clip_rect,
            layout_bp.card_occluders
        );

        // Verify in-place `owRows` selection update: moving cursor within the same visible window
        // must NOT tear down and re-attach row MovieClips (`ow_row_rebuilds_total` unchanged!).
        let rebuilds_before_move = ui_layer.bl2_inventory_driver().unwrap().ow_row_rebuilds_total();
        let mut backpack_moved = backpack_view.clone();
        if backpack_moved.backpack_rows.len() > 1 {
            backpack_moved.backpack_cursor = 1;
            backpack_moved.selected_card = Some(backpack_moved.backpack_rows[1].clone());
            let _ = render_inventory_frame(
                &device,
                &queue,
                &mut ui_layer,
                &overlay,
                w,
                h,
                Some(&backpack_moved),
                2,
            );
            assert_eq!(
                ui_layer.bl2_inventory_driver().unwrap().ow_row_rebuilds_total(),
                rebuilds_before_move,
                "moving cursor within same visible window must update owRows in-place with 0 rebuilds"
            );
        }

        // 4. View 3: Side-by-Side Compare view (step 10 frames so odometer settles cleanly).
        let compare_view = sample_inventory_view(true, true);
        let compare_rgba = render_inventory_frame(
            &device,
            &queue,
            &mut ui_layer,
            &overlay,
            w,
            h,
            Some(&compare_view),
            10,
        );
        let layout_cmp = ui_layer.inventory_visual_layout().unwrap().clone();
        eprintln!(
            "COMPARE tilt={:?}, eq0={:?}, bp_clip={:?}, occluders={:?}, cmp_or_insp={}",
            layout_cmp.tilt,
            layout_cmp.equipped_cells[0].as_ref().map(|c| c.screen_rect),
            layout_cmp.backpack_clip_rect,
            layout_cmp.card_occluders,
            layout_cmp.is_compare_or_inspect,
        );
        assert!(layout_cmp.is_compare_or_inspect);
        assert_eq!(layout_cmp.card_occluders.len(), 2);
        // Verify zero card overlap on Equipped slot 1 and Backpack in Compare mode!
        let eq0 = layout_cmp.equipped_cells[0].as_ref().unwrap().screen_rect;
        let bp_clip = layout_cmp.backpack_clip_rect.unwrap();
        let (left_card, right_card) = if layout_cmp.card_occluders[0][0] < layout_cmp.card_occluders[1][0] {
            (layout_cmp.card_occluders[0], layout_cmp.card_occluders[1])
        } else {
            (layout_cmp.card_occluders[1], layout_cmp.card_occluders[0])
        };
        assert!(
            left_card[2] <= eq0[0] + 2.0,
            "left compare card right edge ({}) must not overlap Equipped slot 1 left ({})",
            left_card[2],
            eq0[0]
        );
        assert!(
            right_card[0] >= eq0[2] - 2.0,
            "right compare card left edge ({}) must not overlap Equipped slot 1 right ({})",
            right_card[0],
            eq0[2]
        );
        assert!(
            right_card[2] <= bp_clip[0] + 18.0,
            "right compare card right edge ({}) must not overlap Backpack panel ({})",
            right_card[2],
            bp_clip[0]
        );

        let diff_eq_bp = equipped_rgba
            .chunks_exact(4)
            .zip(backpack_rgba.chunks_exact(4))
            .filter(|(a, b)| a != b)
            .count();
        let diff_eq_cmp = equipped_rgba
            .chunks_exact(4)
            .zip(compare_rgba.chunks_exact(4))
            .filter(|(a, b)| a != b)
            .count();
        assert!(diff_eq_bp > 20_000, "Backpack focus must differ from Equipped ({diff_eq_bp} px)");
        assert!(diff_eq_cmp > 20_000, "Compare must differ from Equipped ({diff_eq_cmp} px)");

        // 5. Close Inventory again: HUD resumes cleanly without advancing StatusMenu!
        let inv_steps_before_close = ui_layer.player().unwrap().frames_stepped(inv_handle).unwrap();
        let _back_to_hud = render_inventory_frame(&device, &queue, &mut ui_layer, &overlay, w, h, None, 1);
        let inv_steps_after_close = ui_layer.player().unwrap().frames_stepped(inv_handle).unwrap();
        assert_eq!(
            inv_steps_before_close, inv_steps_after_close,
            "closed frames must NEVER advance StatusMenu movie handle"
        );

        // 6. Optional PNG dump outside git for visual inspection.
        if let Ok(dump_dir) = std::env::var("OW_DUMP_INVENTORY_PNG") {
            let dir = std::path::PathBuf::from(dump_dir);
            std::fs::create_dir_all(&dir).expect("create dump dir");
            for (name, data) in [
                ("vp_inv1_equipped.png", &equipped_rgba),
                ("vp_inv1_backpack.png", &backpack_rgba),
                ("vp_inv1_compare.png", &compare_rgba),
            ] {
                let p = dir.join(name);
                std::fs::write(&p, ow_assets::png::encode(w, h, data).unwrap()).unwrap();
                eprintln!("wrote {}", p.display());
            }
        }

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu validation errors: {:?}",
            errors.lock().unwrap()
        );
    }

    #[test]
    fn compare_mode_displays_esc_cancel_and_normal_mode_displays_esc_close() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/StatusMenu.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver = Bl2InventoryDriver::new(handle);

        // Normal (non-compare, non-transfer) mode shows `[Escape] Close` before `[F] Inspect`
        // matching `08_real_status_inventory.png` and `tabs_live.json`.
        let normal_view = sample_inventory_view(false, false);
        assert!(!normal_view.compare_active);
        assert!(normal_view.pending_swap_label.is_none());
        driver.tick(&mut player, &normal_view, 1.0 / 30.0).unwrap();
        match player.get_variable(handle, "tooltips.tooltips.htmlText").unwrap() {
            AsValue::String(s) => {
                let close_pos = s.find("[Escape] Close").expect("expected [Escape] Close in normal view");
                let inspect_pos = s.find("[F] Inspect").expect("expected [F] Inspect in normal view");
                assert!(
                    close_pos < inspect_pos,
                    "expected [Escape] Close before [F] Inspect: {s}"
                );
                assert!(!s.contains("[Escape] Cancel"), "unexpected [Escape] Cancel in normal view: {s}");
                assert!(!s.contains("[Esc]"), "must use [Escape], not [Esc]: {s}");
            }
            other => panic!("expected tooltips htmlText string, got {other:?}"),
        }

        // Compare mode (`compare_active == true`, `compare_card.is_some()`, `pending_swap_label == None`)
        // shows `[Escape] Cancel`.
        let compare_view = sample_inventory_view(true, true);
        assert!(compare_view.compare_active);
        assert!(compare_view.compare_card.is_some());
        assert!(compare_view.pending_swap_label.is_none());
        driver.sync_view(&mut player, &compare_view).unwrap();
        match player.get_variable(handle, "tooltips.tooltips.htmlText").unwrap() {
            AsValue::String(s) => {
                assert!(s.contains("[Escape] Cancel"), "expected [Escape] Cancel in compare mode: {s}");
                assert!(!s.contains("[Escape] Close"), "unexpected [Escape] Close in compare mode: {s}");
            }
            other => panic!("expected tooltips htmlText string, got {other:?}"),
        }

        // Compare flag without a visible compare card (e.g. empty cell) keeps `[Escape] Close` (no phantom cancel).
        let mut empty_compare_view = sample_inventory_view(true, true);
        empty_compare_view.selected_card = None;
        empty_compare_view.compare_card = None;
        driver.sync_view(&mut player, &empty_compare_view).unwrap();
        match player.get_variable(handle, "tooltips.tooltips.htmlText").unwrap() {
            AsValue::String(s) => {
                assert!(s.contains("[Escape] Close"), "expected [Escape] Close when compare_card is None: {s}");
                assert!(!s.contains("[Escape] Cancel"), "unexpected phantom [Escape] Cancel when compare_card is None: {s}");
            }
            other => panic!("expected tooltips htmlText string, got {other:?}"),
        }
    }

    #[test]
    fn tooltips_y_clears_currency_panel_without_clipping_720p_under_echo_tilt() {
        // Representative measured bounds: currencyPanel ends around y = 650 (digits at y = 644),
        // tooltips.tooltips single-line TextField has generous ~50 px internal box height (644..694).
        let currency_bounds = ClipBounds {
            x_min: 180.0,
            x_max: 420.0,
            y_min: 616.0,
            y_max: 650.0,
        };
        let text_bounds = ClipBounds {
            x_min: 120.0,
            x_max: 1160.0,
            y_min: 644.0,
            y_max: 694.0,
        };
        let initial_ty = 644.0;
        let next_ty = compute_tooltips_y(initial_ty, Some(text_bounds), Some(currency_bounds));
        let dy = next_ty - initial_ty;
        let final_y_min = text_bounds.y_min + dy;
        let final_y_max = text_bounds.y_max + dy;

        assert!(
            final_y_min >= currency_bounds.y_max + HINT_CURRENCY_MIN_GAP - 1e-6,
            "tooltip top ({final_y_min}) must sit at least {HINT_CURRENCY_MIN_GAP} px below currencyPanel ({})",
            currency_bounds.y_max
        );
        assert!(
            final_y_max <= HINT_MAX_MOVIE_BOTTOM + 1e-6,
            "tooltip box bottom ({final_y_max}) must stay within HINT_MAX_MOVIE_BOTTOM ({HINT_MAX_MOVIE_BOTTOM})"
        );
        // Single-line glyph band (~22 px tall at 15 pt) stays well inside 720p under the 11-deg ECHO tilt.
        let tilt = Menu3dTilt::from_movie_pose(11.0, 520.0, 360.0);
        let glyph_bottom_movie = (final_y_min + 22.0) as f32;
        for sample_x in [180.0f32, 520.0, 960.0] {
            let [_, clip_y, w] = tilt.project_stage_to_clip(sample_x, glyph_bottom_movie);
            let sy = (1.0 - clip_y / w) * 0.5 * 720.0;
            assert!(
                sy < 710.0,
                "tilted tooltip glyph bottom at x={sample_x} ({sy}) must stay cleanly inside 720p"
            );
        }
    }

    #[test]
    fn status_menu_tabs_cycle_and_hit_test_cover_all_five_tabs() {
        // Verify exact BL2 5-tab top-bar order (header.nav1..nav5).
        assert_eq!(
            StatusMenuTab::ALL,
            [
                StatusMenuTab::MissionLog,
                StatusMenuTab::Map,
                StatusMenuTab::Inventory,
                StatusMenuTab::Skills,
                StatusMenuTab::BadassRank,
            ]
        );
        for (idx, tab) in StatusMenuTab::ALL.iter().enumerate() {
            assert_eq!(tab.index(), idx);
            assert_eq!(StatusMenuTab::from_index(idx), Some(*tab));
            assert_eq!(tab.nav_clip_name(), format!("nav{}", idx + 1));
        }
        assert_eq!(StatusMenuTab::from_index(5), None);

        // Positive & negative wrap-around cycling.
        let mut t = StatusMenuTab::Inventory;
        t = t.cycle(1);
        assert_eq!(t, StatusMenuTab::Skills);
        t = t.cycle(1);
        assert_eq!(t, StatusMenuTab::BadassRank);
        t = t.cycle(1);
        assert_eq!(t, StatusMenuTab::MissionLog);
        t = t.cycle(-1);
        assert_eq!(t, StatusMenuTab::BadassRank);
        assert_eq!(StatusMenuTab::MissionLog.cycle(-6), StatusMenuTab::BadassRank);
        assert_eq!(StatusMenuTab::Map.cycle(10), StatusMenuTab::Map);

        // Fallback top-bar hit-testing covers all 5 tabs cleanly and misses outside / NaN.
        for tab in StatusMenuTab::ALL {
            let r = status_tabs::default_nav_tab_rect(tab);
            let cx = (r[0] + r[2]) * 0.5;
            let cy = (r[1] + r[3]) * 0.5;
            assert_eq!(
                status_tabs::hit_test_default_tab_bar(cx, cy),
                Some(tab),
                "center of default rect for {tab:?} must hit-test back to {tab:?}"
            );
        }
        assert_eq!(status_tabs::hit_test_default_tab_bar(10.0, 10.0), None);
        assert_eq!(status_tabs::hit_test_default_tab_bar(f32::NAN, 40.0), None);
    }

    #[test]
    fn maya_skill_tree_enforces_phaselock_tier_unlocks_max_rank_respec_and_revisions() {
        // Level 1..4: 0 earned points; Level 5: 1 earned point (TRAINING_LEVEL = 5).
        let lv4 = MayaSkillTreeState::new_maya_fallback(4);
        assert_eq!(lv4.available_points(), 0);
        assert!(!lv4.action_skill_unlocked());
        assert!(!lv4.is_tier_unlocked(0, 0));

        let mut tree = MayaSkillTreeState::new_maya_fallback(12);
        assert_eq!(tree.available_points(), 8); // Lv 12 -> 12 - 4 = 8 points
        assert_eq!(tree.branches()[0].name, "Motion");
        assert_eq!(tree.branches()[1].name, "Harmony");
        assert_eq!(tree.branches()[2].name, "Cataclysm");
        assert_eq!(tree.action_skill().name, "Phaselock");

        let mut prev_rev = tree.revision();

        // Attempting to spend on a tree node before unlocking Phaselock is refused with no revision bump.
        assert!(tree.select_node(0, 0));
        assert_ne!(tree.revision(), prev_rev);
        prev_rev = tree.revision();
        assert_eq!(tree.allocate_selected(), Err(SkillSpendError::ActionSkillLocked));
        assert_eq!(tree.revision(), prev_rev);

        // Unlock Phaselock (1st point): opens Tier 0 ONLY across all 3 trees, Tier 1 stays locked.
        assert!(tree.select_action_skill());
        assert_ne!(tree.revision(), prev_rev);
        prev_rev = tree.revision();
        assert_eq!(tree.allocate_selected(), Ok(1));
        assert_ne!(tree.revision(), prev_rev);
        prev_rev = tree.revision();
        assert!(tree.action_skill_unlocked());
        assert_eq!(tree.available_points(), 7);
        assert_eq!(tree.total_points_spent(), 1);
        for b in 0..3 {
            assert!(tree.is_tier_unlocked(b, 0), "tier 0 must be unlocked at 0 pts in branch {b}");
            assert!(!tree.is_tier_unlocked(b, 1), "tier 1 must stay locked at 0 pts in branch {b}");
        }
        // Duplicate Phaselock spend is refused (max rank = 1).
        assert_eq!(
            tree.allocate_selected(),
            Err(SkillSpendError::AlreadyMaxRank { max_rank: 1 })
        );
        assert_eq!(tree.revision(), prev_rev);

        // Tier 1 node in Motion (index 2) is locked before 5 points are invested in Motion.
        assert_eq!(tree.branches()[0].nodes[2].tier, 1);
        assert!(tree.select_node(0, 2));
        prev_rev = tree.revision();
        assert_eq!(
            tree.allocate_selected(),
            Err(SkillSpendError::TierLocked {
                required_points: 5,
                current_points: 0,
            })
        );
        assert_eq!(tree.revision(), prev_rev);

        // Spend 5 points on Tier 0 Motion node 0 -> hits max rank (5/5) AND unlocks Tier 1!
        assert!(tree.select_node(0, 0));
        for expected_rank in 1..=5u8 {
            let r_before = tree.revision();
            assert_eq!(tree.allocate_selected(), Ok(expected_rank));
            assert_eq!(tree.revision(), r_before.wrapping_add(1));
        }
        assert_eq!(tree.points_in_tree(0), 5);
        assert_eq!(tree.available_points(), 2);
        assert!(tree.is_tier_unlocked(0, 1), "5 pts in Motion must unlock tier 1");
        assert!(!tree.is_tier_unlocked(0, 2), "tier 2 requires 10 pts in Motion");
        assert!(!tree.is_tier_unlocked(1, 1), "Harmony tier 1 must remain locked at 0 pts");

        // 6th spend on maxed 5/5 node is refused with AlreadyMaxRank.
        let r_max = tree.revision();
        assert_eq!(
            tree.allocate_selected(),
            Err(SkillSpendError::AlreadyMaxRank { max_rank: 5 })
        );
        assert_eq!(tree.revision(), r_max);

        // Spend 1 point in newly unlocked Tier 1 node (index 2).
        assert!(tree.select_node(0, 2));
        assert_eq!(tree.allocate_selected(), Ok(1));
        assert_eq!(tree.points_in_tree(0), 6);
        assert_eq!(tree.available_points(), 1);
        assert_eq!(tree.total_points_spent(), 7);

        // Respec (`refund_all`) refunds all 7 spent points, resets all ranks & tier locks, and bumps revision.
        let r_before_respec = tree.revision();
        let refunded = tree.refund_all();
        assert_eq!(refunded, 7);
        assert_ne!(tree.revision(), r_before_respec);
        assert_eq!(tree.available_points(), 8);
        assert_eq!(tree.total_points_spent(), 0);
        assert_eq!(tree.points_in_tree(0), 0);
        assert!(!tree.action_skill_unlocked());
        assert!(!tree.is_tier_unlocked(0, 0));
        assert!(!tree.is_tier_unlocked(0, 1));

        // Second respec is a 0-refund no-op that does not bump revision.
        let r_after_respec = tree.revision();
        assert_eq!(tree.refund_all(), 0);
        assert_eq!(tree.revision(), r_after_respec);
    }

    #[test]
    fn driver_switches_all_five_tabs_drives_skills_and_diff_skips_idle_frames() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/StatusMenu.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver: StatusMenuMovieDriver = Bl2InventoryDriver::new(handle);
        let inv_view = sample_inventory_view(false, false);

        // Boot on default Inventory tab.
        assert!(driver.tick(&mut player, &inv_view, 1.0 / 30.0).unwrap());
        assert_eq!(driver.active_tab(), StatusMenuTab::Inventory);
        assert!(driver.wants_inventory_3d_overlay());
        assert_eq!(
            driver.hit_test_skill_node(620.0, 120.0),
            None,
            "skill node hit-testing must be inactive on Inventory tab"
        );

        let mut tabs = StatusMenuTabState::default();
        tabs.skills = MayaSkillTreeState::with_points(6);
        tabs.set_mission_log(MissionLogTabView {
            active_mission_title: "Synthetic Mission Alpha".to_string(),
            active_mission_summary: "Inspect the plaza.".to_string(),
            active_mission_level: 8,
            objectives: vec![
                MissionObjectiveView {
                    label: "Reach the gate".to_string(),
                    completed: true,
                    optional: false,
                    progress: Some((1, 1)),
                },
                MissionObjectiveView {
                    label: "Check the console".to_string(),
                    completed: false,
                    optional: false,
                    progress: Some((0, 1)),
                },
            ],
            tracked_missions: Vec::new(),
            player_level: 10,
            xp_percent: 45,
            ..Default::default()
        });
        tabs.set_map(MapTabView {
            map_name: "Sanctuary".to_string(),
            player_position: [120.0, -340.0, 64.0],
            compass_heading_deg: 90.0,
            zoom_percent: 160.0,
            landmarks: vec![MapLandmarkView {
                label: "Plaza".to_string(),
                kind: "fasttravel".to_string(),
                position: [0.0, 0.0, 0.0],
            }],
        });
        tabs.set_badass_rank(BadassRankTabView {
            badass_rank: 420,
            badass_tokens: 3,
            bonus_stats_enabled: true,
            stat_bonuses: vec![BadassStatBonusView {
                stat_name: "Maximum Health".to_string(),
                bonus_percent_tenths: 25,
            }],
            challenges_completed: 7,
            challenges_total: 40,
            ..Default::default()
        });

        // 1. Switch to Skills tab: hides Inventory panels, highlights header.nav4, pushes ow_status_tab.skills.
        tabs.set_active_tab(StatusMenuTab::Skills);
        assert!(driver.sync_tab_view(&mut player, &tabs).unwrap());
        assert_eq!(driver.active_tab(), StatusMenuTab::Skills);
        assert!(!driver.wants_inventory_3d_overlay());
        assert_eq!(
            player.get_variable(handle, "header.nav4.frame").unwrap(),
            AsValue::String("selected".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "header.nav3.frame").unwrap(),
            AsValue::String("up".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "activeTab").unwrap(),
            AsValue::String("skills".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.skills.available_points").unwrap(),
            AsValue::Number(6.0)
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.skills.action_skill_unlocked").unwrap(),
            AsValue::Bool(false)
        );

        // Identical Skills frame issues 0 AVM1 calls!
        let calls_after_skills = driver.avm_calls_total();
        assert!(!driver.sync_tab_view(&mut player, &tabs).unwrap());
        assert_eq!(
            driver.avm_calls_total(),
            calls_after_skills,
            "unchanged Skills tab must issue 0 AVM1 calls"
        );

        // Hit-test Phaselock and Motion Tier-0 node on Skills tab.
        let action_r = status_tabs::action_skill_movie_rect();
        assert_eq!(
            driver.hit_test_skill_node((action_r[0] + action_r[2]) * 0.5, (action_r[1] + action_r[3]) * 0.5),
            Some((ACTION_SKILL_TREE_INDEX, 0))
        );
        let node0_r = status_tabs::skill_node_movie_rect(0, 0, 0);
        assert_eq!(
            driver.hit_test_skill_node((node0_r[0] + node0_r[2]) * 0.5, (node0_r[1] + node0_r[3]) * 0.5),
            Some((0, 0))
        );

        // Spend Phaselock + 1 point in Motion -> sync updates movie variables cleanly.
        assert_eq!(tabs.skills.allocate_action_skill(), Ok(1));
        assert_eq!(tabs.skills.allocate_node(0, 0), Ok(1));
        assert!(driver.sync_tab_view(&mut player, &tabs).unwrap());
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.skills.action_skill_unlocked").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.skills.branch0_points").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.skills.available_points").unwrap(),
            AsValue::Number(4.0)
        );

        // 2. Mission Log tab.
        tabs.set_active_tab(StatusMenuTab::MissionLog);
        assert!(driver.sync_tab_view(&mut player, &tabs).unwrap());
        assert_eq!(
            player.get_variable(handle, "header.nav1.frame").unwrap(),
            AsValue::String("selected".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.mission_log.title").unwrap(),
            AsValue::String("Synthetic Mission Alpha".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.mission_log.completed_objectives").unwrap(),
            AsValue::Number(1.0)
        );

        // 3. Map tab.
        tabs.set_active_tab(StatusMenuTab::Map);
        assert!(driver.sync_tab_view(&mut player, &tabs).unwrap());
        assert_eq!(
            player.get_variable(handle, "header.nav2.frame").unwrap(),
            AsValue::String("selected".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.map.map_name").unwrap(),
            AsValue::String("Sanctuary".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.map.compass_cardinal").unwrap(),
            AsValue::String("E".to_string())
        );

        // 4. Badass Rank tab.
        tabs.set_active_tab(StatusMenuTab::BadassRank);
        assert!(driver.sync_tab_view(&mut player, &tabs).unwrap());
        assert_eq!(
            player.get_variable(handle, "header.nav5.frame").unwrap(),
            AsValue::String("selected".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.badass_rank.rank").unwrap(),
            AsValue::Number(420.0)
        );
        assert_eq!(
            player.get_variable(handle, "ow_status_tab.badass_rank.tokens").unwrap(),
            AsValue::Number(3.0)
        );

        // 5. Return to Inventory tab: restores header.nav3 + inventory._visible cleanly!
        tabs.set_active_tab(StatusMenuTab::Inventory);
        assert!(
            driver
                .sync_after_advance_with_tabs(&mut player, &inv_view, &tabs)
                .unwrap()
        );
        assert_eq!(driver.active_tab(), StatusMenuTab::Inventory);
        assert!(driver.wants_inventory_3d_overlay());
        assert_eq!(
            player.get_variable(handle, "header.nav3.frame").unwrap(),
            AsValue::String("selected".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "owTabPanel._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn status_tabs_edge_cases_extreme_deltas_nan_maps_and_inspect_restore() {
        // Extreme `isize::MAX` / `isize::MIN` deltas never overflow in cycle/cycle_tree/move_cursor.
        let _ = StatusMenuTab::BadassRank.cycle(isize::MAX);
        let _ = StatusMenuTab::MissionLog.cycle(isize::MIN);
        let mut tree = MayaSkillTreeState::with_points(5);
        assert!(tree.cycle_tree(isize::MAX) < status_tabs::MAYA_TREE_COUNT);
        assert!(tree.cycle_tree(isize::MIN) < status_tabs::MAYA_TREE_COUNT);
        assert!(tree.select_node(0, 1));
        assert!(tree.move_cursor(isize::MAX));
        assert!(tree.move_cursor(isize::MIN));
        assert!(tree.is_action_skill_selected());

        // `viewport_to_stage` rejects zero viewport, non-finite inputs, and scaling overflow.
        assert_eq!(status_tabs::viewport_to_stage(10.0, 10.0, (0, 720)), None);
        assert_eq!(status_tabs::viewport_to_stage(10.0, 10.0, (1280, 0)), None);
        assert_eq!(status_tabs::viewport_to_stage(f32::INFINITY, 10.0, (1280, 720)), None);
        assert_eq!(status_tabs::viewport_to_stage(f32::MAX, 10.0, (1, 1)), None);

        // `tier_required_points` saturates safely on huge `tier` or huge `tier_unlock_steps`.
        assert_eq!(tree.tier_required_points(0, usize::MAX), u32::MAX);
        assert_eq!(tree.tier_required_points(99, usize::MAX), u32::MAX);

        // `set_map` sanitizes NaN/Inf so repeated identical NaN payloads do not churn revisions.
        let mut tabs = StatusMenuTabState::default();
        let nan_map = MapTabView {
            map_name: "TestZone".to_string(),
            player_position: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
            compass_heading_deg: f32::NAN,
            zoom_percent: f32::NAN,
            landmarks: vec![MapLandmarkView {
                label: "Pin".to_string(),
                kind: "poi".to_string(),
                position: [f32::NAN, 1.0, 2.0],
            }],
        };
        assert!(tabs.set_map(nan_map.clone()));
        assert_eq!(tabs.map().player_position, [0.0, 0.0, 0.0]);
        assert_eq!(tabs.map().compass_heading_deg, 0.0);
        assert_eq!(tabs.map().zoom_percent, 135.0);
        assert_eq!(tabs.map().landmarks[0].position, [0.0, 1.0, 2.0]);
        let rev_after_first = tabs.revision();
        assert!(!tabs.set_map(nan_map), "repeated NaN map must not churn revision");
        assert_eq!(tabs.revision(), rev_after_first);

        // Switching directly from Inspect mode to Skills tab restores Inspect tooltip offset cleanly.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/StatusMenu.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver = Bl2InventoryDriver::new(handle);
        let inv_view = sample_inventory_view(false, false);
        assert!(driver.tick(&mut player, &inv_view, 1.0 / 30.0).unwrap());
        player.set_variable(handle, "tooltips._x", AsValue::Number(100.0)).unwrap();
        player
            .set_variable(handle, "tooltips.tooltips._x", AsValue::Number(20.0))
            .unwrap();
        player
            .set_variable(handle, "tooltips.tooltips._width", AsValue::Number(500.0))
            .unwrap();
        let home_tx = player.get_variable(handle, "tooltips._x").unwrap();
        assert_eq!(home_tx, AsValue::Number(100.0));

        driver.set_inspect_mode(true);
        let _ = driver.sync_after_advance(&mut player, &inv_view).unwrap();
        assert!(driver.inspect_applied);
        assert_ne!(player.get_variable(handle, "tooltips._x").unwrap(), home_tx);

        tabs.set_active_tab(StatusMenuTab::Skills);
        assert!(driver.sync_tab_view(&mut player, &tabs).unwrap());
        assert!(!driver.inspect_applied);
        assert_eq!(
            player.get_variable(handle, "tooltips._x").unwrap(),
            home_tx,
            "switching directly from Inspect to Skills must restore tooltips._x"
        );
    }

    #[test]
    fn maya_skill_tree_from_ow_skill_tree_handles_empty_and_synthetic_populated_trees() {
        use ow_attr::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, NumForms, WorldParts};
        use ow_core::NotYet;
        use ow_core::rand::{CrtStream, Rand15};
        use ow_object::heap::{ObjectSpace, Origin};
        use ow_object::ids::{ObjRef, PropAddr, PropId};
        use ow_object::layout::{PropKind, PropertyDecl};
        use ow_object::value::Value;
        use ow_skills::tree::{BranchDef, SkillTree, TierDef, TreeDef};

        struct MiniSkillWorld {
            space: ObjectSpace,
            slots: GlobalSlots,
        }
        impl AttrWorld for MiniSkillWorld {
            fn parts(&mut self) -> WorldParts<'_> {
                WorldParts::new(&mut self.space, None)
            }
            fn globals(&mut self) -> Result<ObjRef, AttrError> {
                Err(NotYet::layer_absent("globals", "ow-world", "synthetic skill test").into())
            }
            fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
                Ok(None)
            }
            fn global_slots(&mut self) -> &mut GlobalSlots {
                &mut self.slots
            }
            fn attribute_changed(
                &mut self,
                _owner: ObjRef,
                _prop: PropId,
                _forms: NumForms,
            ) -> Result<(), AttrError> {
                Ok(())
            }
            fn rng(&mut self, _s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
                Err(NotYet::layer_absent("rng", "ow-world", "synthetic skill test").into())
            }
        }

        let mut world = MiniSkillWorld {
            space: ObjectSpace::new(),
            slots: GlobalSlots::default(),
        };

        // 1. Empty TreeDef falls back cleanly to the 3 synthetic branches and level-derived points.
        let empty_tree = {
            let mut cx = EvalCx::new(&mut world);
            SkillTree::initialize(&mut cx, TreeDef::empty(), None).expect("empty SkillTree")
        };
        let from_empty = MayaSkillTreeState::from_ow_skill_tree(&empty_tree, &world.space, 8);
        assert_eq!(from_empty.branches().len(), 3);
        assert_eq!(from_empty.available_points(), 4);
        assert_eq!(from_empty.action_skill().name, "Phaselock");

        // 2. Populated synthetic TreeDef reads SkillName, SkillDescription, BranchName, MaxGrade, SkillType::Kill.
        let obj_class = world
            .space
            .classes
            .define("Core.Object", None, vec![])
            .unwrap();
        let skill_type_enum_names = [
            "SKILL_TYPE_Passive",
            "SKILL_TYPE_Action",
            "SKILL_TYPE_ActionAugment",
            "SKILL_TYPE_Kill",
            "SKILL_TYPE_Proficiency",
        ]
        .iter()
        .map(|n| world.space.names.intern(n))
        .collect();
        let skill_type_enum = world
            .space
            .classes
            .define_enum("WillowGame.SkillDefinition.ESkillType", skill_type_enum_names)
            .unwrap();
        let decl = |sp: &mut ObjectSpace, n: &str, k: PropKind| {
            PropertyDecl::new(sp.names.intern(n), k)
        };
        let skill_decls = vec![
            decl(&mut world.space, "SkillName", PropKind::Str),
            decl(&mut world.space, "SkillDescription", PropKind::Str),
            decl(
                &mut world.space,
                "SkillType",
                PropKind::Byte {
                    enum_: Some(skill_type_enum),
                },
            ),
            decl(&mut world.space, "MaxGrade", PropKind::Int),
            decl(&mut world.space, "DefaultStartingGrade", PropKind::Int),
        ];
        let skill_class = world
            .space
            .classes
            .define("WillowGame.SkillDefinition", Some(obj_class), skill_decls)
            .unwrap();
        let branch_decls = vec![decl(&mut world.space, "BranchName", PropKind::Str)];
        let branch_class = world
            .space
            .classes
            .define(
                "WillowGame.SkillTreeBranchDefinition",
                Some(obj_class),
                branch_decls,
            )
            .unwrap();

        let set_prop = |sp: &mut ObjectSpace, o: ObjRef, name: &str, val: Value| {
            let cls = sp.heap.get(o).unwrap().class;
            let pid = sp.prop(cls, name).unwrap();
            sp.write(o, PropAddr::scalar(pid), val).unwrap();
        };
        let make_skill = |sp: &mut ObjectSpace, name: &str, desc: &str, stype: u8, max_g: i32, start_g: i32| {
            let r = sp.alloc(skill_class, name, None, Origin::Runtime).unwrap();
            set_prop(sp, r, "SkillName", Value::Str(name.into()));
            set_prop(sp, r, "SkillDescription", Value::Str(desc.into()));
            set_prop(sp, r, "SkillType", Value::Byte(stype));
            set_prop(sp, r, "MaxGrade", Value::Int(max_g));
            set_prop(sp, r, "DefaultStartingGrade", Value::Int(start_g));
            r
        };

        let root_branch = world
            .space
            .alloc(branch_class, "RootBranch", None, Origin::Runtime)
            .unwrap();
        let child_branch = world
            .space
            .alloc(branch_class, "SynthBranchObj", None, Origin::Runtime)
            .unwrap();
        set_prop(
            &mut world.space,
            child_branch,
            "BranchName",
            Value::Str("Synthetic Motion".into()),
        );

        // ESkillType indices: 1 = SKILL_TYPE_Action, 3 = SKILL_TYPE_Kill.
        let action_ref = make_skill(&mut world.space, "SynthLock", "Action desc", 1, 1, 1);
        let kill_ref = make_skill(&mut world.space, "SynthKill", "Kill desc", 3, 5, 2);

        let def = TreeDef {
            object: None,
            branches: vec![
                BranchDef {
                    object: root_branch,
                    parent: None,
                    children: vec![1],
                    tiers: vec![TierDef {
                        skills: vec![action_ref],
                        points_to_unlock_next: 1,
                        cumulative: 0,
                        cells: 1,
                    }],
                    unlock_total: 1,
                },
                BranchDef {
                    object: child_branch,
                    parent: Some(0),
                    children: vec![],
                    tiers: vec![TierDef {
                        skills: vec![kill_ref],
                        points_to_unlock_next: 5,
                        cumulative: 0,
                        cells: 1,
                    }],
                    unlock_total: 5,
                },
            ],
        };
        let pop_tree = {
            let mut cx = EvalCx::new(&mut world);
            SkillTree::initialize(&mut cx, def, None).expect("populated SkillTree")
        };
        let state = MayaSkillTreeState::from_ow_skill_tree(&pop_tree, &world.space, 10);
        assert_eq!(state.action_skill().name, "SynthLock");
        assert_eq!(state.action_skill().summary, "Action desc");
        assert_eq!(state.action_skill().rank, 1);
        assert_eq!(state.branches()[0].name, "Synthetic Motion");
        assert_eq!(state.branches()[0].nodes.len(), 1);
        assert_eq!(state.branches()[0].nodes[0].name, "SynthKill");
        assert_eq!(state.branches()[0].nodes[0].summary, "Kill desc");
        assert_eq!(state.branches()[0].nodes[0].rank, 2);
        assert_eq!(state.branches()[0].nodes[0].max_rank, 5);
        assert!(state.branches()[0].nodes[0].is_kill_skill);
        // Level 10 earns 6 points, minus 3 spent (1 action + 2 kill) = 3 available.
        assert_eq!(state.available_points(), 3);
    }

    #[test]
    fn favorite_trash_tagging_and_bulk_sell_trash_query_behave_deterministically() {
        // Star / X toggle state transitions.
        let mut badge = ItemMarkBadge::None;
        badge = badge.toggle_favorite();
        assert_eq!(badge, ItemMarkBadge::FavoriteStar);
        assert_eq!(badge.scaleform_code(), 2);
        assert_eq!(badge.symbol(), "*");
        badge = badge.toggle_trash();
        assert_eq!(badge, ItemMarkBadge::TrashCross);
        assert_eq!(badge.scaleform_code(), 1);
        assert_eq!(badge.symbol(), "X");
        badge = badge.toggle_trash();
        assert_eq!(badge, ItemMarkBadge::None);
        assert_eq!(badge.scaleform_code(), 0);
        assert_eq!(toggle_item_mark(ItemMark::None, true), ItemMark::Favorite);
        assert_eq!(toggle_item_mark(ItemMark::Favorite, true), ItemMark::None);
        assert_eq!(toggle_item_mark(ItemMark::Favorite, false), ItemMark::Junk);

        let base_card = sample_inventory_view(true, false)
            .backpack_rows
            .into_iter()
            .next()
            .expect("sample inventory view must include at least one backpack card");
        let make_card = |id: u64, mark: ItemMark, equipped: bool, value: i32| {
            let mut c = base_card.clone();
            c.id = id;
            c.title = format!("Synth Item {id}");
            c.mark = mark;
            c.equipped = equipped;
            c.monetary_value = value;
            c
        };

        let mut view = sample_inventory_view(true, false);
        view.backpack_rows = vec![
            make_card(101, ItemMark::Junk, false, 240),
            make_card(102, ItemMark::Favorite, false, 900),
            make_card(103, ItemMark::None, false, 150),
            make_card(104, ItemMark::Junk, false, 360),
            // Equipped trash should never be returned in bulk-sell-trash.
            make_card(105, ItemMark::Junk, true, 500),
        ];

        let summary = Bl2InventoryDriver::bulk_sell_trash_summary(&view);
        assert!(summary.has_trash());
        assert_eq!(summary.item_ids, vec![101, 104]);
        assert_eq!(summary.item_count, 2);
        assert_eq!(summary.total_sell_value, 600);
    }

    #[test]
    fn eridium_cash_and_dynamic_sdu_backpack_capacity_readout_scales_12_to_39() {
        assert_eq!(sdu_backpack_capacity_for_tier(0), 12);
        assert_eq!(sdu_backpack_capacity_for_tier(1), 15);
        assert_eq!(sdu_backpack_capacity_for_tier(5), 27);
        assert_eq!(sdu_backpack_capacity_for_tier(9), 39);
        assert_eq!(sdu_backpack_capacity_for_tier(99), 39);
        assert_eq!(sdu_tier_for_backpack_capacity(12), 0);
        assert_eq!(sdu_tier_for_backpack_capacity(21), 3);
        assert_eq!(sdu_tier_for_backpack_capacity(39), 9);

        assert_eq!(format_credits_with_commas(0), "$0");
        assert_eq!(format_credits_with_commas(1250), "$1,250");
        assert_eq!(format_credits_with_commas(12_345_678), "$12,345,678");

        let mut view = sample_inventory_view(false, false);
        view.money = 4_850;
        view.eridium = 24;
        view.backpack_used = 15;
        view.backpack_capacity = sdu_backpack_capacity_for_tier(3); // 21 slots

        let readout = Bl2InventoryDriver::currency_and_sdu_readout(&view);
        assert_eq!(readout.cash, 4_850);
        assert_eq!(readout.eridium, 24);
        assert_eq!(readout.backpack_used, 15);
        assert_eq!(readout.backpack_max_slots, 21);
        assert_eq!(readout.sdu_tier, 3);
        assert!(!readout.backpack_full);
        assert_eq!(readout.cash_display, "$4,850");
        assert_eq!(readout.eridium_display, "E 24");
        assert_eq!(readout.capacity_display, "15/21");

        let html = readout.format_flash_html();
        assert!(html.contains("$4,850"));
        assert!(html.contains("E 24"));
        assert!(html.contains("BACKPACK 15/21"));

        let full_readout = CurrencyAndSduReadout::from_counts(u32::MAX, 5000, 39, 39);
        assert_eq!(full_readout.cash, MAX_DISPLAY_CREDITS);
        assert_eq!(full_readout.eridium, MAX_DISPLAY_ERIDIUM);
        assert!(full_readout.backpack_full);
        assert_eq!(full_readout.sdu_tier, 9);
        assert_eq!(full_readout.capacity_display, "39/39");
    }

    #[test]
    fn side_by_side_compare_deltas_handle_weapon_shield_stats_and_nan_guards() {
        let view = sample_inventory_view(true, true);
        let template_card = view
            .selected_card
            .clone()
            .expect("compare view must include selected_card");
        let template_stat = template_card
            .stats
            .first()
            .cloned()
            .expect("sample weapon card must include at least one stat");

        let make_stat = |key: &str,
                         label: &str,
                         value: f32,
                         pellets: Option<u32>,
                         decimals: u8,
                         higher: Option<bool>| {
            let mut s = template_stat.clone();
            s.key = key.to_string();
            s.label = label.to_string();
            s.display = String::new();
            s.value = value;
            s.pellets = pellets;
            s.decimals = decimals;
            s.higher_is_better = higher;
            s.icon = String::new();
            s.compare = CompareArrow::None;
            s
        };

        let mut selected = template_card.clone();
        selected.id = 201;
        selected.title = "Synth Rifle B".to_string();
        selected.stats = vec![
            make_stat("damage", "Damage", 42.0, Some(2), 0, Some(true)),
            make_stat("accuracy", "Accuracy", 92.5, None, 1, Some(true)),
            make_stat("fire_rate", "Fire Rate", 6.4, None, 1, Some(true)),
            make_stat("reload_speed", "Reload Speed", 1.8, None, 1, Some(false)),
            make_stat("magazine_size", "Magazine Size", 24.0, None, 0, Some(true)),
            make_stat("shield_capacity", "Capacity", 650.0, None, 0, Some(true)),
            make_stat("recharge_delay", "Recharge Delay", 2.5, None, 2, Some(false)),
            make_stat("nan_stat", "Broken", f32::NAN, None, 1, Some(true)),
        ];

        let mut baseline = template_card;
        baseline.id = 202;
        baseline.title = "Synth Rifle A".to_string();
        baseline.stats = vec![
            make_stat("damage", "Damage", 30.0, Some(2), 0, Some(true)),
            make_stat("accuracy", "Accuracy", 95.0, None, 1, Some(true)),
            make_stat("fire_rate", "Fire Rate", 6.4, None, 1, Some(true)),
            make_stat("reload_speed", "Reload Speed", 2.3, None, 1, Some(false)),
            make_stat("magazine_size", "Magazine Size", 30.0, None, 0, Some(true)),
            make_stat("shield_capacity", "Capacity", 500.0, None, 0, Some(true)),
            make_stat("recharge_delay", "Recharge Delay", 2.0, None, 2, Some(false)),
            make_stat("nan_stat", "Broken", f32::INFINITY, None, 1, Some(true)),
        ];

        let deltas = build_side_by_side_compare_deltas(&selected, &baseline);
        assert_eq!(deltas.len(), 8);

        // Damage: 84 vs 60 -> +24 Better (green)
        assert_eq!(deltas[0].kind, CompareStatKind::Damage);
        assert_eq!(deltas[0].arrow, CompareArrow::Better);
        assert_eq!(deltas[0].quality_sign, "+");
        assert_eq!(deltas[0].formatted_delta, "+24");
        assert_eq!(deltas[0].color_hex, COMPARE_BETTER_HEX);
        assert!(deltas[0].flash_html.contains("#58e058"));

        // Accuracy: 92.5 vs 95.0 -> -2.5 Worse (red)
        assert_eq!(deltas[1].arrow, CompareArrow::Worse);
        assert_eq!(deltas[1].quality_sign, "-");
        assert_eq!(deltas[1].formatted_delta, "-2.5");
        assert_eq!(deltas[1].color_hex, COMPARE_WORSE_HEX);
        assert!(deltas[1].flash_html.contains("#e84848"));

        // Fire Rate: equal
        assert_eq!(deltas[2].arrow, CompareArrow::Equal);
        assert_eq!(deltas[2].quality_sign, "=");
        assert_eq!(deltas[2].formatted_delta, "0.0");

        // Reload Speed: 1.8 vs 2.3 -> -0.5 seconds is FASTER = Better (green)
        assert_eq!(deltas[3].kind, CompareStatKind::ReloadSpeed);
        assert_eq!(deltas[3].arrow, CompareArrow::Better);
        assert_eq!(deltas[3].quality_sign, "+");
        assert_eq!(deltas[3].formatted_delta, "-0.5");
        assert_eq!(deltas[3].color_hex, COMPARE_BETTER_HEX);

        // Magazine Size: 24 vs 30 -> -6 Worse (red)
        assert_eq!(deltas[4].arrow, CompareArrow::Worse);
        assert_eq!(deltas[4].formatted_delta, "-6");

        // Shield Capacity: 650 vs 500 -> +150 Better (green)
        assert_eq!(deltas[5].kind, CompareStatKind::ShieldCapacity);
        assert_eq!(deltas[5].arrow, CompareArrow::Better);
        assert_eq!(deltas[5].formatted_delta, "+150");

        // Shield Recharge Delay: 2.5 vs 2.0 -> +0.50 slower = Worse (red)
        assert_eq!(deltas[6].kind, CompareStatKind::ShieldRechargeDelay);
        assert_eq!(deltas[6].arrow, CompareArrow::Worse);
        assert_eq!(deltas[6].formatted_delta, "+0.50");
        assert_eq!(deltas[6].color_hex, COMPARE_WORSE_HEX);

        // NaN / Inf stat safely produces CompareArrow::None with empty delta
        assert_eq!(deltas[7].arrow, CompareArrow::None);
        assert_eq!(deltas[7].formatted_delta, "");
        assert_eq!(format_signed_fixed(f64::NAN, 1), None);
        assert_eq!(format_signed_fixed(f64::INFINITY, 2), None);
    }

    #[test]
    fn inventory_sort_modes_filter_tie_breaking_quick_equip_and_mark_badge_sync() {
        // 1. PgUp/PgDn cycling across all 5 deterministic sort modes.
        let mut mode = InventorySortMode::Type;
        assert_eq!(mode.label(), "TYPE");
        mode = mode.next();
        assert_eq!(mode, InventorySortMode::Rarity);
        mode = mode.next();
        assert_eq!(mode, InventorySortMode::Value);
        mode = mode.next();
        assert_eq!(mode, InventorySortMode::Level);
        mode = mode.next();
        assert_eq!(mode, InventorySortMode::Manufacturer);
        mode = mode.next();
        assert_eq!(mode, InventorySortMode::Type);
        assert_eq!(InventorySortMode::Type.prev(), InventorySortMode::Manufacturer);
        assert_eq!(InventorySortMode::Type.step(-2), InventorySortMode::Level);
        assert_eq!(InventorySortMode::Value.step(7), InventorySortMode::Manufacturer);

        // Build synthetic card fixtures exercising every sort axis & exact ties.
        let base = sample_inventory_view(true, false)
            .backpack_rows
            .into_iter()
            .next()
            .expect("sample inventory view must include backpack row");
        let make_card = |id: u64,
                         title: &str,
                         manufacturer: &str,
                         rarity: &str,
                         level: u32,
                         value: i32,
                         weapon_family: Option<WeaponFamily>,
                         gear_slot: Option<GearSlotKind>,
                         mark: ItemMark| {
            let mut c = base.clone();
            c.id = id;
            c.title = title.to_string();
            c.manufacturer = manufacturer.to_string();
            c.rarity_name = rarity.to_string();
            c.level = level;
            c.monetary_value = value;
            c.is_weapon = weapon_family.is_some();
            c.weapon_family = weapon_family;
            c.gear_slot = gear_slot;
            c.mark = mark;
            c.equipped = false;
            c
        };

        let cards = vec![
            // id 50: Shield, Legendary, Lv 10, $900, Pangolin, Favorite
            make_card(50, "Aegis Guard", "Pangolin", "Legendary", 10, 900, None, Some(GearSlotKind::Shield), ItemMark::Favorite),
            // id 40: Shotgun, Rare, Lv 12, $600, Jakobs, Trash
            make_card(40, "Coach Carbine", "Jakobs", "Rare", 12, 600, Some(WeaponFamily::Shotgun), None, ItemMark::Junk),
            // id 30: Pistol, Epic, Lv 8, $750, Dahl, None
            make_card(30, "Twin Repeater", "Dahl", "Epic", 8, 750, Some(WeaponFamily::Pistol), None, ItemMark::None),
            // id 20: Pistol, Epic, Lv 8, $750, Dahl, None (exact tie with id 30 except id -> id 20 wins!)
            make_card(20, "Twin Repeater", "Dahl", "Epic", 8, 750, Some(WeaponFamily::Pistol), None, ItemMark::None),
            // id 10: SMG, Common, Lv 14, $200, Maliwan, Trash
            make_card(10, "Spark Sub", "Maliwan", "Common", 14, 200, Some(WeaponFamily::Smg), None, ItemMark::Junk),
        ];

        let sorted_ids = |m: InventorySortMode| -> Vec<u64> {
            sort_backpack_card_indices(&cards, m)
                .into_iter()
                .map(|i| cards[i].id)
                .collect()
        };

        // Type: Pistol (20 before 30 via id tie-break), SMG (10), Shotgun (40), Shield (50).
        assert_eq!(sorted_ids(InventorySortMode::Type), vec![20, 30, 10, 40, 50]);
        // Rarity: Legendary (50), Epic (20, 30), Rare (40), Common (10).
        assert_eq!(sorted_ids(InventorySortMode::Rarity), vec![50, 20, 30, 40, 10]);
        // Value: $900 (50), $750 (20, 30), $600 (40), $200 (10).
        assert_eq!(sorted_ids(InventorySortMode::Value), vec![50, 20, 30, 40, 10]);
        // Level: Lv 14 (10), Lv 12 (40), Lv 10 (50), Lv 8 (20, 30).
        assert_eq!(sorted_ids(InventorySortMode::Level), vec![10, 40, 50, 20, 30]);
        // Manufacturer: Dahl (20, 30), Jakobs (40), Maliwan (10), Pangolin (50).
        assert_eq!(sorted_ids(InventorySortMode::Manufacturer), vec![20, 30, 40, 10, 50]);

        // Permutation invariance: reversing input produces identical sorted ID order for every mode!
        let rev_cards: Vec<InventoryItemCardView> = cards.iter().rev().cloned().collect();
        for m in InventorySortMode::ALL {
            let fwd: Vec<u64> = sort_backpack_card_indices(&cards, m)
                .into_iter()
                .map(|i| cards[i].id)
                .collect();
            let rev: Vec<u64> = sort_backpack_card_indices(&rev_cards, m)
                .into_iter()
                .map(|i| rev_cards[i].id)
                .collect();
            assert_eq!(fwd, rev, "sort mode {m:?} must be permutation-invariant");
        }

        // Filter + Sort presets.
        let favs: Vec<u64> = filter_and_sort_backpack_indices(
            &cards,
            InventoryFilterMode::Favorites,
            InventorySortMode::Value,
        )
        .into_iter()
        .map(|i| cards[i].id)
        .collect();
        assert_eq!(favs, vec![50]);
        let trash: Vec<u64> = filter_and_sort_backpack_indices(
            &cards,
            InventoryFilterMode::Trash,
            InventorySortMode::Level,
        )
        .into_iter()
        .map(|i| cards[i].id)
        .collect();
        assert_eq!(trash, vec![10, 40]);
        let gear: Vec<u64> = filter_and_sort_backpack_indices(
            &cards,
            InventoryFilterMode::Gear,
            InventorySortMode::Type,
        )
        .into_iter()
        .map(|i| cards[i].id)
        .collect();
        assert_eq!(gear, vec![50]);

        // 2. Quick-equip target resolution (empty slot preference, active replacement, gear, level gate).
        let mut view = sample_inventory_view(true, false);
        view.player_level = 10;
        view.slots_unlocked = 3;
        view.equipped_weapons[2] = None; // empty unlocked slot 2
        assert_eq!(
            resolve_quick_equip_target(&view, &cards[2]), // Lv 8 Pistol
            QuickEquipTarget::WeaponSlot {
                slot_index: 2,
                replaces_item_id: None,
            }
        );
        // Level > player_level refused cleanly.
        assert_eq!(
            resolve_quick_equip_target(&view, &cards[1]), // Lv 12 Shotgun vs Lv 10 player
            QuickEquipTarget::LevelTooLow {
                required_level: 12,
                player_level: 10,
            }
        );
        // Gear targets matching GearSlotKind.
        assert!(matches!(
            resolve_quick_equip_target(&view, &cards[0]), // Lv 10 Shield
            QuickEquipTarget::GearSlot {
                slot: GearSlotKind::Shield,
                ..
            }
        ));
        // Already equipped item refused cleanly.
        let mut equipped_card = cards[2].clone();
        equipped_card.equipped = true;
        assert_eq!(
            resolve_quick_equip_target(&view, &equipped_card),
            QuickEquipTarget::AlreadyEquipped
        );

        // 3. Mark badge feedback + driver diff-skipping on identical marks & idle ECHO frames.
        let fav_fb = format_item_mark_feedback(50, "Aegis Guard", ItemMark::Favorite);
        assert_eq!(fav_fb.badge, ItemMarkBadge::FavoriteStar);
        assert_eq!(fav_fb.scaleform_code, 2);
        assert!(fav_fb.toast_text.contains("Favorite (*)"));
        let trash_fb = format_item_mark_feedback(40, "Coach Carbine", ItemMark::Junk);
        assert_eq!(trash_fb.badge, ItemMarkBadge::TrashCross);
        assert_eq!(trash_fb.scaleform_code, 1);
        assert!(trash_fb.toast_text.contains("Trash (X)"));

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/MarkSync.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver: Bl2InventoryMovieDriver = Bl2InventoryDriver::new(handle);
        assert!(driver.tick(&mut player, &view, 1.0 / 30.0).unwrap());

        assert!(
            driver
                .sync_equipped_mark_badge(&mut player, 0, ItemMark::Favorite)
                .unwrap()
        );
        assert_eq!(
            player
                .get_variable(handle, "inventory.equippedPanel.cell1.mark")
                .unwrap(),
            AsValue::Number(2.0)
        );
        let calls_after_fav = driver.avm_calls_total();
        assert!(
            !driver
                .sync_equipped_mark_badge(&mut player, 0, ItemMark::Favorite)
                .unwrap(),
            "repeating the same mark badge must diff-skip with 0 AVM1 calls"
        );
        assert_eq!(driver.avm_calls_total(), calls_after_fav);

        assert!(
            driver
                .sync_equipped_mark_badge(&mut player, 0, ItemMark::Junk)
                .unwrap()
        );
        assert_eq!(
            player
                .get_variable(handle, "inventory.equippedPanel.cell1.mark")
                .unwrap(),
            AsValue::Number(1.0)
        );

        // Static settled ECHO menu frames perform 0 AVM1 calls across repeated syncs.
        let mut tabs = StatusMenuTabState::default();
        assert!(tabs.apply_tab_switch(StatusMenuTabSwitch::NextTab)); // Inventory -> Skills
        assert_eq!(tabs.active_tab(), StatusMenuTab::Skills);
        assert!(
            driver
                .sync_after_advance_with_tabs(&mut player, &view, &tabs)
                .unwrap()
        );
        let calls_after_tab = driver.avm_calls_total();
        for _ in 0..6 {
            assert!(
                driver
                    .sync_after_advance_with_tabs(&mut player, &view, &tabs)
                    .unwrap()
            );
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_after_tab,
            "static ECHO menu frames must perform 0 AVM1 mutations"
        );
    }

    #[test]
    fn real_game_inventory_parity_layout_brackets_spaced_count_ammo_highlight_card_and_dirty_cache() {
        // 1. Exact 4-weapon + 2x2 Shield/ClassMod/GrenadeMod/Relic layout (`08_real_status_inventory.png`).
        assert_eq!(EQUIPPED_CELL_LAYOUT.len(), 8);
        for slot in 0..4 {
            let spec = equipped_cell_spec(slot).unwrap();
            assert_eq!(spec.kind, EquippedCellKind::Weapon(slot));
            assert_eq!(spec.col, 0);
            assert_eq!(spec.row, slot as u8);
            assert_eq!(gear_slot_for_equipped_cell(slot), None);
        }
        let shield = equipped_cell_spec(4).unwrap();
        let grenade = equipped_cell_spec(5).unwrap();
        let class_mod = equipped_cell_spec(6).unwrap();
        let relic = equipped_cell_spec(7).unwrap();
        assert_eq!(shield.kind, EquippedCellKind::Gear(GearSlotKind::Shield));
        assert_eq!((shield.row, shield.col), (4, 0));
        assert_eq!(class_mod.kind, EquippedCellKind::Gear(GearSlotKind::ClassMod));
        assert_eq!((class_mod.row, class_mod.col), (4, 1));
        assert_eq!(grenade.kind, EquippedCellKind::Gear(GearSlotKind::GrenadeMod));
        assert_eq!((grenade.row, grenade.col), (5, 0));
        assert_eq!(relic.kind, EquippedCellKind::Gear(GearSlotKind::Relic));
        assert_eq!((relic.row, relic.col), (5, 1));
        assert_eq!(equipped_cell_spec(8), None);

        // 2. Square-bracketed backpack sort indicator (`BACKPACK [ALL]`, `BACKPACK [COMPARE]`).
        assert_eq!(
            format_backpack_sort_label(StockInventorySortMode::All, false),
            "BACKPACK <font size=\"16\">[ALL]</font>"
        );
        assert_eq!(
            format_backpack_sort_label(StockInventorySortMode::Brands, false),
            "BACKPACK <font size=\"16\">[BRANDS]</font>"
        );
        assert_eq!(
            format_backpack_sort_label(StockInventorySortMode::All, true),
            "BACKPACK <font size=\"16\">[COMPARE]</font>"
        );

        // 3. Spaced backpack count `N / MAX` & `CurrencyAndSduReadout::spaced_capacity_display`.
        assert_eq!(format_backpack_count_spaced(3, 12), "3 / 12");
        assert_eq!(format_backpack_count_spaced(0, 0), "0");
        let readout = CurrencyAndSduReadout::from_counts(2715, 7, 5, 12);
        assert_eq!(readout.spaced_capacity_display, "5 / 12");
        assert_eq!(readout.capacity_display, "5/12");

        // 4. Fun-stats card formatting: standard weapon trait lines render white, explicit `[RED]`
        //    or legendary quote renders red, and `fun_stats_markup` passes through verbatim.
        let mut view = sample_inventory_view(false, false);
        let mut weapon_card = view.selected_card.clone().unwrap();
        weapon_card.rarity_name = "Uncommon".to_string();
        weapon_card.flavor = Some("Fires quickly; +25% Critical Hit Damage".to_string());
        let (white_html, has_white) = format_card_fun_stats_html(&weapon_card, None);
        assert!(has_white);
        assert!(white_html.contains("#f0f4f8"), "standard trait must be white: {white_html}");
        assert!(!white_html.contains("#e84848"), "standard trait must not be red: {white_html}");

        weapon_card.rarity_name = "Legendary".to_string();
        weapon_card.flavor = Some("Synthetic legendary quote.; +50% Weapon Damage".to_string());
        let (leg_html, has_leg) = format_card_fun_stats_html(&weapon_card, None);
        assert!(has_leg);
        assert!(leg_html.contains("#e84848"), "legendary quote line must be red: {leg_html}");
        assert!(leg_html.contains("#f0f4f8"), "trailing stat trait must stay white: {leg_html}");

        // 5. Driver pushes `[ALL]`, `N / MAX`, live `#a4e8f3` + `leading="-2"` tooltips, dynamic
        //    ammo highlight across weapon / grenade mod / shield selection, and maintains 0 AVM1
        //    churn when syncing unchanged state or matching a direct mark update!
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/ParityInv.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver = Bl2InventoryDriver::new(handle);
        view.backpack_used = 4;
        view.backpack_capacity = 12;
        assert!(driver.tick(&mut player, &view, 1.0 / 30.0).unwrap());

        assert_eq!(
            player
                .get_variable(handle, "inventory.storagePanel.sortLabel")
                .unwrap(),
            AsValue::String("BACKPACK <font size=\"16\">[ALL]</font>".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "inventory.storageData").unwrap(),
            AsValue::String("4 / 12".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "inventory.ammo.highlight.frame")
                .unwrap(),
            AsValue::String("pistol".to_string())
        );
        match player.get_variable(handle, "tooltips.tooltips.htmlText").unwrap() {
            AsValue::String(s) => {
                assert!(s.contains("leading=\"-2\""), "expected leading=-2: {s}");
                assert!(s.contains("#a4e8f3"), "expected live #a4e8f3 cyan: {s}");
                assert!(s.contains("[E] Select/Compare"), "expected Select/Compare: {s}");
                assert!(s.contains("[F] Inspect"), "expected Inspect: {s}");
            }
            other => panic!("expected tooltip html string, got {other:?}"),
        }

        // Selecting a Grenade Mod switches ammo highlight to `"grenade"`, Shield switches to `"none"`.
        let mut grenade_view = view.clone();
        grenade_view.equipped_cursor = 5;
        grenade_view.selected_card = grenade_view.equipped_gear[1].clone();
        driver.sync_view(&mut player, &grenade_view).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "inventory.ammo.highlight.frame")
                .unwrap(),
            AsValue::String("grenade".to_string())
        );
        let mut shield_view = view.clone();
        shield_view.equipped_cursor = 4;
        shield_view.selected_card = shield_view.equipped_gear[0].clone();
        driver.sync_view(&mut player, &shield_view).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "inventory.ammo.highlight.frame")
                .unwrap(),
            AsValue::String("none".to_string())
        );

        // Direct equipped mark badge update updates cache so subsequent matching `sync_view` does 0 calls!
        driver.sync_view(&mut player, &view).unwrap();
        assert!(driver.sync_equipped_mark_badge(&mut player, 0, ItemMark::Favorite).unwrap());
        let mut fav_view = view.clone();
        if let Some(w0) = fav_view.equipped_weapons[0].as_mut() {
            w0.mark = ItemMark::Favorite;
        }
        if let Some(sel) = fav_view.selected_card.as_mut() {
            sel.mark = ItemMark::Favorite;
        }
        driver.sync_view(&mut player, &fav_view).unwrap();
        let calls_after_fav_sync = driver.avm_calls_total();
        for _ in 0..5 {
            driver.sync_view(&mut player, &fav_view).unwrap();
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_after_fav_sync,
            "unchanged view after mark update must issue 0 AVM1 calls"
        );
    }

    #[test]
    fn w6_12_item_card_fun_stats_never_clips_or_overlaps_manufacturer_logo_row() {
        // 1. Pure layout solver expands `funstats._height` and shifts bottom-row icons cleanly
        //    below `funstats._y + textHeight + FUN_STATS_BOTTOM_CLEARANCE` for single-line,
        //    wrapped, and multi-line fun stats.
        let (field_h_single, shift_single) =
            compute_fun_stats_layout_shift(20.0, Some(220.0), Some(232.0));
        assert!(
            field_h_single >= 20.0 + FUN_STATS_FIELD_HEIGHT_PAD,
            "funstats._height must include gutter/descender padding: {field_h_single:?}"
        );
        assert!(
            232.0 + shift_single >= 220.0 + 20.0 + FUN_STATS_BOTTOM_CLEARANCE - 1e-6,
            "single-line explosive trait must clear manufacturer top: shift={shift_single:?}"
        );

        let (field_h_multi, shift_multi) =
            compute_fun_stats_layout_shift(62.0, Some(220.0), Some(236.0));
        assert!(field_h_multi >= 62.0 + FUN_STATS_FIELD_HEIGHT_PAD);
        assert!(
            236.0 + shift_multi >= 220.0 + 62.0 + FUN_STATS_BOTTOM_CLEARANCE - 1e-6,
            "multi-line traits + red text must clear manufacturer top: shift={shift_multi:?}"
        );

        // Non-finite or zero text height stays a safe no-op.
        assert_eq!(compute_fun_stats_layout_shift(0.0, Some(220.0), Some(230.0)), (0.0, 0.0));
        assert_eq!(compute_fun_stats_layout_shift(f64::NAN, Some(220.0), Some(230.0)), (0.0, 0.0));

        // 2. Host-formatted HTML trims trailing newline and applies compact negative leading, while
        //    preserving explicit `extras_markup` verbatim.
        let view = sample_inventory_view(false, false);
        let mut torgue_card = view.selected_card.clone().unwrap();
        torgue_card.title = "Synth Explosive Hand Cannon".to_string();
        torgue_card.manufacturer = "Torgue".to_string();
        torgue_card.element = Some("explosive".to_string());
        torgue_card.rarity_name = "Uncommon".to_string();
        torgue_card.flavor = Some("Deals bonus explosive damage".to_string());
        let (fmt_html, has_fmt) = format_card_fun_stats_html(&torgue_card, None);
        assert!(has_fmt);
        assert!(fmt_html.contains("leading=\"-2\""), "expected compact leading=-2: {fmt_html}");
        assert!(
            !fmt_html.ends_with('\n'),
            "fun_stats HTML must not carry trailing blank newline: {fmt_html:?}"
        );
        let raw_markup = "• <font color=\"#FFFFFF\">Deals bonus explosive damage</font>";
        let (pass_html, has_pass) = format_card_fun_stats_html(&torgue_card, Some(raw_markup));
        assert!(has_pass);
        assert_eq!(pass_html, raw_markup);

        // 3. Drive `populate_item_card` on synthetic mock SWF with tight initial manufacturer &
        //    elementalIcon placement and cramped `funstats._height`: verify `fit_fun_stats` grows
        //    `funstats._height`, pushes manufacturer/typeIcon/elementalIcon cleanly below
        //    `funstats._y + textHeight + FUN_STATS_BOTTOM_CLEARANCE`, and grows `SetDirectHeight`.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/ClipGuardInv.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver = Bl2InventoryDriver::new(handle);
        let _ = driver.tick(&mut player, &view, 1.0 / 30.0).unwrap();

        // Seed tight mock `ItemCard` geometry simulating Ruffle's missing `numLines`:
        // `funstats` sits at y=224 with textHeight=34 (wrapped `"• Deals bonus explosive damage"`),
        // cramped `_height=20`, while `manufacturer` and `elementalIcon` sit right below at y=236!
        for (path, val) in [
            ("inventory.mainCard.dynamicHeight", 280.0),
            ("inventory.mainCard.funstats._y", 224.0),
            ("inventory.mainCard.funstats._height", 20.0),
            ("inventory.mainCard.funstats.textHeight", 34.0),
            ("inventory.mainCard.manufacturer._y", 236.0),
            ("inventory.mainCard.typeIcon._y", 238.0),
            ("inventory.mainCard.elementalIcon._y", 236.0),
        ] {
            player
                .set_variable(handle, path, AsValue::Number(val))
                .expect("mock property must set cleanly");
        }
        driver
            .populate_item_card(
                &mut player,
                "inventory.mainCard",
                Some(&torgue_card),
                None,
                "highlight",
                8,
                CardPresentationExtras {
                    element: Some("explosive"),
                    fun_stats_markup: Some(raw_markup),
                },
            )
            .unwrap();

        assert_eq!(
            player.get_variable(handle, "inventory.mainCard.funStats").unwrap(),
            AsValue::String(raw_markup.to_string())
        );
        let mut num_var = |path: &str| -> f64 {
            match player.get_variable(handle, path).unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected number for {path}, got {other:?}"),
            }
        };
        let new_field_h = num_var("inventory.mainCard.funstats._height");
        let mfr_y = num_var("inventory.mainCard.manufacturer._y");
        let type_y = num_var("inventory.mainCard.typeIcon._y");
        let elem_y = num_var("inventory.mainCard.elementalIcon._y");
        let direct_h = num_var("inventory.mainCard.directH");
        let expected_bottom = 224.0 + 34.0 + FUN_STATS_BOTTOM_CLEARANCE;
        assert!(
            new_field_h >= 34.0 + FUN_STATS_FIELD_HEIGHT_PAD - 1e-6,
            "funstats._height must expand above textHeight + pad: {new_field_h:?}"
        );
        assert!(
            mfr_y >= expected_bottom - 1e-6 && elem_y >= expected_bottom - 1e-6 && type_y >= expected_bottom - 1e-6,
            "bottom logo/icon row must clear funstats bottom ({expected_bottom:?}): mfr={mfr_y:?} elem={elem_y:?} type={type_y:?}"
        );
        assert!(
            direct_h >= 280.0 + (expected_bottom - 236.0) - 1e-6,
            "SetDirectHeight must grow card height by the full clearance shift: {direct_h:?}"
        );
    }

    #[test]
    #[ignore]
    fn real_bl2_statusmenu_torgue_fun_stats_zero_clipping_on_wgpu() {
        let Some(cooked) = resolve_bl2_cooked_dir() else {
            return;
        };
        let hud_bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
            .expect("convert_hud_bundle must succeed on real install");
        let status_bundle = ow_assets::swf_movie::convert_status_menu_bundle(&cooked)
            .expect("convert_status_menu_bundle must succeed on real install");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("no GPU or fallback adapter available");
        let (device, queue) = crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host real torgue funstats proof"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("failed to request wgpu device");

        let (w, h) = (1280u32, 720u32);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let overlay = crate::overlay::Overlay::new(&device, format);
        let mut ui_layer = crate::play::ui_layer::WindowedUiLayer::with_bl2_hud(hud_bundle)
            .with_bl2_inventory(status_bundle);
        ui_layer
            .attach(&device, &queue, format, (w, h))
            .expect("attach must succeed");

        // 1. Single-line explosive pistol card with raw fun_stats_markup (synthetic fixture).
        let mut view = sample_inventory_view(false, false);
        let mut card = view.selected_card.clone().unwrap();
        card.title = "Synth Heavy Cannon".to_string();
        card.manufacturer = "Torgue".to_string();
        card.rarity_name = "Uncommon".to_string();
        card.rarity_color = [0.16, 0.85, 0.22];
        card.element = Some("explosive".to_string());
        card.flavor = Some("Deals bonus explosive damage".to_string());
        card.fun_stats_markup =
            Some("• <font color=\"#FFFFFF\">Deals bonus explosive damage</font>".to_string());
        view.selected_card = Some(card.clone());
        let single_rgba =
            render_inventory_frame(&device, &queue, &mut ui_layer, &overlay, w, h, Some(&view), 8);

        let inv_handle = ui_layer.bl2_inventory_driver().unwrap().movie();
        let inspect_card = |player: &mut RuffleMoviePlayer, label: &str| {
            let num = |p: &mut RuffleMoviePlayer, path: &str| -> f64 {
                match p.get_variable(inv_handle, path).unwrap() {
                    AsValue::Number(v) => v,
                    _ => f64::NAN,
                }
            };
            let fy = num(player, "inventory.mainCard.funstats._y");
            let fh = num(player, "inventory.mainCard.funstats._height");
            let fth = num(player, "inventory.mainCard.funstats.textHeight");
            let my = num(player, "inventory.mainCard.manufacturer._y");
            let ey = num(player, "inventory.mainCard.elementalIcon._y");
            let ty = num(player, "inventory.mainCard.typeIcon._y");
            let fb = player.get_bounds_in(inv_handle, "inventory.mainCard.funstats", "inventory.mainCard").unwrap();
            let mb = player.get_bounds_in(inv_handle, "inventory.mainCard.manufacturer", "inventory.mainCard").unwrap();
            let eb = player.get_bounds_in(inv_handle, "inventory.mainCard.elementalIcon", "inventory.mainCard").unwrap();
            let tb = player.get_bounds_in(inv_handle, "inventory.mainCard.typeIcon", "inventory.mainCard").unwrap();
            let bb = player.get_bounds_in(inv_handle, "inventory.mainCard.bkgd", "inventory.mainCard").unwrap();
            eprintln!(
                "{label}: fun_y={fy:?} fun_h={fh:?} textH={fth:?} mfr_y={my:?} elem_y={ey:?} type_y={ty:?} | fun_b={fb:?} mfr_b={mb:?} elem_b={eb:?} type_b={tb:?} bkgd_b={bb:?}"
            );
            assert!(fh >= fth + 6.0, "{label}: funstats._height ({fh:?}) must exceed textHeight ({fth:?})");
            let fun_bottom = fy + fth;
            if let Some(b) = mb {
                assert!(
                    b.y_min >= fun_bottom + 4.0,
                    "{label}: manufacturer top ({:?}) overlaps funstats bottom ({fun_bottom:?})",
                    b.y_min
                );
            }
            if let Some(b) = eb {
                assert!(
                    b.y_min >= fun_bottom + 4.0,
                    "{label}: elementalIcon top ({:?}) overlaps funstats bottom ({fun_bottom:?})",
                    b.y_min
                );
            }
            if let Some(b) = tb {
                assert!(
                    b.y_min >= fun_bottom + 4.0,
                    "{label}: typeIcon top ({:?}) overlaps funstats bottom ({fun_bottom:?})",
                    b.y_min
                );
            }
        };
        inspect_card(ui_layer.player_mut().unwrap(), "TORGUE_SINGLE");

        // 2. Multi-line card with synthetic red flavor line + multiple traits.
        let mut multi_view = view.clone();
        let mut multi_card = card;
        multi_card.rarity_name = "Legendary".to_string();
        multi_card.rarity_color = [1.0, 0.56, 0.08];
        multi_card.flavor = Some(
            "Synthetic red flavor quote line.; +50% Weapon Damage; Consumes 3 ammo per shot; Deals bonus explosive damage"
                .to_string(),
        );
        multi_card.fun_stats_markup = None;
        multi_view.selected_card = Some(multi_card);
        let multi_rgba = render_inventory_frame(
            &device,
            &queue,
            &mut ui_layer,
            &overlay,
            w,
            h,
            Some(&multi_view),
            8,
        );
        inspect_card(ui_layer.player_mut().unwrap(), "TORGUE_MULTI");

        if let Ok(dump_dir) = std::env::var("OW_DUMP_INVENTORY_PNG") {
            let dir = std::path::PathBuf::from(dump_dir);
            std::fs::create_dir_all(&dir).expect("create dump dir");
            std::fs::write(
                dir.join("w6_12_torgue_single.png"),
                ow_assets::png::encode(w, h, &single_rgba).unwrap(),
            )
            .unwrap();
            std::fs::write(
                dir.join("w6_12_torgue_multi.png"),
                ow_assets::png::encode(w, h, &multi_rgba).unwrap(),
            )
            .unwrap();
        }
    }
}
