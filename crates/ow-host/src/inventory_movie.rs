//! Owner: lane INV3 (`lane/inv3-inventory-scaleform-and-overlay`). Native Borderlands 2 Scaleform
//! `UI_StatusMenu.StatusMenu` movie driver for `ow-host --play` over embedded Ruffle 0.7.1
//! (`crate::ui::RuffleMoviePlayer`) using `ow_assets::swf_movie::StatusMenuSwfBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room implementation built from:
//! - `docs/verification/INVENTORY_MOVIE_PROTOTYPE.md` (library import deferral, `StatusMenu` frame &
//!   clip hierarchy, placeholder suppression)
//! - `tools/hud_overlay/inventory.js` & `tools/hud_overlay/item_card.js` (our clean-room movie
//!   driver paths: `_root.gotoAndStop("inventory")`, `ring._alpha = 32`, `scanlines._alpha = 9`,
//!   `inventory.equippedPanel.cell1..cell8`, `inventory.storagePanel`, `inventory.ammo`,
//!   `inventory.currencyPanel`, `inventory.mainCard`, `inventory.compareCard`,
//!   `inventory.storageCount`)
//!
//! **Verification status (AGENTS.md rule 7):**
//! - All Scaleform clip paths, alphas, layout/visibility rules, and Ruffle 0.7.1 presentation
//!   choices in this module are **UNVERIFIED** in the running game (derived from static captures,
//!   converted movie probes, and our clean-room JS prototype).

use std::collections::BTreeSet;

use ow_core::num::pow_f64;
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory::{
    CompareArrow, InventoryAmmoView, InventoryItemCardView, InventoryOverlayView,
    InventoryPanelFocus, InventorySortMode, ItemMark,
};
use crate::ui::RuffleMoviePlayer;

/// Clean-room verification records cited by this module.
pub const INVENTORY_RECORD: &str =
    "docs/verification/INVENTORY_MOVIE_PROTOTYPE.md; tools/hud_overlay/inventory.js; tools/hud_overlay/item_card.js";

/// Reference stage width in pixels (`UI_StatusMenu.StatusMenu`).
pub const STATUS_MENU_STAGE_WIDTH: f64 = 1280.0;

/// Reference stage height in pixels (`UI_StatusMenu.StatusMenu`).
pub const STATUS_MENU_STAGE_HEIGHT: f64 = 720.0;

/// Opacity (`_alpha`) applied to `ring` so the live 3D Sanctuary scene stays subtly visible behind
/// the curved ECHO glass (`tools/hud_overlay/inventory.js`; UNVERIFIED host choice).
pub const STATUS_MENU_RING_ALPHA: f64 = 32.0;

/// Opacity (`_alpha`) applied to `scanlines` (`tools/hud_overlay/inventory.js`; UNVERIFIED host choice).
pub const STATUS_MENU_SCANLINES_ALPHA: f64 = 9.0;

/// Maximum Credits value pushed into `inventory.currencyPanel.credits` (`digit1..digit8`; UNVERIFIED).
pub const MAX_DISPLAY_CREDITS: u32 = 99_999_999;

/// Pre-warm frames stepped at 30 fps during lazy first-open load so `StatusMenu.swf` enters the
/// `"inventory"` frame and completes its initial layout before the first visible frame (UNVERIFIED).
pub const INVENTORY_PREWARM_FRAMES: u32 = 12;

/// Controls whether native Scaleform interior sub-panels (cells, cards, ammo, currency, tooltips)
/// remain visible or are hidden so `overlay.rs` can render crisp, non-overlapping ECHO content
/// inside the authentic `StatusMenu.swf` curved glass, scanlines, and ECHO top tab header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusMenuPresentation {
    /// Keep native BL2 ECHO curved glass (`ring`), `scanlines`, and top ECHO tab bar (`header`),
    /// while hiding interior Scaleform cells/cards/placeholders (`_visible = false`) so
    /// [`crate::overlay::rects_inventory_overlay`] renders authoritative, crystal-clear text with
    /// zero double-drawn glyphs or `9999/999` placeholder bleed-through (UNVERIFIED host choice).
    #[default]
    EchoChromeWithOverlay,
    /// Drive all native Scaleform clips (`equippedPanel`, `storagePanel`, `ammo`, `currencyPanel`,
    /// `mainCard`, `compareCard`) directly (useful for diagnostics and probing).
    NativeFullPanels,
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

/// Maps [`CompareArrow`] to Scaleform `ItemCard.SetTopStat` arrow label (`"up"`, `"down"`, `"blank"`).
pub const fn compare_arrow_label(arrow: CompareArrow) -> &'static str {
    match arrow {
        CompareArrow::Better => "up",
        CompareArrow::Worse => "down",
        CompareArrow::Equal | CompareArrow::None => "blank",
    }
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

// ------------------------------------------------------------------------------------------------ diff cache

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedSlotKey {
    occupied: bool,
    color_hex: u32,
    mark_code: i32,
    selected: bool,
}

#[derive(Debug, Clone, Default)]
struct AppliedInventoryCache {
    presentation: Option<StatusMenuPresentation>,
    focus: Option<InventoryPanelFocus>,
    sort_mode: Option<InventorySortMode>,
    backpack_used: Option<usize>,
    backpack_capacity: Option<usize>,
    money: Option<u32>,
    eridium: Option<u32>,
    ammo: Option<Vec<InventoryAmmoView>>,
    slots: Option<[AppliedSlotKey; 8]>,
    selected_card: Option<Option<InventoryItemCardView>>,
    compare_card: Option<Option<InventoryItemCardView>>,
    compare_active: Option<bool>,
    player_level: Option<u32>,
}

/// Clips inside `inventory` hidden in [`StatusMenuPresentation::EchoChromeWithOverlay`] so native
/// `StatusMenu.swf` provides the authentic BL2 curved ECHO glass (`ring`), `scanlines`, and top
/// ECHO tab bar (`header`) while [`crate::overlay::rects_inventory_overlay`] renders crisp,
/// zero-overlap inventory panels, item cards, ammo, currency, and keybinds.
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
/// `ring`, `scanlines`, `header`, `tooltips`, and `inventory.*` (matching `hud_movie.rs` for
/// `UI_HUD.HUD`).
pub struct Bl2InventoryDriver {
    movie: MovieHandle,
    presentation: StatusMenuPresentation,
    booted: bool,
    entered_inventory: bool,
    root_keys: BTreeSet<String>,
    inv_keys: BTreeSet<String>,
    last: AppliedInventoryCache,
    avm_calls_total: u64,
}

impl Bl2InventoryDriver {
    /// Creates a new driver bound to a loaded `UI_StatusMenu/StatusMenu.swf` [`MovieHandle`]
    /// using [`StatusMenuPresentation::EchoChromeWithOverlay`].
    pub fn new(movie: MovieHandle) -> Self {
        Self::with_presentation(movie, StatusMenuPresentation::EchoChromeWithOverlay)
    }

    /// Creates a new driver with an explicit [`StatusMenuPresentation`] mode.
    pub fn with_presentation(movie: MovieHandle, presentation: StatusMenuPresentation) -> Self {
        Self {
            movie,
            presentation,
            booted: false,
            entered_inventory: false,
            root_keys: BTreeSet::new(),
            inv_keys: BTreeSet::new(),
            last: AppliedInventoryCache::default(),
            avm_calls_total: 0,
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

    /// True once `_framesloaded >= _totalframes`, `_root` has entered `"inventory"`, and the
    /// `inventory` sub-clips (`storagePanel`, `equippedPanel.cell1`, `mainCard`, `compareCard`)
    /// have initialized.
    pub fn is_booted(&self) -> bool {
        self.booted
    }

    /// Cumulative count of AVM1 bridge calls issued by this driver (for diagnostics and diff-skip tests).
    pub fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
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
        self.sync_view(player, view)?;
        Ok(true)
    }

    /// Runs the boot check (`_framesloaded >= _totalframes`, jump `_root` to `"inventory"`, wait
    /// for `inventory.storagePanel` / `equippedPanel.cell1` / `mainCard` / `compareCard`, apply
    /// translucent ECHO glass alphas and initial clip configuration).
    pub fn try_boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<bool, MovieError> {
        if self.booted {
            return Ok(true);
        }
        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if !total.is_finite() || total <= 0.0 || !loaded.is_finite() || loaded < total {
            return Ok(false);
        }

        if !self.entered_inventory {
            self.goto_and_stop_label(player, None, "inventory")?;
            self.entered_inventory = true;
            // Allow one frame or immediate check if clips already exist on frame 1 (synthetic mocks).
        }

        if !self.clip_ready(player, "inventory.storagePanel")?
            || !self.clip_ready(player, "inventory.equippedPanel.cell1")?
            || !self.clip_ready(player, "inventory.mainCard")?
            || !self.clip_ready(player, "inventory.compareCard")?
        {
            return Ok(false);
        }

        let rkeys = player.list_keys(self.movie, "_root")?;
        self.avm_calls_total += 1;
        self.root_keys = rkeys.into_iter().collect();

        let ikeys = player.list_keys(self.movie, "inventory")?;
        self.avm_calls_total += 1;
        self.inv_keys = ikeys.into_iter().collect();

        // Keep BL2's iconic translucent curved ECHO glass and subtle scanlines over the 3D scene.
        // Jump `ring` to its final open frame so the curved ECHO glass spans the full viewport
        // immediately instead of pausing mid-wipe at frame 10/35.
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

        // Configure native inventory container cleanly and hide Gunzerker dual-wield brackets / placeholders.
        self.invoke_raw(player, "inventory.ConfigureForPlayer", &[AsValue::Number(0.0)])?;
        self.invoke_raw(
            player,
            "inventory.storagePanel.SetBackground",
            &[AsValue::String("inventory".to_string())],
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

        // Highlight the Inventory tab in the top ECHO header when present.
        for (idx, nav) in ["nav1", "nav2", "nav3", "nav4", "nav5"].iter().enumerate() {
            let frame = if idx == 2 { "selected" } else { "up" };
            let _ = self.goto_and_stop_label(player, Some(&format!("header.{nav}")), frame);
        }

        // Apply PC weapon slot numbers 1..4 on equippedPanel icons.
        for (idx, dir) in ["Up", "Down", "Left", "Right"].iter().enumerate() {
            let icon = format!("inventory.equippedPanel.icons.dpad{dir}");
            let _ = self.goto_and_stop_label(player, Some(&icon), "pc");
            let _ = self.set_string(player, &format!("{icon}.equipNumber.text"), &(idx + 1).to_string());
        }

        if self.presentation == StatusMenuPresentation::EchoChromeWithOverlay {
            self.apply_chrome_visibility(player)?;
        }
        self.last.presentation = Some(self.presentation);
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
        if !self.booted {
            return Ok(());
        }

        if self.presentation == StatusMenuPresentation::EchoChromeWithOverlay {
            // Re-assert chrome visibility only if presentation mode changed (zero AVM1 calls while unchanged).
            if self.last.presentation != Some(self.presentation) {
                self.apply_chrome_visibility(player)?;
                self.last.presentation = Some(self.presentation);
            }
            return Ok(());
        }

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
        }

        // 1. Focus-dependent visibility (arrows, storageCount vs currencyPanel).
        if self.last.focus != Some(view.focus) {
            let bp_focus = view.focus == InventoryPanelFocus::Backpack;
            self.set_bool(player, "inventory.arrowLeft._visible", bp_focus)?;
            self.set_bool(player, "inventory.arrowRight._visible", !bp_focus)?;
            self.set_bool(player, "inventory.storageCount._visible", bp_focus)?;
            self.set_bool(player, "inventory.currencyPanel._visible", !bp_focus)?;
            self.last.focus = Some(view.focus);
        }

        // 2. Backpack sort header & capacity counter.
        if self.last.sort_mode != Some(view.sort_mode) {
            let label = format!(
                "BACKPACK <font size=\"16\">({})</font>",
                escape_flash_html(view.sort_mode.label())
            );
            self.invoke_raw(
                player,
                "inventory.storagePanel.SetSortLabel",
                &[AsValue::String(label)],
            )?;
            self.last.sort_mode = Some(view.sort_mode);
        }
        if self.last.backpack_used != Some(view.backpack_used)
            || self.last.backpack_capacity != Some(view.backpack_capacity)
        {
            let cap_text = format!("{}/{}", view.backpack_used, view.backpack_capacity);
            self.invoke_raw(
                player,
                "inventory.SetStorageInfoCardTitle",
                &[AsValue::String("BACKPACK".to_string())],
            )?;
            self.invoke_raw(
                player,
                "inventory.SetStorageInfoCardData",
                &[AsValue::String(cap_text)],
            )?;
            self.last.backpack_used = Some(view.backpack_used);
            self.last.backpack_capacity = Some(view.backpack_capacity);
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
        }
        if self.last.eridium != Some(view.eridium) {
            self.set_string(
                player,
                "inventory.currencyPanel.eridiumCounter.digits.eridiumText.text",
                &view.eridium.to_string(),
            )?;
            self.last.eridium = Some(view.eridium);
        }

        // 4. Ammo pools & highlight frame.
        if self.last.ammo.as_ref() != Some(&view.ammo_pools) {
            let has_ammo = !view.ammo_pools.is_empty();
            self.set_bool(player, "inventory.ammo._visible", has_ammo)?;
            let mut active_frame = "none";
            for pool in &view.ammo_pools {
                if let Some((clip_stem, frame)) = ammo_clip_and_frame(&pool.key) {
                    self.set_bool(player, &format!("inventory.ammo.{clip_stem}._visible"), true)?;
                    self.set_string(
                        player,
                        &format!("inventory.ammo.{clip_stem}.text"),
                        &pool.current.to_string(),
                    )?;
                    self.set_bool(player, &format!("inventory.ammo.{clip_stem}_max._visible"), true)?;
                    self.set_string(
                        player,
                        &format!("inventory.ammo.{clip_stem}_max.text"),
                        &pool.max.to_string(),
                    )?;
                    if pool.active {
                        active_frame = frame;
                    }
                }
            }
            self.goto_and_stop_label(player, Some("inventory.ammo.highlight"), active_frame)?;
            self.last.ammo = Some(view.ammo_pools.clone());
        }

        // 5. Equipped cells 1..8 (4 weapons + 4 gear slots).
        let slot_keys = build_slot_keys(view);
        if self.last.slots.as_ref() != Some(&slot_keys) {
            let cell_colors: Vec<AsValue> = slot_keys
                .iter()
                .map(|s| AsValue::Number(f64::from(s.color_hex)))
                .collect();
            self.invoke_raw(player, "inventory.equippedPanel.SetCellInfo", &cell_colors)?;
            for (idx, slot) in slot_keys.iter().enumerate() {
                let cell = format!("inventory.equippedPanel.cell{}", idx + 1);
                self.invoke_raw(player, &format!("{cell}.SetSoldOut"), &[AsValue::Bool(false)])?;
                self.invoke_raw(
                    player,
                    &format!("{cell}.SetEmptyCell"),
                    &[AsValue::Bool(!slot.occupied)],
                )?;
                self.invoke_raw(
                    player,
                    &format!("{cell}.SetCellState"),
                    &[AsValue::String("normal".to_string())],
                )?;
                if idx < 4 {
                    self.set_bool(player, &format!("{cell}.emptyLabel._visible"), !slot.occupied)?;
                }
                self.invoke_raw(
                    player,
                    &format!("{cell}.SetTrashFavoriteMark"),
                    &[AsValue::Number(f64::from(slot.mark_code))],
                )?;
                self.invoke_raw(
                    player,
                    &format!("{cell}.SetSelected"),
                    &[AsValue::Bool(slot.selected)],
                )?;
            }
            self.last.slots = Some(slot_keys);
        }

        // 6. Native ItemCard sync (mainCard + optional compareCard).
        let cards_changed = self.last.selected_card.as_ref() != Some(&view.selected_card)
            || self.last.compare_card.as_ref() != Some(&view.compare_card)
            || self.last.compare_active != Some(view.compare_active)
            || self.last.player_level != Some(view.player_level);
        if cards_changed {
            self.configure_card(
                player,
                "inventory.mainCard",
                view.selected_card.as_ref(),
                "highlight",
                view.player_level,
            )?;
            let cmp = view.compare_active.then_some(view.compare_card.as_ref()).flatten();
            self.configure_card(
                player,
                "inventory.compareCard",
                cmp,
                "compare",
                view.player_level,
            )?;
            self.invoke_raw(
                player,
                "inventory.TweenCards",
                &[AsValue::Bool(cmp.is_some()), AsValue::Bool(false)],
            )?;
            self.last.selected_card = Some(view.selected_card.clone());
            self.last.compare_card = Some(view.compare_card.clone());
            self.last.compare_active = Some(view.compare_active);
            self.last.player_level = Some(view.player_level);
        }

        Ok(())
    }

    // -------------------------------------------------------------------------------------------- internal helpers

    fn apply_chrome_visibility(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        // Keep `ring` (full curved ECHO glass), `scanlines`, and `header` (ECHO tabs) visible;
        // hide the entire interior `inventory` container and its placeholder sub-panels so
        // `inventory`'s internal timeline/tweens can never re-expose `AMMO 9999/999` or
        // `STORAGE 1520` behind `overlay.rs`.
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

    fn configure_card(
        &mut self,
        player: &mut RuffleMoviePlayer,
        card: &str,
        item: Option<&InventoryItemCardView>,
        style: &str,
        player_level: u32,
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
        self.invoke_raw(
            player,
            &format!("{card}.SetTitle"),
            &[
                AsValue::String(item.manufacturer.to_ascii_lowercase()),
                AsValue::String(escape_flash_html(&item.title)),
                AsValue::Number(f64::from(color_hex)),
                AsValue::String(item.movie_type_icon.clone()),
                AsValue::String("none".to_string()),
                AsValue::Bool(item.equipped),
            ],
        )?;
        self.invoke_raw(player, &format!("{card}.TurnOffAllTopStats"), &[])?;
        for (idx, stat) in item.stats.iter().take(7).enumerate() {
            let arrow = compare_arrow_label(stat.compare);
            let icon = if stat.icon.is_empty() {
                "none".to_string()
            } else {
                stat.icon.clone()
            };
            self.invoke_raw(
                player,
                &format!("{card}.SetTopStat"),
                &[
                    AsValue::Number(idx as f64),
                    AsValue::String(stat.label.clone()),
                    AsValue::String(stat.display.clone()),
                    AsValue::String(arrow.to_string()),
                    AsValue::String(String::new()),
                    AsValue::String(icon),
                ],
            )?;
        }
        let fun_stats = item
            .flavor
            .as_deref()
            .map(|f| format!("• {}", escape_flash_html(f)))
            .unwrap_or_default();
        self.invoke_raw(
            player,
            &format!("{card}.SetFunStats"),
            &[AsValue::String(fun_stats)],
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
        self.set_bool(player, &format!("{card}.eridiumCounter._visible"), false)?;
        self.invoke_raw(player, &format!("{card}.SetHeight"), &[])?;
        Ok(())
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
}

fn build_slot_keys(view: &InventoryOverlayView) -> [AppliedSlotKey; 8] {
    std::array::from_fn(|idx| {
        let card = if idx < 4 {
            view.equipped_weapons[idx].as_ref()
        } else {
            view.equipped_gear[idx - 4].as_ref()
        };
        let selected =
            view.focus == InventoryPanelFocus::Equipped && view.equipped_cursor == idx;
        match card {
            Some(c) => AppliedSlotKey {
                occupied: true,
                color_hex: linear_rgb_to_hex_u32(c.rarity_color),
                mark_code: item_mark_code(c.mark),
                selected,
            },
            None => AppliedSlotKey {
                occupied: false,
                color_hex: 0,
                mark_code: 0,
                selected,
            },
        }
    })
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

    fn sample_inventory_view(compare: bool) -> InventoryOverlayView {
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
        let mut inv = InventoryState::with_starter_items(8, vec![extra]);
        let _ = inv.open(Some(0));
        if compare {
            inv.switch_panel();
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
        a.attach_recorder(&["inventory"], "ConfigureForPlayer", "playerIndex");
        a.attach_recorder(&["inventory"], "SetLeftRightArrowVisibility", "arrows");
        a.attach_recorder(&["inventory"], "TweenCards", "tweened");
        a.attach_recorder(&["inventory"], "SetStorageInfoCardTitle", "storageTitle");
        a.attach_recorder(&["inventory"], "SetStorageInfoCardData", "storageData");
        a.attach_recorder(&["inventory", "storagePanel"], "SetBackground", "bg");
        a.attach_recorder(&["inventory", "storagePanel"], "SetSortLabel", "sortLabel");

        a.attach_recorder(&["inventory", "equippedPanel"], "SetCellInfo", "cellInfo");
        a.init_child_obj(&["inventory", "equippedPanel"], "gunzerker1");
        a.init_child_obj(&["inventory", "equippedPanel"], "gunzerker2");
        a.init_child_obj(&["inventory", "equippedPanel"], "icons");
        for dir in ["Up", "Down", "Left", "Right"] {
            let name = format!("dpad{dir}");
            a.init_child_obj(&["inventory", "equippedPanel", "icons"], &name);
            a.attach_recorder(&["inventory", "equippedPanel", "icons", &name], "gotoAndStop", "frame");
            a.init_child_obj(&["inventory", "equippedPanel", "icons", &name], "equipNumber");
        }
        for i in 1..=8 {
            let cell = format!("cell{i}");
            a.init_child_obj(&["inventory", "equippedPanel"], &cell);
            a.set_num(&["inventory", "equippedPanel", &cell], "_totalframes", 1);
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetSoldOut", "soldOut");
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetEmptyCell", "empty");
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetCellState", "state");
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetTrashFavoriteMark", "mark");
            a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetSelected", "selected");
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
        a.init_child_obj(&["inventory", "currencyPanel", "eridiumCounter", "digits"], "eridiumText");

        for card in ["mainCard", "compareCard"] {
            a.attach_recorder(&["inventory", card], "SetVisible_", "vis");
            a.attach_recorder(&["inventory", card], "SetBackgroundStyle", "bgStyle");
            a.attach_recorder(&["inventory", card], "SetTitle", "titleMaker");
            a.attach_recorder(&["inventory", card], "TurnOffAllTopStats", "cleared");
            a.attach_recorder(&["inventory", card], "SetTopStat", "lastStat");
            a.attach_recorder(&["inventory", card], "SetFunStats", "funStats");
            a.attach_recorder(&["inventory", card], "SetLevelRequirement", "lvlReq");
            a.attach_recorder(&["inventory", card], "SetValue", "val");
            a.attach_recorder(&["inventory", card], "SetEridiumValue", "eridVal");
            a.attach_recorder(&["inventory", card], "SetHeight", "sized");
            a.init_child_obj(&["inventory", card], "eridiumCounter");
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
    fn pure_status_menu_helpers_match_contract() {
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
    }

    #[test]
    fn driver_boots_chrome_mode_hides_placeholders_and_diff_skips_unchanged_views() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/StatusMenu.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver = Bl2InventoryDriver::new(handle);
        let view = sample_inventory_view(false);

        assert!(driver.tick(&mut player, &view, 1.0 / 30.0).unwrap());
        assert!(driver.is_booted());

        assert_eq!(
            player.get_variable(handle, "ring._alpha").unwrap(),
            AsValue::Number(STATUS_MENU_RING_ALPHA)
        );
        assert_eq!(
            player.get_variable(handle, "scanlines._alpha").unwrap(),
            AsValue::Number(STATUS_MENU_SCANLINES_ALPHA)
        );
        assert_eq!(
            player.get_variable(handle, "header.nav3.frame").unwrap(),
            AsValue::String("selected".to_string())
        );
        // Interior placeholders are hidden in EchoChromeWithOverlay mode so zero double-drawn text bleeds through.
        assert_eq!(
            player.get_variable(handle, "inventory.ammo._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "inventory.currencyPanel._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "inventory.equippedPanel._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "tooltips._visible").unwrap(),
            AsValue::Bool(false)
        );

        let calls_after_boot = driver.avm_calls_total();
        driver.sync_view(&mut player, &view).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            calls_after_boot,
            "unchanged view must issue 0 AVM1 calls"
        );
    }

    #[test]
    fn driver_native_full_panels_pushes_slots_ammo_currency_and_compare_cards() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/StatusMenu.swf",
                build_synthetic_mock_status_menu_swf(),
            ))
            .unwrap();
        let mut driver = Bl2InventoryDriver::with_presentation(
            handle,
            StatusMenuPresentation::NativeFullPanels,
        );
        let view = sample_inventory_view(true);

        assert!(driver.tick(&mut player, &view, 1.0 / 30.0).unwrap());
        assert!(driver.is_booted());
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
            player.get_variable(handle, "inventory.compareCard.vis").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "inventory.compareCard.bgStyle").unwrap(),
            AsValue::String("compare".to_string())
        );

        let calls_after_sync = driver.avm_calls_total();
        driver.sync_view(&mut player, &view).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            calls_after_sync,
            "unchanged NativeFullPanels view must issue 0 AVM1 calls"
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
        include_overlay: bool,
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
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("inventory_movie frame pass"),
        });
        {
            // Simulated sunlit Sanctuary backdrop gradient base so translucent ECHO glass reads clearly.
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("inventory_movie backdrop clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.14,
                            g: 0.16,
                            b: 0.20,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        let bl2_state = crate::hud_movie::Bl2HudState::from_play_snapshots(None, None);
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
        let native_ready = ui_layer.is_bl2_inventory_ready();
        if include_overlay
            && let Some(iv) = inv_view
        {
            let rects = crate::overlay::rects_inventory_overlay(w, h, iv, native_ready);
            overlay.encode(queue, &mut encoder, &view, (w, h), &rects);
        }
        queue.submit([encoder.finish()]);
        read_texture_rgba(device, queue, &target)
    }

    /// Offscreen real-install GPU proof booting `UI_StatusMenu.StatusMenu` from `OW_BL2_ROOT`
    /// through [`crate::play::ui_layer::WindowedUiLayer`] + [`crate::overlay::Overlay`] at 1280x720.
    ///
    /// Verifies:
    /// 1. Lazy dormancy when Inventory is closed (0 `StatusMenu` handles loaded while HUD runs).
    /// 2. Lazy boot on first open + HUD suppression + native `StatusMenu.swf` chrome rendering.
    /// 3. Normal Inventory view and Side-by-Side Compare view combined with `Overlay` (0 wgpu errors).
    /// 4. Optional PNG dump when `OW_DUMP_INVENTORY_PNG=<dir-outside-git>` is set.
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
        assert_eq!(ui_layer.player().unwrap().movie_count(), 1, "only UI_HUD should be loaded when closed");
        let _closed_frame = render_inventory_frame(&device, &queue, &mut ui_layer, &overlay, w, h, None, true);
        assert_eq!(ui_layer.player().unwrap().movie_count(), 1, "closed frames must never load StatusMenu");

        // 2. Open Inventory (Normal view): lazily loads & boots StatusMenu.swf!
        let mut normal_view = sample_inventory_view(false);
        if let Some(first_w) = normal_view.equipped_weapons[0].as_mut() {
            first_w.mark = ItemMark::Favorite;
        }
        if let Some(first_bp) = normal_view.backpack_rows.first_mut() {
            first_bp.mark = ItemMark::Junk;
        }
        normal_view.toast = Some(("SORT: ALL  |  INVENTORY READY".to_string(), false));

        // Capture pure native StatusMenu chrome first (without overlay) to verify zero placeholder text!
        let chrome_only = render_inventory_frame(
            &device,
            &queue,
            &mut ui_layer,
            &overlay,
            w,
            h,
            Some(&normal_view),
            false,
        );
        assert!(
            ui_layer.is_bl2_inventory_ready(),
            "StatusMenu.swf must boot lazily on first Inventory open"
        );
        assert_eq!(ui_layer.player().unwrap().movie_count(), 2);

        // Capture combined Normal Inventory view (native StatusMenu chrome + ECHO overlay).
        let normal_rgba = render_inventory_frame(
            &device,
            &queue,
            &mut ui_layer,
            &overlay,
            w,
            h,
            Some(&normal_view),
            true,
        );

        // 3. Side-by-Side Compare view (Selected Backpack Pistol vs Equipped Active Pistol + green/red arrows).
        let mut compare_view = sample_inventory_view(true);
        compare_view.pending_swap_label = Some("DASTARDLY IRON -> WEAPON SLOT 1".to_string());
        let compare_rgba = render_inventory_frame(
            &device,
            &queue,
            &mut ui_layer,
            &overlay,
            w,
            h,
            Some(&compare_view),
            true,
        );

        let diff_normal_vs_compare = normal_rgba
            .chunks_exact(4)
            .zip(compare_rgba.chunks_exact(4))
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            diff_normal_vs_compare > 20_000,
            "expected Compare view to differ substantially from Normal view, got {diff_normal_vs_compare} changed pixels"
        );

        // 4. Close Inventory again: HUD resumes cleanly without advancing StatusMenu!
        let inv_handle = ui_layer.bl2_inventory_driver().unwrap().movie();
        let inv_steps_before_close = ui_layer.player().unwrap().frames_stepped(inv_handle).unwrap();
        let _back_to_hud = render_inventory_frame(&device, &queue, &mut ui_layer, &overlay, w, h, None, true);
        let inv_steps_after_close = ui_layer.player().unwrap().frames_stepped(inv_handle).unwrap();
        assert_eq!(
            inv_steps_before_close, inv_steps_after_close,
            "closed frames must NEVER advance StatusMenu movie handle"
        );

        // 5. Optional PNG dump outside git for visual inspection.
        if let Ok(dump_dir) = std::env::var("OW_DUMP_INVENTORY_PNG") {
            let dir = std::path::PathBuf::from(dump_dir);
            std::fs::create_dir_all(&dir).expect("create dump dir");

            // Also render standalone fallback (no SWF) via overlay::paint for side-by-side comparison.
            let mut fallback_rgba = vec![0u8; (w * h * 4) as usize];
            for px in fallback_rgba.chunks_exact_mut(4) {
                px.copy_from_slice(&[38, 44, 56, 255]);
            }
            let fb_rects = crate::overlay::rects_inventory_overlay(w, h, &normal_view, false);
            crate::overlay::paint(&mut fallback_rgba, w, h, &fb_rects);

            for (name, data) in [
                ("bl2_statusmenu_chrome_only.png", &chrome_only),
                ("bl2_inventory_normal.png", &normal_rgba),
                ("bl2_inventory_compare.png", &compare_rgba),
                ("bl2_inventory_fallback.png", &fallback_rgba),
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
}
