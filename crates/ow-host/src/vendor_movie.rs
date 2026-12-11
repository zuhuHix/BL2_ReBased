//! Owner: lane MENU-VP1 (`lane/menu-vp1-native-vendor-and-pause-movies`).
//! Native Borderlands 2 Scaleform `UI_VendingMachine.VendingMachineInterface` +
//! `UI_TwoPanelInterface.TwoPanelInterface` movie driver for `ow-host` over embedded Ruffle 0.7.1
//! (`crate::ui::RuffleMoviePlayer`) using `ow_assets::swf_movie::VendingMachineSwfBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built cleanly from direct local observation of
//! `UI_VendingMachine.VendingMachineInterface` and `UI_TwoPanelInterface.TwoPanelInterface` SWFs
//! and `tools/hud_overlay/vending_movie.js`:
//! - Root (`1280x720`, 2 frames): `ring`, `vendingMachine` (`iotd`, `ammo`, `credits`, `eridium`,
//!   `healthBar`, `shieldBar`, `feedback`, `scanlines`), `sway`, and `twoPanelInterface`
//!   (or `owTPI.main` loaded via `loadMovie` when nested library imports are unresolved in Ruffle).
//! - `twoPanelInterface` (`TwoPanelInterface`): `SetHeader(frame, title)`,
//!   `SetNavHeaderIconCount(count)`, `SetActiveTab(side)`, `SetTooltipText(html)`,
//!   `SetStorageInfoCardTitle`, `SetStorageInfoCardData`, `header` (`HeaderNavBar`: `SetTitle`,
//!   `leftIcon`, `middleIcon`, `rightIcon`, `pcCloseButton`), `storagePanel` (`StoragePanel`:
//!   `SetBackground`, `SetSortLabel`, `SetEmptyPanelWidget`, `list`, `moreUp`, `moreDown`,
//!   `pcSortButton`), `mainCard` (`ItemCard`), `compareCard`, `playerPanel`, `tooltipsWrapper`.
//! - `vendingMachine.iotd` (`ItemOfTheDayPanel`): `SetBackground`, `SetLocalizedStrings`,
//!   `SetTimeRemaining`, `SetCellStatus`, `SetSelected`, `cell` (`SetEmptyCell`, `SetSoldOut`,
//!   `SetRarityColor`).
//! - `vendingMachine.credits` (`Value`: `SetLanguageExt`, `SetValue`), `vendingMachine.eridium`
//!   (`SetValue`), and `vendingMachine.feedback` (`Feedback`: `Trigger(frame, label)`).
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Clip paths, frame labels (`"weapons"`, `"ammo"`, `"medicine"`, `"eridium"`, `"left"`,
//!   `"middle"`, `"right"`, `"purchased"`, `"sold"`, `"bad"`), and AS2 class method names were
//!   observed directly on the installed BL2 SWFs.
//! - All host presentation/layout calibrations (scroll window size `8`, affordability alpha `45`,
//!   3D tilt fallback `7.24 deg`, ring/scanlines opacity `32`/`9`, fallback normalized click rects,
//!   and item card stat projection from [`crate::vendors::VendorOverlayView`]) are **UNVERIFIED**
//!   in the running game.
//! - Per `AGENTS.md` rule 1, no game-derived item names, weapon prose, or SWF bytes are embedded
//!   in this module; unit tests use clean-room synthetic SWFs only (rule 9).

use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory_movie::escape_flash_html;
use crate::inventory_movie::status_tabs::point_in_rect;
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};
use crate::vendors::{VendorOverlayView, VendorRowView, VendorTab};

/// Clean-room type alias for [`VendorOverlayView`] consumed by [`Bl2VendorMovieDriver`].
pub type VendorView = VendorOverlayView;

/// Clean-room verification record note for this module.
pub const VENDOR_MOVIE_RECORD: &str =
    "observed UI_VendingMachine.VendingMachineInterface + UI_TwoPanelInterface.TwoPanelInterface; tools/hud_overlay/vending_movie.js; UNVERIFIED in running game";

/// Reference stage width in pixels matching `VendingMachineInterface.swf` (`1280x720`).
pub const VENDOR_STAGE_WIDTH: f64 = 1280.0;

/// Reference stage height in pixels matching `VendingMachineInterface.swf` (`1280x720`).
pub const VENDOR_STAGE_HEIGHT: f64 = 720.0;

/// Maximum pre-warm frames stepped at 24/30 fps while booting `VendingMachineInterface.swf`
/// (`UNVERIFIED` host bound).
pub const VENDOR_PREWARM_FRAMES: u32 = 32;

/// Default settle frames stepped after boot or state changes before returning to 0-render idle
/// caching (`UNVERIFIED` host choice).
pub const VENDOR_SETTLE_FRAMES: u8 = 4;

/// Default Y-axis 3D tilt in degrees matching `StatusMenu` when the movie reports zero `_yrotation`
/// (`UNVERIFIED` host calibration).
pub const DEFAULT_VENDOR_Y_ROTATION_DEG: f64 = 7.24;

/// Maximum visible rows rendered inside the vendor scrollable list panel (`UNVERIFIED` host layout).
pub const VENDOR_VISIBLE_ROWS: usize = 8;

/// Maximum frames stepped while waiting for standalone `TwoPanelInterface.swf` (`owTPI`) to load
/// in Ruffle (`tools/hud_overlay/vending_movie.js:213-219`; `UNVERIFIED` host bound).
const VENDOR_TPI_BOOT_FRAMES: u32 = 24;

/// Maximum frames stepped while waiting for `SharedWillowComponents.swf` (`owIcons`) to attach
/// `item card - weapon type` (`tools/hud_overlay/vending_movie.js:220-227`; `UNVERIFIED` host bound).
const VENDOR_ICONS_BOOT_FRAMES: u32 = 12;

/// Vertical pixel gap between dynamically attached `inventory - cell` rows (`vending_movie.js`; `UNVERIFIED`).
const VENDOR_ROW_GAP: f64 = 2.0;

/// Fraction of cell height filled by the centered rarity-tinted type icon (`vending_movie.js`; `UNVERIFIED`).
const VENDOR_ICON_FILL: f64 = 0.72;

/// Horizontal shift applied to `owTPI.main.mainCard._x` so the Item Card sits cleanly left of
/// `storagePanel` with a ~15 px gap and zero overlap (`UNVERIFIED` host layout calibration).
const VENDOR_CARD_SHIFT_X: f64 = -170.0;

/// Maximum Credits value pushed into `vendingMachine.credits` (`digit1..digit8`; `UNVERIFIED`).
pub const MAX_VENDOR_DISPLAY_CREDITS: u32 = 99_999_999;

/// Opacity (`_alpha`) applied to `ring` and `scanlines` (`UNVERIFIED` host calibration).
const VENDOR_RING_ALPHA: f64 = 32.0;
const VENDOR_SCANLINES_ALPHA: f64 = 9.0;

/// Opacity (`_alpha`) applied to unaffordable or sold-out rows (`UNVERIFIED` host calibration).
const UNAFFORDABLE_ROW_ALPHA: f64 = 45.0;

/// Universal footer tooltip text colour and size (`#A4E8F3` at `SIZE="15"`, matching StatusMenu;
/// layout inside VendingMachineInterface remains `UNVERIFIED`).
const TOOLTIP_COLOR: &str = "#A4E8F3";
const TOOLTIP_SIZE: u32 = 15;

/// Row text colours (`UNVERIFIED` host palette).
const ROW_SELECTED_COLOR: &str = "#FFD100";
const ROW_NORMAL_COLOR: &str = "#E6F2FA";
const ROW_DIMMED_COLOR: &str = "#8A929A";
const ROW_PRICE_ERROR_COLOR: &str = "#E84848";

/// Fallback `1280x720` hit-test geometry used only when a synthetic mock SWF has no vector shapes
/// for `getBounds(_root)` (`UNVERIFIED` host layout calibration).
const FALLBACK_TAB_SELL_RECT: [f32; 4] = [310.0, 62.0, 445.0, 108.0];
const FALLBACK_TAB_BUY_RECT: [f32; 4] = [455.0, 62.0, 590.0, 108.0];
const FALLBACK_TAB_BUYBACK_RECT: [f32; 4] = [600.0, 62.0, 735.0, 108.0];
const FALLBACK_CLOSE_RECT: [f32; 4] = [1165.0, 56.0, 1230.0, 104.0];
const FALLBACK_IOTD_RECT: [f32; 4] = [78.0, 148.0, 342.0, 354.0];
const FALLBACK_LIST_X0: f32 = 665.0;
const FALLBACK_LIST_X1: f32 = 1140.0;
const FALLBACK_LIST_Y0: f32 = 152.0;
const FALLBACK_LIST_ROW_PITCH: f32 = 58.0;
const FALLBACK_LIST_ROW_HEIGHT: f32 = 52.0;

// ------------------------------------------------------------------------------------------------ public enums & structs

/// Machine visual theme mapped to BL2's `HeaderNavBar` / `StoragePanel` / `ItemOfTheDayPanel`
/// frame labels (`"weapons"`, `"ammo"`, `"medicine"`, `"eridium"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorShopTheme {
    Weapons,
    Ammo,
    Health,
    BlackMarket,
}

impl VendorShopTheme {
    /// Observed Scaleform frame label for `SetHeader`, `SetBackground`, and `iotd.SetBackground`.
    pub const fn frame_label(self) -> &'static str {
        match self {
            VendorShopTheme::Weapons => "weapons",
            VendorShopTheme::Ammo => "ammo",
            VendorShopTheme::Health => "medicine",
            VendorShopTheme::BlackMarket => "eridium",
        }
    }

    /// Infers the shop theme from `VendorOverlayView::shop_kind_label` (`UNVERIFIED` host mapping).
    pub fn from_shop_kind_label(label: &str) -> Self {
        let upper = label.to_ascii_uppercase();
        if upper.contains("BLACK MARKET") || upper.contains("ERIDIUM") {
            VendorShopTheme::BlackMarket
        } else if upper.contains("AMMO") || upper.contains("GRENADE") {
            VendorShopTheme::Ammo
        } else if upper.contains("HEALTH") || upper.contains("MED") || upper.contains("SHIELD") {
            VendorShopTheme::Health
        } else {
            VendorShopTheme::Weapons
        }
    }
}

/// Active tab displayed in the native `TwoPanelInterface` header (`Buy`, `BuyBack`, `Sell`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorMovieTab {
    Buy,
    BuyBack,
    Sell,
}

impl VendorMovieTab {
    /// Observed `HeaderNavBar.SetActiveTab(_side)` argument (`tools/hud_overlay/vending_movie.js`).
    pub const fn header_side(self) -> &'static str {
        match self {
            VendorMovieTab::Sell => "left",
            VendorMovieTab::Buy => "middle",
            VendorMovieTab::BuyBack => "right",
        }
    }

    /// Concise tab heading displayed in `TwoPanelInterface.SetHeader`.
    pub const fn header_title(self) -> &'static str {
        match self {
            VendorMovieTab::Buy => "BUY",
            VendorMovieTab::BuyBack => "BUY BACK",
            VendorMovieTab::Sell => "SELL",
        }
    }
}

impl From<VendorTab> for VendorMovieTab {
    fn from(tab: VendorTab) -> Self {
        match tab {
            VendorTab::Buy => VendorMovieTab::Buy,
            VendorTab::Sell => VendorMovieTab::Sell,
        }
    }
}

/// Interactive click action returned by [`Bl2VendorMovieDriver::hit_test_click`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorClickAction {
    SelectTab(VendorMovieTab),
    SelectRow(usize),
    SelectFeatured,
    Close,
}

/// One projected `1280x720` stage-space hitbox tracked by [`Bl2VendorMovieDriver`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VendorHitRect {
    pub action: VendorClickAction,
    pub screen_rect: [f32; 4],
}

/// Diagnostic summary of clips discovered during [`Bl2VendorMovieDriver::boot`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VendorBootReport {
    pub has_vending_machine: bool,
    pub has_two_panel_interface: bool,
    pub has_iotd: bool,
    pub has_header: bool,
    pub has_currency: bool,
    pub has_item_card: bool,
}

// ------------------------------------------------------------------------------------------------ pure helpers

/// Converts linear RGB `[r, g, b]` (`0.0..=1.0`) to a packed `0xRRGGBB` colour integer for
/// Scaleform `SetRarityColor` / `ItemCard.SetTitle`.
pub fn rgb_f32_to_hex_u32(rgb: [f32; 3]) -> u32 {
    let ch = |c: f32| -> u32 {
        if !c.is_finite() {
            return 255;
        }
        ((c.clamp(0.0, 1.0) * 255.0).round() as i32).clamp(0, 255) as u32
    };
    (ch(rgb[0]) << 16) | (ch(rgb[1]) << 8) | ch(rgb[2])
}

/// Formats a `0xRRGGBB` colour integer as `#RRGGBB`.
pub fn hex_u32_to_css(hex: u32) -> String {
    format!("#{:06X}", hex & 0x00FF_FFFF)
}

/// Formats a row price string with its currency symbol (e.g. `"$140"`, `"ERID 4"`, or `"SOLD OUT"`).
pub fn format_vendor_price(row: &VendorRowView) -> String {
    if row.sold_out {
        return "SOLD OUT".to_string();
    }
    let price = row.price.max(0);
    if row.currency_symbol.is_empty() {
        format!("${price}")
    } else {
        format!("{}{price}", row.currency_symbol)
    }
}

/// Infers the BL2 `item card - weapon type` frame label (`"Pistol"`, `"SMG"`, `"ar"`, `"Shotgun"`,
/// `"Sniper"`, `"Rocket"`, `"Shield"`, `"Grenade"`, `"health"`) for a vendor row from its title,
/// subtitle, and machine theme (`tools/hud_overlay/vending_movie.js:39-50`; `UNVERIFIED` stand-in).
pub fn vendor_row_icon_frame(row: &VendorRowView, theme: VendorShopTheme) -> Option<&'static str> {
    let hay = format!(
        "{} {}",
        row.title.to_ascii_lowercase(),
        row.subtitle.to_ascii_lowercase()
    );
    if hay.contains("pistol") || hay.contains("repeater") || hay.contains("revolver") {
        Some("Pistol")
    } else if hay.contains("smg") || hay.contains("submachine") {
        Some("SMG")
    } else if hay.contains("shotgun") {
        Some("Shotgun")
    } else if hay.contains("sniper") {
        Some("Sniper")
    } else if hay.contains("launcher") || hay.contains("rocket") {
        Some("Rocket")
    } else if hay.contains("assault") || hay.contains("rifle") {
        Some("ar")
    } else if hay.contains("shield") {
        Some("Shield")
    } else if hay.contains("grenade") {
        Some("Grenade")
    } else if hay.contains("health")
        || hay.contains("medkit")
        || hay.contains("medical")
        || hay.contains("medicine")
        || hay.contains("vial")
        || hay.contains("insta")
    {
        Some("health")
    } else {
        match theme {
            VendorShopTheme::Weapons => Some("Pistol"),
            VendorShopTheme::Ammo => Some("Grenade"),
            VendorShopTheme::Health => Some("health"),
            VendorShopTheme::BlackMarket => Some("Pistol"),
        }
    }
}

/// Computes the top row index of a scrolling window of `visible_slots` rows keeping `selected`
/// visible (`UNVERIFIED` host list scrolling).
pub fn vendor_scroll_top(
    row_count: usize,
    selected: usize,
    previous_top: usize,
    visible_slots: usize,
) -> usize {
    if visible_slots == 0 || row_count == 0 {
        return 0;
    }
    let max_top = row_count.saturating_sub(visible_slots);
    let mut top = previous_top.min(max_top);
    let sel = selected.min(row_count.saturating_sub(1));
    if sel < top {
        top = sel;
    } else if sel >= top.saturating_add(visible_slots) {
        top = sel.saturating_add(1).saturating_sub(visible_slots);
    }
    top
}

/// Formats the universal `#A4E8F3` `SIZE="15"` footer tooltip HTML bar for the vending screen
/// (`UNVERIFIED` host wording).
pub fn format_vendor_tooltip_html(tab: VendorMovieTab, toast: Option<&str>) -> String {
    let action_label = match tab {
        VendorMovieTab::Buy => "[Enter] Buy / Sell",
        VendorMovieTab::BuyBack => "[Enter] Buy Back",
        VendorMovieTab::Sell => "[Enter] Buy / Sell",
    };
    let bar = match toast.filter(|t| !t.trim().is_empty()) {
        Some(msg) => format!(
            "{msg}   |   {action_label}   [Q] Switch Tab   [Escape] Close"
        ),
        None => format!("{action_label}   [Q] Switch Tab   [Escape] Close"),
    };
    format!(
        "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}</font></p>",
        escape_flash_html(&bar)
    )
}

/// Formats one scrollable vendor row's HTML label with rarity tint, selection highlight, and
/// affordability / sold-out styling (`UNVERIFIED` host layout).
pub fn format_vendor_row_html(row: &VendorRowView, selected: bool) -> String {
    let title_color = if selected {
        ROW_SELECTED_COLOR
    } else if row.sold_out || !row.affordable {
        ROW_DIMMED_COLOR
    } else {
        ROW_NORMAL_COLOR
    };
    let price_color = if row.sold_out {
        ROW_DIMMED_COLOR
    } else if !row.affordable {
        ROW_PRICE_ERROR_COLOR
    } else if selected {
        ROW_SELECTED_COLOR
    } else {
        ROW_NORMAL_COLOR
    };
    let price_str = format_vendor_price(row);
    format!(
        "<font face=\"$WillowBody\" size=\"15\" color=\"{title_color}\">{}</font>  <font face=\"$WillowBody\" size=\"14\" color=\"{price_color}\">{}</font>",
        escape_flash_html(&row.title),
        escape_flash_html(&price_str),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VendorSyncKey {
    view_hash: u64,
    player_eridium: u32,
    tab: VendorMovieTab,
}

fn hash_vendor_row(h: &mut u64, row: &VendorRowView) {
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(h, row.title.as_bytes());
    mix(h, &[0xff]);
    mix(h, row.subtitle.as_bytes());
    mix(h, &[0xff]);
    mix(h, row.rarity_name.as_bytes());
    mix(h, &[0xff]);
    for c in row.rarity_color {
        mix(h, &c.to_bits().to_le_bytes());
    }
    mix(h, &row.price.to_le_bytes());
    mix(h, row.currency_symbol.as_bytes());
    mix(
        h,
        &[
            u8::from(row.featured),
            u8::from(row.sold_out),
            u8::from(row.affordable),
        ],
    );
}

fn hash_vendor_view(view: &VendorOverlayView) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, view.vendor_name.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, view.shop_kind_label.as_bytes());
    mix(&mut h, &[0xff]);
    mix(
        &mut h,
        &[match view.tab {
            VendorTab::Buy => 1,
            VendorTab::Sell => 2,
        }],
    );
    mix(&mut h, &(view.selected_index as u64).to_le_bytes());
    mix(&mut h, &view.player_money.to_le_bytes());
    mix(&mut h, view.countdown_text.as_bytes());
    mix(&mut h, &[0xff]);
    if let Some(ref feat) = view.featured {
        mix(&mut h, &[1]);
        hash_vendor_row(&mut h, feat);
    } else {
        mix(&mut h, &[0]);
    }
    mix(&mut h, &(view.rows.len() as u64).to_le_bytes());
    for row in &view.rows {
        hash_vendor_row(&mut h, row);
    }
    if let Some(ref toast) = view.toast {
        mix(&mut h, &[1, u8::from(view.toast_is_error)]);
        mix(&mut h, toast.as_bytes());
    } else {
        mix(&mut h, &[0]);
    }
    h
}

// ------------------------------------------------------------------------------------------------ Bl2VendorMovieDriver

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native Vending Machine movies
/// (`UI_VendingMachine.VendingMachineInterface` + `UI_TwoPanelInterface.TwoPanelInterface`)
/// running inside [`RuffleMoviePlayer`].
pub struct Bl2VendorMovieDriver {
    movie: MovieHandle,
    booted: bool,
    boot_report: VendorBootReport,
    tpi_prefix: Option<String>,
    icons_ready: bool,
    card_home_x: Option<f64>,
    tilt: Menu3dTilt,
    player_eridium: u32,
    tab_override: Option<VendorMovieTab>,
    list_top: usize,
    row_serial: u64,
    drawn_row_clips: Vec<(usize, String)>,
    drawn_icon_clips: Vec<String>,
    last_toast: Option<(String, bool)>,
    hit_rects: Vec<VendorHitRect>,
    last_sync_key: Option<VendorSyncKey>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2VendorMovieDriver {
    /// Creates a new driver bound to a loaded `UI_VendingMachine/VendingMachineInterface.swf`
    /// [`MovieHandle`].
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            boot_report: VendorBootReport::default(),
            tpi_prefix: None,
            icons_ready: false,
            card_home_x: None,
            tilt: Menu3dTilt::from_movie_pose(
                DEFAULT_VENDOR_Y_ROTATION_DEG,
                VENDOR_STAGE_WIDTH * 0.5,
                VENDOR_STAGE_HEIGHT * 0.5,
            ),
            player_eridium: 0,
            tab_override: None,
            list_top: 0,
            row_serial: 0,
            drawn_row_clips: Vec::new(),
            drawn_icon_clips: Vec::new(),
            last_toast: None,
            hit_rects: Vec::new(),
            last_sync_key: None,
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] driven by this Vending Machine driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once [`Self::boot`] has succeeded.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Clip availability detected during [`Self::boot`].
    pub const fn boot_report(&self) -> VendorBootReport {
        self.boot_report
    }

    /// Resolved `TwoPanelInterface` clip path prefix (`"owTPI.main"` on real BL2 SWFs,
    /// `"twoPanelInterface"` on synthetic mocks, or `None` when absent).
    pub fn tpi_prefix(&self) -> Option<&str> {
        self.tpi_prefix.as_deref()
    }

    /// Current stage-space 3D perspective tilt matching `StatusMenu` (`1280x720`).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// True while booting or settling before returning to 0-render idle caching.
    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Current top index of the visible scrollable item list window.
    pub const fn list_top(&self) -> usize {
        self.list_top
    }

    /// Currently projected `1280x720` stage-space hitboxes.
    pub fn hit_rects(&self) -> &[VendorHitRect] {
        &self.hit_rects
    }

    /// Updates the player's Eridium balance pushed into `vendingMachine.eridium`.
    pub fn set_player_eridium(&mut self, eridium: u32) {
        self.player_eridium = eridium;
    }

    /// Optionally overrides the displayed tab (e.g. to render `VendorMovieTab::BuyBack`).
    pub fn set_active_tab_override(&mut self, tab: Option<VendorMovieTab>) {
        self.tab_override = tab;
    }

    /// Boots `VendingMachineInterface.swf` safely, stepping frames within [`VENDOR_PREWARM_FRAMES`],
    /// detecting `vendingMachine`, `twoPanelInterface` (or loading `owTPI` when nested imports are
    /// unresolved in Ruffle), `iotd`, `header`, currency counters, and `mainCard` gracefully without
    /// panicking if any clip is absent in synthetic mocks.
    pub fn boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<VendorBootReport, MovieError> {
        if self.booted {
            return Ok(self.boot_report);
        }

        let mut loaded_ok = false;
        for _ in 0..VENDOR_PREWARM_FRAMES {
            let total = self.get_number(player, "_totalframes")?;
            let loaded = self.get_number(player, "_framesloaded")?;
            if total.is_finite() && total > 0.0 && loaded.is_finite() && loaded >= total {
                loaded_ok = true;
                break;
            }
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        if !loaded_ok {
            return Err(MovieError::Backend(
                "VendingMachineInterface movie did not finish loading frames within boot budget"
                    .to_string(),
            ));
        }

        // Advance at least to frame 2 on a multi-frame movie so frame-2 `twoPanelInterface` is placed.
        let total = self.get_number(player, "_totalframes")?;
        if total.is_finite() && total >= 2.0 {
            let cur = self.get_number(player, "_currentframe")?;
            if !cur.is_finite() || cur < 2.0 {
                let _ = self.invoke_raw(player, "gotoAndStop", &[AsValue::Number(2.0)]);
                let _ = player.advance(self.movie, 1.0 / 24.0)?;
            }
        }

        let has_vm = self.clip_exists(player, "vendingMachine")?;
        let has_iotd = has_vm && self.clip_exists(player, "vendingMachine.iotd")?;
        let has_currency = has_vm
            && (self.clip_exists(player, "vendingMachine.credits")?
                || self.clip_exists(player, "vendingMachine.eridium")?);

        // Prefer a fully hydrated `twoPanelInterface` (both `storagePanel.list` and
        // `mainCard.titleLine` present). On real BL2 `VendingMachineInterface.swf`, Ruffle does
        // not resolve nested imports inside the placed `twoPanelInterface` stub, so hide it and
        // load `../UI_TwoPanelInterface/TwoPanelInterface.swf` standalone into `owTPI`
        // (`tools/hud_overlay/vending_movie.js:213-227`).
        let mut tpi_prefix: Option<String> = None;
        if self.clip_exists(player, "twoPanelInterface.storagePanel.list")?
            && self.clip_exists(player, "twoPanelInterface.mainCard.titleLine")?
        {
            tpi_prefix = Some("twoPanelInterface".to_string());
        } else if self.clip_exists(player, "owTPI.main.storagePanel.list")?
            && self.clip_exists(player, "owTPI.main.mainCard.titleLine")?
        {
            tpi_prefix = Some("owTPI.main".to_string());
        } else if self.clip_exists(player, "twoPanelInterface")? {
            let _ = self.set_bool(player, "twoPanelInterface._visible", false);
            let _ = self.invoke_raw(
                player,
                "createEmptyMovieClip",
                &[AsValue::String("owTPI".to_string()), AsValue::Number(5000.0)],
            );
            let _ = self.invoke_raw(
                player,
                "owTPI.loadMovie",
                &[AsValue::String(
                    "../UI_TwoPanelInterface/TwoPanelInterface.swf".to_string(),
                )],
            );
            for _ in 0..VENDOR_TPI_BOOT_FRAMES {
                let _ = player.advance(self.movie, 1.0 / 24.0)?;
                if self.clip_exists(player, "owTPI.main.storagePanel.list")?
                    && self.clip_exists(player, "owTPI.main.mainCard.titleLine")?
                {
                    let main_tf = self.get_number(player, "owTPI.main._totalframes")?;
                    let main_cf = self.get_number(player, "owTPI.main._currentframe")?;
                    let main_settled =
                        !main_tf.is_finite() || main_tf <= 1.0 || (main_cf.is_finite() && main_cf >= main_tf);
                    if main_settled {
                        tpi_prefix = Some("owTPI.main".to_string());
                        break;
                    }
                }
            }
            if tpi_prefix.is_none()
                && self.clip_exists(player, "owTPI.main.storagePanel.list")?
                && self.clip_exists(player, "owTPI.main.mainCard.titleLine")?
            {
                tpi_prefix = Some("owTPI.main".to_string());
            }
            if tpi_prefix.is_none() {
                // Synthetic mock without external `TwoPanelInterface.swf`: restore placed clip.
                let _ = self.invoke_raw(player, "owTPI.removeMovieClip", &[]);
                let _ = self.set_bool(player, "twoPanelInterface._visible", true);
                if self.clip_exists(player, "twoPanelInterface.storagePanel")?
                    || self.clip_exists(player, "twoPanelInterface.header")?
                    || self.clip_exists(player, "twoPanelInterface.mainCard")?
                {
                    tpi_prefix = Some("twoPanelInterface".to_string());
                }
            }
        }

        // Guarantee CLIK intro tweens on `owTPI.main` and `vendingMachine` finish before bounds
        // or icon placement (covers both freshly loaded and pre-existing `owTPI.main`).
        if tpi_prefix.as_deref() == Some("owTPI.main") {
            for clip in [
                "owTPI",
                "owTPI.main",
                "owTPI.main.storagePanel",
                "owTPI.main.mainCard",
                "vendingMachine",
                "vendingMachine.iotd",
            ] {
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.tweenEnd"),
                    &[AsValue::Bool(true)],
                );
            }
        }

        // Load `SharedWillowComponents.swf` into `owIcons` so we can attach rarity-tinted
        // `item card - weapon type` icons over each stock cell and Item of the Day.
        self.icons_ready = false;
        if tpi_prefix.as_deref() == Some("owTPI.main") {
            let _ = self.invoke_raw(
                player,
                "createEmptyMovieClip",
                &[
                    AsValue::String("owIcons".to_string()),
                    AsValue::Number(6000.0),
                ],
            );
            let _ = self.invoke_raw(
                player,
                "owIcons.loadMovie",
                &[AsValue::String(
                    "../SharedWillowComponents/SharedWillowComponents.swf".to_string(),
                )],
            );
            for _ in 0..VENDOR_ICONS_BOOT_FRAMES {
                let _ = player.advance(self.movie, 1.0 / 24.0)?;
                let _ = self.invoke_raw(
                    player,
                    "owIcons.attachMovie",
                    &[
                        AsValue::String("item card - weapon type".to_string()),
                        AsValue::String("owProbe".to_string()),
                        AsValue::Number(1.0),
                    ],
                );
                if self.clip_exists(player, "owIcons.owProbe.tintClip")? {
                    let _ = self.invoke_raw(player, "owIcons.owProbe.removeMovieClip", &[]);
                    self.icons_ready = true;
                    break;
                }
                let _ = self.invoke_raw(player, "owIcons.owProbe.removeMovieClip", &[]);
            }
            if !self.icons_ready {
                let _ = self.invoke_raw(player, "owIcons.removeMovieClip", &[]);
            }
        }

        let has_header = match tpi_prefix.as_deref() {
            Some(p) => self.clip_exists(player, &format!("{p}.header"))?,
            None => false,
        };
        let has_item_card = match tpi_prefix.as_deref() {
            Some(p) => self.clip_exists(player, &format!("{p}.mainCard"))?,
            None => false,
        };

        // Soften ring/scanlines and hide unused stock panels gracefully.
        if self.clip_exists(player, "ring")? {
            let _ = self.set_number(player, "ring._alpha", VENDOR_RING_ALPHA);
        }
        if has_vm {
            for clip in [
                "vendingMachine.ammo",
                "vendingMachine.healthBar",
                "vendingMachine.shieldBar",
            ] {
                if self.clip_exists(player, clip)? {
                    let _ = self.set_bool(player, &format!("{clip}._visible"), false);
                }
            }
            if self.clip_exists(player, "vendingMachine.scanlines")? {
                let _ = self.set_number(
                    player,
                    "vendingMachine.scanlines._alpha",
                    VENDOR_SCANLINES_ALPHA,
                );
            }
        }
        if let Some(ref p) = tpi_prefix {
            if p == "owTPI.main" && self.clip_exists(player, "owTPI.dynamicBackgroundClip")? {
                let _ = self.set_bool(player, "owTPI.dynamicBackgroundClip._visible", false);
            }
            for sub in ["compareCard", "playerPanel", "storagePanel.list", "storagePanel.pcSortButton"] {
                let path = format!("{p}.{sub}");
                if self.clip_exists(player, &path)? {
                    let _ = self.set_bool(player, &format!("{path}._visible"), false);
                }
            }
        }

        self.tpi_prefix = tpi_prefix;
        self.boot_report = VendorBootReport {
            has_vending_machine: has_vm,
            has_two_panel_interface: self.tpi_prefix.is_some(),
            has_iotd,
            has_header,
            has_currency,
            has_item_card,
        };
        self.update_3d_tilt(player)?;
        self.booted = true;
        self.settle_frames_remaining = VENDOR_SETTLE_FRAMES;
        self.last_frames_stepped = player.frames_stepped(self.movie).unwrap_or(0);
        Ok(self.boot_report)
    }

    /// Convenience wrapper that updates `player_eridium` and calls [`Self::sync_view`].
    pub fn sync_view_with_currency(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
        player_eridium: u32,
    ) -> Result<bool, MovieError> {
        self.player_eridium = player_eridium;
        self.sync_view(player, view)
    }

    /// Diff-pushes `view` into the booted Vending Machine Scaleform movie.
    ///
    /// Returns `Ok(true)` when state changed and was pushed into AVM1, or `Ok(false)` when
    /// skipped via diff-caching (issuing **0 AVM1 calls** once settled).
    pub fn sync_view(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.boot(player)?;
        }

        let active_tab = self
            .tab_override
            .unwrap_or_else(|| VendorMovieTab::from(view.tab));
        let sync_key = VendorSyncKey {
            view_hash: hash_vendor_view(view),
            player_eridium: self.player_eridium,
            tab: active_tab,
        };

        let state_changed = self.last_sync_key != Some(sync_key);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(false);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        if !state_changed {
            if frame_advanced {
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if self.settle_frames_remaining == 0 {
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets(player, view)?;
                }
            }
            return Ok(false);
        }

        self.sync_view_inner(player, view, active_tab)?;
        self.last_sync_key = Some(sync_key);
        self.settle_frames_remaining = VENDOR_SETTLE_FRAMES;
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player, view)?;
        Ok(true)
    }

    /// Hit-tests normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` against the
    /// active vendor tabs, visible list rows, Item of the Day panel, and close button.
    pub fn hit_test_click(&self, norm_x: f32, norm_y: f32) -> Option<VendorClickAction> {
        if !norm_x.is_finite()
            || !norm_y.is_finite()
            || !(0.0..=1.0).contains(&norm_x)
            || !(0.0..=1.0).contains(&norm_y)
        {
            return None;
        }
        let stage_x = norm_x * (VENDOR_STAGE_WIDTH as f32);
        let stage_y = norm_y * (VENDOR_STAGE_HEIGHT as f32);
        for hit in self.hit_rects.iter().rev() {
            if point_in_rect(stage_x, stage_y, hit.screen_rect) {
                return Some(hit.action);
            }
        }
        None
    }

    // -------------------------------------------------------------------------------------------- internal sync

    fn sync_view_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
        active_tab: VendorMovieTab,
    ) -> Result<(), MovieError> {
        let theme = VendorShopTheme::from_shop_kind_label(&view.shop_kind_label);
        let frame = theme.frame_label();
        let header_title = if view.vendor_name.trim().is_empty() {
            active_tab.header_title().to_string()
        } else {
            format!(
                "{} - {}",
                view.vendor_name.to_ascii_uppercase(),
                active_tab.header_title()
            )
        };

        // 1. Header, hidden stock placeholders & theme tint (`TwoPanelInterface` + `HeaderNavBar` + `StoragePanel`).
        if let Some(tpi) = self.tpi_prefix.clone() {
            if tpi == "owTPI.main" && self.clip_exists(player, "owTPI.dynamicBackgroundClip")? {
                let _ = self.set_bool(player, "owTPI.dynamicBackgroundClip._visible", false);
            }
            for sub in [
                "compareCard",
                "playerPanel",
                "storagePanel.list",
                "storagePanel.pcSortButton",
            ] {
                let path = format!("{tpi}.{sub}");
                if self.clip_exists(player, &path)? {
                    let _ = self.set_bool(player, &format!("{path}._visible"), false);
                }
            }
            let _ = self.invoke_raw(
                player,
                &format!("{tpi}.SetHeader"),
                &[
                    AsValue::String(frame.to_string()),
                    AsValue::String(header_title.clone()),
                ],
            );
            let _ = self.invoke_raw(
                player,
                &format!("{tpi}.SetNavHeaderIconCount"),
                &[AsValue::Number(3.0)],
            );
            let _ = self.invoke_raw(
                player,
                &format!("{tpi}.SetActiveTab"),
                &[AsValue::String(active_tab.header_side().to_string())],
            );
            let _ = self.invoke_raw(
                player,
                &format!("{tpi}.SetStorageInfoCardTitle"),
                &[AsValue::String("STOCK".to_string())],
            );
            let _ = self.invoke_raw(
                player,
                &format!("{tpi}.SetStorageInfoCardData"),
                &[AsValue::String(format!("{} ITEMS", view.rows.len()))],
            );
            if self.clip_exists(player, &format!("{tpi}.header"))? {
                let _ = self.invoke_raw(
                    player,
                    &format!("{tpi}.header.SetTitle"),
                    &[AsValue::String(header_title)],
                );
            }
            if self.clip_exists(player, &format!("{tpi}.storagePanel"))? {
                let _ = self.invoke_raw(
                    player,
                    &format!("{tpi}.storagePanel.SetBackground"),
                    &[AsValue::String(frame.to_string())],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{tpi}.storagePanel.SetSortLabel"),
                    &[AsValue::String(view.shop_kind_label.clone())],
                );
            }
        }

        // 2. Currency counters (`vendingMachine.credits` and `vendingMachine.eridium`).
        if self.boot_report.has_vending_machine {
            let is_black_market = theme == VendorShopTheme::BlackMarket;
            let clamped_cash = view.player_money.min(MAX_VENDOR_DISPLAY_CREDITS);
            if self.clip_exists(player, "vendingMachine.credits")? {
                let _ = self.set_bool(player, "vendingMachine.credits._visible", !is_black_market);
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.credits.SetLanguageExt",
                    &[AsValue::String("INT".to_string())],
                );
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.credits.SetValue",
                    &[AsValue::Number(f64::from(clamped_cash))],
                );
                let _ = self.set_string(
                    player,
                    "vendingMachine.credits.cashText",
                    &format!("${clamped_cash}"),
                );
            }
            if self.clip_exists(player, "vendingMachine.eridium")? {
                let _ = self.set_bool(player, "vendingMachine.eridium._visible", is_black_market);
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.eridium.SetValue",
                    &[AsValue::Number(f64::from(self.player_eridium))],
                );
            }
        }

        // 3. Scrollable item list rows (`{tpi}.storagePanel`) — clears previous dynamic cells + icons first.
        let featured_selected = active_tab == VendorMovieTab::Buy
            && view.featured.is_some()
            && view
                .rows
                .get(view.selected_index)
                .is_some_and(|r| r.featured);
        self.sync_list_rows(player, view, active_tab, theme, featured_selected)?;

        // 4. Item of the Day (`vendingMachine.iotd`) — drawn after `sync_list_rows` so its icon stays in `owIcons`.
        if self.boot_report.has_iotd {
            let _ = self.invoke_raw(
                player,
                "vendingMachine.iotd.SetBackground",
                &[AsValue::String(frame.to_string())],
            );
            let _ = self.invoke_raw(
                player,
                "vendingMachine.iotd.SetLocalizedStrings",
                &[
                    AsValue::String("ITEM OF THE DAY".to_string()),
                    AsValue::String(String::new()),
                ],
            );
            let _ = self.invoke_raw(
                player,
                "vendingMachine.iotd.SetTimeRemaining",
                &[AsValue::String(view.countdown_text.clone())],
            );
            if let Some(ref feat) = view.featured {
                let color_hex = rgb_f32_to_hex_u32(feat.rarity_color);
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.SetCellStatus",
                    &[AsValue::Bool(false), AsValue::Bool(feat.sold_out)],
                );
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.cell.SetEmptyCell",
                    &[AsValue::Bool(false)],
                );
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.cell.SetSoldOut",
                    &[AsValue::Bool(feat.sold_out)],
                );
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.cell.SetRarityColor",
                    &[AsValue::Number(f64::from(color_hex))],
                );
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.SetSelected",
                    &[AsValue::Bool(featured_selected)],
                );
                if self.clip_exists(player, "vendingMachine.iotd.titleText")? {
                    let _ = self.set_html_text(
                        player,
                        "vendingMachine.iotd.titleText",
                        &format!(
                            "<font face=\"$WillowBody\" size=\"14\" color=\"{}\">{}</font>",
                            hex_u32_to_css(color_hex),
                            escape_flash_html(&feat.title)
                        ),
                    );
                }
                if self.clip_exists(player, "vendingMachine.iotd.priceText")? {
                    let _ = self.set_html_text(
                        player,
                        "vendingMachine.iotd.priceText",
                        &format!(
                            "<font face=\"$WillowBody\" size=\"14\">{}</font>",
                            escape_flash_html(&format_vendor_price(feat))
                        ),
                    );
                }
                self.draw_cell_icon(player, "vendingMachine.iotd.cell.hitTestClip", feat, theme)?;
            } else {
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.SetCellStatus",
                    &[AsValue::Bool(true), AsValue::Bool(false)],
                );
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.cell.SetEmptyCell",
                    &[AsValue::Bool(true)],
                );
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.cell.SetSoldOut",
                    &[AsValue::Bool(false)],
                );
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.SetSelected",
                    &[AsValue::Bool(false)],
                );
                if self.clip_exists(player, "vendingMachine.iotd.titleText")? {
                    let _ = self.set_html_text(player, "vendingMachine.iotd.titleText", "");
                }
                if self.clip_exists(player, "vendingMachine.iotd.priceText")? {
                    let _ = self.set_html_text(player, "vendingMachine.iotd.priceText", "");
                }
            }
        }

        // 5. Selected item card (`{tpi}.mainCard`).
        let selected_row = view
            .rows
            .get(view.selected_index)
            .or(view.featured.as_ref());
        self.sync_item_card(player, selected_row, active_tab, theme)?;

        // 6. Feedback toast animation (`vendingMachine.feedback.Trigger`).
        let next_toast = view
            .toast
            .as_ref()
            .map(|msg| (msg.clone(), view.toast_is_error));
        if self.last_toast != next_toast {
            self.last_toast = next_toast;
            if let Some(ref msg) = view.toast
                && self.boot_report.has_vending_machine
                && self.clip_exists(player, "vendingMachine.feedback")?
            {
                let fb_frame = if view.toast_is_error {
                    "bad"
                } else if active_tab == VendorMovieTab::Sell {
                    "sold"
                } else {
                    "purchased"
                };
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.feedback.Trigger",
                    &[
                        AsValue::String(fb_frame.to_string()),
                        AsValue::String(msg.to_ascii_uppercase()),
                    ],
                );
            }
        }

        // 7. Universal `#A4E8F3` `SIZE="15"` footer tooltips.
        let tooltip_html = format_vendor_tooltip_html(active_tab, view.toast.as_deref());
        if let Some(ref tpi) = self.tpi_prefix.clone() {
            let _ = self.invoke_raw(
                player,
                &format!("{tpi}.SetTooltipText"),
                &[AsValue::String(tooltip_html.clone())],
            );
            let wrapper_field = format!("{tpi}.tooltipsWrapper.tooltips");
            if self.clip_exists(player, &wrapper_field)? {
                let _ = self.set_html_text(player, &wrapper_field, &tooltip_html);
            }
        }
        if self.clip_exists(player, "tooltips.tooltips")? {
            let _ = self.set_html_text(player, "tooltips.tooltips", &tooltip_html);
        }

        Ok(())
    }

    fn sync_list_rows(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
        active_tab: VendorMovieTab,
        theme: VendorShopTheme,
        featured_selected: bool,
    ) -> Result<(), MovieError> {
        let Some(tpi) = self.tpi_prefix.clone() else {
            return Ok(());
        };
        let panel = format!("{tpi}.storagePanel");
        if !self.clip_exists(player, &panel)? {
            return Ok(());
        }

        let rows_container = format!("{panel}.owRows");
        // Clear previously attached dynamic cells & type icons so stale clips never linger.
        let prev_clips: Vec<(usize, String)> = std::mem::take(&mut self.drawn_row_clips);
        for (_, clip_name) in prev_clips {
            let _ = self.invoke_raw(
                player,
                &format!("{rows_container}.{clip_name}.removeMovieClip"),
                &[],
            );
        }
        let prev_icons: Vec<String> = std::mem::take(&mut self.drawn_icon_clips);
        for icon_name in prev_icons {
            let _ = self.invoke_raw(
                player,
                &format!("owIcons.{icon_name}.removeMovieClip"),
                &[],
            );
        }

        let is_empty = view.rows.is_empty();
        let _ = self.invoke_raw(
            player,
            &format!("{panel}.SetEmptyPanelWidget"),
            &[
                AsValue::Bool(is_empty),
                AsValue::Bool(is_empty && active_tab == VendorMovieTab::Buy),
            ],
        );

        if is_empty {
            self.list_top = 0;
            if self.clip_exists(player, &format!("{panel}.moreUp"))? {
                let _ = self.set_bool(player, &format!("{panel}.moreUp._visible"), false);
            }
            if self.clip_exists(player, &format!("{panel}.moreDown"))? {
                let _ = self.set_bool(player, &format!("{panel}.moreDown._visible"), false);
            }
            for slot in 0..VENDOR_VISIBLE_ROWS {
                let fixed_row = format!("{panel}.row{slot}");
                if self.clip_exists(player, &fixed_row)? {
                    let _ = self.set_bool(player, &format!("{fixed_row}._visible"), false);
                }
            }
            return Ok(());
        }

        if !self.clip_exists(player, &rows_container)? {
            let _ = self.invoke_raw(
                player,
                &format!("{panel}.createEmptyMovieClip"),
                &[AsValue::String("owRows".to_string()), AsValue::Number(2000.0)],
            );
        }

        let list_x = self.get_number(player, &format!("{panel}.list._x"))?;
        let list_y = self.get_number(player, &format!("{panel}.list._y"))?;
        let list_w = self.get_number(player, &format!("{panel}.list._width"))?;
        let list_h = self.get_number(player, &format!("{panel}.list._height"))?;
        if list_x.is_finite() {
            let _ = self.set_number(player, &format!("{rows_container}._x"), list_x);
        }
        if list_y.is_finite() {
            let _ = self.set_number(player, &format!("{rows_container}._y"), list_y);
        }

        // Measure a probe `inventory - cell` in its own local space to scale rows cleanly to
        // `storagePanel.list._width` and compute visible row pitch (`vending_movie.js:341-348`).
        let mut cell_layout: Option<(ClipBounds, f64, f64, usize)> = None;
        if list_w.is_finite() && list_w > 1.0 && list_h.is_finite() && list_h > 1.0 {
            self.row_serial = self.row_serial.wrapping_add(1);
            let probe_name = format!("owProbe{}", self.row_serial);
            let probe_path = format!("{rows_container}.{probe_name}");
            let _ = self.invoke_raw(
                player,
                &format!("{rows_container}.attachMovie"),
                &[
                    AsValue::String("inventory - cell".to_string()),
                    AsValue::String(probe_name),
                    AsValue::Number(99.0),
                ],
            );
            let probe_bounds = player.get_bounds_in(self.movie, &probe_path, &probe_path)?;
            self.avm_calls_total += 1;
            let _ = self.invoke_raw(player, &format!("{probe_path}.removeMovieClip"), &[]);
            if let Some(cell) = probe_bounds
                && cell.width() > 1.0
                && cell.height() > 1.0
            {
                let scale = list_w / cell.width();
                let pitch = cell.height() * scale + VENDOR_ROW_GAP;
                if scale.is_finite() && scale > 0.01 && pitch.is_finite() && pitch > 1.0 {
                    let fits = (((list_h + VENDOR_ROW_GAP) / pitch).floor() as usize).max(1);
                    cell_layout = Some((cell, scale, pitch, fits));
                }
            }
        }

        let visible_cap = cell_layout.map_or(VENDOR_VISIBLE_ROWS, |(_, _, _, fits)| fits);
        self.list_top = vendor_scroll_top(
            view.rows.len(),
            view.selected_index,
            self.list_top,
            visible_cap,
        );

        let end = self.list_top.saturating_add(visible_cap).min(view.rows.len());
        let has_more_up = self.list_top > 0;
        let has_more_down = end < view.rows.len();
        if self.clip_exists(player, &format!("{panel}.moreUp"))? {
            let _ = self.set_bool(player, &format!("{panel}.moreUp._visible"), has_more_up);
        }
        if self.clip_exists(player, &format!("{panel}.moreDown"))? {
            let _ = self.set_bool(player, &format!("{panel}.moreDown._visible"), has_more_down);
        }

        for (slot, row_idx) in (self.list_top..end).enumerate() {
            let row = &view.rows[row_idx];
            let selected = row_idx == view.selected_index;
            let cell_selected = !featured_selected && selected;
            let color_hex = rgb_f32_to_hex_u32(row.rarity_color);
            let alpha = if row.sold_out || !row.affordable {
                UNAFFORDABLE_ROW_ALPHA
            } else {
                100.0
            };

            // Attach native `inventory - cell` into `owRows` when supported by the loaded movie.
            self.row_serial = self.row_serial.wrapping_add(1);
            let clip_name = format!("owRow{}", self.row_serial);
            let depth = 100.0 + ((self.row_serial % 10_000) as f64);
            let _ = self.invoke_raw(
                player,
                &format!("{rows_container}.attachMovie"),
                &[
                    AsValue::String("inventory - cell".to_string()),
                    AsValue::String(clip_name.clone()),
                    AsValue::Number(depth),
                ],
            );

            let dynamic_path = format!("{rows_container}.{clip_name}");
            if self.clip_exists(player, &dynamic_path)? {
                if let Some((cell, scale, pitch, _)) = cell_layout {
                    let y = (slot as f64) * pitch;
                    let _ = self.set_number(player, &format!("{dynamic_path}._xscale"), scale * 100.0);
                    let _ = self.set_number(player, &format!("{dynamic_path}._yscale"), scale * 100.0);
                    let _ = self.set_number(player, &format!("{dynamic_path}._x"), -cell.x_min * scale);
                    let _ = self.set_number(player, &format!("{dynamic_path}._y"), y - cell.y_min * scale);
                } else {
                    let y = (slot as f64) * f64::from(FALLBACK_LIST_ROW_PITCH);
                    let _ = self.set_number(player, &format!("{dynamic_path}._y"), y);
                }
                let _ = self.set_number(player, &format!("{dynamic_path}._alpha"), alpha);
                let _ = self.invoke_raw(
                    player,
                    &format!("{dynamic_path}.SetSoldOut"),
                    &[AsValue::Bool(row.sold_out)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{dynamic_path}.SetEmptyCell"),
                    &[AsValue::Bool(false)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{dynamic_path}.SetRarityColor"),
                    &[AsValue::Number(f64::from(color_hex))],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{dynamic_path}.SetSelected"),
                    &[AsValue::Bool(cell_selected)],
                );
                self.draw_cell_icon(player, &format!("{dynamic_path}.hitTestClip"), row, theme)?;
                self.drawn_row_clips.push((row_idx, clip_name));
            }

            // Also populate fixed synthetic row slots `storagePanel.row{slot}` when present
            // (used by synthetic mock SWFs without `SharedWillowInventory` library symbols).
            let fixed_row = format!("{panel}.row{slot}");
            if self.clip_exists(player, &fixed_row)? {
                let _ = self.set_bool(player, &format!("{fixed_row}._visible"), true);
                let _ = self.set_number(player, &format!("{fixed_row}._alpha"), alpha);
                let _ = self.set_bool(player, &format!("{fixed_row}.selected"), selected);
                let _ = self.set_bool(
                    player,
                    &format!("{fixed_row}.affordable"),
                    row.affordable && !row.sold_out,
                );
                let _ = self.set_number(
                    player,
                    &format!("{fixed_row}.rarityColor"),
                    f64::from(color_hex),
                );
                let _ = self.set_html_text(
                    player,
                    &format!("{fixed_row}.labelField"),
                    &format_vendor_row_html(row, selected),
                );
                let _ = self.set_string(
                    player,
                    &format!("{fixed_row}.priceText"),
                    &format_vendor_price(row),
                );
            }
        }

        // Hide trailing unused synthetic fixed row slots.
        let drawn_slots = end.saturating_sub(self.list_top);
        for slot in drawn_slots..VENDOR_VISIBLE_ROWS {
            let fixed_row = format!("{panel}.row{slot}");
            if self.clip_exists(player, &fixed_row)? {
                let _ = self.set_bool(player, &format!("{fixed_row}._visible"), false);
            }
        }

        Ok(())
    }

    fn draw_cell_icon(
        &mut self,
        player: &mut RuffleMoviePlayer,
        cell_path: &str,
        row: &VendorRowView,
        theme: VendorShopTheme,
    ) -> Result<(), MovieError> {
        if !self.icons_ready || row.sold_out {
            return Ok(());
        }
        let Some(frame) = vendor_row_icon_frame(row, theme) else {
            return Ok(());
        };
        let Some(box_bounds) = self.read_bounds_root(player, cell_path)? else {
            return Ok(());
        };
        if box_bounds.width() <= 1.0 || box_bounds.height() <= 1.0 {
            return Ok(());
        }
        self.row_serial = self.row_serial.wrapping_add(1);
        let name = format!("owIcon{}", self.row_serial);
        let depth = 100.0 + ((self.row_serial % 10_000) as f64);
        let icon_path = format!("owIcons.{name}");
        let _ = self.invoke_raw(
            player,
            "owIcons.attachMovie",
            &[
                AsValue::String("item card - weapon type".to_string()),
                AsValue::String(name.clone()),
                AsValue::Number(depth),
            ],
        );
        let color_hex = rgb_f32_to_hex_u32(row.rarity_color);
        let _ = self.invoke_raw(
            player,
            &format!("{icon_path}.SetFrameAndTint"),
            &[
                AsValue::String(frame.to_string()),
                AsValue::Number(f64::from(color_hex)),
            ],
        );
        let own = player.get_bounds_in(self.movie, &icon_path, &icon_path)?;
        self.avm_calls_total += 1;
        let Some(own) = own.filter(|b| b.width() > 1.0 && b.height() > 1.0) else {
            let _ = self.invoke_raw(player, &format!("{icon_path}.removeMovieClip"), &[]);
            return Ok(());
        };
        let sx = (box_bounds.width() * 0.80) / own.width();
        let sy = (box_bounds.height() * VENDOR_ICON_FILL) / own.height();
        let scale = sx.min(sy);
        if !(scale.is_finite() && scale > 0.01) {
            let _ = self.invoke_raw(player, &format!("{icon_path}.removeMovieClip"), &[]);
            return Ok(());
        }
        let _ = self.set_number(player, &format!("{icon_path}._xscale"), scale * 100.0);
        let _ = self.set_number(player, &format!("{icon_path}._yscale"), scale * 100.0);
        let cx =
            0.5 * (box_bounds.x_min + box_bounds.x_max) - 0.5 * (own.x_min + own.x_max) * scale;
        let cy =
            0.5 * (box_bounds.y_min + box_bounds.y_max) - 0.5 * (own.y_min + own.y_max) * scale;
        let _ = self.set_number(player, &format!("{icon_path}._x"), cx);
        let _ = self.set_number(player, &format!("{icon_path}._y"), cy);
        let alpha = if row.affordable {
            100.0
        } else {
            UNAFFORDABLE_ROW_ALPHA
        };
        let _ = self.set_number(player, &format!("{icon_path}._alpha"), alpha);
        self.drawn_icon_clips.push(name);
        Ok(())
    }

    fn sync_item_card(
        &mut self,
        player: &mut RuffleMoviePlayer,
        item: Option<&VendorRowView>,
        active_tab: VendorMovieTab,
        theme: VendorShopTheme,
    ) -> Result<(), MovieError> {
        let Some(tpi) = self.tpi_prefix.clone() else {
            return Ok(());
        };
        let card = format!("{tpi}.mainCard");
        if !self.clip_exists(player, &card)? {
            return Ok(());
        }

        if self.card_home_x.is_none() {
            let x = self.get_number(player, &format!("{card}._x"))?;
            if x.is_finite() {
                self.card_home_x = Some(x);
            }
        }
        if tpi == "owTPI.main"
            && let Some(home_x) = self.card_home_x
        {
            let _ = self.set_number(
                player,
                &format!("{card}._x"),
                home_x + VENDOR_CARD_SHIFT_X,
            );
        }

        let _ = self.set_bool(player, &format!("{card}._visible"), item.is_some());
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetVisible_"),
            &[AsValue::Bool(item.is_some())],
        );
        let Some(item) = item else {
            return Ok(());
        };

        let color_hex = rgb_f32_to_hex_u32(item.rarity_color);
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetBackgroundStyle"),
            &[AsValue::String("highlight".to_string())],
        );
        let icon_frame = vendor_row_icon_frame(item, theme);
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetTitle"),
            &[
                AsValue::String(String::new()),
                AsValue::String(escape_flash_html(&item.title)),
                AsValue::Number(f64::from(color_hex)),
                AsValue::String(icon_frame.unwrap_or("none").to_string()),
                AsValue::String("none".to_string()),
                AsValue::Bool(false),
            ],
        );
        if self.clip_exists(player, &format!("{card}.typeIcon"))? {
            let _ = self.set_bool(
                player,
                &format!("{card}.typeIcon._visible"),
                icon_frame.is_some(),
            );
            if let Some(frame) = icon_frame {
                let _ = self.invoke_raw(
                    player,
                    &format!("{card}.typeIcon.SetFrameAndTint"),
                    &[
                        AsValue::String(frame.to_string()),
                        AsValue::Number(f64::from(color_hex)),
                    ],
                );
            }
        }
        let _ = self.invoke_raw(player, &format!("{card}.TurnOffAllTopStats"), &[]);

        let price_label = match active_tab {
            VendorMovieTab::Sell => "SELL VALUE",
            VendorMovieTab::Buy | VendorMovieTab::BuyBack => "PRICE",
        };
        let price_str = format_vendor_price(item);
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetTopStat"),
            &[
                AsValue::Number(0.0),
                AsValue::String(price_label.to_string()),
                AsValue::String(price_str),
                AsValue::String("blank".to_string()),
                AsValue::String(String::new()),
                AsValue::String("none".to_string()),
            ],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetTopStat"),
            &[
                AsValue::Number(1.0),
                AsValue::String("RARITY".to_string()),
                AsValue::String(item.rarity_name.clone()),
                AsValue::String("blank".to_string()),
                AsValue::String(String::new()),
                AsValue::String("none".to_string()),
            ],
        );

        let status_note = if item.sold_out {
            "SOLD OUT"
        } else if !item.affordable {
            "INSUFFICIENT FUNDS"
        } else if item.featured {
            "ITEM OF THE DAY"
        } else {
            ""
        };
        let mut fun_html = format!(
            "<font face=\"$WillowBody\" size=\"14\" color=\"#E6F2FA\">{}</font>",
            escape_flash_html(&item.subtitle)
        );
        if !status_note.is_empty() {
            let note_color = if item.sold_out || !item.affordable {
                ROW_PRICE_ERROR_COLOR
            } else {
                ROW_SELECTED_COLOR
            };
            fun_html.push_str(&format!(
                "\n<font face=\"$WillowBody\" size=\"14\" color=\"{note_color}\">{status_note}</font>"
            ));
        }
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetFunStats"),
            &[AsValue::String(fun_html)],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetLevelRequirement"),
            &[
                AsValue::Bool(false),
                AsValue::Bool(true),
                AsValue::Bool(false),
                AsValue::String(String::new()),
            ],
        );
        let is_eridium = item.currency_symbol.to_ascii_uppercase().contains("ERID");
        let price_val = f64::from(item.price.max(0));
        if is_eridium {
            let _ = self.invoke_raw(player, &format!("{card}.SetValue"), &[AsValue::Number(0.0)]);
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetEridiumValue"),
                &[AsValue::Number(price_val)],
            );
        } else {
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetValue"),
                &[AsValue::Number(price_val)],
            );
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetEridiumValue"),
                &[AsValue::Number(0.0)],
            );
        }
        let _ = self.invoke_raw(player, &format!("{card}.SetHeight"), &[]);
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let probe_clip = self
            .tpi_prefix
            .clone()
            .unwrap_or_else(|| "vendingMachine".to_string());
        let yrot = self.get_number(player, &format!("{probe_clip}._yrotation"))?;
        let ox = self.get_number(player, &format!("{probe_clip}._x"))?;
        let oy = self.get_number(player, &format!("{probe_clip}._y"))?;
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_VENDOR_Y_ROTATION_DEG
        };
        let x = if ox.is_finite() && ox.abs() > 0.01 {
            ox
        } else {
            VENDOR_STAGE_WIDTH * 0.5
        };
        let y = if oy.is_finite() && oy.abs() > 0.01 {
            oy
        } else {
            VENDOR_STAGE_HEIGHT * 0.5
        };
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    fn refresh_hit_targets(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
    ) -> Result<(), MovieError> {
        self.hit_rects.clear();
        let tpi = self.tpi_prefix.clone();

        // 1. Tabs (live `getBounds` when available, else `UNVERIFIED` fallback layout rects).
        let tab_specs = [
            ("leftIcon", VendorMovieTab::Sell, FALLBACK_TAB_SELL_RECT),
            ("middleIcon", VendorMovieTab::Buy, FALLBACK_TAB_BUY_RECT),
            ("rightIcon", VendorMovieTab::BuyBack, FALLBACK_TAB_BUYBACK_RECT),
        ];
        for (icon_clip, tab, fallback) in tab_specs {
            let live = match tpi.as_deref() {
                Some(p) => self.read_bounds_root(player, &format!("{p}.header.{icon_clip}"))?,
                None => None,
            };
            let rect = live
                .map(|b| self.tilt.project_rect_f32(b))
                .unwrap_or(fallback);
            self.hit_rects.push(VendorHitRect {
                action: VendorClickAction::SelectTab(tab),
                screen_rect: rect,
            });
        }

        // 2. Item of the Day panel.
        if view.featured.is_some() {
            let live = if self.boot_report.has_iotd {
                match self.read_bounds_root(player, "vendingMachine.iotd.cell.hitTestClip")? {
                    Some(b) => Some(b),
                    None => self.read_bounds_root(player, "vendingMachine.iotd")?,
                }
            } else {
                None
            };
            let rect = live
                .map(|b| self.tilt.project_rect_f32(b))
                .unwrap_or(FALLBACK_IOTD_RECT);
            self.hit_rects.push(VendorHitRect {
                action: VendorClickAction::SelectFeatured,
                screen_rect: rect,
            });
        }

        // 3. Visible list rows (live attached cells first, else `UNVERIFIED` fallback rows).
        if !self.drawn_row_clips.is_empty()
            && let Some(ref p) = tpi
        {
            for (slot, (row_idx, clip_name)) in self.drawn_row_clips.clone().iter().enumerate() {
                let path = format!("{p}.storagePanel.owRows.{clip_name}");
                let live = self.read_bounds_root(player, &path)?;
                let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
                let fallback = [FALLBACK_LIST_X0, y0, FALLBACK_LIST_X1, y0 + FALLBACK_LIST_ROW_HEIGHT];
                let rect = live
                    .map(|b| self.tilt.project_rect_f32(b))
                    .unwrap_or(fallback);
                self.hit_rects.push(VendorHitRect {
                    action: VendorClickAction::SelectRow(*row_idx),
                    screen_rect: rect,
                });
            }
        } else {
            let end = (self.list_top + VENDOR_VISIBLE_ROWS).min(view.rows.len());
            for (slot, row_idx) in (self.list_top..end).enumerate() {
                let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
                self.hit_rects.push(VendorHitRect {
                    action: VendorClickAction::SelectRow(row_idx),
                    screen_rect: [
                        FALLBACK_LIST_X0,
                        y0,
                        FALLBACK_LIST_X1,
                        y0 + FALLBACK_LIST_ROW_HEIGHT,
                    ],
                });
            }
        }

        // 4. Close button (pushed last so it wins any overlap).
        let close_live = match tpi.as_deref() {
            Some(p) => self.read_bounds_root(player, &format!("{p}.header.pcCloseButton"))?,
            None => None,
        };
        let close_rect = close_live
            .map(|b| self.tilt.project_rect_f32(b))
            .unwrap_or(FALLBACK_CLOSE_RECT);
        self.hit_rects.push(VendorHitRect {
            action: VendorClickAction::Close,
            screen_rect: close_rect,
        });

        Ok(())
    }

    // -------------------------------------------------------------------------------------------- AVM1 helpers

    fn clip_exists(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
        // Real Flash `MovieClip` / `TextField` instances serialize to `Undefined`/`Null` directly
        // across `ExternalInterface`, so probe scalar `_name` first, then `_x`, then the object
        // itself (for synthetic plain-Object mocks).
        let name = player.get_variable(self.movie, &format!("{path}._name"))?;
        self.avm_calls_total += 1;
        if let AsValue::String(s) = name
            && !s.is_empty()
        {
            return Ok(true);
        }
        let x = player.get_variable(self.movie, &format!("{path}._x"))?;
        self.avm_calls_total += 1;
        if let AsValue::Number(n) = x
            && n.is_finite()
        {
            return Ok(true);
        }
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(!matches!(val, AsValue::Undefined | AsValue::Null))
    }

    fn set_html_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        html: &str,
    ) -> Result<(), MovieError> {
        self.set_bool(player, &format!("{path}.html"), true)?;
        self.set_string(player, &format!("{path}.htmlText"), html)
    }

    fn read_bounds_root(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        let b = player.get_bounds_in(self.movie, clip_path, "_root")?;
        self.avm_calls_total += 1;
        Ok(b)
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

// ------------------------------------------------------------------------------------------------ unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use ow_ui::movie::MovieDescriptor;

    /// Clean-room synthetic mock SWF mirroring `VendingMachineInterface.swf` + `TwoPanelInterface`
    /// clip paths and AS2 setter methods (AGENTS.md rule 9 — zero game payloads).
    fn build_synthetic_vendor_swf(include_two_panel: bool) -> Vec<u8> {
        use ruffle_core::swf::{
            self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips,
        };

        const OP_END: u8 = 0x00;
        const OP_STOP: u8 = 0x07;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;
        const OP_PUSH: u8 = 0x96;

        let push_str = |buf: &mut Vec<u8>, s: &str| {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let push_i32 = |buf: &mut Vec<u8>, v: i32| {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let init_child = |buf: &mut Vec<u8>, parent: &[&str], name: &str| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, name);
            push_i32(buf, 0);
            buf.push(OP_INIT_OBJECT);
            buf.push(OP_SET_MEMBER);
        };
        let set_num = |buf: &mut Vec<u8>, parent: &[&str], field: &str, val: i32| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, field);
            push_i32(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let define_recorder = |buf: &mut Vec<u8>,
                               parent: &[&str],
                               method_name: &str,
                               params: &[&str],
                               stores: &[(&str, &str)]| {
            let mut body = Vec::new();
            for &(dst, param) in stores {
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, dst);
                push_str(&mut body, param);
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
            }
            body.push(OP_END);

            let mut hdr = Vec::new();
            hdr.push(0);
            hdr.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for p in params {
                hdr.extend_from_slice(p.as_bytes());
                hdr.push(0);
            }
            hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());

            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method_name);
            buf.push(OP_DEFINE_FUNCTION);
            buf.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            buf.extend_from_slice(&hdr);
            buf.extend_from_slice(&body);
            buf.push(OP_SET_MEMBER);
        };

        let mut asm = Vec::new();
        init_child(&mut asm, &[], "ring");
        init_child(&mut asm, &[], "vendingMachine");
        init_child(&mut asm, &["vendingMachine"], "scanlines");
        init_child(&mut asm, &["vendingMachine"], "credits");
        init_child(&mut asm, &["vendingMachine"], "eridium");
        init_child(&mut asm, &["vendingMachine"], "ammo");
        init_child(&mut asm, &["vendingMachine"], "healthBar");
        init_child(&mut asm, &["vendingMachine"], "shieldBar");
        init_child(&mut asm, &["vendingMachine"], "feedback");
        init_child(&mut asm, &["vendingMachine"], "iotd");
        init_child(&mut asm, &["vendingMachine", "iotd"], "cell");
        init_child(&mut asm, &["vendingMachine", "iotd"], "titleText");
        init_child(&mut asm, &["vendingMachine", "iotd"], "priceText");

        define_recorder(
            &mut asm,
            &["vendingMachine", "credits"],
            "SetValue",
            &["v"],
            &[("rec_credits", "v")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "credits"],
            "SetLanguageExt",
            &["l"],
            &[("rec_lang", "l")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "eridium"],
            "SetValue",
            &["v"],
            &[("rec_eridium", "v")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "iotd"],
            "SetBackground",
            &["f"],
            &[("rec_iotd_bg", "f")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "iotd"],
            "SetTimeRemaining",
            &["t"],
            &[("rec_iotd_timer", "t")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "iotd"],
            "SetSelected",
            &["s"],
            &[("rec_iotd_sel", "s")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "iotd", "cell"],
            "SetRarityColor",
            &["c"],
            &[("rec_iotd_color", "c")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "feedback"],
            "Trigger",
            &["f", "l"],
            &[("rec_fb_frame", "f"), ("rec_fb_label", "l")],
        );

        if include_two_panel {
            init_child(&mut asm, &[], "twoPanelInterface");
            set_num(&mut asm, &["twoPanelInterface"], "_x", 640);
            set_num(&mut asm, &["twoPanelInterface"], "_y", 360);
            init_child(&mut asm, &["twoPanelInterface"], "header");
            init_child(&mut asm, &["twoPanelInterface", "header"], "leftIcon");
            init_child(&mut asm, &["twoPanelInterface", "header"], "middleIcon");
            init_child(&mut asm, &["twoPanelInterface", "header"], "rightIcon");
            init_child(&mut asm, &["twoPanelInterface", "header"], "pcCloseButton");
            init_child(&mut asm, &["twoPanelInterface"], "storagePanel");
            init_child(&mut asm, &["twoPanelInterface", "storagePanel"], "list");
            init_child(&mut asm, &["twoPanelInterface", "storagePanel"], "moreUp");
            init_child(&mut asm, &["twoPanelInterface", "storagePanel"], "moreDown");
            for slot in 0..VENDOR_VISIBLE_ROWS {
                let row_name = format!("row{slot}");
                init_child(&mut asm, &["twoPanelInterface", "storagePanel"], &row_name);
                init_child(
                    &mut asm,
                    &["twoPanelInterface", "storagePanel", &row_name],
                    "labelField",
                );
            }
            init_child(&mut asm, &["twoPanelInterface"], "mainCard");
            init_child(&mut asm, &["twoPanelInterface"], "tooltipsWrapper");
            init_child(
                &mut asm,
                &["twoPanelInterface", "tooltipsWrapper"],
                "tooltips",
            );

            define_recorder(
                &mut asm,
                &["twoPanelInterface"],
                "SetHeader",
                &["f", "t"],
                &[("rec_hdr_frame", "f"), ("rec_hdr_title", "t")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface"],
                "SetActiveTab",
                &["side"],
                &[("rec_tab_side", "side")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface"],
                "SetTooltipText",
                &["tip"],
                &[("rec_tooltip", "tip")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "storagePanel"],
                "SetBackground",
                &["f"],
                &[("rec_panel_bg", "f")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "mainCard"],
                "SetTitle",
                &["m", "t", "c", "ty", "e", "eq"],
                &[("rec_card_title", "t"), ("rec_card_color", "c")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "mainCard"],
                "SetValue",
                &["v"],
                &[("rec_card_value", "v")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "mainCard"],
                "SetFunStats",
                &["h"],
                &[("rec_card_fun", "h")],
            );
        }

        asm.push(OP_STOP);
        asm.push(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(24.0),
            num_frames: 2,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&asm),
            Tag::ShowFrame,
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic vendor SWF must serialize");
        out
    }

    fn build_minimal_empty_swf(frame_count: u16) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0x00);
        body.extend_from_slice(&[0x00, 24]);
        body.extend_from_slice(&frame_count.to_le_bytes());
        if frame_count > 0 {
            body.extend_from_slice(&((1u16 << 6)).to_le_bytes());
        }
        body.extend_from_slice(&0u16.to_le_bytes());
        let total_len = (8 + body.len()) as u32;
        let mut swf = Vec::with_capacity(total_len as usize);
        swf.extend_from_slice(b"FWS");
        swf.push(8);
        swf.extend_from_slice(&total_len.to_le_bytes());
        swf.extend_from_slice(&body);
        swf
    }

    fn make_synthetic_view(tab: VendorTab, selected_index: usize) -> VendorOverlayView {
        let feat = VendorRowView {
            title: "Synth Featured Unit".to_string(),
            subtitle: "LV 5 SYNTH GEAR | ITEM OF THE DAY".to_string(),
            rarity_name: "Rare".to_string(),
            rarity_color: [0.2, 0.5, 1.0],
            price: 420,
            currency_symbol: "$".to_string(),
            featured: true,
            sold_out: false,
            affordable: true,
        };
        let row2 = VendorRowView {
            title: "Synth Shelf Item <A & B>".to_string(),
            subtitle: "LV 5 SYNTH MODULE".to_string(),
            rarity_name: "Common".to_string(),
            rarity_color: [1.0, 1.0, 1.0],
            price: 9999,
            currency_symbol: "$".to_string(),
            featured: false,
            sold_out: false,
            affordable: false,
        };
        let mut view = VendorOverlayView {
            vendor_name: "Synth Vendor".to_string(),
            shop_kind_label: "WEAPONS".to_string(),
            tab,
            selected_index,
            player_money: 1250,
            countdown_text: "18:45".to_string(),
            featured: Some(feat.clone()),
            rows: vec![feat, row2],
            toast: None,
            toast_is_error: false,
        };
        if tab == VendorTab::Sell {
            view.featured = None;
        }
        view
    }

    #[test]
    fn pure_helpers_theme_scroll_color_and_tooltip_format() {
        assert_eq!(VendorShopTheme::from_shop_kind_label("WEAPONS").frame_label(), "weapons");
        assert_eq!(VendorShopTheme::from_shop_kind_label("AMMO & GRENADES").frame_label(), "ammo");
        assert_eq!(VendorShopTheme::from_shop_kind_label("HEALTH & SHIELDS").frame_label(), "medicine");
        assert_eq!(VendorShopTheme::from_shop_kind_label("BLACK MARKET (ERIDIUM)").frame_label(), "eridium");

        assert_eq!(rgb_f32_to_hex_u32([1.0, 0.5, 0.0]), 0xFF8000);
        assert_eq!(hex_u32_to_css(0xFF8000), "#FF8000");

        assert_eq!(vendor_scroll_top(12, 0, 0, 8), 0);
        assert_eq!(vendor_scroll_top(12, 9, 0, 8), 2);
        assert_eq!(vendor_scroll_top(12, 1, 2, 8), 1);

        let tip = format_vendor_tooltip_html(VendorMovieTab::Buy, None);
        assert!(tip.contains("#A4E8F3"));
        assert!(tip.contains("size=\"15\""));
        assert!(tip.contains("[Q] Switch Tab"));
        assert!(tip.contains("[Escape] Close"));

        let mut row = make_synthetic_view(VendorTab::Buy, 0).rows.remove(0);
        row.title = "Synth Pistol".to_string();
        assert_eq!(vendor_row_icon_frame(&row, VendorShopTheme::Weapons), Some("Pistol"));
        row.title = "Synth SMG".to_string();
        assert_eq!(vendor_row_icon_frame(&row, VendorShopTheme::Weapons), Some("SMG"));
        row.title = "Synth Shield".to_string();
        assert_eq!(vendor_row_icon_frame(&row, VendorShopTheme::Health), Some("Shield"));
        row.title = "Synth Grenade Mod".to_string();
        assert_eq!(vendor_row_icon_frame(&row, VendorShopTheme::Ammo), Some("Grenade"));
    }

    #[test]
    fn synthetic_vendor_driver_boots_syncs_all_panels_and_diff_skips() {
        let swf = build_synthetic_vendor_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_VendingMachine/VendingMachineInterface.swf",
                swf,
            ))
            .expect("load synthetic vendor SWF");

        let mut driver = Bl2VendorMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("boot must succeed");
        assert!(driver.is_booted());
        assert!(report.has_vending_machine);
        assert!(report.has_two_panel_interface);
        assert!(report.has_iotd);
        assert!(report.has_header);
        assert!(report.has_currency);
        assert!(report.has_item_card);

        let view = make_synthetic_view(VendorTab::Buy, 0);
        assert!(
            driver
                .sync_view_with_currency(&mut player, &view, 12)
                .expect("first sync must push")
        );

        assert_eq!(
            player.get_variable(handle, "rec_hdr_frame").unwrap(),
            AsValue::String("weapons".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_tab_side").unwrap(),
            AsValue::String("middle".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_credits").unwrap(),
            AsValue::Number(1250.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_eridium").unwrap(),
            AsValue::Number(12.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_iotd_timer").unwrap(),
            AsValue::String("18:45".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_iotd_sel").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_title").unwrap(),
            AsValue::String("Synth Featured Unit".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_value").unwrap(),
            AsValue::Number(420.0)
        );
        // Row 1 is unaffordable -> dimmed alpha 45.0.
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row1._alpha")
                .unwrap(),
            AsValue::Number(UNAFFORDABLE_ROW_ALPHA)
        );
        match player.get_variable(handle, "rec_tooltip").unwrap() {
            AsValue::String(s) => {
                assert!(s.contains("#A4E8F3"), "expected #A4E8F3 tooltip, got {s}");
                assert!(s.contains("size=\"15\""), "expected size=15 tooltip, got {s}");
            }
            other => panic!("expected tooltip string, got {other:?}"),
        }

        // Advance settle frames and verify 0-AVM-call idle diff-skip!
        for _ in 0..usize::from(VENDOR_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_view(&mut player, &view).unwrap());
        }
        assert!(!driver.needs_settle_frames());
        let calls_at_idle = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(!driver.sync_view(&mut player, &view).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_at_idle,
            "idle settled vendor driver must issue 0 AVM1 calls"
        );

        // Switch to Sell tab + select row 1 + trigger toast feedback.
        let mut sell_view = make_synthetic_view(VendorTab::Sell, 1);
        sell_view.toast = Some("SOLD SYNTH ITEM".to_string());
        assert!(driver.sync_view(&mut player, &sell_view).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_tab_side").unwrap(),
            AsValue::String("left".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_title").unwrap(),
            AsValue::String("Synth Shelf Item &lt;A &amp; B&gt;".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_fb_frame").unwrap(),
            AsValue::String("sold".to_string())
        );

        // Same toast text with flipped `toast_is_error = true` must re-trigger `"bad"` feedback.
        sell_view.toast_is_error = true;
        assert!(driver.sync_view(&mut player, &sell_view).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_fb_frame").unwrap(),
            AsValue::String("bad".to_string())
        );

        // Empty row list must hide previously visible fixed synthetic rows (`row0`, `row1`).
        sell_view.rows.clear();
        assert!(driver.sync_view(&mut player, &sell_view).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row0._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row1._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn vendor_hit_test_click_resolves_tabs_iotd_rows_and_close() {
        let swf = build_synthetic_vendor_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_VendingMachine/VendingMachineInterface.swf",
                swf,
            ))
            .expect("load synthetic vendor SWF");
        let mut driver = Bl2VendorMovieDriver::new(handle);
        let view = make_synthetic_view(VendorTab::Buy, 0);
        driver.sync_view(&mut player, &view).unwrap();

        let cx = |r: [f32; 4]| (0.5 * (r[0] + r[2])) / (VENDOR_STAGE_WIDTH as f32);
        let cy = |r: [f32; 4]| (0.5 * (r[1] + r[3])) / (VENDOR_STAGE_HEIGHT as f32);

        assert_eq!(
            driver.hit_test_click(cx(FALLBACK_TAB_SELL_RECT), cy(FALLBACK_TAB_SELL_RECT)),
            Some(VendorClickAction::SelectTab(VendorMovieTab::Sell))
        );
        assert_eq!(
            driver.hit_test_click(cx(FALLBACK_TAB_BUY_RECT), cy(FALLBACK_TAB_BUY_RECT)),
            Some(VendorClickAction::SelectTab(VendorMovieTab::Buy))
        );
        assert_eq!(
            driver.hit_test_click(cx(FALLBACK_TAB_BUYBACK_RECT), cy(FALLBACK_TAB_BUYBACK_RECT)),
            Some(VendorClickAction::SelectTab(VendorMovieTab::BuyBack))
        );
        assert_eq!(
            driver.hit_test_click(cx(FALLBACK_IOTD_RECT), cy(FALLBACK_IOTD_RECT)),
            Some(VendorClickAction::SelectFeatured)
        );
        assert_eq!(
            driver.hit_test_click(cx(FALLBACK_CLOSE_RECT), cy(FALLBACK_CLOSE_RECT)),
            Some(VendorClickAction::Close)
        );
        let row1_rect = [
            FALLBACK_LIST_X0,
            FALLBACK_LIST_Y0 + FALLBACK_LIST_ROW_PITCH,
            FALLBACK_LIST_X1,
            FALLBACK_LIST_Y0 + FALLBACK_LIST_ROW_PITCH + FALLBACK_LIST_ROW_HEIGHT,
        ];
        assert_eq!(
            driver.hit_test_click(cx(row1_rect), cy(row1_rect)),
            Some(VendorClickAction::SelectRow(1))
        );
        assert_eq!(driver.hit_test_click(-0.1, 0.5), None);
        assert_eq!(driver.hit_test_click(f32::NAN, 0.5), None);
    }

    #[test]
    fn vendor_driver_handles_missing_clips_and_broken_movie_gracefully() {
        // Missing TwoPanelInterface in synthetic mock -> boots & syncs without panicking.
        let swf = build_synthetic_vendor_swf(false);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_VendingMachine/PartialVendor.swf",
                swf,
            ))
            .expect("load partial vendor SWF");
        let mut driver = Bl2VendorMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("partial mock must boot");
        assert!(report.has_vending_machine);
        assert!(!report.has_two_panel_interface);
        let view = make_synthetic_view(VendorTab::Buy, 0);
        assert!(driver.sync_view(&mut player, &view).unwrap());

        // 0-frame broken SWF -> fails cleanly after VENDOR_PREWARM_FRAMES.
        let bad = player
            .load(&MovieDescriptor::new(
                "UI_VendingMachine/Broken.swf",
                build_minimal_empty_swf(0),
            ))
            .expect("load empty swf");
        let mut bad_driver = Bl2VendorMovieDriver::new(bad);
        assert!(bad_driver.boot(&mut player).is_err());
        assert!(!bad_driver.is_booted());
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages and runs headless Ruffle"]
    fn real_install_vendor_movie_driver_boots_and_syncs_headless() {
        use std::path::PathBuf;
        let game_root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 install not found");
        let bundle = ow_assets::swf_movie::prepare_vending_machine_swf_bundle(&game_root, None)
            .expect("prepare_vending_machine_swf_bundle");
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new(
                    "UI_VendingMachine/VendingMachineInterface.swf",
                    bundle.vending_swf,
                ),
                bundle.virtual_assets,
            )
            .expect("load real VendingMachineInterface.swf");
        let mut driver = Bl2VendorMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("real vendor boot");
        assert!(report.has_vending_machine, "expected vendingMachine clip");
        assert!(report.has_iotd, "expected vendingMachine.iotd clip");
        assert!(report.has_currency, "expected currency clips");
        assert_eq!(
            driver.tpi_prefix(),
            Some("owTPI.main"),
            "real VendingMachineInterface.swf must load standalone TwoPanelInterface.swf into owTPI.main"
        );
        assert!(report.has_header, "expected owTPI.main.header clip");
        assert!(report.has_item_card, "expected owTPI.main.mainCard clip");
        let view = make_synthetic_view(VendorTab::Buy, 0);
        assert!(driver.sync_view_with_currency(&mut player, &view, 5).unwrap());
        assert!(
            !driver.drawn_row_clips.is_empty(),
            "expected dynamic inventory - cell stock rows attached in owTPI.main.storagePanel.owRows"
        );
        let first_clip = driver.drawn_row_clips[0].1.clone();
        let row_path = format!("owTPI.main.storagePanel.owRows.{first_clip}");
        let hit_path = format!("{row_path}.hitTestClip");
        let b_hit_0 = player
            .get_bounds_in(handle, &hit_path, "_root")
            .unwrap()
            .expect("first row hitTestClip bounds");
        let b_card_0 = player
            .get_bounds_in(handle, "owTPI.main.mainCard", "_root")
            .unwrap()
            .expect("mainCard bounds");
        let b_panel_0 = player
            .get_bounds_in(handle, "owTPI.main.storagePanel", "_root")
            .unwrap()
            .expect("storagePanel bounds");
        let _ = player.advance(handle, 1.0 / 24.0).unwrap();
        let _ = player.advance(handle, 1.0 / 24.0).unwrap();
        let b_hit_2 = player
            .get_bounds_in(handle, &hit_path, "_root")
            .unwrap()
            .expect("settled row hitTestClip bounds");
        assert!(
            (b_hit_0.x_min - b_hit_2.x_min).abs() < 2.0
                && (b_hit_0.y_min - b_hit_2.y_min).abs() < 2.0,
            "owTPI.main must be settled before icons are placed: f0={b_hit_0:?} f2={b_hit_2:?}"
        );
        assert!(
            b_card_0.x_max <= b_panel_0.x_min,
            "mainCard must sit cleanly left of storagePanel without overlap: card={b_card_0:?} panel={b_panel_0:?}"
        );
    }
}
