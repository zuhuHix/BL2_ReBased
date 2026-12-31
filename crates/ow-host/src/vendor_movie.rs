//! Owner: lane MENU-VP1 (`lane/menu-vp1-native-vendor-and-pause-movies`) & lane
//! P3-PAUSE-AND-VENDOR-PARITY (`lane/p3-pause-and-vendor-parity`).
//! Native Borderlands 2 Scaleform `UI_VendingMachine.VendingMachineInterface` +
//! `UI_TwoPanelInterface.TwoPanelInterface` movie driver for `ow-host` over embedded Ruffle 0.7.1
//! (`crate::ui::RuffleMoviePlayer`) using `ow_assets::swf_movie::VendingMachineSwfBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built cleanly from direct local observation of
//! `UI_VendingMachine.VendingMachineInterface` and `UI_TwoPanelInterface.TwoPanelInterface` SWFs,
//! `tools/hud_overlay/vending_movie.js`, and live-confirmed 2026-12-12 real-game Vendor captures
//! (`local/realgame/full_parity_ref/04_real_vendor_ammo_buy.png` &
//! `05_real_vendor_weapons_buy.png`):
//! - Root (`1280x720`, 2 frames): `ring`, `vendingMachine` (`iotd`, `ammo`, `credits`, `eridium`,
//!   `healthBar`, `shieldBar`, `feedback`, `scanlines`), `sway`, and `twoPanelInterface`
//!   (or `owTPI.main` loaded via `loadMovie` when nested library imports are unresolved in Ruffle).
//! - `twoPanelInterface` (`TwoPanelInterface`): `SetHeader(frame, title)` (`"PURCHASE"` / `"SELL"`
//!   / `"BUY BACK"`), `SetNavHeaderIconCount(3)`, `SetActiveTab(side)` (`"left"` = Buy Back,
//!   `"middle"` = Purchase, `"right"` = Sell), `SetTooltipText(html)`,
//!   `SetStorageInfoCardTitle("BACKPACK")`, `SetStorageInfoCardData("<used>/<cap>")`,
//!   `header` (`HeaderNavBar`), `storagePanel` (`StoragePanel`: `SetBackground`, `SetSortLabel`
//!   (`"SHOP"` / `"BACKPACK"` / `"BUY BACK"`), `SetEmptyPanelWidget`, `list`, `moreUp`, `moreDown`),
//!   `mainCard` (`ItemCard`), `compareCard`, `playerPanel`, `tooltipsWrapper`.
//! - `vendingMachine.iotd` (`ItemOfTheDayPanel`): `SetBackground`,
//!   `SetLocalizedStrings("ITEM OF THE DAY", "Time is running out!")`, `SetTimeRemaining`,
//!   `SetCellStatus`, `SetSelected`, `cell` (`SetEmptyCell`, `SetSoldOut`, `SetRarityColor`).
//! - `vendingMachine.ammo`: native 7-pool ammo readout (`ammo_repeater`, `ammo_ar`, `ammo_shotgun`,
//!   `ammo_smg`, `ammo_sniper`, `ammo_rocket`, `ammo_grenade`, plus `_max` suffixes and `highlight`
//!   frame) shown on Ammo Dump machines.
//! - `vendingMachine.healthBar` (`SetHealth`) & `vendingMachine.shieldBar` (`SetShield`) shown on
//!   Dr. Zed health machines.
//! - `vendingMachine.credits` (`SetLanguageExt`, `SetValue`), `vendingMachine.eridium` (`SetValue`),
//!   and `vendingMachine.feedback` (`Trigger(frame, label)`).
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Live-confirmed (2026-12-12 captures `04_real_vendor_ammo_buy.png` &
//!   `05_real_vendor_weapons_buy.png`): top header (`PURCHASE`), list title (`SHOP`), centered
//!   white uppercase section headers (`AMMO`, `GRENADES`, `GRENADE MODS`, `WEAPONS`), full
//!   `mainCard` weapon stat layout & clean Ammo/Consumable card with bottom `$<price>` rolling
//!   digit plate, `ITEM OF THE DAY` `"Time is running out!"` caption, bottom-right `BACKPACK
//!   <used>/<cap>` counter, bottom-left `AMMO` panel with yellow highlight on Ammo Dump, and exact
//!   bottom tooltip bar (`[Enter] Purchase   [Delete] Sell Trash   [E] Compare   [Page Up]/[Page
//!   Down] Sort   [F] Inspect   [Escape] Cancel`).
//! - Observed on installed BL2 SWFs: clip paths, frame labels (`"weapons"`, `"ammo"`, `"medicine"`,
//!   `"eridium"`, `"left"`, `"middle"`, `"right"`, `"purchased"`, `"sold"`, `"bad"`), `_yrotation`
//!   (`5.0`), and AS2 method signatures.
//! - **UNVERIFIED** host stand-ins: fallback 2D rarity-tinted `typeIcon` cell artwork when no 3D
//!   thumbnail is supplied, fallback backpack default (`0/12`) when Wave 2 has not provided counts,
//!   row grouping fallback from `VendorOverlayView` strings, `VENDOR_CARD_SHIFT_X`, scroll window
//!   layout, affordability alpha `45`, ring/scanlines opacity `32`/`9`, 3D tilt fallback `6.0 deg`,
//!   and fallback click rects.
//! - Per `AGENTS.md` rule 1, no game-derived item names, weapon prose, or SWF bytes are embedded
//!   in this module; unit tests use clean-room synthetic SWFs only (rule 9).

use std::collections::BTreeMap;

use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory_movie::{escape_flash_html, project_card_occluder_to_stage};
use crate::inventory_movie::status_tabs::point_in_rect;
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};
use crate::vendors::{VendorOverlayView, VendorRowView, VendorTab};

pub use crate::vendors::{
    MAX_BUYBACK_ITEMS, VENDOR_COMPARE_BETTER_HEX, VENDOR_COMPARE_EQUAL_HEX,
    VENDOR_COMPARE_WORSE_HEX, VENDOR_INSPECT_PITCH_MAX_DEG, VENDOR_INSPECT_PITCH_MIN_DEG,
    VENDOR_INSPECT_ZOOM_DEFAULT, VENDOR_INSPECT_ZOOM_MAX, VENDOR_INSPECT_ZOOM_MIN,
    VendorBuybackError, VendorBuybackStack, VendorCompareCardStatRow, VendorCompareSnapshot,
    VendorCompareStatDelta, VendorCompareStatKind, VendorEscapeAction, VendorInspectTarget,
    VendorSellEntry, VendorSellSource, VendorSellTrashOutcome, VendorSortMode,
    VendorStatCompareRow, VendorStatCompareSummary, VendorStatDeltaKind,
};

/// Clean-room type alias for [`VendorOverlayView`] consumed by [`Bl2VendorMovieDriver`].
pub type VendorView = VendorOverlayView;

/// Clean-room verification record note for this module.
pub const VENDOR_MOVIE_RECORD: &str =
    "observed UI_VendingMachine.VendingMachineInterface + UI_TwoPanelInterface.TwoPanelInterface; layout live-confirmed 2026-12-12 (04_real_vendor_ammo_buy.png, 05_real_vendor_weapons_buy.png); host fallbacks UNVERIFIED";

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

/// Default Y-axis 3D tilt in degrees matching BL2's curved ECHO vending glass (~6 deg;
/// `owTPI.main._yrotation` reads `5.0` on the installed SWF; `UNVERIFIED` host calibration).
pub const DEFAULT_VENDOR_Y_ROTATION_DEG: f64 = 6.0;

/// Maximum visible rows rendered inside the vendor scrollable list panel (`UNVERIFIED` host layout).
pub const VENDOR_VISIBLE_ROWS: usize = 8;

/// Default backpack capacity displayed in the bottom-right `BACKPACK` box when caller details
/// omit explicit counts (`UNVERIFIED` host fallback matching starting BL2 backpack capacity `12`).
const DEFAULT_BACKPACK_CAPACITY: usize = 12;

/// Maximum frames stepped while waiting for standalone `TwoPanelInterface.swf` (`owTPI`) to load
/// in Ruffle (`tools/hud_overlay/vending_movie.js:213-219`; `UNVERIFIED` host bound).
const VENDOR_TPI_BOOT_FRAMES: u32 = 24;

/// Maximum frames stepped while waiting for `SharedWillowComponents.swf` (`owIcons`) to attach
/// `item card - weapon type` (`tools/hud_overlay/vending_movie.js:220-227`; `UNVERIFIED` host bound).
const VENDOR_ICONS_BOOT_FRAMES: u32 = 12;

/// Vertical pitch in panel pixels reserved for each centered uppercase section header
/// (`tools/hud_overlay/vending_movie.js:151`; `UNVERIFIED`).
const VENDOR_HEADER_PITCH: f64 = 24.0;

/// Vertical pixel gap between dynamically attached `inventory - cell` rows (`vending_movie.js`; `UNVERIFIED`).
const VENDOR_ROW_GAP: f64 = 2.0;

/// Fraction of cell height filled by the centered rarity-tinted type icon (`vending_movie.js`; `UNVERIFIED`).
const VENDOR_ICON_FILL: f64 = 0.72;

/// Horizontal shift applied to `owTPI.main.mainCard._x` so the Item Card sits cleanly left of
/// `storagePanel` with a ~15 px gap and zero overlap (`UNVERIFIED` host layout calibration).
const VENDOR_CARD_SHIFT_X: f64 = -170.0;

/// Horizontal offset applied to `owTPI.main.compareCard._x` relative to `mainCard._x` so the
/// equipped Compare Card sits cleanly side-by-side without overlapping `mainCard` (`UNVERIFIED`).
const VENDOR_COMPARE_CARD_OFFSET_X: f64 = -335.0;

/// Maximum Credits value pushed into `vendingMachine.credits` (`digit1..digit8`;
/// `WillowInventory.GetCappedCurrencyAmount(0, ...) = 99_999_999`).
pub const MAX_VENDOR_DISPLAY_CREDITS: u32 = 99_999_999;

/// Maximum Eridium value pushed into `vendingMachine.eridium`
/// (`WillowInventory.GetCappedCurrencyAmount(1, ...) = 500`,
/// `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §3.2).
pub const MAX_VENDOR_DISPLAY_ERIDIUM: u32 = 500;

/// Opacity (`_alpha`) applied to `ring` and `scanlines` (`UNVERIFIED` host calibration).
const VENDOR_RING_ALPHA: f64 = 32.0;
const VENDOR_SCANLINES_ALPHA: f64 = 9.0;

/// Opacity (`_alpha`) applied to unaffordable or sold-out rows (`UNVERIFIED` host calibration).
const UNAFFORDABLE_ROW_ALPHA: f64 = 45.0;

/// Universal footer tooltip text colour and size (`#A4E8F3` at `SIZE="15"`, matching StatusMenu;
/// dimmed action colour `#707C84` for unpurchasable `[Enter] Purchase` as observed on
/// `04_real_vendor_ammo_buy.png` & `05_real_vendor_weapons_buy.png`; hex values `UNVERIFIED`).
const TOOLTIP_COLOR: &str = "#A4E8F3";
const TOOLTIP_DISABLED_COLOR: &str = "#707C84";
const TOOLTIP_SIZE: u32 = 15;

/// `ItemCard` stat & fun-stats calibration matching `inventory_movie.rs` / `item_card.js`
/// (`UNVERIFIED` host calibration).
const VENDOR_CARD_TEXT_SIZE: u32 = 16;
const VENDOR_CARD_TEXT_COLOR: u32 = 0xFFFFFF;
const VENDOR_CARD_SUBTITLE_COLOR: u32 = 0xA4E8F3;
const VENDOR_CARD_PROJECTILE_SIZE: u32 = 10;
const VENDOR_CARD_PROJECTILE_COLOR: u32 = 0xFFD100;
const VENDOR_FUN_STATS_OVERLAP: f64 = 6.0;
const VENDOR_ARROW_VALUE_GAP: f64 = 2.0;

/// Row text colours (`UNVERIFIED` host palette).
const ROW_SELECTED_COLOR: &str = "#FFD100";
const ROW_NORMAL_COLOR: &str = "#E6F2FA";
const ROW_DIMMED_COLOR: &str = "#8A929A";
const ROW_PRICE_ERROR_COLOR: &str = "#E84848";

/// Fallback `1280x720` hit-test geometry used only when a synthetic mock SWF has no vector shapes
/// for `getBounds(_root)` (`UNVERIFIED` host layout calibration).
const FALLBACK_TAB_BUYBACK_RECT: [f32; 4] = [310.0, 62.0, 445.0, 108.0];
const FALLBACK_TAB_BUY_RECT: [f32; 4] = [455.0, 62.0, 590.0, 108.0];
const FALLBACK_TAB_SELL_RECT: [f32; 4] = [600.0, 62.0, 735.0, 108.0];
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

    /// Canonical uppercase Borderlands 2 vendor machine banner (`MARCUS MUNITIONS`, `AMMO DUMP`,
    /// `ZED'S MEDS`, `BLACK MARKET`).
    pub const fn banner_title(self) -> &'static str {
        match self {
            VendorShopTheme::Weapons => "MARCUS MUNITIONS",
            VendorShopTheme::Ammo => "AMMO DUMP",
            VendorShopTheme::Health => "ZED'S MEDS",
            VendorShopTheme::BlackMarket => "BLACK MARKET",
        }
    }

    /// Representative panel accent colour (`0xRRGGBB`) matching BL2's four machine palettes
    /// (Marcus crimson-red `05`, Ammo green `04`, Zed slate-cyan, Black Market purple; `UNVERIFIED`).
    pub const fn accent_color_hex(self) -> u32 {
        match self {
            VendorShopTheme::Weapons => 0xC83C32,
            VendorShopTheme::Ammo => 0x6AA824,
            VendorShopTheme::Health => 0x7A98A8,
            VendorShopTheme::BlackMarket => 0x9C44D8,
        }
    }

    /// Infers the shop theme from `VendorOverlayView::shop_kind_label` or machine name (`UNVERIFIED`).
    pub fn from_shop_kind_label(label: &str) -> Self {
        let upper = label.to_ascii_uppercase();
        if upper.contains("BLACK MARKET")
            || upper.contains("ERIDIUM")
            || upper.contains("EARL")
            || upper.contains("SDU")
        {
            VendorShopTheme::BlackMarket
        } else if upper.contains("AMMO") || upper.contains("GRENADE") {
            VendorShopTheme::Ammo
        } else if upper.contains("HEALTH")
            || upper.contains("MED")
            || upper.contains("SHIELD")
            || upper.contains("ZED")
        {
            VendorShopTheme::Health
        } else {
            VendorShopTheme::Weapons
        }
    }

    /// Infers the shop theme from `view.shop_kind_label`, falling back to `view.vendor_name` when
    /// `shop_kind_label` is generic (e.g. `"VENDING MACHINE"` or empty; `UNVERIFIED`).
    pub fn from_vendor_view(view: &VendorOverlayView) -> Self {
        let label_upper = view.shop_kind_label.trim().to_ascii_uppercase();
        let is_generic = label_upper.is_empty() || label_upper == "VENDING MACHINE";
        if !is_generic {
            let from_label = Self::from_shop_kind_label(&view.shop_kind_label);
            if from_label != VendorShopTheme::Weapons
                || label_upper.contains("WEAPON")
                || label_upper.contains("MARCUS")
                || label_upper.contains("GUN")
            {
                return from_label;
            }
        }
        Self::from_shop_kind_label(&view.vendor_name)
    }

    /// Currency mode used by this vendor theme (`Eridium` for Crazy Earl's Black Market,
    /// `Cash` for standard Marcus / Zed / Ammo machines; `UNVERIFIED` host rule).
    pub const fn currency_kind(self) -> VendorCurrencyKind {
        match self {
            VendorShopTheme::BlackMarket => VendorCurrencyKind::Eridium,
            VendorShopTheme::Weapons | VendorShopTheme::Ammo | VendorShopTheme::Health => {
                VendorCurrencyKind::Cash
            }
        }
    }
}

/// Effective purchase status for a vendor row evaluated against live wallet, ammo pools, health,
/// and backpack capacity in BL2's `WillowVendingMachineBase.GetItemStatus` order (`04` & `05`
/// captures; host projection `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VendorRowPurchaseStatus {
    Purchasable,
    SoldOut,
    BackpackFull,
    InsufficientFunds,
    InsufficientEridium,
    AmmoFull,
    HealthFull,
}

impl VendorRowPurchaseStatus {
    /// True only when the player can buy this row right now.
    pub const fn is_purchasable(self) -> bool {
        matches!(self, VendorRowPurchaseStatus::Purchasable)
    }

    /// Short uppercase status badge displayed on fallback cards / diagnostics when unpurchasable.
    pub const fn status_label(self) -> Option<&'static str> {
        match self {
            VendorRowPurchaseStatus::Purchasable => None,
            VendorRowPurchaseStatus::SoldOut => Some("SOLD OUT"),
            VendorRowPurchaseStatus::BackpackFull => Some("BACKPACK FULL"),
            VendorRowPurchaseStatus::InsufficientFunds => Some("INSUFFICIENT FUNDS"),
            VendorRowPurchaseStatus::InsufficientEridium => Some("INSUFFICIENT ERIDIUM"),
            VendorRowPurchaseStatus::AmmoFull => Some("AMMO FULL"),
            VendorRowPurchaseStatus::HealthFull => Some("HEALTH FULL"),
        }
    }
}

/// Currency mode rendered in the vendor movie (`Cash` vs `Eridium`; `UNVERIFIED` host type).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VendorCurrencyKind {
    Cash,
    Eridium,
}

impl VendorCurrencyKind {
    /// Short currency prefix used in formatted price badges (`"$"` vs `"ER "`; `UNVERIFIED`).
    pub const fn symbol(self) -> &'static str {
        match self {
            VendorCurrencyKind::Cash => "$",
            VendorCurrencyKind::Eridium => "ER ",
        }
    }

    /// Uppercase currency badge label (`"CASH"` vs `"ERIDIUM"`; `UNVERIFIED`).
    pub const fn badge_label(self) -> &'static str {
        match self {
            VendorCurrencyKind::Cash => "CASH",
            VendorCurrencyKind::Eridium => "ERIDIUM",
        }
    }

    /// Formats a non-negative integer amount in this currency (`"$140"` vs `"ER 4"`).
    pub fn format_amount(self, amount: i32) -> String {
        let clamped = amount.max(0);
        match self {
            VendorCurrencyKind::Cash => format!("${clamped}"),
            VendorCurrencyKind::Eridium => format!("ER {clamped}"),
        }
    }

    /// Infers the effective currency for a vendor row from its `currency_symbol` and machine theme
    /// (`UNVERIFIED` host mapping).
    pub fn infer_from_row(row: &VendorRowView, theme: VendorShopTheme) -> Self {
        let sym = row.currency_symbol.trim().to_ascii_uppercase();
        if sym.contains("ERID") || sym == "ER" || theme == VendorShopTheme::BlackMarket {
            VendorCurrencyKind::Eridium
        } else {
            VendorCurrencyKind::Cash
        }
    }

    /// Checks whether the player can afford `price` given live cash and Eridium balances.
    pub const fn can_afford(self, price: i32, player_money: u32, player_eridium: u32) -> bool {
        if price <= 0 {
            return true;
        }
        let cost = price as u32;
        match self {
            VendorCurrencyKind::Cash => player_money >= cost,
            VendorCurrencyKind::Eridium => player_eridium >= cost,
        }
    }
}

/// Maximum clamped Item of the Day countdown duration in seconds (`99:59`; `UNVERIFIED`).
pub const MAX_IOTD_COUNTDOWN_SECONDS: f32 = 5999.0;

/// Maximum sold items retained in [`VendorBuyBackLedger`] (matching `MAX_BUY_BACK_ENTRIES = 20`;
/// `UNVERIFIED` in game).
pub const MAX_BUY_BACK_LEDGER_ENTRIES: usize = 20;

/// Default Eridium SDU upgrade tier cap per category in Crazy Earl's Sanctuary Black Market
/// (`UNVERIFIED` host stand-in).
pub const DEFAULT_BLACK_MARKET_MAX_TIER: u8 = 5;

/// SDU upgrade categories stocked by Crazy Earl's Black Market in Sanctuary (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlackMarketSduKind {
    Backpack,
    Bank,
    Pistol,
    Smg,
    Shotgun,
    AssaultRifle,
    Sniper,
    RocketLauncher,
    Grenade,
}

impl BlackMarketSduKind {
    /// All 9 SDU upgrade categories in deterministic catalog order (`UNVERIFIED`).
    pub const ALL: [BlackMarketSduKind; 9] = [
        BlackMarketSduKind::Backpack,
        BlackMarketSduKind::Bank,
        BlackMarketSduKind::Pistol,
        BlackMarketSduKind::Smg,
        BlackMarketSduKind::Shotgun,
        BlackMarketSduKind::AssaultRifle,
        BlackMarketSduKind::Sniper,
        BlackMarketSduKind::RocketLauncher,
        BlackMarketSduKind::Grenade,
    ];

    /// Clean-room own-words display title for this SDU category (`UNVERIFIED`).
    pub const fn display_name(self) -> &'static str {
        match self {
            BlackMarketSduKind::Backpack => "Backpack SDU",
            BlackMarketSduKind::Bank => "Bank SDU",
            BlackMarketSduKind::Pistol => "Pistol Ammo SDU",
            BlackMarketSduKind::Smg => "SMG Ammo SDU",
            BlackMarketSduKind::Shotgun => "Shotgun Ammo SDU",
            BlackMarketSduKind::AssaultRifle => "Assault Rifle Ammo SDU",
            BlackMarketSduKind::Sniper => "Sniper Rifle Ammo SDU",
            BlackMarketSduKind::RocketLauncher => "Rocket Launcher Ammo SDU",
            BlackMarketSduKind::Grenade => "Grenade SDU",
        }
    }

    /// Clean-room own-words capacity unit label (`"slots"` / `"rounds"` / `"grenades"`; `UNVERIFIED`).
    pub const fn unit_label(self) -> &'static str {
        match self {
            BlackMarketSduKind::Backpack | BlackMarketSduKind::Bank => "slots",
            BlackMarketSduKind::Grenade => "grenades",
            BlackMarketSduKind::Pistol
            | BlackMarketSduKind::Smg
            | BlackMarketSduKind::Shotgun
            | BlackMarketSduKind::AssaultRifle
            | BlackMarketSduKind::Sniper
            | BlackMarketSduKind::RocketLauncher => "rounds",
        }
    }

    /// Best-matching `item card - weapon type` icon frame label (`UNVERIFIED` stand-in).
    pub const fn type_icon_frame(self) -> Option<&'static str> {
        match self {
            BlackMarketSduKind::Backpack | BlackMarketSduKind::Bank => Some("Artifact"),
            BlackMarketSduKind::Pistol => Some("Pistol"),
            BlackMarketSduKind::Smg => Some("SMG"),
            BlackMarketSduKind::Shotgun => Some("Shotgun"),
            BlackMarketSduKind::AssaultRifle => Some("ar"),
            BlackMarketSduKind::Sniper => Some("Sniper"),
            BlackMarketSduKind::RocketLauncher => Some("Rocket"),
            BlackMarketSduKind::Grenade => Some("Grenade"),
        }
    }

    /// Starting capacity before any Black Market SDU tiers are bought (`UNVERIFIED` host stand-in).
    pub const fn base_capacity(self) -> u32 {
        match self {
            BlackMarketSduKind::Backpack => 12,
            BlackMarketSduKind::Bank => 6,
            BlackMarketSduKind::Pistol => 200,
            BlackMarketSduKind::Smg => 360,
            BlackMarketSduKind::Shotgun => 80,
            BlackMarketSduKind::AssaultRifle => 280,
            BlackMarketSduKind::Sniper => 48,
            BlackMarketSduKind::RocketLauncher => 12,
            BlackMarketSduKind::Grenade => 3,
        }
    }

    /// Capacity gained per SDU upgrade tier (`UNVERIFIED` host stand-in).
    pub const fn capacity_step(self) -> u32 {
        match self {
            BlackMarketSduKind::Backpack => 3,
            BlackMarketSduKind::Bank => 2,
            BlackMarketSduKind::Pistol => 100,
            BlackMarketSduKind::Smg => 120,
            BlackMarketSduKind::Shotgun => 20,
            BlackMarketSduKind::AssaultRifle => 140,
            BlackMarketSduKind::Sniper => 12,
            BlackMarketSduKind::RocketLauncher => 3,
            BlackMarketSduKind::Grenade => 1,
        }
    }

    /// Default tier cap in Sanctuary (`UNVERIFIED` host stand-in).
    pub const fn default_max_tier(self) -> u8 {
        DEFAULT_BLACK_MARKET_MAX_TIER
    }

    /// Eridium cost for purchasing `tier_zero_based` (`0` = first upgrade, `UNVERIFIED` host curve:
    /// `4, 8, 12, 16, 20` for base tiers 0..5, scaling monotonically above tier 4).
    pub const fn tier_cost_eridium(tier_zero_based: u8) -> u32 {
        match tier_zero_based {
            0 => 4,
            1 => 8,
            2 => 12,
            3 => 16,
            4 => 20,
            extra => 20u32.saturating_add((extra as u32 - 4).saturating_mul(10)),
        }
    }
}

/// Failure reason when attempting to buy an SDU upgrade from [`BlackMarketCatalog`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlackMarketPurchaseError {
    UnknownUpgrade,
    AlreadyMaxed,
    InsufficientEridium { required: u32, available: u32 },
}

/// One Eridium SDU upgrade row in Crazy Earl's Black Market (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlackMarketSduRow {
    pub kind: BlackMarketSduKind,
    pub current_tier: u8,
    pub max_tier: u8,
    pub current_capacity: u32,
    pub next_capacity: u32,
    pub next_cost_eridium: u32,
}

impl BlackMarketSduRow {
    /// Builds a validated SDU row, clamping `current_tier <= max_tier`.
    pub fn new(kind: BlackMarketSduKind, current_tier: u8, max_tier: u8) -> Self {
        let clamped_tier = current_tier.min(max_tier);
        let base = kind.base_capacity();
        let step = kind.capacity_step();
        let current_capacity = base.saturating_add(u32::from(clamped_tier).saturating_mul(step));
        let maxed = clamped_tier >= max_tier;
        let next_capacity = if maxed {
            current_capacity
        } else {
            current_capacity.saturating_add(step)
        };
        let next_cost_eridium = if maxed {
            0
        } else {
            BlackMarketSduKind::tier_cost_eridium(clamped_tier)
        };
        Self {
            kind,
            current_tier: clamped_tier,
            max_tier,
            current_capacity,
            next_capacity,
            next_cost_eridium,
        }
    }

    /// True when this SDU upgrade has reached its maximum tier and can no longer be purchased.
    pub const fn is_maxed(&self) -> bool {
        self.current_tier >= self.max_tier
    }

    /// True when the player owns enough Eridium and this SDU is not maxed out.
    pub const fn can_purchase(&self, player_eridium: u32) -> bool {
        !self.is_maxed() && player_eridium >= self.next_cost_eridium
    }

    /// Compact tier progress badge (e.g. `"TIER 2/5"` or `"MAX (5/5)"`; `UNVERIFIED`).
    pub fn progress_label(&self) -> String {
        if self.is_maxed() {
            format!("MAX ({}/{})", self.current_tier, self.max_tier)
        } else {
            format!("TIER {}/{}", self.current_tier, self.max_tier)
        }
    }

    /// Projects this SDU row into a [`VendorRowView`] priced in Eridium (`"ER "`).
    pub fn to_vendor_row(&self, player_eridium: u32) -> VendorRowView {
        let maxed = self.is_maxed();
        let affordable = self.can_purchase(player_eridium);
        let subtitle = if maxed {
            format!(
                "{} | Capacity: {} {} (Maxed)",
                self.progress_label(),
                self.current_capacity,
                self.kind.unit_label()
            )
        } else {
            format!(
                "{} | {} -> {} {}",
                self.progress_label(),
                self.current_capacity,
                self.next_capacity,
                self.kind.unit_label()
            )
        };
        VendorRowView {
            title: self.kind.display_name().to_string(),
            subtitle,
            rarity_name: if maxed {
                "Maxed Upgrade".to_string()
            } else {
                "Eridium SDU".to_string()
            },
            rarity_color: [0.65, 0.25, 0.95],
            price: if maxed {
                0
            } else {
                self.next_cost_eridium.min(i32::MAX as u32) as i32
            },
            currency_symbol: VendorCurrencyKind::Eridium.symbol().to_string(),
            featured: false,
            sold_out: maxed,
            affordable,
        }
    }

    /// Builds a structured [`VendorCardDetail`] displaying current tier, capacity, and next upgrade.
    pub fn to_card_detail(&self) -> VendorCardDetail {
        let mut stats = vec![
            VendorCardStat::new("Upgrade Tier", self.progress_label(), "none"),
            VendorCardStat::new(
                "Current Capacity",
                format!("{} {}", self.current_capacity, self.kind.unit_label()),
                "none",
            ),
        ];
        let fun_stats = if self.is_maxed() {
            stats.push(VendorCardStat::new("Status", "MAXED", "none"));
            vec![VendorFunStatLine::colored_bullet(
                "Maximum capacity reached for this upgrade.",
                0x8A929A,
            )]
        } else {
            stats.push(
                VendorCardStat::new(
                    "Next Capacity",
                    format!("{} {}", self.next_capacity, self.kind.unit_label()),
                    "none",
                )
                .with_compare(VendorCompareArrow::Better),
            );
            vec![VendorFunStatLine::colored_bullet(
                format!(
                    "Permanently expands {} capacity by +{} {} for ER {}.",
                    self.kind.display_name(),
                    self.kind.capacity_step(),
                    self.kind.unit_label(),
                    self.next_cost_eridium
                ),
                0xD08CFF,
            )]
        };
        VendorCardDetail {
            manufacturer: String::new(),
            type_icon: self.kind.type_icon_frame().map(str::to_string),
            element: None,
            level_requirement: None,
            stats,
            consumable_subtitle: None,
            fun_stats,
            fun_stats_markup: None,
            thumbnail_url: None,
            has_external_thumbnail: false,
        }
    }
}

/// Complete Sanctuary Black Market SDU catalog state (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlackMarketCatalog {
    pub rows: Vec<BlackMarketSduRow>,
}

impl Default for BlackMarketCatalog {
    fn default() -> Self {
        Self::default_sanctuary()
    }
}

impl BlackMarketCatalog {
    /// Builds all 9 Sanctuary Black Market SDU upgrade rows starting at tier 0 (`UNVERIFIED`).
    pub fn default_sanctuary() -> Self {
        let rows = BlackMarketSduKind::ALL
            .into_iter()
            .map(|kind| BlackMarketSduRow::new(kind, 0, kind.default_max_tier()))
            .collect();
        Self { rows }
    }

    /// Looks up an SDU row by [`BlackMarketSduKind`].
    pub fn row(&self, kind: BlackMarketSduKind) -> Option<&BlackMarketSduRow> {
        self.rows.iter().find(|r| r.kind == kind)
    }

    /// Attempts to purchase the next tier of `kind`, deducting from `player_eridium` on success.
    pub fn try_purchase(
        &mut self,
        kind: BlackMarketSduKind,
        player_eridium: &mut u32,
    ) -> Result<&BlackMarketSduRow, BlackMarketPurchaseError> {
        let idx = self
            .rows
            .iter()
            .position(|r| r.kind == kind)
            .ok_or(BlackMarketPurchaseError::UnknownUpgrade)?;
        if self.rows[idx].is_maxed() {
            return Err(BlackMarketPurchaseError::AlreadyMaxed);
        }
        let cost = self.rows[idx].next_cost_eridium;
        if *player_eridium < cost {
            return Err(BlackMarketPurchaseError::InsufficientEridium {
                required: cost,
                available: *player_eridium,
            });
        }
        *player_eridium -= cost;
        let next_tier = self.rows[idx].current_tier.saturating_add(1);
        let max_tier = self.rows[idx].max_tier;
        self.rows[idx] = BlackMarketSduRow::new(kind, next_tier, max_tier);
        Ok(&self.rows[idx])
    }

    /// Attempts to purchase the next tier of the SDU at row `index`, deducting from
    /// `player_eridium` on success and rejecting out-of-bounds indices cleanly.
    pub fn try_purchase_at(
        &mut self,
        index: usize,
        player_eridium: &mut u32,
    ) -> Result<&BlackMarketSduRow, BlackMarketPurchaseError> {
        let kind = self
            .rows
            .get(index)
            .map(|r| r.kind)
            .ok_or(BlackMarketPurchaseError::UnknownUpgrade)?;
        self.try_purchase(kind, player_eridium)
    }

    /// Builds a ready-to-sync `(VendorOverlayView, VendorMovieDetails)` pair for
    /// [`Bl2VendorMovieDriver::sync_view_with_details`].
    pub fn build_overlay_view(
        &self,
        player_eridium: u32,
        selected_index: usize,
        toast: Option<(String, bool)>,
    ) -> (VendorOverlayView, VendorMovieDetails) {
        let rows: Vec<VendorRowView> = self
            .rows
            .iter()
            .map(|r| r.to_vendor_row(player_eridium))
            .collect();
        let row_details: Vec<Option<VendorCardDetail>> = self
            .rows
            .iter()
            .map(|r| Some(r.to_card_detail()))
            .collect();
        let clamped_selected = if rows.is_empty() {
            0
        } else {
            selected_index.min(rows.len() - 1)
        };
        let (toast_msg, toast_is_error) = match toast {
            Some((msg, is_err)) => (Some(msg), is_err),
            None => (None, false),
        };
        let view = VendorOverlayView {
            vendor_name: "Black Market".to_string(),
            shop_kind_label: "BLACK MARKET (ERIDIUM)".to_string(),
            tab: VendorTab::Buy,
            selected_index: clamped_selected,
            player_money: 0,
            countdown_text: "00:00".to_string(),
            featured: None,
            rows,
            toast: toast_msg,
            toast_is_error,
        };
        let details = VendorMovieDetails::default()
            .with_eridium(player_eridium)
            .with_row_details(row_details);
        (view, details)
    }
}

/// One sold item recorded in [`VendorBuyBackLedger`] at its exact full refund price (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct VendorBuyBackRecord {
    pub row: VendorRowView,
    pub detail: Option<VendorCardDetail>,
    pub refund_price: i32,
}

/// Bounded Buy Back ledger preserving sold items at exact full-refund pricing (no markup;
/// `UNVERIFIED` host helper matching `MAX_BUY_BACK_LEDGER_ENTRIES`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VendorBuyBackLedger {
    entries: Vec<VendorBuyBackRecord>,
}

impl VendorBuyBackLedger {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[VendorBuyBackRecord] {
        &self.entries
    }

    /// Records a sold item, preserving its exact full refund price (`>= 0`) and keeping the
    /// newest [`MAX_BUY_BACK_LEDGER_ENTRIES`] items (FIFO eviction).
    pub fn record_sale(&mut self, mut item: VendorRowView, detail: Option<VendorCardDetail>) {
        let refund_price = item.price.max(0);
        item.price = refund_price;
        item.sold_out = false;
        item.featured = false;
        if item.currency_symbol.trim().is_empty() {
            item.currency_symbol = "$".to_string();
        }
        if self.entries.len() >= MAX_BUY_BACK_LEDGER_ENTRIES {
            let overflow = self.entries.len() + 1 - MAX_BUY_BACK_LEDGER_ENTRIES;
            self.entries.drain(0..overflow);
        }
        self.entries.push(VendorBuyBackRecord {
            row: item,
            detail,
            refund_price,
        });
    }

    /// Produces live Buy Back [`VendorRowView`] + [`VendorCardDetail`] vectors with affordability
    /// evaluated against `player_money` at exact full refund pricing.
    pub fn buy_back_rows(
        &self,
        player_money: u32,
    ) -> (Vec<VendorRowView>, Vec<Option<VendorCardDetail>>) {
        let mut rows = Vec::with_capacity(self.entries.len());
        let mut details = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            let mut row = entry.row.clone();
            row.price = entry.refund_price;
            row.sold_out = false;
            row.featured = false;
            row.affordable = VendorCurrencyKind::Cash.can_afford(entry.refund_price, player_money, 0);
            rows.push(row);
            details.push(entry.detail.clone());
        }
        (rows, details)
    }

    /// Buys back the item at `index` for its exact `refund_price`, deducting from `player_money`.
    pub fn try_buy_back(
        &mut self,
        index: usize,
        player_money: &mut u32,
    ) -> Result<VendorBuyBackRecord, &'static str> {
        let Some(entry) = self.entries.get(index) else {
            return Err("NO ITEMS");
        };
        let cost = entry.refund_price.max(0) as u32;
        if *player_money < cost {
            return Err("INSUFFICIENT FUNDS");
        }
        *player_money -= cost;
        Ok(self.entries.remove(index))
    }
}

/// Visual framing hint for the Item of the Day card & countdown badge (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VendorIotdFrameStyle {
    pub background_style: &'static str,
    pub show_featured_badge: bool,
    pub urgency_color_hex: &'static str,
}

/// Stock progression tier across early Southern Shelf / Liar's Berg (level 2–3) and Sanctuary
/// (level 7–9+) vending machines (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VendorStockTier {
    EarlyOpening,
    LiarsBerg,
    SanctuaryMid,
    HighLevel,
}

impl VendorStockTier {
    /// Classifies an item or vendor level into its progression band (`UNVERIFIED`).
    pub const fn for_level(level: u32) -> Self {
        match level {
            0..=1 => VendorStockTier::EarlyOpening,
            2..=4 => VendorStockTier::LiarsBerg,
            5..=12 => VendorStockTier::SanctuaryMid,
            _ => VendorStockTier::HighLevel,
        }
    }

    /// Monotonic finite BL2 economy level-scaling multiplier (`1.12^(level - 1)`, clamped `1..=80`;
    /// `GD_Economy.Universal.Att_UniversalPriceIncreasePerLevelScaler = 1.12`, confirmed live on
    /// 63/63 rows in `docs/verification/VENDORS.md` §6).
    pub fn level_price_scale(level: u32) -> f32 {
        let lv = level.clamp(1, 80);
        let scale = ow_core::num::pow_f32(1.12_f32, (lv - 1) as f32);
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        }
    }

    /// Live-confirmed BL2 Sanctuary vending markup factor (`level * 0.14 + 4.1`, confirmed on
    /// 79/79 live rows in `VENDORS.md` §3; e.g. `5.22x` at Level 8 Sanctuary).
    pub fn sanctuary_buy_markup(item_level: u32) -> f32 {
        let lv = item_level.clamp(1, 80) as f32;
        lv * 0.14_f32 + 4.1_f32
    }

    /// Exact BL2 Sanctuary shop buy price (`trunc(monetary_value * (level * 0.14 + 4.1))`, capped
    /// at [`MAX_VENDOR_DISPLAY_CREDITS`]; confirmed on 79/79 rows in `VENDORS.md` §3 and verified on
    /// `04_real_vendor_ammo_buy.png` `$10` & `05_real_vendor_weapons_buy.png` `$840`).
    pub fn buy_price_from_monetary_value(monetary_value: i32, item_level: u32) -> i32 {
        if monetary_value <= 0 {
            return 0;
        }
        let product = (monetary_value as f32) * Self::sanctuary_buy_markup(item_level);
        if !product.is_finite() || product <= 0.0 {
            return monetary_value.max(1);
        }
        let trunc = ow_core::num::trunc_i32(product);
        trunc.clamp(1, MAX_VENDOR_DISPLAY_CREDITS as i32)
    }

    /// Exact BL2 player sell-to-buy payout ratio (`1.0 / (level * 0.14 + 4.1)` since selling pays
    /// exact `MonetaryValue` while buying applies `level * 0.14 + 4.1`).
    pub fn sell_to_buy_ratio(item_level: u32) -> f32 {
        1.0_f32 / Self::sanctuary_buy_markup(item_level)
    }

    /// Scales a base vendor price cleanly across Liar's Berg and Sanctuary item levels using BL2's
    /// confirmed `1.12` economy level scaler (`VENDORS.md` §6).
    pub fn scale_stock_price(base_price: i32, item_level: u32) -> i32 {
        if base_price <= 0 {
            return 0;
        }
        let scaled = (base_price as f64) * f64::from(Self::level_price_scale(item_level));
        if !scaled.is_finite() {
            return base_price.max(1);
        }
        (scaled.round() as i64).clamp(1, i64::from(MAX_VENDOR_DISPLAY_CREDITS as i32)) as i32
    }
}

/// Deterministic item-card layout metrics computed across Liar's Berg (lv 2–3) and Sanctuary
/// (lv 7–9+) stock so item cards scale cleanly without clipping or overlapping badges (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VendorCardLayoutMetrics {
    pub stock_tier: VendorStockTier,
    pub effective_item_level: u32,
    pub level_requirement_met: bool,
    pub title_lines: u8,
    pub visible_stat_rows: usize,
    pub estimated_fun_lines: usize,
    pub extra_card_height_px: f64,
}

/// Active tab displayed in the native `TwoPanelInterface` header (`Buy`, `BuyBack`, `Sell`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorMovieTab {
    Buy,
    BuyBack,
    Sell,
}

impl VendorMovieTab {
    /// Observed `HeaderNavBar.SetActiveTab(_side)` argument matching real BL2's header icons
    /// (`leftIcon` = `buyback-*`, `middleIcon` = `$` purchase, `rightIcon` = `backpack-*` sell;
    /// live-confirmed 2026-12-12 `04_real_vendor_ammo_buy.png` & `05_real_vendor_weapons_buy.png`).
    pub const fn header_side(self) -> &'static str {
        match self {
            VendorMovieTab::BuyBack => "left",
            VendorMovieTab::Buy => "middle",
            VendorMovieTab::Sell => "right",
        }
    }

    /// Top header tab heading displayed in `TwoPanelInterface.SetHeader` (live-confirmed
    /// 2026-12-12: `"PURCHASE"` on Buy tab; `"SELL"` and `"BUY BACK"` on Sell / Buy Back tabs).
    pub const fn header_title(self) -> &'static str {
        match self {
            VendorMovieTab::Buy => "PURCHASE",
            VendorMovieTab::BuyBack => "BUY BACK",
            VendorMovieTab::Sell => "SELL",
        }
    }

    /// List panel header label passed to `storagePanel.SetSortLabel` (live-confirmed 2026-12-12:
    /// `"SHOP"` on Buy tab, `"BACKPACK"` on Sell tab).
    pub const fn list_panel_title(self) -> &'static str {
        match self {
            VendorMovieTab::Buy => "SHOP",
            VendorMovieTab::Sell => "BACKPACK",
            VendorMovieTab::BuyBack => "BUY BACK",
        }
    }

    /// Advances to the next tab in `Buy -> Sell -> BuyBack -> Buy` order.
    pub const fn next(self) -> Self {
        match self {
            VendorMovieTab::Buy => VendorMovieTab::Sell,
            VendorMovieTab::Sell => VendorMovieTab::BuyBack,
            VendorMovieTab::BuyBack => VendorMovieTab::Buy,
        }
    }

    /// Moves to the previous tab in `Buy -> BuyBack -> Sell -> Buy` order.
    pub const fn prev(self) -> Self {
        match self {
            VendorMovieTab::Buy => VendorMovieTab::BuyBack,
            VendorMovieTab::BuyBack => VendorMovieTab::Sell,
            VendorMovieTab::Sell => VendorMovieTab::Buy,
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

impl VendorBootReport {
    /// True when any critical clip required to avoid blank rendering is absent (`UNVERIFIED`
    /// host-side diagnostic check).
    pub const fn has_missing_critical_clips(&self) -> bool {
        !self.has_vending_machine
            || !self.has_two_panel_interface
            || !self.has_header
            || !self.has_item_card
    }

    /// Names of missing expected Scaleform clips discovered during boot (`UNVERIFIED` telemetry).
    pub fn missing_clip_names(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if !self.has_vending_machine {
            missing.push("vendingMachine");
        }
        if !self.has_two_panel_interface {
            missing.push("twoPanelInterface");
        }
        if !self.has_iotd {
            missing.push("vendingMachine.iotd");
        }
        if !self.has_header {
            missing.push("twoPanelInterface.header");
        }
        if !self.has_currency {
            missing.push("vendingMachine.credits/eridium");
        }
        if !self.has_item_card {
            missing.push("twoPanelInterface.mainCard");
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

/// Strictly additive boot and fallback telemetry snapshot for [`Bl2VendorMovieDriver`]
/// (`UNVERIFIED` host-side budget thresholds and diagnostics).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VendorBootDiagnostics {
    pub boot_ticks: u32,
    pub boot_budget_frames: u32,
    pub boot_budget_exceeded: bool,
    pub used_external_tpi: bool,
    pub used_fallback_tpi: bool,
    pub icons_ready: bool,
    pub using_dynamic_rows: bool,
    pub settle_frames_remaining: u8,
    pub avm_calls_total: u64,
    pub boot_report: VendorBootReport,
}

impl VendorBootDiagnostics {
    /// True when the boot budget was exceeded or any critical clip is missing.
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
        if self.used_fallback_tpi {
            notes.push("fallback twoPanelInterface stub".to_string());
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

/// One grouped entry rendered inside `storagePanel.owRows`: either a centered white uppercase
/// section header (`AMMO`, `GRENADES`, `GRENADE MODS`, `WEAPONS`, `HEALTH`, `SHIELDS`, `CLASS MODS`)
/// or an item cell pointing back to its index in `VendorOverlayView::rows`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorListEntry {
    Header(&'static str),
    Row { row_index: usize },
}

/// Compare arrow indicator for a [`VendorCardStat`] row (`"up"`, `"down"`, `"blank"`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VendorCompareArrow {
    #[default]
    None,
    Better,
    Worse,
    Equal,
}

impl VendorCompareArrow {
    pub const fn as_label(self) -> &'static str {
        match self {
            VendorCompareArrow::Better => "up",
            VendorCompareArrow::Worse => "down",
            VendorCompareArrow::None | VendorCompareArrow::Equal => "blank",
        }
    }

    /// Returns the symmetric arrow shown on the paired equipped `compareCard` (`Better <-> Worse`).
    pub const fn inverted(self) -> Self {
        match self {
            VendorCompareArrow::Better => VendorCompareArrow::Worse,
            VendorCompareArrow::Worse => VendorCompareArrow::Better,
            VendorCompareArrow::Equal => VendorCompareArrow::Equal,
            VendorCompareArrow::None => VendorCompareArrow::None,
        }
    }

    /// Display tint hex (`VENDOR_COMPARE_BETTER_HEX` green, `VENDOR_COMPARE_WORSE_HEX` red,
    /// `VENDOR_COMPARE_EQUAL_HEX` neutral; `UNVERIFIED`).
    pub const fn color_hex(self) -> u32 {
        match self {
            VendorCompareArrow::Better => VENDOR_COMPARE_BETTER_HEX,
            VendorCompareArrow::Worse => VENDOR_COMPARE_WORSE_HEX,
            VendorCompareArrow::None | VendorCompareArrow::Equal => VENDOR_COMPARE_EQUAL_HEX,
        }
    }
}

impl From<VendorStatDeltaKind> for VendorCompareArrow {
    fn from(kind: VendorStatDeltaKind) -> Self {
        match kind {
            VendorStatDeltaKind::None => VendorCompareArrow::None,
            VendorStatDeltaKind::Better => VendorCompareArrow::Better,
            VendorStatDeltaKind::Worse => VendorCompareArrow::Worse,
            VendorStatDeltaKind::Equal => VendorCompareArrow::Equal,
        }
    }
}

impl From<VendorCompareArrow> for VendorStatDeltaKind {
    fn from(arrow: VendorCompareArrow) -> Self {
        match arrow {
            VendorCompareArrow::None => VendorStatDeltaKind::None,
            VendorCompareArrow::Better => VendorStatDeltaKind::Better,
            VendorCompareArrow::Worse => VendorStatDeltaKind::Worse,
            VendorCompareArrow::Equal => VendorStatDeltaKind::Equal,
        }
    }
}

/// One structured stat row on the native BL2 `ItemCard` (`Damage`, `Accuracy`, `Fire Rate`,
/// `Reload Speed`, `Magazine Size`, elemental DPS/Chance, shield/grenade stats).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorCardStat {
    pub label: String,
    pub display: String,
    pub icon: String,
    pub compare: VendorCompareArrow,
    pub pellets: Option<u32>,
}

impl VendorCardStat {
    pub fn new(
        label: impl Into<String>,
        display: impl Into<String>,
        icon: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            display: display.into(),
            icon: icon.into(),
            compare: VendorCompareArrow::None,
            pellets: None,
        }
    }

    pub fn with_compare(mut self, compare: VendorCompareArrow) -> Self {
        self.compare = compare;
        self
    }

    pub fn with_pellets(mut self, pellets: u32) -> Self {
        self.pellets = (pellets > 1).then_some(pellets);
        self
    }
}

/// One bulleted perk / description line rendered inside `mainCard.funstats`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorFunStatLine {
    pub text: String,
    pub color_hex: Option<u32>,
    pub bulleted: bool,
}

impl VendorFunStatLine {
    pub fn bullet(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color_hex: None,
            bulleted: true,
        }
    }

    pub fn colored_bullet(text: impl Into<String>, color_hex: u32) -> Self {
        Self {
            text: text.into(),
            color_hex: Some(color_hex & 0x00FF_FFFF),
            bulleted: true,
        }
    }
}

/// Optional rich BL2 `ItemCard` and thumbnail metadata for a vendor row or `ITEM OF THE DAY`,
/// supplied by Wave 2 via [`VendorMovieDetails`] (keeping existing [`VendorOverlayView`] callers
/// 100% backwards-compatible).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VendorCardDetail {
    /// Lowercase BL2 manufacturer frame tag (`"dahl"`, `"jakobs"`, `"hyperion"`, `"torgue"`,
    /// `"maliwan"`, `"vladof"`, `"tediore"`, `"bandit"`, `"anshin"`, `"pangolin"`, or `""`).
    pub manufacturer: String,
    /// Explicit `item card - weapon type` frame label (`"Pistol"`, `"SMG"`, `"ar"`, `"Shotgun"`,
    /// `"Sniper"`, `"Rocket"`, `"Shield"`, `"Grenade"`, `"health"`, `"Class Mod"`, `"Artifact"`).
    pub type_icon: Option<String>,
    /// Optional elemental icon frame (`"fire"`, `"shock"`, `"corrosive"`, `"slag"`, `"explosive"`).
    pub element: Option<String>,
    /// Optional required level (`> 1` displays `"LEVEL REQUIREMENT: <N>"` top banner).
    pub level_requirement: Option<u32>,
    /// Structured weapon / shield / grenade mod top stat rows (up to 7).
    pub stats: Vec<VendorCardStat>,
    /// Optional cyan subtitle bar shown on Ammo / Health consumable cards (e.g. `"Ammunition"` or
    /// `"Health"`, matching `04_real_vendor_ammo_buy.png`).
    pub consumable_subtitle: Option<String>,
    /// Structured perk / description lines formatted into `SetFunStats`.
    pub fun_stats: Vec<VendorFunStatLine>,
    /// Optional pre-formatted Flash HTML passed directly to `SetFunStats` when non-empty.
    pub fun_stats_markup: Option<String>,
    /// Optional virtual PNG/SWF asset URL loaded into the cell via `loadMovie` when registered in
    /// `RuffleMoviePlayer`'s virtual asset table.
    pub thumbnail_url: Option<String>,
    /// When true, suppresses the 2D rarity-tinted `typeIcon` fallback in this cell so Wave 2 can
    /// composite a GPU-rendered 3D thumbnail using [`Bl2VendorMovieDriver::visual_layout`].
    pub has_external_thumbnail: bool,
}

/// One ammo pool entry `(current, max)` for the native Ammo Dump bottom-left `AMMO` panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VendorAmmoPoolEntry {
    pub current: i32,
    pub max: i32,
}

/// Ammo pool identifier mapped to `vendingMachine.ammo` text-field stems and `highlight` frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorAmmoKind {
    Pistol,
    Ar,
    Shotgun,
    Smg,
    Sniper,
    Launcher,
    Grenade,
}

impl VendorAmmoKind {
    /// Returns `(clip_stem, highlight_frame)` observed on `vendingMachine.ammo` (`VENDORS.md` §10).
    pub const fn clip_and_highlight(self) -> (&'static str, &'static str) {
        match self {
            VendorAmmoKind::Pistol => ("ammo_repeater", "pistol"),
            VendorAmmoKind::Ar => ("ammo_ar", "ar"),
            VendorAmmoKind::Shotgun => ("ammo_shotgun", "shotgun"),
            VendorAmmoKind::Smg => ("ammo_smg", "smg"),
            VendorAmmoKind::Sniper => ("ammo_sniper", "sniper"),
            VendorAmmoKind::Launcher => ("ammo_rocket", "rocket"),
            VendorAmmoKind::Grenade => ("ammo_grenade", "grenade"),
        }
    }
}

/// Live 7-pool ammo readout displayed in `vendingMachine.ammo` on Ammo Dump machines
/// (live-confirmed 2026-12-12 `04_real_vendor_ammo_buy.png`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VendorAmmoPanelSnapshot {
    pub pistol: VendorAmmoPoolEntry,
    pub ar: VendorAmmoPoolEntry,
    pub shotgun: VendorAmmoPoolEntry,
    pub smg: VendorAmmoPoolEntry,
    pub sniper: VendorAmmoPoolEntry,
    pub launcher: VendorAmmoPoolEntry,
    pub grenade: VendorAmmoPoolEntry,
    /// Optional explicit yellow highlight override; when `None`, inferred from the selected row.
    pub highlighted: Option<VendorAmmoKind>,
}

impl VendorAmmoPanelSnapshot {
    /// Returns the `(current, max)` pool entry for `kind`.
    pub const fn pool(self, kind: VendorAmmoKind) -> VendorAmmoPoolEntry {
        match kind {
            VendorAmmoKind::Pistol => self.pistol,
            VendorAmmoKind::Ar => self.ar,
            VendorAmmoKind::Shotgun => self.shotgun,
            VendorAmmoKind::Smg => self.smg,
            VendorAmmoKind::Sniper => self.sniper,
            VendorAmmoKind::Launcher => self.launcher,
            VendorAmmoKind::Grenade => self.grenade,
        }
    }

    /// True when the pool for `kind` has a positive cap and is completely full (`current >= max`).
    pub const fn is_full(self, kind: VendorAmmoKind) -> bool {
        let entry = self.pool(kind);
        entry.max > 0 && entry.current >= entry.max
    }

    /// Rounds or grenades missing before the pool for `kind` reaches its cap (`>= 0`).
    pub const fn missing(self, kind: VendorAmmoKind) -> i32 {
        let entry = self.pool(kind);
        if entry.max > entry.current {
            entry.max - entry.current
        } else {
            0
        }
    }

    /// Evaluates all 7 ammo pools for a quick `"Refill All Ammo"` action cue (`UNVERIFIED`).
    pub fn refill_all_cue(
        self,
        player_money: u32,
        cost_per_missing_pool: i32,
    ) -> VendorAmmoRefillCue {
        compute_ammo_refill_cue(&self, player_money, cost_per_missing_pool)
    }
}

/// Summary & prompt badge for Ammo Dump `"Refill All Ammo"` interaction (`UNVERIFIED` host cue).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorAmmoRefillCue {
    pub pools_needing_refill: usize,
    pub total_missing_rounds: i32,
    pub estimated_cost: i32,
    pub affordable: bool,
    pub label: String,
}

/// Computes the Ammo Dump `"Refill All Ammo"` cue from all 7 pools and live player cash
/// (`UNVERIFIED` host stand-in pricing; zero game-derived price table).
pub fn compute_ammo_refill_cue(
    ammo: &VendorAmmoPanelSnapshot,
    player_money: u32,
    cost_per_missing_pool: i32,
) -> VendorAmmoRefillCue {
    const ALL_POOLS: [VendorAmmoKind; 7] = [
        VendorAmmoKind::Pistol,
        VendorAmmoKind::Ar,
        VendorAmmoKind::Shotgun,
        VendorAmmoKind::Smg,
        VendorAmmoKind::Sniper,
        VendorAmmoKind::Launcher,
        VendorAmmoKind::Grenade,
    ];
    let mut pools_needing_refill = 0usize;
    let mut total_missing_rounds: i32 = 0;
    for kind in ALL_POOLS {
        let missing = ammo.missing(kind);
        if missing > 0 {
            pools_needing_refill += 1;
            total_missing_rounds = total_missing_rounds.saturating_add(missing);
        }
    }
    if pools_needing_refill == 0 {
        return VendorAmmoRefillCue {
            pools_needing_refill: 0,
            total_missing_rounds: 0,
            estimated_cost: 0,
            affordable: true,
            label: "ALL AMMO FULL".to_string(),
        };
    }
    let unit = cost_per_missing_pool.max(0);
    let estimated_cost = unit.saturating_mul(pools_needing_refill as i32);
    let affordable = VendorCurrencyKind::Cash.can_afford(estimated_cost, player_money, 0);
    let label = if affordable {
        format!("[R] Refill All Ammo (${estimated_cost})")
    } else {
        format!("[R] Refill All Ammo (${estimated_cost}) - Insufficient Funds")
    };
    VendorAmmoRefillCue {
        pools_needing_refill,
        total_missing_rounds,
        estimated_cost,
        affordable,
        label,
    }
}

/// Live player health & shield values displayed in `vendingMachine.healthBar` / `shieldBar` on
/// Dr. Zed machines (`VENDORS.md` §10).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VendorHealthShieldSnapshot {
    pub health_current: f32,
    pub health_max: f32,
    pub shield_current: f32,
    pub shield_max: f32,
}

/// Side-by-side equipped item card & stat-delta payload rendered on `{tpi}.compareCard` when
/// `[E]` Compare Mode is active (`UNVERIFIED` host layout).
#[derive(Debug, Clone, PartialEq)]
pub struct VendorCompareCardData {
    pub equipped_slot_index: usize,
    pub equipped_slot_label: String,
    pub equipped_row: VendorRowView,
    pub equipped_detail: VendorCardDetail,
    pub stat_deltas: Vec<VendorCompareStatDelta>,
    pub cyclable_slot_count: usize,
}

impl VendorCompareCardData {
    /// Converts a [`VendorCompareSnapshot`] from [`crate::vendors::VendorsState::compare_snapshot`]
    /// into a ready-to-render [`VendorCompareCardData`] for `{tpi}.compareCard` (`UNVERIFIED`).
    pub fn from_snapshot(snapshot: &VendorCompareSnapshot) -> Self {
        let equipped_row = VendorRowView {
            title: snapshot.equipped_title.clone(),
            subtitle: snapshot.equipped_subtitle.clone(),
            rarity_name: snapshot.equipped_rarity_name.clone(),
            rarity_color: snapshot.equipped_rarity_color,
            price: snapshot.equipped_value.max(0),
            currency_symbol: "$".to_string(),
            featured: false,
            sold_out: false,
            affordable: true,
        };
        let stats: Vec<VendorCardStat> = snapshot
            .equipped_stats
            .iter()
            .map(|row| {
                let arrow = snapshot
                    .stat_deltas
                    .iter()
                    .find(|d| d.label.eq_ignore_ascii_case(&row.label))
                    .map(|d| VendorCompareArrow::from(d.delta_kind).inverted())
                    .unwrap_or(VendorCompareArrow::None);
                let mut st = VendorCardStat::new(row.label.clone(), row.display.clone(), row.icon.clone())
                    .with_compare(arrow);
                if let Some(p) = row.pellets {
                    st = st.with_pellets(p);
                }
                st
            })
            .collect();
        let mut fun_stats = vec![VendorFunStatLine::colored_bullet(
            snapshot.equipped_slot_label.clone(),
            0xA4E8F3,
        )];
        if let Some(ref flav) = snapshot.equipped_flavor {
            for line in flav.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                fun_stats.push(VendorFunStatLine::bullet(line));
            }
        }
        let equipped_detail = VendorCardDetail {
            manufacturer: snapshot.equipped_manufacturer.clone(),
            type_icon: snapshot.equipped_type_icon.clone(),
            element: snapshot.equipped_element.clone(),
            level_requirement: (snapshot.equipped_level > 1).then_some(snapshot.equipped_level),
            stats,
            consumable_subtitle: None,
            fun_stats,
            fun_stats_markup: snapshot.equipped_fun_stats_markup.clone(),
            thumbnail_url: None,
            has_external_thumbnail: false,
        };
        Self {
            equipped_slot_index: snapshot.equipped_slot_index,
            equipped_slot_label: snapshot.equipped_slot_label.clone(),
            equipped_row,
            equipped_detail,
            stat_deltas: snapshot.stat_deltas.clone(),
            cyclable_slot_count: snapshot.cyclable_slot_count,
        }
    }

    /// Computes a compact [`VendorStatCompareSummary`] with green up / red down / neutral arrows
    /// from this card's `stat_deltas` (inverting `ShieldRechargeDelay` / `ReloadSpeed`; **UNVERIFIED**).
    pub fn compare_summary(&self) -> VendorStatCompareSummary {
        VendorStatCompareSummary::from_deltas(&self.stat_deltas)
    }
}

/// Formats a compact Flash HTML badge summarizing upgrade/downgrade arrow counts from a
/// [`VendorStatCompareSummary`] (e.g. `▲2 ▼1`; **UNVERIFIED** host markup).
pub fn format_compare_summary_badge_html(summary: &VendorStatCompareSummary) -> String {
    let color = hex_u32_to_css(summary.overall_color_hex);
    let label = match summary.overall_arrow {
        VendorStatDeltaKind::Better => {
            format!("▲{} ▼{}", summary.upgrades, summary.downgrades)
        }
        VendorStatDeltaKind::Worse => {
            format!("▼{} ▲{}", summary.downgrades, summary.upgrades)
        }
        VendorStatDeltaKind::Equal => format!("—{}", summary.neutrals),
        VendorStatDeltaKind::None => "—".to_string(),
    };
    format!(
        "<FONT COLOR=\"{color}\">{}</FONT>",
        escape_flash_html(&label)
    )
}

// ------------------------------------------------------------------------------------------------ first-hour shield & grenade archetype badges (UNVERIFIED)

/// Concise shield behavior archetype tag surfaced on vendor & HUD stat cards (`UNVERIFIED`
/// host taxonomy and display colors; zero Gearbox prose).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GearShieldArchetype {
    Amp,
    Nova,
    Spike,
    Turtle,
    Booster,
    FastRecharge,
}

impl GearShieldArchetype {
    /// All supported shield behavior archetypes in deterministic display order.
    pub const ALL: [Self; 6] = [
        Self::Amp,
        Self::Nova,
        Self::Spike,
        Self::Turtle,
        Self::Booster,
        Self::FastRecharge,
    ];

    /// Short uppercase archetype label (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Amp => "AMP",
            Self::Nova => "NOVA",
            Self::Spike => "SPIKE",
            Self::Turtle => "TURTLE",
            Self::Booster => "BOOSTER",
            Self::FastRecharge => "FAST-RECHARGE",
        }
    }

    /// Compact bracketed badge tag suited for narrow list rows & stat cards (`UNVERIFIED`).
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Amp => "[AMP]",
            Self::Nova => "[NOVA]",
            Self::Spike => "[SPIKE]",
            Self::Turtle => "[TURTLE]",
            Self::Booster => "[BOOSTER]",
            Self::FastRecharge => "[FAST-RECH]",
        }
    }

    /// High-contrast `0xRRGGBB` badge accent tint (`UNVERIFIED` host stand-in palette).
    pub const fn color_hex(self) -> u32 {
        match self {
            Self::Amp => 0xFFD100,
            Self::Nova => 0xFF7B29,
            Self::Spike => 0xE05BFF,
            Self::Turtle => 0x4FC3F7,
            Self::Booster => 0x66FF77,
            Self::FastRecharge => 0x64E8FF,
        }
    }

    /// Concise own-words one-line behavior hint (`UNVERIFIED`, zero Gearbox prose).
    pub const fn summary_hint(self) -> &'static str {
        match self {
            Self::Amp => "Drains shield for boosted shot damage",
            Self::Nova => "Emits radial blast when depleted",
            Self::Spike => "Damages melee attackers while active",
            Self::Turtle => "High capacity with lower max health",
            Self::Booster => "Chance to drop shield booster cells",
            Self::FastRecharge => "Rapid recharge rate and short delay",
        }
    }

    /// Classifies a shield archetype from lowercase ASCII-folded haystack text (`UNVERIFIED`).
    pub fn from_keywords(haystack: &str) -> Option<Self> {
        let lower = haystack.to_ascii_lowercase();
        if lower.contains("amp shot")
            || lower.contains("amp damage")
            || lower.contains("amp shield")
            || contains_word_ascii(&lower, "amp")
        {
            Some(Self::Amp)
        } else if lower.contains("nova") {
            Some(Self::Nova)
        } else if lower.contains("spike") || lower.contains("roid") {
            Some(Self::Spike)
        } else if lower.contains("turtle") {
            Some(Self::Turtle)
        } else if lower.contains("booster") {
            Some(Self::Booster)
        } else if lower.contains("fast-recharge")
            || lower.contains("fast recharge")
            || lower.contains("quick recharge")
            || lower.contains("rapid recharge")
        {
            Some(Self::FastRecharge)
        } else {
            None
        }
    }

    /// Infers a shield archetype from card type/title/perk lines, returning `None` for non-shield
    /// items (`UNVERIFIED`).
    pub fn infer_from_card(
        type_icon: Option<&str>,
        title: &str,
        fun_stats: &[VendorFunStatLine],
    ) -> Option<Self> {
        let is_shield = type_icon.is_some_and(|t| t.to_ascii_lowercase().contains("shield"))
            || title.to_ascii_lowercase().contains("shield");
        if !is_shield {
            return None;
        }
        if let Some(hit) = Self::from_keywords(title) {
            return Some(hit);
        }
        for line in fun_stats {
            if let Some(hit) = Self::from_keywords(&line.text) {
                return Some(hit);
            }
        }
        None
    }
}

/// Concise grenade delivery mode tag surfaced on vendor & HUD stat cards (`UNVERIFIED`
/// host taxonomy and display colors; zero Gearbox prose).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GearGrenadeDelivery {
    Lobbed,
    Longbow,
    Rubberized,
    Homing,
    Mirv,
}

impl GearGrenadeDelivery {
    /// All supported grenade delivery modes in deterministic display order.
    pub const ALL: [Self; 5] = [
        Self::Lobbed,
        Self::Longbow,
        Self::Rubberized,
        Self::Homing,
        Self::Mirv,
    ];

    /// Short uppercase delivery label (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lobbed => "LOBBED",
            Self::Longbow => "LONGBOW",
            Self::Rubberized => "RUBBERIZED",
            Self::Homing => "HOMING",
            Self::Mirv => "MIRV",
        }
    }

    /// Compact bracketed badge tag suited for narrow list rows & stat cards (`UNVERIFIED`).
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Lobbed => "[LOBBED]",
            Self::Longbow => "[LONGBOW]",
            Self::Rubberized => "[RUBBER]",
            Self::Homing => "[HOMING]",
            Self::Mirv => "[MIRV]",
        }
    }

    /// High-contrast `0xRRGGBB` badge accent tint (`UNVERIFIED` host stand-in palette).
    pub const fn color_hex(self) -> u32 {
        match self {
            Self::Lobbed => 0xB8C7D9,
            Self::Longbow => 0x64E8FF,
            Self::Rubberized => 0xFFAA33,
            Self::Homing => 0x7CFF6B,
            Self::Mirv => 0xFF5D5D,
        }
    }

    /// Concise own-words one-line delivery behavior hint (`UNVERIFIED`, zero Gearbox prose).
    pub const fn summary_hint(self) -> &'static str {
        match self {
            Self::Lobbed => "Standard arcing throw trajectory",
            Self::Longbow => "Teleports directly to aimed surface",
            Self::Rubberized => "Bounces repeatedly before detonation",
            Self::Homing => "Steers automatically toward nearby foes",
            Self::Mirv => "Splits into multiple child grenades",
        }
    }

    /// Classifies a grenade delivery mode from keyword text (`UNVERIFIED`).
    pub fn from_keywords(haystack: &str) -> Option<Self> {
        let lower = haystack.to_ascii_lowercase();
        if lower.contains("longbow") {
            Some(Self::Longbow)
        } else if lower.contains("rubberized") || lower.contains("bounc") {
            Some(Self::Rubberized)
        } else if lower.contains("homing") {
            Some(Self::Homing)
        } else if lower.contains("mirv") || lower.contains("cluster") || lower.contains("splits") {
            Some(Self::Mirv)
        } else if lower.contains("lobbed") {
            Some(Self::Lobbed)
        } else {
            None
        }
    }

    /// Infers a grenade delivery mode from card type/title/perk lines, returning `None` for
    /// non-grenade items (`UNVERIFIED`).
    pub fn infer_from_card(
        type_icon: Option<&str>,
        title: &str,
        fun_stats: &[VendorFunStatLine],
    ) -> Option<Self> {
        let is_grenade = type_icon.is_some_and(|t| t.to_ascii_lowercase().contains("grenade"))
            || title.to_ascii_lowercase().contains("grenade");
        if !is_grenade {
            return None;
        }
        if let Some(hit) = Self::from_keywords(title) {
            return Some(hit);
        }
        for line in fun_stats {
            if let Some(hit) = Self::from_keywords(&line.text) {
                return Some(hit);
            }
        }
        None
    }
}

/// Unified vendor/HUD archetype badge for shields and grenade mods (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GearArchetypeBadge {
    Shield(GearShieldArchetype),
    Grenade(GearGrenadeDelivery),
}

impl GearArchetypeBadge {
    /// Short uppercase label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Shield(s) => s.label(),
            Self::Grenade(g) => g.label(),
        }
    }

    /// Compact bracketed badge tag (`"[AMP]"`, `"[LONGBOW]"`, etc.).
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Shield(s) => s.short_tag(),
            Self::Grenade(g) => g.short_tag(),
        }
    }

    /// High-contrast `0xRRGGBB` accent tint (`UNVERIFIED`).
    pub const fn color_hex(self) -> u32 {
        match self {
            Self::Shield(s) => s.color_hex(),
            Self::Grenade(g) => g.color_hex(),
        }
    }

    /// Concise own-words behavior hint (`UNVERIFIED`).
    pub const fn summary_hint(self) -> &'static str {
        match self {
            Self::Shield(s) => s.summary_hint(),
            Self::Grenade(g) => g.summary_hint(),
        }
    }

    /// True when this badge describes a shield behavior archetype.
    pub const fn is_shield(self) -> bool {
        matches!(self, Self::Shield(_))
    }

    /// Infers a shield or grenade badge from a vendor row and optional card detail (`UNVERIFIED`).
    pub fn infer_from_vendor_card(
        row: &VendorRowView,
        detail: Option<&VendorCardDetail>,
    ) -> Option<Self> {
        let type_icon = detail
            .and_then(|d| d.type_icon.as_deref())
            .or_else(|| (!row.subtitle.trim().is_empty()).then_some(row.subtitle.as_str()));
        let empty_stats: [VendorFunStatLine; 0] = [];
        let fun_stats = detail.map(|d| d.fun_stats.as_slice()).unwrap_or(&empty_stats);
        let title = if row.subtitle.trim().is_empty() {
            row.title.as_str()
        } else {
            // Check subtitle too via a quick combined scan when detail has no type_icon.
            row.title.as_str()
        };
        if let Some(shield) = GearShieldArchetype::infer_from_card(type_icon, title, fun_stats)
            .or_else(|| GearShieldArchetype::infer_from_card(type_icon, &row.subtitle, fun_stats))
        {
            return Some(Self::Shield(shield));
        }
        if let Some(grenade) = GearGrenadeDelivery::infer_from_card(type_icon, title, fun_stats)
            .or_else(|| GearGrenadeDelivery::infer_from_card(type_icon, &row.subtitle, fun_stats))
        {
            return Some(Self::Grenade(grenade));
        }
        None
    }

    /// Formats this badge as escaped Flash `$WillowBody` HTML (`UNVERIFIED` host markup).
    pub fn format_html(self) -> String {
        format_gear_archetype_badge_html(&self)
    }
}

fn contains_word_ascii(lower_haystack: &str, needle: &str) -> bool {
    let h = lower_haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return false;
    }
    let mut start = 0usize;
    while let Some(pos) = lower_haystack
        .get(start..)
        .and_then(|tail| tail.find(needle))
    {
        let abs = start + pos;
        let end = abs + n.len();
        let before_ok = abs == 0
            || h.get(abs - 1)
                .is_none_or(|b| !b.is_ascii_alphanumeric());
        let after_ok = h.get(end).is_none_or(|b| !b.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
        if !lower_haystack.is_char_boundary(start) {
            while start < h.len() && !lower_haystack.is_char_boundary(start) {
                start += 1;
            }
        }
    }
    false
}

/// Formats a [`GearArchetypeBadge`] as an escaped Flash HTML tag (`UNVERIFIED` host markup,
/// UTF-8 safe).
pub fn format_gear_archetype_badge_html(badge: &GearArchetypeBadge) -> String {
    let color = hex_u32_to_css(badge.color_hex());
    format!(
        "<font face=\"$WillowBody\" size=\"12\" color=\"{color}\">{}</font>",
        escape_flash_html(badge.short_tag())
    )
}

/// Formats a compact stat-card HTML line pairing a shield/grenade archetype badge with its
/// concise own-words hint (`UNVERIFIED` host markup, UTF-8 safe).
pub fn format_gear_archetype_card_line_html(badge: &GearArchetypeBadge) -> String {
    let color = hex_u32_to_css(badge.color_hex());
    format!(
        "<font face=\"$WillowBody\" size=\"13\" color=\"{color}\">{}</font> <font face=\"$WillowBody\" size=\"12\" color=\"#DFFBFF\">{}</font>",
        escape_flash_html(badge.short_tag()),
        escape_flash_html(badge.summary_hint())
    )
}

/// Outcome of handling `[Esc]` inside [`VendorMovieState`] (`UNVERIFIED` layered cancel hierarchy):
/// exits `[F]` 3D Inspect first, then `[E]` Compare mode, and signals vendor close otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorMovieEscapeOutcome {
    ExitedInspect,
    ExitedCompare,
    CloseVendor,
}

/// Client-side interactive mode state for the native Vendor Scaleform movie:
/// `[E]` Compare Mode, `[PgUp]`/`[PgDn]` Sort Mode, and `[F]` 3D Inspect turntable
/// (**UNVERIFIED** host presentation state).
#[derive(Debug, Clone, PartialEq)]
pub struct VendorMovieState {
    pub compare_active: bool,
    pub compare_equipped_slot: usize,
    pub sort_mode: Option<VendorSortMode>,
    pub inspect_active: bool,
    pub inspect_yaw_deg: f32,
    pub inspect_pitch_deg: f32,
    pub inspect_zoom: f32,
    pub inspected_item: Option<VendorInspectTarget>,
}

impl Default for VendorMovieState {
    fn default() -> Self {
        Self::new()
    }
}

impl VendorMovieState {
    pub const fn new() -> Self {
        Self {
            compare_active: false,
            compare_equipped_slot: 0,
            sort_mode: None,
            inspect_active: false,
            inspect_yaw_deg: 0.0,
            inspect_pitch_deg: 0.0,
            inspect_zoom: VENDOR_INSPECT_ZOOM_DEFAULT,
            inspected_item: None,
        }
    }

    /// Toggles `[E]` side-by-side Compare Mode (exiting 3D Inspect if active).
    pub fn toggle_compare(&mut self) -> bool {
        self.compare_active = !self.compare_active;
        if self.compare_active {
            self.inspect_active = false;
            self.inspected_item = None;
        }
        self.compare_active
    }

    /// Cycles the compared equipped slot index across `0..slot_count` with wrap-around.
    pub fn cycle_compare_slot(&mut self, delta: i32, slot_count: usize) -> usize {
        if slot_count == 0 {
            self.compare_equipped_slot = 0;
            return 0;
        }
        let cur = self.compare_equipped_slot.min(slot_count - 1);
        let next = (cur as i64 + i64::from(delta)).rem_euclid(slot_count as i64) as usize;
        self.compare_equipped_slot = next;
        next
    }

    /// Advances the active [`VendorSortMode`] (`[PgDn]`), wrapping `Manufacturer -> Type`.
    pub fn cycle_sort_next(&mut self) -> VendorSortMode {
        let next = self.sort_mode.unwrap_or(VendorSortMode::Type).next();
        self.sort_mode = Some(next);
        next
    }

    /// Moves to the previous [`VendorSortMode`] (`[PgUp]`), wrapping `Type -> Manufacturer`.
    pub fn cycle_sort_prev(&mut self) -> VendorSortMode {
        let prev = self.sort_mode.unwrap_or(VendorSortMode::Type).prev();
        self.sort_mode = Some(prev);
        prev
    }

    /// Toggles `[F]` 3D Inspect mode, resetting turntable yaw/pitch/zoom when entering and exiting
    /// Compare Mode so both modes never fight for viewport space.
    pub fn toggle_inspect(&mut self) -> bool {
        self.inspect_active = !self.inspect_active;
        if self.inspect_active {
            self.compare_active = false;
            self.inspect_yaw_deg = 0.0;
            self.inspect_pitch_deg = 0.0;
            self.inspect_zoom = VENDOR_INSPECT_ZOOM_DEFAULT;
        } else {
            self.inspected_item = None;
        }
        self.inspect_active
    }

    /// Toggles `[F]` 3D Inspect mode while binding the active [`VendorInspectTarget`] descriptor
    /// for `play/drawer.rs` / `inventory_scene.rs`.
    pub fn toggle_inspect_with_item(&mut self, item: Option<VendorInspectTarget>) -> bool {
        if self.inspect_active {
            self.inspect_active = false;
            self.inspected_item = None;
            false
        } else {
            self.compare_active = false;
            self.inspect_active = true;
            self.inspect_yaw_deg = 0.0;
            self.inspect_pitch_deg = 0.0;
            self.inspect_zoom = VENDOR_INSPECT_ZOOM_DEFAULT;
            self.inspected_item = item;
            true
        }
    }

    /// Rotates the 3D Inspect turntable by `(dyaw, dpitch)` degrees, wrapping yaw into
    /// `[0.0, 360.0)` and clamping pitch into `[-70.0, 70.0]` with `NaN`/`Inf` guards.
    pub fn rotate_inspect(&mut self, dyaw: f32, dpitch: f32) -> bool {
        if !self.inspect_active {
            return false;
        }
        let dy = if dyaw.is_finite() { dyaw } else { 0.0 };
        let dp = if dpitch.is_finite() { dpitch } else { 0.0 };
        let next_yaw = (self.inspect_yaw_deg + dy).rem_euclid(360.0);
        let next_pitch = (self.inspect_pitch_deg + dp)
            .clamp(VENDOR_INSPECT_PITCH_MIN_DEG, VENDOR_INSPECT_PITCH_MAX_DEG);
        if (next_yaw - self.inspect_yaw_deg).abs() < 1e-6
            && (next_pitch - self.inspect_pitch_deg).abs() < 1e-6
        {
            return false;
        }
        self.inspect_yaw_deg = next_yaw;
        self.inspect_pitch_deg = next_pitch;
        true
    }

    /// Adjusts 3D Inspect camera zoom by `delta`, clamping to `[0.6, 2.0]` and rejecting non-finite
    /// values.
    pub fn zoom_inspect(&mut self, delta: f32) -> bool {
        if !self.inspect_active || !delta.is_finite() {
            return false;
        }
        let next_zoom = (self.inspect_zoom + delta)
            .clamp(VENDOR_INSPECT_ZOOM_MIN, VENDOR_INSPECT_ZOOM_MAX);
        if (next_zoom - self.inspect_zoom).abs() < 1e-6 {
            return false;
        }
        self.inspect_zoom = next_zoom;
        true
    }

    /// Returns the active inspected 3D item descriptor while Inspect Mode is open.
    pub fn inspected_item(&self) -> Option<&VendorInspectTarget> {
        self.inspect_active
            .then_some(self.inspected_item.as_ref())
            .flatten()
    }

    /// Handles `[Esc]`: exits 3D Inspect first, then Compare Mode, then signals closing the vendor.
    pub fn handle_escape(&mut self) -> VendorMovieEscapeOutcome {
        if self.inspect_active {
            self.inspect_active = false;
            self.inspected_item = None;
            VendorMovieEscapeOutcome::ExitedInspect
        } else if self.compare_active {
            self.compare_active = false;
            VendorMovieEscapeOutcome::ExitedCompare
        } else {
            VendorMovieEscapeOutcome::CloseVendor
        }
    }
}

/// Optional rich Wave-2 vendor presentation snapshot synchronized alongside [`VendorOverlayView`].
#[derive(Debug, Clone, PartialEq)]
pub struct VendorMovieDetails {
    pub player_level: u32,
    pub player_eridium: u32,
    pub backpack_used: Option<usize>,
    pub backpack_capacity: Option<usize>,
    pub ammo_panel: Option<VendorAmmoPanelSnapshot>,
    pub health_shield: Option<VendorHealthShieldSnapshot>,
    /// Per-row card & thumbnail details indexed parallel to `VendorOverlayView::rows`.
    pub row_details: Vec<Option<VendorCardDetail>>,
    /// Optional override detail for `VendorOverlayView::featured` (`ITEM OF THE DAY`).
    pub featured_detail: Option<VendorCardDetail>,
    /// When true, suppresses fallback 2D `typeIcon` silhouettes on all cells so Wave 2's GPU
    /// thumbnail compositor renders 3D item thumbnails cleanly over [`VendorVisualLayout`].
    pub external_thumbnails_active: bool,
    /// Optional active `[PgUp]`/`[PgDn]` sort mode displayed in the vendor header/footer (`UNVERIFIED`).
    pub sort_mode: Option<VendorSortMode>,
    /// Optional active `[E]` Compare Mode equipped card & stat deltas rendered on `{tpi}.compareCard` (`UNVERIFIED`).
    pub compare_card: Option<VendorCompareCardData>,
    /// True while `[F]` 3D Inspect mode is active (`UNVERIFIED`).
    pub inspect_active: bool,
    /// 3D Inspect turntable yaw in degrees (`0.0..360.0`; `UNVERIFIED`).
    pub inspect_yaw_deg: f32,
    /// 3D Inspect turntable pitch in degrees (`-70.0..=70.0`; `UNVERIFIED`).
    pub inspect_pitch_deg: f32,
    /// 3D Inspect camera zoom multiplier (`0.6..=2.0`; `UNVERIFIED`).
    pub inspect_zoom: f32,
    /// Active inspected 3D item descriptor for `play/drawer.rs` / `inventory_scene.rs` (`UNVERIFIED`).
    pub inspect_target: Option<VendorInspectTarget>,
}

impl Default for VendorMovieDetails {
    fn default() -> Self {
        Self {
            // Host stand-in Sanctuary arrival level (`UNVERIFIED` in the running game; callers
            // override via `with_player_level` from live player state).
            player_level: 8,
            player_eridium: 0,
            backpack_used: None,
            backpack_capacity: None,
            ammo_panel: None,
            health_shield: None,
            row_details: Vec::new(),
            featured_detail: None,
            external_thumbnails_active: false,
            sort_mode: None,
            compare_card: None,
            inspect_active: false,
            inspect_yaw_deg: 0.0,
            inspect_pitch_deg: 0.0,
            inspect_zoom: VENDOR_INSPECT_ZOOM_DEFAULT,
            inspect_target: None,
        }
    }
}

impl VendorMovieDetails {
    pub fn with_player_level(mut self, level: u32) -> Self {
        self.player_level = level;
        self
    }

    pub fn with_eridium(mut self, eridium: u32) -> Self {
        self.player_eridium = eridium;
        self
    }

    pub fn with_backpack(mut self, used: usize, capacity: usize) -> Self {
        self.backpack_used = Some(used);
        self.backpack_capacity = Some(capacity);
        self
    }

    pub fn with_ammo_panel(mut self, ammo: VendorAmmoPanelSnapshot) -> Self {
        self.ammo_panel = Some(ammo);
        self
    }

    pub fn with_health_shield(mut self, hs: VendorHealthShieldSnapshot) -> Self {
        self.health_shield = Some(hs);
        self
    }

    pub fn with_row_details(mut self, details: Vec<Option<VendorCardDetail>>) -> Self {
        self.row_details = details;
        self
    }

    pub fn with_featured_detail(mut self, detail: VendorCardDetail) -> Self {
        self.featured_detail = Some(detail);
        self
    }

    pub fn with_external_thumbnails(mut self, active: bool) -> Self {
        self.external_thumbnails_active = active;
        self
    }

    pub fn with_sort_mode(mut self, mode: VendorSortMode) -> Self {
        self.sort_mode = Some(mode);
        self
    }

    pub fn with_compare(mut self, compare: VendorCompareCardData) -> Self {
        self.compare_card = Some(compare);
        self
    }

    pub fn with_compare_snapshot(mut self, snapshot: &VendorCompareSnapshot) -> Self {
        self.compare_card = Some(VendorCompareCardData::from_snapshot(snapshot));
        self
    }

    pub fn with_inspect(
        mut self,
        active: bool,
        yaw_deg: f32,
        pitch_deg: f32,
        zoom: f32,
        target: Option<VendorInspectTarget>,
    ) -> Self {
        self.inspect_active = active;
        self.inspect_yaw_deg = if yaw_deg.is_finite() {
            yaw_deg.rem_euclid(360.0)
        } else {
            0.0
        };
        self.inspect_pitch_deg = if pitch_deg.is_finite() {
            pitch_deg.clamp(VENDOR_INSPECT_PITCH_MIN_DEG, VENDOR_INSPECT_PITCH_MAX_DEG)
        } else {
            0.0
        };
        self.inspect_zoom = if zoom.is_finite() {
            zoom.clamp(VENDOR_INSPECT_ZOOM_MIN, VENDOR_INSPECT_ZOOM_MAX)
        } else {
            VENDOR_INSPECT_ZOOM_DEFAULT
        };
        self.inspect_target = active.then_some(target).flatten();
        self
    }

    /// Populates `sort_mode`, `compare_card`, and `inspect_*` fields directly from a live
    /// [`crate::vendors::VendorsState`] (single-line drop-in helper for `play/menus.rs`; `UNVERIFIED`).
    pub fn with_vendor_state(
        mut self,
        vendors: &crate::vendors::VendorsState,
        loadout: Option<&crate::loadout::PlayLoadout>,
        inventory: Option<&crate::inventory::InventoryState>,
    ) -> Self {
        if vendors.is_sort_applied() {
            self.sort_mode = Some(vendors.sort_mode());
        }
        if let Some(snapshot) = vendors.compare_snapshot(loadout, inventory) {
            self.compare_card = Some(VendorCompareCardData::from_snapshot(&snapshot));
        } else {
            self.compare_card = None;
        }
        self.inspect_active = vendors.is_inspect_active();
        self.inspect_yaw_deg = vendors.inspect_yaw_deg();
        self.inspect_pitch_deg = vendors.inspect_pitch_deg();
        self.inspect_zoom = vendors.inspect_zoom();
        self.inspect_target = vendors.inspected_item().cloned();
        self
    }
}

/// Projected `1280x720` screen-space cell metadata exported by [`Bl2VendorMovieDriver::visual_layout`]
/// so Wave 2's GPU 3D thumbnail compositor can render item thumbnails into each visible stock cell
/// and `ITEM OF THE DAY` box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VendorCellVisualSlot {
    /// Index in `VendorOverlayView::rows` (or `None` for a standalone `ITEM OF THE DAY` box).
    pub row_index: Option<usize>,
    /// Projected `1280x720` screen-space AABB `[x0, y0, x1, y1]` of `cell.hitTestClip`.
    pub screen_rect: [f32; 4],
    pub rarity_color: [f32; 3],
    pub selected: bool,
    pub affordable: bool,
    pub sold_out: bool,
    pub featured: bool,
}

/// Complete `1280x720` projected visual layout exported by [`Bl2VendorMovieDriver::visual_layout`]
/// matching [`crate::inventory_movie::InventoryVisualLayout`].
#[derive(Debug, Clone, PartialEq)]
pub struct VendorVisualLayout {
    pub tilt: Menu3dTilt,
    pub stock_cells: Vec<VendorCellVisualSlot>,
    pub iotd_cell: Option<VendorCellVisualSlot>,
    pub list_clip_rect: Option<[f32; 4]>,
    pub card_occluders: Vec<[f32; 4]>,
    /// True while `[E]` Compare Mode or `[F]` 3D Inspect Mode is active (`UNVERIFIED`).
    pub is_compare_or_inspect: bool,
}

impl Default for VendorVisualLayout {
    fn default() -> Self {
        Self {
            tilt: Menu3dTilt::from_movie_pose(
                DEFAULT_VENDOR_Y_ROTATION_DEG,
                VENDOR_STAGE_WIDTH * 0.5,
                VENDOR_STAGE_HEIGHT * 0.5,
            ),
            stock_cells: Vec::new(),
            iotd_cell: None,
            list_clip_rect: None,
            card_occluders: Vec::new(),
            is_compare_or_inspect: false,
        }
    }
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

/// Formats a Credits wallet amount with BL2's thousands separator (`2715` -> `"$2,715"`,
/// matching `04_real_vendor_ammo_buy.png` and `05_real_vendor_weapons_buy.png`).
pub fn format_cash_with_commas(amount: u32) -> String {
    let digits = amount.min(MAX_VENDOR_DISPLAY_CREDITS).to_string();
    let bytes = digits.as_bytes();
    let mut out = String::with_capacity(digits.len() + 4);
    out.push('$');
    for (i, &b) in bytes.iter().enumerate() {
        let rem = bytes.len() - i;
        if i > 0 && rem % 3 == 0 {
            out.push(',');
        }
        out.push(char::from(b));
    }
    out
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

/// Formats a row price string respecting explicit [`VendorCurrencyKind`] (`"$140"` vs `"ER 4"`
/// or `"SOLD OUT"`; `UNVERIFIED` host helper).
pub fn format_vendor_price_for_theme(row: &VendorRowView, theme: VendorShopTheme) -> String {
    if row.sold_out {
        return "SOLD OUT".to_string();
    }
    let currency = VendorCurrencyKind::infer_from_row(row, theme);
    if currency == VendorCurrencyKind::Eridium {
        currency.format_amount(row.price)
    } else {
        format_vendor_price(row)
    }
}

/// Evaluates [`VendorRowPurchaseStatus`] for `row` in BL2's `WillowVendingMachineBase.GetItemStatus`
/// precedence order (`SoldOut` -> `BackpackFull` -> `InsufficientFunds`/`Eridium` ->
/// `AmmoFull`/`HealthFull` -> `Purchasable`), matching the real-game dimming observed on
/// `04_real_vendor_ammo_buy.png` (full AR/Shotgun/SMG/Sniper/Grenade ammo) and
/// `05_real_vendor_weapons_buy.png` (`BACKPACK 13/12` full).
pub fn evaluate_vendor_row_purchase_status(
    row: &VendorRowView,
    theme: VendorShopTheme,
    tab: VendorMovieTab,
    details: &VendorMovieDetails,
) -> VendorRowPurchaseStatus {
    if tab == VendorMovieTab::Sell {
        return VendorRowPurchaseStatus::Purchasable;
    }
    if row.sold_out {
        return VendorRowPurchaseStatus::SoldOut;
    }
    let consumable = is_consumable_row(row, theme);
    let is_black_market = theme == VendorShopTheme::BlackMarket;
    let is_eridium =
        VendorCurrencyKind::infer_from_row(row, theme) == VendorCurrencyKind::Eridium;

    // 1. Equippable items require free backpack room (consumables & Black Market SDUs do not).
    if consumable.is_none()
        && !is_black_market
        && let (Some(used), Some(cap)) = (details.backpack_used, details.backpack_capacity)
        && cap > 0
        && used >= cap
    {
        return VendorRowPurchaseStatus::BackpackFull;
    }

    // 2. Currency affordability check.
    if !row.affordable {
        return if is_eridium {
            VendorRowPurchaseStatus::InsufficientEridium
        } else {
            VendorRowPurchaseStatus::InsufficientFunds
        };
    }

    // 3. Immediate-use consumable full-pool check (Ammo Dump & Dr. Zed's Meds).
    if consumable == Some("Ammunition")
        && let (Some(ammo), Some(kind)) = (details.ammo_panel, infer_vendor_ammo_kind(row))
        && ammo.is_full(kind)
    {
        return VendorRowPurchaseStatus::AmmoFull;
    }
    if consumable == Some("Health")
        && let Some(hs) = details.health_shield
        && hs.health_current.is_finite()
        && hs.health_max.is_finite()
        && hs.health_max > 0.0
        && hs.health_current >= hs.health_max - 0.5
    {
        return VendorRowPurchaseStatus::HealthFull;
    }

    VendorRowPurchaseStatus::Purchasable
}

/// Formats a finite clamped Item of the Day countdown timer (`"MM:SS"`), safely guarding against
/// `NaN`, `±Inf`, negative durations, and durations exceeding `99:59` (`UNVERIFIED` host helper).
pub fn format_iotd_countdown_mm_ss(remaining_seconds: f32) -> String {
    if !remaining_seconds.is_finite() || remaining_seconds <= 0.0 {
        return "00:00".to_string();
    }
    let clamped = remaining_seconds.clamp(0.0, MAX_IOTD_COUNTDOWN_SECONDS);
    let total_secs = clamped.ceil() as u32;
    let mins = (total_secs / 60).min(99);
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

/// Parses a sanitized or raw `"MM:SS"` / numeric countdown string into finite remaining seconds
/// clamped to `0.0..=MAX_IOTD_COUNTDOWN_SECONDS` (`UNVERIFIED` host helper).
pub fn parse_iotd_countdown_seconds(raw: &str) -> f32 {
    let trimmed = raw.trim();
    if let Some((m_str, s_str)) = trimmed.split_once(':')
        && let (Ok(m), Ok(s)) = (m_str.trim().parse::<u32>(), s_str.trim().parse::<u32>())
    {
        let total = m
            .saturating_mul(60)
            .saturating_add(s)
            .min(MAX_IOTD_COUNTDOWN_SECONDS as u32);
        return total as f32;
    }
    if let Ok(secs) = trimmed.parse::<f32>()
        && secs.is_finite()
        && secs > 0.0
    {
        return secs.clamp(0.0, MAX_IOTD_COUNTDOWN_SECONDS);
    }
    0.0
}

/// Sanitizes an arbitrary countdown string into a finite clamped `"MM:SS"` display string
/// (preserving valid `"19:40"` timers while rejecting `NaN`/`Inf`/negative/malformed strings;
/// `UNVERIFIED` host helper).
pub fn sanitize_iotd_countdown_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((m_str, s_str)) = trimmed.split_once(':')
        && let (Ok(m), Ok(s)) = (m_str.trim().parse::<u32>(), s_str.trim().parse::<u32>())
    {
        let total = m.saturating_mul(60).saturating_add(s).min(MAX_IOTD_COUNTDOWN_SECONDS as u32);
        return format!("{:02}:{:02}", total / 60, total % 60);
    }
    if let Ok(secs) = trimmed.parse::<f32>() {
        return format_iotd_countdown_mm_ss(secs);
    }
    "00:00".to_string()
}

/// Computes the Item of the Day spotlight framing and countdown urgency tint (`UNVERIFIED`).
pub fn iotd_frame_style(remaining_seconds: f32, featured_selected: bool) -> VendorIotdFrameStyle {
    let finite_secs = if remaining_seconds.is_finite() {
        remaining_seconds.clamp(0.0, MAX_IOTD_COUNTDOWN_SECONDS)
    } else {
        0.0
    };
    let urgency_color_hex = if finite_secs <= 30.0 {
        "#FF5555"
    } else if finite_secs <= 120.0 {
        "#FFD100"
    } else {
        "#A4E8F3"
    };
    VendorIotdFrameStyle {
        background_style: if featured_selected { "highlight" } else { "normal" },
        show_featured_badge: true,
        urgency_color_hex,
    }
}

/// Default Item-of-the-Day restock cycle duration in seconds (`20:00`; `UNVERIFIED` host constant).
pub const IOTD_RESTOCK_CYCLE_SECS: f32 = 1200.0;

/// Threshold in seconds below which the IOTD timer enters [`IotdUrgencyTier::WarningUnder60s`]
/// (`UNVERIFIED` host calibration).
pub const IOTD_WARNING_THRESHOLD_SECS: f32 = 60.0;

/// Threshold in seconds below which the IOTD timer enters [`IotdUrgencyTier::CriticalUnder15s`]
/// (`UNVERIFIED` host calibration).
pub const IOTD_CRITICAL_THRESHOLD_SECS: f32 = 15.0;

/// Urgency tier for the ticking Item-of-the-Day countdown (`UNVERIFIED` host palette).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IotdUrgencyTier {
    /// Normal countdown (`>= 60.0 s`).
    Normal,
    /// Warning countdown (`15.0 s <= t < 60.0 s`).
    WarningUnder60s,
    /// Critical countdown (`< 15.0 s`).
    CriticalUnder15s,
}

impl IotdUrgencyTier {
    /// Distinct hex colour token (`#RRGGBB`) for this urgency tier (`UNVERIFIED` host palette).
    pub const fn color_hex(self) -> &'static str {
        match self {
            IotdUrgencyTier::Normal => "#A4E8F3",
            IotdUrgencyTier::WarningUnder60s => "#FFD100",
            IotdUrgencyTier::CriticalUnder15s => "#FF4444",
        }
    }

    /// Packed `0xRRGGBB` RGB token matching [`Self::color_hex`] (`UNVERIFIED` host palette).
    pub const fn color_rgb(self) -> u32 {
        match self {
            IotdUrgencyTier::Normal => 0xA4_E8_F3,
            IotdUrgencyTier::WarningUnder60s => 0xFF_D1_00,
            IotdUrgencyTier::CriticalUnder15s => 0xFF_44_44,
        }
    }
}

/// Ticking `20:00` (`1200.0 s`) Item-of-the-Day countdown with wrap-around restock detection
/// and urgency tiering (`UNVERIFIED` host timer model).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VendorIotdCountdown {
    remaining_secs: f32,
    cycle_secs: f32,
    restock_count: u64,
}

impl Default for VendorIotdCountdown {
    fn default() -> Self {
        Self::new()
    }
}

impl VendorIotdCountdown {
    /// Creates a fresh `20:00` (`1200.0 s`) countdown timer.
    pub const fn new() -> Self {
        Self {
            remaining_secs: IOTD_RESTOCK_CYCLE_SECS,
            cycle_secs: IOTD_RESTOCK_CYCLE_SECS,
            restock_count: 0,
        }
    }

    /// Creates a countdown initialized to `remaining_secs`, clamping finite values into
    /// `0.0..=IOTD_RESTOCK_CYCLE_SECS` and falling back to `20:00` for non-finite inputs.
    pub fn with_remaining(remaining_secs: f32) -> Self {
        let clamped = if remaining_secs.is_finite() {
            remaining_secs.clamp(0.0, IOTD_RESTOCK_CYCLE_SECS)
        } else {
            IOTD_RESTOCK_CYCLE_SECS
        };
        Self {
            remaining_secs: clamped,
            cycle_secs: IOTD_RESTOCK_CYCLE_SECS,
            restock_count: 0,
        }
    }

    /// Remaining seconds in the current restock cycle.
    pub const fn remaining_secs(&self) -> f32 {
        self.remaining_secs
    }

    /// Configured cycle duration in seconds (`1200.0` by default).
    pub const fn cycle_secs(&self) -> f32 {
        self.cycle_secs
    }

    /// Total number of restock wraps observed since creation.
    pub const fn restock_count(&self) -> u64 {
        self.restock_count
    }

    /// Advances the countdown by `dt_sec` seconds, ignoring `NaN`, `±Inf`, and non-positive
    /// steps. Returns `true` when the timer reaches or wraps past `00:00` (restock triggered).
    pub fn tick(&mut self, dt_sec: f32) -> bool {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        if !self.cycle_secs.is_finite() || self.cycle_secs <= 0.0 {
            self.cycle_secs = IOTD_RESTOCK_CYCLE_SECS;
        }
        if !self.remaining_secs.is_finite() {
            self.remaining_secs = self.cycle_secs;
        }
        let next = self.remaining_secs - dt_sec;
        if next <= 0.0 {
            let overshoot = -next;
            let rem = if overshoot.is_finite() {
                overshoot.rem_euclid(self.cycle_secs)
            } else {
                0.0
            };
            let extra_wraps = if overshoot.is_finite() && overshoot >= self.cycle_secs {
                let raw = (overshoot / self.cycle_secs).floor();
                if raw.is_finite() && raw >= 0.0 {
                    raw.min(u64::MAX as f32) as u64
                } else {
                    0
                }
            } else {
                0
            };
            self.remaining_secs = if rem <= 0.0 {
                self.cycle_secs
            } else {
                (self.cycle_secs - rem).clamp(0.0, self.cycle_secs)
            };
            self.restock_count = self
                .restock_count
                .saturating_add(1u64.saturating_add(extra_wraps));
            return true;
        }
        self.remaining_secs = next.clamp(0.0, self.cycle_secs);
        false
    }

    /// Formats the remaining countdown as `"MM:SS"` (e.g. `"19:59"` down to `"00:00"`),
    /// guarding against non-finite or negative values.
    pub fn formatted_mm_ss(&self) -> String {
        if !self.remaining_secs.is_finite() || self.remaining_secs <= 0.0 {
            return "00:00".to_string();
        }
        let clamped = self.remaining_secs.clamp(0.0, MAX_IOTD_COUNTDOWN_SECONDS);
        let total_secs = clamped.floor() as u32;
        let mins = (total_secs / 60).min(99);
        let secs = total_secs % 60;
        format!("{mins:02}:{secs:02}")
    }

    /// Current urgency tier derived from [`Self::remaining_secs`] (`UNVERIFIED` thresholds).
    pub fn urgency_tier(&self) -> IotdUrgencyTier {
        if !self.remaining_secs.is_finite() || self.remaining_secs < IOTD_CRITICAL_THRESHOLD_SECS {
            IotdUrgencyTier::CriticalUnder15s
        } else if self.remaining_secs < IOTD_WARNING_THRESHOLD_SECS {
            IotdUrgencyTier::WarningUnder60s
        } else {
            IotdUrgencyTier::Normal
        }
    }

    /// Projects this countdown state into a [`VendorIotdFrameStyle`] (`UNVERIFIED`).
    pub fn frame_style(&self, featured_selected: bool) -> VendorIotdFrameStyle {
        VendorIotdFrameStyle {
            background_style: if featured_selected { "highlight" } else { "normal" },
            show_featured_badge: true,
            urgency_color_hex: self.urgency_tier().color_hex(),
        }
    }
}

/// Formats an unsigned 32-bit currency amount with ASCII thousands separators
/// (e.g. `1240` -> `"1,240"`).
pub fn format_u32_with_commas(amount: u32) -> String {
    let digits = amount.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Candidate backpack item inspected by [`SellAllTrashPreview`] (`UNVERIFIED` host helper).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SellTrashCandidate {
    pub is_trash: bool,
    pub is_favorite: bool,
    pub sell_price: u32,
}

impl SellTrashCandidate {
    pub const fn new(is_trash: bool, is_favorite: bool, sell_price: u32) -> Self {
        Self {
            is_trash,
            is_favorite,
            sell_price,
        }
    }

    /// True only when the item is marked Trash and is NOT protected as Favorite.
    pub const fn is_eligible(self) -> bool {
        self.is_trash && !self.is_favorite
    }
}

/// Pure preview summary for the one-button **Sell All Trash** action (`UNVERIFIED` host helper).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SellAllTrashPreview {
    pub item_count: usize,
    pub total_payout: u32,
    pub badge: String,
}

impl SellAllTrashPreview {
    /// Computes the preview from an iterator of [`SellTrashCandidate`] items, always protecting
    /// items flagged as Favorite and saturating payout addition at `u32::MAX`.
    pub fn from_candidates(items: impl IntoIterator<Item = SellTrashCandidate>) -> Self {
        let mut item_count = 0usize;
        let mut total_payout = 0u32;
        for item in items {
            if item.is_eligible() {
                item_count = item_count.saturating_add(1);
                total_payout = total_payout.saturating_add(item.sell_price);
            }
        }
        let badge = if item_count == 0 {
            String::new()
        } else {
            format!(
                "Sell {item_count} Trash (+${})",
                format_u32_with_commas(total_payout)
            )
        };
        Self {
            item_count,
            total_payout,
            badge,
        }
    }

    /// Computes the preview directly from [`VendorSellEntry`] records, selling only items marked
    /// `ItemMark::Junk` and never touching `ItemMark::Favorite`.
    pub fn from_sell_entries(entries: &[VendorSellEntry]) -> Self {
        Self::from_candidates(entries.iter().map(|entry| SellTrashCandidate {
            is_trash: entry.mark == crate::inventory::ItemMark::Junk,
            is_favorite: entry.mark == crate::inventory::ItemMark::Favorite,
            sell_price: entry.sell_price.max(0) as u32,
        }))
    }

    /// True when no backpack items are eligible for Sell-All-Trash.
    pub const fn is_empty(&self) -> bool {
        self.item_count == 0
    }
}

/// Per-ammo-type specification for [`AmmoRefillAllSummary`] (`UNVERIFIED` host pricing model).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AmmoRefillPoolSpec {
    pub kind: VendorAmmoKind,
    pub unlocked: bool,
    pub current: u32,
    pub max: u32,
    /// Rounds or grenades restored by one vendor ammo pack (`0` is clamped to `1`).
    pub rounds_per_pack: u32,
    /// Cash cost per single ammo pack.
    pub pack_cost: u32,
}

impl AmmoRefillPoolSpec {
    pub const fn new(
        kind: VendorAmmoKind,
        unlocked: bool,
        current: u32,
        max: u32,
        rounds_per_pack: u32,
        pack_cost: u32,
    ) -> Self {
        Self {
            kind,
            unlocked,
            current,
            max,
            rounds_per_pack,
            pack_cost,
        }
    }

    /// Number of ammo packs needed to fill this pool (`0` when locked or already full).
    pub const fn packs_needed(self) -> u32 {
        if !self.unlocked || self.max == 0 || self.current >= self.max {
            return 0;
        }
        let missing = self.max - self.current;
        let per_pack = if self.rounds_per_pack == 0 {
            1
        } else {
            self.rounds_per_pack
        };
        missing.div_ceil(per_pack)
    }

    /// Saturating cash cost to buy all [`Self::packs_needed`] for this pool.
    pub const fn total_cost(self) -> u32 {
        self.packs_needed().saturating_mul(self.pack_cost)
    }
}

/// Affordability classification returned by [`AmmoRefillAllSummary`] (`UNVERIFIED` host model).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AmmoRefillStatus {
    /// All unlocked ammo pools are already at maximum capacity.
    AlreadyFull,
    /// Player cash covers every pack required across all unlocked non-full pools.
    AffordableFull,
    /// Player cash is below the full refill cost (covers `0..total_packs_needed` packs).
    PartialAffordable,
}

/// Total pack count and saturating cash cost calculator across all 7 ammo pools
/// (Pistol, SMG, Shotgun, AR, Sniper, Launcher, Grenade; `UNVERIFIED` host calculator).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmmoRefillAllSummary {
    pub pools_needing_refill: usize,
    pub total_packs_needed: u32,
    pub total_cost: u32,
    pub affordable_packs: u32,
    pub affordable_cost: u32,
    pub status: AmmoRefillStatus,
    pub badge: String,
}

impl AmmoRefillAllSummary {
    /// Computes total ammo packs needed, saturating cost, and full vs partial vs already-full
    /// status against `player_money`.
    pub fn compute(specs: &[AmmoRefillPoolSpec], player_money: u32) -> Self {
        let mut pools_needing_refill = 0usize;
        let mut total_packs_needed = 0u32;
        let mut total_cost = 0u32;

        for spec in specs {
            let packs = spec.packs_needed();
            if packs > 0 {
                pools_needing_refill = pools_needing_refill.saturating_add(1);
                total_packs_needed = total_packs_needed.saturating_add(packs);
                total_cost = total_cost.saturating_add(spec.total_cost());
            }
        }

        if pools_needing_refill == 0 {
            return Self {
                pools_needing_refill: 0,
                total_packs_needed: 0,
                total_cost: 0,
                affordable_packs: 0,
                affordable_cost: 0,
                status: AmmoRefillStatus::AlreadyFull,
                badge: "ALL AMMO FULL".to_string(),
            };
        }

        if player_money >= total_cost {
            return Self {
                pools_needing_refill,
                total_packs_needed,
                total_cost,
                affordable_packs: total_packs_needed,
                affordable_cost: total_cost,
                status: AmmoRefillStatus::AffordableFull,
                badge: format!("Refill All (${})", format_u32_with_commas(total_cost)),
            };
        }

        let mut remaining_money = player_money;
        let mut affordable_packs = 0u32;
        let mut affordable_cost = 0u32;
        for spec in specs {
            let packs = spec.packs_needed();
            if packs == 0 {
                continue;
            }
            if spec.pack_cost == 0 {
                affordable_packs = affordable_packs.saturating_add(packs);
                continue;
            }
            let buy = (remaining_money / spec.pack_cost).min(packs);
            if buy > 0 {
                let spent = buy.saturating_mul(spec.pack_cost);
                remaining_money = remaining_money.saturating_sub(spent);
                affordable_packs = affordable_packs.saturating_add(buy);
                affordable_cost = affordable_cost.saturating_add(spent);
            }
        }

        Self {
            pools_needing_refill,
            total_packs_needed,
            total_cost,
            affordable_packs,
            affordable_cost,
            status: AmmoRefillStatus::PartialAffordable,
            badge: format!(
                "Partial Refill ({affordable_packs}/{total_packs_needed} packs, ${})",
                format_u32_with_commas(affordable_cost)
            ),
        }
    }

    /// Convenience helper building all 7 ammo specs from a [`VendorAmmoPanelSnapshot`],
    /// treating any pool with `max > 0` as unlocked.
    pub fn from_panel_snapshot(
        snapshot: &VendorAmmoPanelSnapshot,
        rounds_per_pack: u32,
        pack_cost: u32,
        player_money: u32,
    ) -> Self {
        const ALL_KINDS: [VendorAmmoKind; 7] = [
            VendorAmmoKind::Pistol,
            VendorAmmoKind::Smg,
            VendorAmmoKind::Shotgun,
            VendorAmmoKind::Ar,
            VendorAmmoKind::Sniper,
            VendorAmmoKind::Launcher,
            VendorAmmoKind::Grenade,
        ];
        let specs: Vec<AmmoRefillPoolSpec> = ALL_KINDS
            .into_iter()
            .map(|kind| {
                let entry = snapshot.pool(kind);
                AmmoRefillPoolSpec::new(
                    kind,
                    entry.max > 0,
                    entry.current.max(0) as u32,
                    entry.max.max(0) as u32,
                    rounds_per_pack,
                    pack_cost,
                )
            })
            .collect();
        Self::compute(&specs, player_money)
    }
}

/// Computes deterministic item-card sizing metrics across Liar's Berg (lv 2–3) and Sanctuary
/// (lv 7–9+) stock so cards scale cleanly with stat count, title wrapping, and perk lines
/// (`UNVERIFIED` host layout model).
pub fn compute_vendor_card_layout(
    item: &VendorRowView,
    detail: Option<&VendorCardDetail>,
    player_level: u32,
) -> VendorCardLayoutMetrics {
    let effective_item_level = detail
        .and_then(|d| d.level_requirement)
        .or_else(|| infer_level_from_subtitle(&item.subtitle))
        .unwrap_or(1)
        .max(1);
    let stock_tier = VendorStockTier::for_level(effective_item_level);
    let level_requirement_met = effective_item_level <= player_level.max(1);
    let title_lines: u8 = if item.title.chars().count() > 22 { 2 } else { 1 };
    let visible_stat_rows = detail
        .map(|d| d.stats.len().min(7))
        .unwrap_or_else(|| usize::from(!item.rarity_name.trim().is_empty()));
    let estimated_fun_lines = if let Some(d) = detail {
        if !d.fun_stats.is_empty() {
            d.fun_stats
                .iter()
                .map(|line| (line.text.chars().count().max(1)).div_ceil(34))
                .sum()
        } else if let Some(ref m) = d.fun_stats_markup {
            m.lines().count().max(1)
        } else {
            usize::from(!item.subtitle.trim().is_empty())
        }
    } else {
        usize::from(!item.subtitle.trim().is_empty())
    };
    let stat_overflow = visible_stat_rows.saturating_sub(5) as f64;
    let extra_card_height_px = (f64::from(title_lines.saturating_sub(1)) * 18.0
        + stat_overflow * 20.0
        + (estimated_fun_lines as f64) * 18.0)
        .clamp(0.0, 420.0);
    VendorCardLayoutMetrics {
        stock_tier,
        effective_item_level,
        level_requirement_met,
        title_lines,
        visible_stat_rows,
        estimated_fun_lines,
        extra_card_height_px,
    }
}

/// Infers the [`VendorAmmoKind`] corresponding to an ammo vendor row for highlighting the native
/// `vendingMachine.ammo.highlight` clip (`04_real_vendor_ammo_buy.png`; `UNVERIFIED` stand-in).
pub fn infer_vendor_ammo_kind(row: &VendorRowView) -> Option<VendorAmmoKind> {
    let hay = format!(
        "{} {}",
        row.title.to_ascii_lowercase(),
        row.subtitle.to_ascii_lowercase()
    );
    if hay.contains("grenade mod") {
        return None;
    }
    if hay.contains("grenade") {
        Some(VendorAmmoKind::Grenade)
    } else if hay.contains("pistol") || hay.contains("repeater") || hay.contains("revolver") {
        Some(VendorAmmoKind::Pistol)
    } else if hay.contains("smg") || hay.contains("submachine") {
        Some(VendorAmmoKind::Smg)
    } else if hay.contains("shotgun") || hay.contains("shell") {
        Some(VendorAmmoKind::Shotgun)
    } else if hay.contains("sniper") {
        Some(VendorAmmoKind::Sniper)
    } else if hay.contains("launcher") || hay.contains("rocket") {
        Some(VendorAmmoKind::Launcher)
    } else if hay.contains("assault") || hay.contains("rifle") {
        Some(VendorAmmoKind::Ar)
    } else {
        None
    }
}

/// Returns true when `row` represents an Ammo or Health consumable pack rather than equippable gear.
fn is_consumable_row(row: &VendorRowView, theme: VendorShopTheme) -> Option<&'static str> {
    let title_l = row.title.to_ascii_lowercase();
    let sub_l = row.subtitle.to_ascii_lowercase();
    if title_l.contains("grenade mod") || title_l.contains("class mod") || title_l.contains("shield") {
        return None;
    }
    if title_l.contains("ammo")
        || title_l.contains("bullets")
        || title_l.contains("shells")
        || title_l.contains("rockets")
        || sub_l.contains("bullets")
        || sub_l.contains("shells")
        || sub_l.contains("rockets")
        || (theme == VendorShopTheme::Ammo && title_l.contains("grenade") && !title_l.contains("mod"))
    {
        return Some("Ammunition");
    }
    if title_l.contains("health")
        || title_l.contains("medkit")
        || title_l.contains("insta")
        || title_l.contains("vial")
        || sub_l.contains("heals ")
    {
        return Some("Health");
    }
    None
}

/// Infers an integer level from `subtitle` tokens like `"LV 8 ..."` or `"LEVEL 8"` when no
/// explicit [`VendorCardDetail::level_requirement`] is supplied (`UNVERIFIED` fallback parser).
fn infer_level_from_subtitle(subtitle: &str) -> Option<u32> {
    let tokens: Vec<&str> = subtitle.split_whitespace().collect();
    for pair in tokens.windows(2) {
        let tag = pair[0].trim_matches(|c: char| !c.is_ascii_alphanumeric());
        if tag.eq_ignore_ascii_case("lv")
            || tag.eq_ignore_ascii_case("lvl")
            || tag.eq_ignore_ascii_case("level")
        {
            let digits = pair[1].trim_matches(|c: char| !c.is_ascii_digit());
            if let Ok(lv) = digits.parse::<u32>()
                && lv > 0
            {
                return Some(lv);
            }
        }
    }
    None
}

/// Infers the centered uppercase section header (`AMMO`, `GRENADES`, `GRENADE MODS`, `WEAPONS`,
/// `HEALTH`, `SHIELDS`, `CLASS MODS`, `UPGRADES`) matching BL2's real vending panels
/// (`04_real_vendor_ammo_buy.png`, `05_real_vendor_weapons_buy.png`).
pub fn vendor_row_section_label(
    row: &VendorRowView,
    theme: VendorShopTheme,
    tab: VendorMovieTab,
) -> &'static str {
    let hay = format!(
        "{} {}",
        row.title.to_ascii_lowercase(),
        row.subtitle.to_ascii_lowercase()
    );
    if tab != VendorMovieTab::Buy {
        if hay.contains("shield") {
            return "SHIELDS";
        } else if hay.contains("grenade mod") {
            return "GRENADE MODS";
        } else if hay.contains("class mod") {
            return "CLASS MODS";
        } else if hay.contains("relic") || hay.contains("artifact") {
            return "RELICS";
        } else if hay.contains("ammo") || hay.contains("health") {
            return "ITEMS";
        } else {
            return "WEAPONS";
        }
    }
    match theme {
        VendorShopTheme::Weapons => "WEAPONS",
        VendorShopTheme::Ammo => {
            if hay.contains("grenade mod") || (hay.contains("grenade") && hay.contains("mod")) {
                "GRENADE MODS"
            } else if hay.contains("grenade") {
                "GRENADES"
            } else if hay.contains("ammo")
                || hay.contains("bullet")
                || hay.contains("shell")
                || hay.contains("rocket")
                || hay.contains("pistol")
                || hay.contains("smg")
                || hay.contains("rifle")
                || hay.contains("shotgun")
                || hay.contains("sniper")
                || hay.contains("launcher")
            {
                "AMMO"
            } else {
                "GRENADE MODS"
            }
        }
        VendorShopTheme::Health => {
            if hay.contains("class mod") {
                "CLASS MODS"
            } else if hay.contains("relic") || hay.contains("artifact") {
                "RELICS"
            } else if hay.contains("shield") {
                "SHIELDS"
            } else if hay.contains("health")
                || hay.contains("medkit")
                || hay.contains("medical")
                || hay.contains("medicine")
                || hay.contains("vial")
                || hay.contains("insta")
            {
                "HEALTH"
            } else {
                "SHIELDS"
            }
        }
        VendorShopTheme::BlackMarket => {
            if hay.contains("sdu") || hay.contains("upgrade") || hay.contains("capacity") {
                "UPGRADES"
            } else {
                "ERIDIUM"
            }
        }
    }
}

/// Groups `rows` into ordered [`VendorListEntry`] headers and cells for `storagePanel`.
///
/// On [`VendorMovieTab::Buy`], featured `ITEM OF THE DAY` rows are excluded from the stock list
/// because they are rendered in the dedicated `vendingMachine.iotd` panel (matching `04` & `05`).
/// Sections keep their first-seen order and rows preserve their relative order within each section.
pub fn build_vendor_list_entries(
    rows: &[VendorRowView],
    theme: VendorShopTheme,
    tab: VendorMovieTab,
) -> Vec<VendorListEntry> {
    let mut section_order: Vec<&'static str> = Vec::new();
    let mut buckets: Vec<Vec<usize>> = Vec::new();

    for (idx, row) in rows.iter().enumerate() {
        if tab == VendorMovieTab::Buy && row.featured {
            continue;
        }
        let sec = vendor_row_section_label(row, theme, tab);
        if let Some(pos) = section_order.iter().position(|&s| s == sec) {
            buckets[pos].push(idx);
        } else {
            section_order.push(sec);
            buckets.push(vec![idx]);
        }
    }

    let mut entries = Vec::with_capacity(rows.len() + section_order.len());
    for (sec, indices) in section_order.into_iter().zip(buckets) {
        entries.push(VendorListEntry::Header(sec));
        for row_index in indices {
            entries.push(VendorListEntry::Row { row_index });
        }
    }
    entries
}

/// Groups `rows` into [`VendorListEntry`] entries respecting an optional active [`VendorSortMode`].
///
/// - When `sort_mode` is `None` or `Some(VendorSortMode::Type)`, preserves BL2's grouped uppercase
///   section headers (`AMMO`, `GRENADES`, `GRENADE MODS`, `WEAPONS`, `HEALTH`, `SHIELDS`, etc.) via
///   [`build_vendor_list_entries`].
/// - For non-Type sort modes (`Rarity`, `Value`, `Level`, `Manufacturer`), preserves the exact
///   sorted row order under a single sort header (`"BY RARITY"`, `"BY VALUE"`, `"BY LEVEL"`,
///   `"BY MANUFACTURER"`) without re-bucketing rows out of sorted order (`UNVERIFIED`).
pub fn build_vendor_list_entries_for_sort(
    rows: &[VendorRowView],
    theme: VendorShopTheme,
    tab: VendorMovieTab,
    sort_mode: Option<VendorSortMode>,
) -> Vec<VendorListEntry> {
    let header_label = match sort_mode {
        None | Some(VendorSortMode::Type) => {
            return build_vendor_list_entries(rows, theme, tab);
        }
        Some(VendorSortMode::Rarity) => "BY RARITY",
        Some(VendorSortMode::Value) => "BY VALUE",
        Some(VendorSortMode::Level) => "BY LEVEL",
        Some(VendorSortMode::Manufacturer) => "BY MANUFACTURER",
    };
    let mut entries = Vec::with_capacity(rows.len() + 1);
    for (idx, row) in rows.iter().enumerate() {
        if tab == VendorMovieTab::Buy && row.featured {
            continue;
        }
        if entries.is_empty() {
            entries.push(VendorListEntry::Header(header_label));
        }
        entries.push(VendorListEntry::Row { row_index: idx });
    }
    entries
}

/// Computes the top index into `entries` using exact pixel heights (`header_pitch` for section
/// headers, `row_pitch` for item cells, and `budget_h` total vertical space) so the selected row
/// (and its immediately preceding header when both fit in `budget_h`) is guaranteed visible,
/// never scrolls prematurely when all entries fit, and never leaves `top` past `entries.len()`.
pub fn vendor_entry_scroll_top_px(
    entries: &[VendorListEntry],
    selected_row_index: Option<usize>,
    previous_top: usize,
    header_pitch: f64,
    row_pitch: f64,
    budget_h: f64,
) -> usize {
    if entries.is_empty()
        || !header_pitch.is_finite()
        || !row_pitch.is_finite()
        || !budget_h.is_finite()
        || row_pitch <= 0.0
        || budget_h <= 0.0
    {
        return 0;
    }
    let hp = header_pitch.max(0.0);
    let entry_h = |e: VendorListEntry| -> f64 {
        match e {
            VendorListEntry::Header(_) => hp,
            VendorListEntry::Row { .. } => row_pitch,
        }
    };

    // Smallest start index from which all remaining entries fit in `budget_h`.
    let mut suffix_h = 0.0;
    let mut max_top = entries.len();
    for i in (0..entries.len()).rev() {
        let h = entry_h(entries[i]);
        if i + 1 < entries.len() && suffix_h + h > budget_h + 1e-3 {
            break;
        }
        suffix_h += h;
        max_top = i;
    }
    if max_top >= entries.len() {
        max_top = entries.len().saturating_sub(1);
    }

    let mut top = previous_top.min(max_top);
    let Some(sel_row) = selected_row_index else {
        return top;
    };
    let Some(at) = entries
        .iter()
        .position(|e| matches!(e, VendorListEntry::Row { row_index } if *row_index == sel_row))
    else {
        return top;
    };

    // Include the immediately preceding section header only when both header + selected row fit.
    let wanted = if at > 0
        && matches!(entries[at - 1], VendorListEntry::Header(_))
        && hp + row_pitch <= budget_h + 1e-3
    {
        at - 1
    } else {
        at
    };

    if wanted < top {
        top = wanted;
    }
    // Ensure `entries[top..=at]` fits inside `budget_h` so `entries[at]` is guaranteed to be drawn.
    while top < at {
        let span_h: f64 = entries[top..=at].iter().copied().map(entry_h).sum();
        if span_h <= budget_h + 1e-3 {
            break;
        }
        top += 1;
    }
    top.min(at)
}

/// Computes the top index into `entries` so the selected row (and its immediately preceding
/// section header) stay inside the visible `visible_slots` window (`vending_movie.js:90-99`).
pub fn vendor_entry_scroll_top(
    entries: &[VendorListEntry],
    selected_row_index: Option<usize>,
    previous_top: usize,
    visible_slots: usize,
) -> usize {
    if visible_slots == 0 || entries.is_empty() {
        return 0;
    }
    vendor_entry_scroll_top_px(
        entries,
        selected_row_index,
        previous_top,
        1.0,
        1.0,
        visible_slots as f64,
    )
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
    } else if hay.contains("class mod") {
        None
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

/// Formats the live-confirmed single-line bottom tooltip bar for the vending screen
/// (`04_real_vendor_ammo_buy.png` & `05_real_vendor_weapons_buy.png`:
/// `[Enter] Purchase   [Delete] Sell Trash   [E] Compare   [Page Up]/[Page Down] Sort   [F] Inspect   [Escape] Cancel`).
///
/// Transaction toasts are intentionally NOT prepended to the footer bar (they render on BL2's
/// native `vendingMachine.feedback` clip instead) so the bar stays strictly single-line at 1280×720.
pub fn format_vendor_tooltip_html(tab: VendorMovieTab, _toast: Option<&str>) -> String {
    format_vendor_tooltip_html_for_state(tab, None, false, false)
}

/// Formats the single-line bottom tooltip bar matching the exact active vendor mode & key bindings:
/// - Default browse (`[Enter]` Buy/Sell/Buy Back, `[Delete]` Sell Trash, `[E]` Compare,
///   `[Page Up]/[Page Down]` Sort, `[F]` Inspect, `[Escape]` Cancel — live-confirmed 2026-12-12 on
///   `04_real_vendor_ammo_buy.png` & `05_real_vendor_weapons_buy.png`; active sort badge `UNVERIFIED`).
/// - Compare mode (`[Enter]` Buy/Sell/Buy Back, `[E]` End Compare, `[Left]/[Right]` Cycle Slot,
///   `[F]` Inspect, `[Escape]` Back; `UNVERIFIED`).
/// - 3D Inspect mode (`[Drag/Arrows]` Rotate, `[Wheel/+/-]` Zoom, `[F]` Exit Inspect,
///   `[Escape]` Back; `UNVERIFIED`).
pub fn format_vendor_tooltip_html_for_state(
    tab: VendorMovieTab,
    sort_mode: Option<VendorSortMode>,
    compare_active: bool,
    inspect_active: bool,
) -> String {
    format_vendor_tooltip_html_with_availability(
        tab,
        sort_mode,
        compare_active,
        inspect_active,
        true,
    )
}

/// Formats the single-line bottom tooltip bar with live-confirmed action dimming when the
/// currently selected item cannot be purchased (full ammo pool on `04_real_vendor_ammo_buy.png`,
/// full backpack `13/12` on `05_real_vendor_weapons_buy.png`, sold out, or insufficient funds).
pub fn format_vendor_tooltip_html_with_availability(
    tab: VendorMovieTab,
    sort_mode: Option<VendorSortMode>,
    compare_active: bool,
    inspect_active: bool,
    action_enabled: bool,
) -> String {
    let action_label = match tab {
        VendorMovieTab::Buy => "[Enter] Purchase",
        VendorMovieTab::BuyBack => "[Enter] Buy Back",
        VendorMovieTab::Sell => "[Enter] Sell",
    };
    if inspect_active {
        let bar = "[Drag/Arrows] Rotate   [Wheel/+/-] Zoom   [F] Exit Inspect   [Escape] Back";
        return format!(
            "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}</font></p>",
            escape_flash_html(bar)
        );
    }
    let tail = if compare_active {
        "   [E] End Compare   [Left]/[Right] Cycle Slot   [F] Inspect   [Escape] Back".to_string()
    } else {
        let sort_segment = match sort_mode {
            Some(mode) => format!("[Page Up]/[Page Down] Sort: {}", mode.label()),
            None => "[Page Up]/[Page Down] Sort".to_string(),
        };
        format!(
            "   [Delete] Sell Trash   [E] Compare   {sort_segment}   [F] Inspect   [Escape] Cancel"
        )
    };
    if action_enabled {
        let bar = format!("{action_label}{tail}");
        format!(
            "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}</font></p>",
            escape_flash_html(&bar)
        )
    } else {
        format!(
            "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_DISABLED_COLOR}\">{}</font><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}</font></p>",
            escape_flash_html(action_label),
            escape_flash_html(&tail)
        )
    }
}

/// Formats the Ammo Dump bottom tooltip bar with an optional `"[R] Refill All Ammo ($X)"` cue
/// when viewing the Buy tab with at least one non-full ammo pool (`UNVERIFIED` host extension
/// preserving [`format_vendor_tooltip_html_with_availability`] verbatim for non-Ammo screens).
pub fn format_vendor_tooltip_html_with_ammo_refill(
    tab: VendorMovieTab,
    sort_mode: Option<VendorSortMode>,
    action_enabled: bool,
    refill_cue: Option<&VendorAmmoRefillCue>,
) -> String {
    let base = format_vendor_tooltip_html_with_availability(
        tab,
        sort_mode,
        false,
        false,
        action_enabled,
    );
    let Some(cue) = refill_cue.filter(|c| c.pools_needing_refill > 0 && tab == VendorMovieTab::Buy)
    else {
        return base;
    };
    let color = if cue.affordable {
        TOOLTIP_COLOR
    } else {
        ROW_PRICE_ERROR_COLOR
    };
    let refill_span = format!(
        "<font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{color}\">   {}</font>",
        escape_flash_html(&cue.label)
    );
    if let Some(idx) = base.rfind("</p>")
        && let (Some(head), Some(tail)) = (base.get(..idx), base.get(idx..))
    {
        let mut out = String::with_capacity(base.len() + refill_span.len());
        out.push_str(head);
        out.push_str(&refill_span);
        out.push_str(tail);
        out
    } else {
        base
    }
}

/// Returns `true` when `toast` represents an actual buy/sell/refusal transaction that should play
/// BL2's `vendingMachine.feedback.Trigger` animation (suppressing informational `"SORT: ..."`
/// toasts so cycling sort order never flashes a bogus `"PURCHASED"` stamp).
fn is_feedback_transaction_toast(msg: &str, is_error: bool) -> bool {
    if is_error {
        return true;
    }
    let upper = msg.trim().to_ascii_uppercase();
    !upper.is_empty() && !upper.starts_with("SORT:")
}

/// Maps a host vendor toast message, error flag, and active tab to BL2's native
/// `vendingMachine.feedback.Trigger(frame, label)` pair (`"sold"` / `"purchased"` / `"bad"` + short
/// authentic BL2 banner label that fits without clipping over the cash counter; **UNVERIFIED**
/// host mapping).
pub fn format_vendor_feedback_trigger(
    msg: &str,
    is_error: bool,
    active_tab: VendorMovieTab,
) -> (&'static str, &'static str) {
    let upper = msg.trim().to_ascii_uppercase();
    if is_error {
        let label = if upper.contains("SOLD OUT") {
            "SOLD OUT"
        } else if upper.contains("BACKPACK FULL") {
            "BACKPACK FULL"
        } else if upper.contains("INSUFFICIENT FUNDS") {
            "INSUFFICIENT FUNDS"
        } else if upper.contains("AMMO FULL") {
            "AMMO FULL"
        } else if upper.contains("HEALTH FULL") {
            "HEALTH FULL"
        } else if upper.contains("ERIDIUM") {
            "INSUFFICIENT ERIDIUM"
        } else if upper.contains("MAX BACKPACK") {
            "MAX CAPACITY"
        } else if upper.contains("CANNOT SELL") {
            "CANNOT SELL"
        } else if upper.contains("NO TRASH") {
            "NO TRASH"
        } else if upper.contains("NOTHING TO COMPARE")
            || upper.contains("NO EQUIPPED")
            || upper.contains("CANNOT COMPARE")
        {
            "CANNOT COMPARE"
        } else if upper.contains("NO ITEMS") || upper.contains("NO WEAPONS") {
            "NO ITEMS"
        } else {
            "DENIED"
        };
        return ("bad", label);
    }

    // Choose `"sold"` whenever `msg` starts with `"SOLD"` (excluding `"SOLD OUT"`), even if the
    // player already switched tabs to `BuyBack` right after selling.
    let is_sold_msg = upper.starts_with("SOLD")
        && !upper.starts_with("SOLD OUT")
        && upper.as_bytes().get(4).is_none_or(|b| !b.is_ascii_alphanumeric());
    if is_sold_msg || active_tab == VendorMovieTab::Sell {
        ("sold", "SOLD")
    } else {
        ("purchased", "PURCHASED")
    }
}

/// Formats the status toast shown after a live one-button **Sell All Trash** transaction
/// (`UNVERIFIED` host-tuned toast copy).
pub fn format_sell_trash_toast(sold_count: usize, total_cash_gained: u32) -> String {
    match sold_count {
        0 => "No Trash Items to Sell".to_string(),
        1 => format!("Sold 1 Trash Item for ${total_cash_gained}"),
        n => format!("Sold {n} Trash Items for ${total_cash_gained}"),
    }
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

/// Additive variant of [`format_vendor_row_html`] that appends a compact shield/grenade archetype
/// badge (`[AMP]`, `[NOVA]`, `[LONGBOW]`, etc.) when one is inferred (`UNVERIFIED` host markup).
pub fn format_vendor_row_html_with_archetype(
    row: &VendorRowView,
    detail: Option<&VendorCardDetail>,
    selected: bool,
) -> String {
    let base = format_vendor_row_html(row, selected);
    match GearArchetypeBadge::infer_from_vendor_card(row, detail) {
        Some(badge) => format!("{base}  {}", format_gear_archetype_badge_html(&badge)),
        None => base,
    }
}

/// Strips internal `VendorSellEntry` row tags (`[BP] `, `[BP/JUNK] `, `[BP/FAV] `, `[1] `..`[4] `)
/// before rendering the item title onto the BL2 Vendor `ItemCard` (`SetTitle`), so the Sell tab
/// shows clean weapon/gear titles matching real Borderlands 2.
pub fn strip_vendor_sell_row_prefix(title: &str) -> &str {
    for tag in [
        "[BP/JUNK] ",
        "[BP/FAV] ",
        "[BP] ",
        "[1] ",
        "[2] ",
        "[3] ",
        "[4] ",
    ] {
        if let Some(rest) = title.strip_prefix(tag) {
            return rest;
        }
    }
    title
}

fn format_card_font(html_body: &str, size: u32, tint: u32) -> String {
    format!(
        "<font face=\"$WillowBody\" size=\"{size}\" color=\"#{:06x}\">{html_body}</font>",
        tint & 0x00FF_FFFF
    )
}

fn is_non_finite_vendor_stat_token(token: &str) -> bool {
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

/// Scrubs non-finite float tokens (`"NaN"`, `"inf"`, `"-inf"`, `"Infinity"`, `"-nan(ind)"`,
/// `"1.#IND"`, `"NaNx7"`, etc.) out of vendor item card stat display strings so cards never print
/// raw non-finite text. Falls back to `"--"` (`UNVERIFIED` host guard).
pub fn scrub_vendor_stat_value_text(raw: &str, _pellets: Option<u32>) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "--".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_legacy_msvc = lower.contains("#ind")
        || lower.contains("#inf")
        || lower.contains("#qnan")
        || lower.contains("#snan");
    let has_bad_token = has_legacy_msvc
        || trimmed
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|tok| !tok.is_empty())
            .any(is_non_finite_vendor_stat_token);
    if has_bad_token {
        "--".to_string()
    } else {
        trimmed.to_string()
    }
}

fn format_vendor_stat_main_html(stat: &VendorCardStat) -> String {
    let clean_display = scrub_vendor_stat_value_text(&stat.display, stat.pellets);
    if let Some(pellets) = stat.pellets.filter(|&p| p > 1) {
        let suffix = format!("x{pellets}");
        if let Some(prefix) = clean_display.strip_suffix(&suffix) {
            return format!(
                "{}<font size=\"{VENDOR_CARD_PROJECTILE_SIZE}\" color=\"#{VENDOR_CARD_PROJECTILE_COLOR:06x}\">{suffix}</font>",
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
            "{}<font size=\"{VENDOR_CARD_PROJECTILE_SIZE}\" color=\"#{VENDOR_CARD_PROJECTILE_COLOR:06x}\">x{right}</font>",
            escape_flash_html(left),
        );
    }
    escape_flash_html(&clean_display)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VendorSyncKey {
    view_hash_no_countdown: u64,
    sanitized_countdown: String,
    details_hash: u64,
    movie_state_hash: u64,
    player_eridium: u32,
    tab: VendorMovieTab,
}

impl VendorSyncKey {
    fn same_except_countdown(&self, other: &Self) -> bool {
        self.view_hash_no_countdown == other.view_hash_no_countdown
            && self.details_hash == other.details_hash
            && self.movie_state_hash == other.movie_state_hash
            && self.player_eridium == other.player_eridium
            && self.tab == other.tab
    }
}

fn mix_bytes(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn hash_vendor_row(h: &mut u64, row: &VendorRowView) {
    mix_bytes(h, row.title.as_bytes());
    mix_bytes(h, &[0xff]);
    mix_bytes(h, row.subtitle.as_bytes());
    mix_bytes(h, &[0xff]);
    mix_bytes(h, row.rarity_name.as_bytes());
    mix_bytes(h, &[0xff]);
    for c in row.rarity_color {
        mix_bytes(h, &c.to_bits().to_le_bytes());
    }
    mix_bytes(h, &row.price.to_le_bytes());
    mix_bytes(h, row.currency_symbol.as_bytes());
    mix_bytes(
        h,
        &[
            u8::from(row.featured),
            u8::from(row.sold_out),
            u8::from(row.affordable),
        ],
    );
}

fn hash_vendor_view_without_countdown(view: &VendorOverlayView) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    mix_bytes(&mut h, view.vendor_name.as_bytes());
    mix_bytes(&mut h, &[0xff]);
    mix_bytes(&mut h, view.shop_kind_label.as_bytes());
    mix_bytes(&mut h, &[0xff]);
    mix_bytes(
        &mut h,
        &[match view.tab {
            VendorTab::Buy => 1,
            VendorTab::Sell => 2,
        }],
    );
    mix_bytes(&mut h, &(view.selected_index as u64).to_le_bytes());
    mix_bytes(&mut h, &view.player_money.to_le_bytes());
    if let Some(ref feat) = view.featured {
        mix_bytes(&mut h, &[1]);
        hash_vendor_row(&mut h, feat);
    } else {
        mix_bytes(&mut h, &[0]);
    }
    mix_bytes(&mut h, &(view.rows.len() as u64).to_le_bytes());
    for row in &view.rows {
        hash_vendor_row(&mut h, row);
    }
    if let Some(ref toast) = view.toast {
        mix_bytes(&mut h, &[1, u8::from(view.toast_is_error)]);
        mix_bytes(&mut h, toast.as_bytes());
    } else {
        mix_bytes(&mut h, &[0]);
    }
    h
}

fn hash_card_detail(h: &mut u64, detail: &VendorCardDetail) {
    mix_bytes(h, detail.manufacturer.as_bytes());
    mix_bytes(h, &[0xff]);
    if let Some(ref t) = detail.type_icon {
        mix_bytes(h, &[1]);
        mix_bytes(h, t.as_bytes());
    } else {
        mix_bytes(h, &[0]);
    }
    if let Some(ref e) = detail.element {
        mix_bytes(h, &[1]);
        mix_bytes(h, e.as_bytes());
    } else {
        mix_bytes(h, &[0]);
    }
    if let Some(lv) = detail.level_requirement {
        mix_bytes(h, &[1]);
        mix_bytes(h, &lv.to_le_bytes());
    } else {
        mix_bytes(h, &[0]);
    }
    mix_bytes(h, &(detail.stats.len() as u64).to_le_bytes());
    for s in &detail.stats {
        mix_bytes(h, s.label.as_bytes());
        mix_bytes(h, &[0xff]);
        mix_bytes(h, s.display.as_bytes());
        mix_bytes(h, &[0xff]);
        mix_bytes(h, s.icon.as_bytes());
        mix_bytes(
            h,
            &[match s.compare {
                VendorCompareArrow::None => 0,
                VendorCompareArrow::Better => 1,
                VendorCompareArrow::Worse => 2,
                VendorCompareArrow::Equal => 3,
            }],
        );
        mix_bytes(h, &s.pellets.unwrap_or(0).to_le_bytes());
    }
    if let Some(ref sub) = detail.consumable_subtitle {
        mix_bytes(h, &[1]);
        mix_bytes(h, sub.as_bytes());
    } else {
        mix_bytes(h, &[0]);
    }
    mix_bytes(h, &(detail.fun_stats.len() as u64).to_le_bytes());
    for line in &detail.fun_stats {
        mix_bytes(h, line.text.as_bytes());
        mix_bytes(h, &line.color_hex.unwrap_or(u32::MAX).to_le_bytes());
        mix_bytes(h, &[u8::from(line.bulleted)]);
    }
    if let Some(ref m) = detail.fun_stats_markup {
        mix_bytes(h, &[1]);
        mix_bytes(h, m.as_bytes());
    } else {
        mix_bytes(h, &[0]);
    }
    if let Some(ref u) = detail.thumbnail_url {
        mix_bytes(h, &[1]);
        mix_bytes(h, u.as_bytes());
    } else {
        mix_bytes(h, &[0]);
    }
    mix_bytes(h, &[u8::from(detail.has_external_thumbnail)]);
}

fn hash_vendor_details(details: &VendorMovieDetails) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    mix_bytes(&mut h, &details.player_level.to_le_bytes());
    mix_bytes(&mut h, &details.player_eridium.to_le_bytes());
    mix_bytes(
        &mut h,
        &(details.backpack_used.unwrap_or(usize::MAX) as u64).to_le_bytes(),
    );
    mix_bytes(
        &mut h,
        &(details.backpack_capacity.unwrap_or(usize::MAX) as u64).to_le_bytes(),
    );
    if let Some(ammo) = details.ammo_panel {
        mix_bytes(&mut h, &[1]);
        for p in [
            ammo.pistol,
            ammo.ar,
            ammo.shotgun,
            ammo.smg,
            ammo.sniper,
            ammo.launcher,
            ammo.grenade,
        ] {
            mix_bytes(&mut h, &p.current.to_le_bytes());
            mix_bytes(&mut h, &p.max.to_le_bytes());
        }
        mix_bytes(
            &mut h,
            &[match ammo.highlighted {
                None => 0,
                Some(VendorAmmoKind::Pistol) => 1,
                Some(VendorAmmoKind::Ar) => 2,
                Some(VendorAmmoKind::Shotgun) => 3,
                Some(VendorAmmoKind::Smg) => 4,
                Some(VendorAmmoKind::Sniper) => 5,
                Some(VendorAmmoKind::Launcher) => 6,
                Some(VendorAmmoKind::Grenade) => 7,
            }],
        );
    } else {
        mix_bytes(&mut h, &[0]);
    }
    if let Some(hs) = details.health_shield {
        mix_bytes(&mut h, &[1]);
        mix_bytes(&mut h, &hs.health_current.to_bits().to_le_bytes());
        mix_bytes(&mut h, &hs.health_max.to_bits().to_le_bytes());
        mix_bytes(&mut h, &hs.shield_current.to_bits().to_le_bytes());
        mix_bytes(&mut h, &hs.shield_max.to_bits().to_le_bytes());
    } else {
        mix_bytes(&mut h, &[0]);
    }
    mix_bytes(&mut h, &(details.row_details.len() as u64).to_le_bytes());
    for entry in &details.row_details {
        if let Some(d) = entry {
            mix_bytes(&mut h, &[1]);
            hash_card_detail(&mut h, d);
        } else {
            mix_bytes(&mut h, &[0]);
        }
    }
    if let Some(ref feat) = details.featured_detail {
        mix_bytes(&mut h, &[1]);
        hash_card_detail(&mut h, feat);
    } else {
        mix_bytes(&mut h, &[0]);
    }
    mix_bytes(&mut h, &[u8::from(details.external_thumbnails_active)]);
    mix_bytes(
        &mut h,
        &[match details.sort_mode {
            None => 0,
            Some(VendorSortMode::Type) => 1,
            Some(VendorSortMode::Rarity) => 2,
            Some(VendorSortMode::Value) => 3,
            Some(VendorSortMode::Level) => 4,
            Some(VendorSortMode::Manufacturer) => 5,
        }],
    );
    if let Some(ref cmp) = details.compare_card {
        mix_bytes(&mut h, &[1]);
        mix_bytes(&mut h, &(cmp.equipped_slot_index as u64).to_le_bytes());
        mix_bytes(&mut h, cmp.equipped_slot_label.as_bytes());
        hash_vendor_row(&mut h, &cmp.equipped_row);
        hash_card_detail(&mut h, &cmp.equipped_detail);
        mix_bytes(&mut h, &(cmp.stat_deltas.len() as u64).to_le_bytes());
        for d in &cmp.stat_deltas {
            mix_bytes(&mut h, d.key.as_bytes());
            mix_bytes(&mut h, &[0xff]);
            mix_bytes(&mut h, d.label.as_bytes());
            mix_bytes(&mut h, &[0xff]);
            mix_bytes(&mut h, d.candidate_display.as_bytes());
            mix_bytes(&mut h, &[0xff]);
            mix_bytes(&mut h, d.formatted_delta.as_bytes());
            let kind_tag = match d.delta_kind {
                VendorStatDeltaKind::None => 0u8,
                VendorStatDeltaKind::Better => 1,
                VendorStatDeltaKind::Worse => 2,
                VendorStatDeltaKind::Equal => 3,
            };
            mix_bytes(&mut h, &[kind_tag]);
            mix_bytes(&mut h, &d.color_hex.to_le_bytes());
        }
    } else {
        mix_bytes(&mut h, &[0]);
    }
    mix_bytes(&mut h, &[u8::from(details.inspect_active)]);
    mix_bytes(&mut h, &details.inspect_yaw_deg.to_bits().to_le_bytes());
    mix_bytes(&mut h, &details.inspect_pitch_deg.to_bits().to_le_bytes());
    mix_bytes(&mut h, &details.inspect_zoom.to_bits().to_le_bytes());
    if let Some(ref tgt) = details.inspect_target {
        mix_bytes(&mut h, &[1]);
        mix_bytes(&mut h, tgt.title().as_bytes());
    } else {
        mix_bytes(&mut h, &[0]);
    }
    h
}

fn hash_movie_state(state: &VendorMovieState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    mix_bytes(&mut h, &[u8::from(state.compare_active)]);
    mix_bytes(&mut h, &(state.compare_equipped_slot as u64).to_le_bytes());
    mix_bytes(
        &mut h,
        &[match state.sort_mode {
            None => 0,
            Some(VendorSortMode::Type) => 1,
            Some(VendorSortMode::Rarity) => 2,
            Some(VendorSortMode::Value) => 3,
            Some(VendorSortMode::Level) => 4,
            Some(VendorSortMode::Manufacturer) => 5,
        }],
    );
    mix_bytes(&mut h, &[u8::from(state.inspect_active)]);
    mix_bytes(&mut h, &state.inspect_yaw_deg.to_bits().to_le_bytes());
    mix_bytes(&mut h, &state.inspect_pitch_deg.to_bits().to_le_bytes());
    mix_bytes(&mut h, &state.inspect_zoom.to_bits().to_le_bytes());
    if let Some(ref tgt) = state.inspected_item {
        mix_bytes(&mut h, &[1]);
        mix_bytes(&mut h, tgt.title().as_bytes());
    } else {
        mix_bytes(&mut h, &[0]);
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
    boot_ticks: u32,
    boot_budget_exceeded: bool,
    used_external_tpi: bool,
    used_fallback_tpi: bool,
    boot_report: VendorBootReport,
    tpi_prefix: Option<String>,
    icons_ready: bool,
    card_home_x: Option<f64>,
    card_stat_main_x: BTreeMap<String, f64>,
    tilt: Menu3dTilt,
    player_eridium: u32,
    tab_override: Option<VendorMovieTab>,
    details: VendorMovieDetails,
    movie_state: VendorMovieState,
    list_top: usize,
    last_active_tab: Option<VendorMovieTab>,
    last_vendor_name: Option<String>,
    last_theme: Option<VendorShopTheme>,
    last_iotd_frame_style: Option<VendorIotdFrameStyle>,
    using_dynamic_rows: bool,
    row_serial: u64,
    drawn_row_clips: Vec<(usize, String)>,
    drawn_header_clips: Vec<String>,
    drawn_icon_clips: Vec<String>,
    drawn_thumb_clips: Vec<String>,
    pending_thumb_fits: Vec<(String, ClipBounds)>,
    last_toast: Option<(String, bool)>,
    hit_rects: Vec<VendorHitRect>,
    visual_layout: VendorVisualLayout,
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
            boot_ticks: 0,
            boot_budget_exceeded: false,
            used_external_tpi: false,
            used_fallback_tpi: false,
            boot_report: VendorBootReport::default(),
            tpi_prefix: None,
            icons_ready: false,
            card_home_x: None,
            card_stat_main_x: BTreeMap::new(),
            tilt: Menu3dTilt::from_movie_pose(
                DEFAULT_VENDOR_Y_ROTATION_DEG,
                VENDOR_STAGE_WIDTH * 0.5,
                VENDOR_STAGE_HEIGHT * 0.5,
            ),
            player_eridium: 0,
            tab_override: None,
            details: VendorMovieDetails::default(),
            movie_state: VendorMovieState::new(),
            list_top: 0,
            last_active_tab: None,
            last_vendor_name: None,
            last_theme: None,
            last_iotd_frame_style: None,
            using_dynamic_rows: false,
            row_serial: 0,
            drawn_row_clips: Vec::new(),
            drawn_header_clips: Vec::new(),
            drawn_icon_clips: Vec::new(),
            drawn_thumb_clips: Vec::new(),
            pending_thumb_fits: Vec::new(),
            last_toast: None,
            hit_rects: Vec::new(),
            visual_layout: VendorVisualLayout::default(),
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

    /// Strictly additive boot and fallback telemetry snapshot (`UNVERIFIED` host thresholds).
    pub const fn boot_diagnostics(&self) -> VendorBootDiagnostics {
        VendorBootDiagnostics {
            boot_ticks: self.boot_ticks,
            boot_budget_frames: VENDOR_PREWARM_FRAMES,
            boot_budget_exceeded: self.boot_budget_exceeded,
            used_external_tpi: self.used_external_tpi,
            used_fallback_tpi: self.used_fallback_tpi,
            icons_ready: self.icons_ready,
            using_dynamic_rows: self.using_dynamic_rows,
            settle_frames_remaining: self.settle_frames_remaining,
            avm_calls_total: self.avm_calls_total,
            boot_report: self.boot_report,
        }
    }

    /// Human-readable boot/fallback diagnostic summary (`"ok"` when all critical clips loaded).
    pub fn boot_fallback_summary(&self) -> String {
        self.boot_diagnostics().fallback_summary()
    }

    /// Resolved `TwoPanelInterface` clip path prefix (`"owTPI.main"` on real BL2 SWFs,
    /// `"twoPanelInterface"` on synthetic mocks, or `None` when absent).
    pub fn tpi_prefix(&self) -> Option<&str> {
        self.tpi_prefix.as_deref()
    }

    /// Current stage-space 3D perspective tilt matching BL2's curved ECHO glass (~6 deg Y-rotation).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// Current `1280x720` projected visual layout (stock cells, `ITEM OF THE DAY`, clip rect,
    /// card occluders, and 3D tilt) for Wave 2's GPU 3D item thumbnail compositor.
    pub fn visual_layout(&self) -> &VendorVisualLayout {
        &self.visual_layout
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

    /// Most recently synced [`VendorShopTheme`].
    pub const fn active_theme(&self) -> Option<VendorShopTheme> {
        self.last_theme
    }

    /// Canonical uppercase BL2 machine banner (`MARCUS MUNITIONS`, `ZED'S MEDS`, `AMMO DUMP`,
    /// `BLACK MARKET`) for the most recently synced vending machine.
    pub fn active_banner_title(&self) -> Option<&'static str> {
        self.last_theme.map(VendorShopTheme::banner_title)
    }

    /// Most recently computed Item of the Day spotlight framing & countdown urgency style.
    pub const fn iotd_frame_style(&self) -> Option<VendorIotdFrameStyle> {
        self.last_iotd_frame_style
    }

    /// Currently projected `1280x720` stage-space hitboxes.
    pub fn hit_rects(&self) -> &[VendorHitRect] {
        &self.hit_rects
    }

    /// Updates the player's Eridium balance pushed into `vendingMachine.eridium`.
    pub fn set_player_eridium(&mut self, eridium: u32) {
        self.player_eridium = eridium;
        self.details.player_eridium = eridium;
    }

    /// Optionally overrides the displayed tab (e.g. to render `VendorMovieTab::BuyBack`).
    pub fn set_active_tab_override(&mut self, tab: Option<VendorMovieTab>) {
        self.tab_override = tab;
    }

    /// Updates the player's backpack count & capacity shown in the bottom-right `BACKPACK` box.
    pub fn set_backpack_counts(&mut self, used: usize, capacity: usize) {
        self.details.backpack_used = Some(used);
        self.details.backpack_capacity = Some(capacity);
    }

    /// Updates the live 7-pool ammo panel displayed on Ammo Dump machines.
    pub fn set_ammo_panel(&mut self, ammo: Option<VendorAmmoPanelSnapshot>) {
        self.details.ammo_panel = ammo;
    }

    /// Updates the live player health & shield bars displayed on Dr. Zed machines.
    pub fn set_health_shield(&mut self, hs: Option<VendorHealthShieldSnapshot>) {
        self.details.health_shield = hs;
    }

    /// Toggles suppression of fallback 2D `typeIcon` cell artwork when Wave 2 composites 3D GPU
    /// item thumbnails directly over [`Self::visual_layout`].
    pub fn set_external_thumbnails_active(&mut self, active: bool) {
        self.details.external_thumbnails_active = active;
    }

    /// Replaces the full optional [`VendorMovieDetails`] snapshot (stats, ammo, backpack, thumbnails).
    pub fn set_movie_details(&mut self, details: Option<VendorMovieDetails>) {
        self.details = details.unwrap_or_default();
        self.player_eridium = self.details.player_eridium;
    }

    /// Read-only access to the driver's interactive [`VendorMovieState`] (Compare / Sort / Inspect).
    pub const fn state(&self) -> &VendorMovieState {
        &self.movie_state
    }

    /// Mutable access to the driver's interactive [`VendorMovieState`] (Compare / Sort / Inspect).
    pub fn state_mut(&mut self) -> &mut VendorMovieState {
        &mut self.movie_state
    }

    /// Toggles `[E]` side-by-side Compare Mode inside the vendor movie driver (`UNVERIFIED`).
    pub fn toggle_compare(&mut self) -> bool {
        self.movie_state.toggle_compare()
    }

    /// True while `[E]` Compare Mode is active on either the driver state or synced details.
    pub fn is_compare_active(&self) -> bool {
        (self.movie_state.compare_active || self.details.compare_card.is_some())
            && !self.is_inspect_active()
    }

    /// Cycles the compared equipped slot index across `0..slot_count` (`Left`/`Right`/`Up`/`Down`).
    pub fn cycle_compare_slot(&mut self, delta: i32, slot_count: usize) -> usize {
        self.movie_state.cycle_compare_slot(delta, slot_count)
    }

    /// Active [`VendorSortMode`] override, if set via driver state or details.
    pub fn sort_mode(&self) -> Option<VendorSortMode> {
        self.movie_state.sort_mode.or(self.details.sort_mode)
    }

    /// Explicitly sets or clears the displayed [`VendorSortMode`] label.
    pub fn set_sort_mode(&mut self, mode: Option<VendorSortMode>) {
        self.movie_state.sort_mode = mode;
    }

    /// Advances the displayed [`VendorSortMode`] (`[PgDn]`).
    pub fn cycle_sort_next(&mut self) -> VendorSortMode {
        self.movie_state.cycle_sort_next()
    }

    /// Moves to the previous displayed [`VendorSortMode`] (`[PgUp]`).
    pub fn cycle_sort_prev(&mut self) -> VendorSortMode {
        self.movie_state.cycle_sort_prev()
    }

    /// Toggles `[F]` 3D Inspect mode on the vendor movie driver (`UNVERIFIED`).
    pub fn toggle_inspect(&mut self) -> bool {
        self.movie_state.toggle_inspect()
    }

    /// Toggles `[F]` 3D Inspect mode and attaches `item` for `play/drawer.rs` / `inventory_scene.rs`.
    pub fn toggle_inspect_with_item(&mut self, item: Option<VendorInspectTarget>) -> bool {
        self.movie_state.toggle_inspect_with_item(item)
    }

    /// True while `[F]` 3D Inspect mode is active on either the driver state or synced details.
    pub const fn is_inspect_active(&self) -> bool {
        self.movie_state.inspect_active || self.details.inspect_active
    }

    /// Current 3D Inspect turntable yaw in degrees (`0.0..360.0`).
    pub const fn inspect_yaw_deg(&self) -> f32 {
        if self.movie_state.inspect_active {
            self.movie_state.inspect_yaw_deg
        } else {
            self.details.inspect_yaw_deg
        }
    }

    /// Current 3D Inspect turntable pitch in degrees (`-70.0..=70.0`).
    pub const fn inspect_pitch_deg(&self) -> f32 {
        if self.movie_state.inspect_active {
            self.movie_state.inspect_pitch_deg
        } else {
            self.details.inspect_pitch_deg
        }
    }

    /// Current 3D Inspect camera zoom multiplier (`0.6..=2.0`).
    pub const fn inspect_zoom(&self) -> f32 {
        if self.movie_state.inspect_active {
            self.movie_state.inspect_zoom
        } else {
            self.details.inspect_zoom
        }
    }

    /// Active inspected 3D item descriptor for `play/drawer.rs` / `inventory_scene.rs`, if any.
    pub fn inspected_item(&self) -> Option<&VendorInspectTarget> {
        if !self.is_inspect_active() {
            return None;
        }
        self.movie_state
            .inspected_item
            .as_ref()
            .or(self.details.inspect_target.as_ref())
    }

    /// Rotates the 3D Inspect turntable by `(dyaw, dpitch)` degrees with yaw wrap & pitch clamp.
    pub fn rotate_inspect(&mut self, dyaw: f32, dpitch: f32) -> bool {
        self.movie_state.rotate_inspect(dyaw, dpitch)
    }

    /// Adjusts 3D Inspect camera zoom by `delta` clamped to `[0.6, 2.0]`.
    pub fn zoom_inspect(&mut self, delta: f32) -> bool {
        self.movie_state.zoom_inspect(delta)
    }

    /// Handles `[Esc]` in the layered vendor UI hierarchy (Inspect -> Compare -> CloseVendor).
    pub fn handle_escape(&mut self) -> VendorMovieEscapeOutcome {
        self.movie_state.handle_escape()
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
        self.boot_ticks = 0;
        self.boot_budget_exceeded = false;
        for _ in 0..VENDOR_PREWARM_FRAMES {
            self.boot_ticks = self.boot_ticks.saturating_add(1);
            let total = self.get_number(player, "_totalframes")?;
            let loaded = self.get_number(player, "_framesloaded")?;
            if total.is_finite() && total > 0.0 && loaded.is_finite() && loaded >= total {
                loaded_ok = true;
                break;
            }
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        if !loaded_ok {
            self.boot_budget_exceeded = true;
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
        let mut used_external_tpi = false;
        let mut used_fallback_tpi = false;
        if self.clip_exists(player, "twoPanelInterface.storagePanel.list")?
            && self.clip_exists(player, "twoPanelInterface.mainCard.titleLine")?
        {
            tpi_prefix = Some("twoPanelInterface".to_string());
        } else if self.clip_exists(player, "owTPI.main.storagePanel.list")?
            && self.clip_exists(player, "owTPI.main.mainCard.titleLine")?
        {
            tpi_prefix = Some("owTPI.main".to_string());
            used_external_tpi = true;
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
                    let main_settled = !main_tf.is_finite()
                        || main_tf <= 1.0
                        || (main_cf.is_finite() && main_cf >= main_tf);
                    if main_settled {
                        tpi_prefix = Some("owTPI.main".to_string());
                        used_external_tpi = true;
                        break;
                    }
                }
            }
            if tpi_prefix.is_none()
                && self.clip_exists(player, "owTPI.main.storagePanel.list")?
                && self.clip_exists(player, "owTPI.main.mainCard.titleLine")?
            {
                tpi_prefix = Some("owTPI.main".to_string());
                used_external_tpi = true;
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
                    used_fallback_tpi = true;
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
        // `item card - weapon type` fallback icons over each stock cell and Item of the Day.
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
            for sub in [
                "compareCard",
                "playerPanel",
                "storagePanel.list",
                "storagePanel.pcSortButton",
            ] {
                let path = format!("{p}.{sub}");
                if self.clip_exists(player, &path)? {
                    let _ = self.set_bool(player, &format!("{path}._visible"), false);
                }
            }
        }

        self.tpi_prefix = tpi_prefix;
        self.used_external_tpi = used_external_tpi;
        self.used_fallback_tpi = used_fallback_tpi;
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
        self.details.player_eridium = player_eridium;
        self.sync_view(player, view)
    }

    /// Convenience wrapper for Wave 2 that installs rich [`VendorMovieDetails`] (rolled weapon
    /// stats, ammo pools, health/shield bars, backpack counts, and thumbnail metadata) and calls
    /// [`Self::sync_view`].
    pub fn sync_view_with_details(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
        details: &VendorMovieDetails,
    ) -> Result<bool, MovieError> {
        self.details = details.clone();
        self.player_eridium = details.player_eridium;
        self.sync_view(player, view)
    }

    /// Convenience wrapper for Crazy Earl's Black Market (Eridium SDU catalog) that builds the
    /// Eridium overlay view & card details and syncs via [`Self::sync_view_with_details`]
    /// (`UNVERIFIED` host helper).
    pub fn sync_black_market(
        &mut self,
        player: &mut RuffleMoviePlayer,
        catalog: &BlackMarketCatalog,
        player_eridium: u32,
        selected_index: usize,
        toast: Option<(String, bool)>,
    ) -> Result<bool, MovieError> {
        let (view, details) = catalog.build_overlay_view(player_eridium, selected_index, toast);
        self.sync_view_with_details(player, &view, &details)
    }

    fn effective_selected_index(view: &VendorOverlayView) -> usize {
        if view.rows.is_empty() {
            0
        } else {
            view.selected_index.min(view.rows.len() - 1)
        }
    }

    fn iotd_should_be_visible(
        &self,
        view: &VendorOverlayView,
        active_tab: VendorMovieTab,
        theme: VendorShopTheme,
    ) -> bool {
        if self.is_inspect_active() || active_tab != VendorMovieTab::Buy {
            return false;
        }
        if view.featured.is_some() {
            return true;
        }
        theme != VendorShopTheme::BlackMarket
    }

    /// Diff-pushes `view` into the booted Vending Machine Scaleform movie.
    ///
    /// Returns `Ok(true)` when state changed and was pushed into AVM1, or `Ok(false)` when
    /// skipped via diff-caching (issuing **0 AVM1 calls** once settled). When only the Item of the
    /// Day `MM:SS` countdown ticked, takes the 1-call timer fast path (`SetTimeRemaining`) — or
    /// 0 AVM calls when IOTD is hidden — with zero list/icon/card teardown.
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
        let sanitized_countdown = sanitize_iotd_countdown_text(&view.countdown_text);
        let sync_key = VendorSyncKey {
            view_hash_no_countdown: hash_vendor_view_without_countdown(view),
            sanitized_countdown,
            details_hash: hash_vendor_details(&self.details),
            movie_state_hash: hash_movie_state(&self.movie_state),
            player_eridium: self.player_eridium.min(MAX_VENDOR_DISPLAY_ERIDIUM),
            tab: active_tab,
        };

        let state_changed = self.last_sync_key.as_ref() != Some(&sync_key);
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
                self.fit_pending_virtual_thumbnails(player)?;
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if self.settle_frames_remaining == 0 {
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets(player, view, active_tab)?;
                }
            }
            return Ok(false);
        }

        // Timer-only fast path: if ONLY the `MM:SS` countdown changed, never tear down or rebuild
        // `storagePanel`, `owRows`, `owIcons`, `mainCard`, or `hit_rects`!
        if let Some(prev) = self.last_sync_key.as_ref()
            && prev.same_except_countdown(&sync_key)
        {
            let theme = VendorShopTheme::from_vendor_view(view);
            let show_iotd = self.iotd_should_be_visible(view, active_tab, theme);
            let sel_idx = Self::effective_selected_index(view);
            let featured_selected = active_tab == VendorMovieTab::Buy
                && view.featured.is_some()
                && (view.rows.is_empty()
                    || view.rows.get(sel_idx).is_some_and(|r| r.featured));
            if show_iotd && self.boot_report.has_iotd {
                let secs = parse_iotd_countdown_seconds(&sync_key.sanitized_countdown);
                self.last_iotd_frame_style = Some(iotd_frame_style(secs, featured_selected));
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.iotd.SetTimeRemaining",
                    &[AsValue::String(sync_key.sanitized_countdown.clone())],
                );
                self.last_sync_key = Some(sync_key);
                // Returning `Ok(true)` already causes `play/ui_layer.rs` to advance and re-render
                // the stage once for the new timer digits without triggering layout/hit-rect
                // re-probes on the following frame.
                return Ok(true);
            }
            self.last_iotd_frame_style = None;
            self.last_sync_key = Some(sync_key);
            return Ok(false);
        }

        self.sync_view_inner(player, view, active_tab)?;
        self.last_sync_key = Some(sync_key);
        self.settle_frames_remaining = VENDOR_SETTLE_FRAMES;
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player, view, active_tab)?;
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
        let theme = VendorShopTheme::from_vendor_view(view);
        self.last_theme = Some(theme);
        let frame = theme.frame_label();
        let header_title = active_tab.header_title().to_string();
        let effective_sort_mode = self.sort_mode();
        let effective_inspect_active = self.is_inspect_active();
        let effective_compare_active = self.is_compare_active();
        let list_title = match effective_sort_mode {
            Some(mode) => format!("{} - {}", active_tab.list_panel_title(), mode.label()),
            None => active_tab.list_panel_title().to_string(),
        };
        let backpack_used = self.details.backpack_used.unwrap_or(match active_tab {
            VendorMovieTab::Sell => view.rows.len(),
            VendorMovieTab::Buy | VendorMovieTab::BuyBack => 0,
        });
        let backpack_cap = self
            .details
            .backpack_capacity
            .unwrap_or(DEFAULT_BACKPACK_CAPACITY)
            .max(1);

        // 1. Header, hidden stock placeholders, BACKPACK box & list title (`TwoPanelInterface`).
        if let Some(tpi) = self.tpi_prefix.clone() {
            if tpi == "owTPI.main" && self.clip_exists(player, "owTPI.dynamicBackgroundClip")? {
                let _ = self.set_bool(player, "owTPI.dynamicBackgroundClip._visible", false);
            }
            for sub in [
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
                &[AsValue::String("BACKPACK".to_string())],
            );
            let _ = self.invoke_raw(
                player,
                &format!("{tpi}.SetStorageInfoCardData"),
                &[AsValue::String(format!("{backpack_used}/{backpack_cap}"))],
            );
            if self.clip_exists(player, &format!("{tpi}.header"))? {
                let _ = self.invoke_raw(
                    player,
                    &format!("{tpi}.header.SetTitle"),
                    &[AsValue::String(header_title)],
                );
            }
            if self.clip_exists(player, &format!("{tpi}.storagePanel"))? {
                let _ = self.set_bool(
                    player,
                    &format!("{tpi}.storagePanel._visible"),
                    !effective_inspect_active,
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{tpi}.storagePanel.SetBackground"),
                    &[AsValue::String(frame.to_string())],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{tpi}.storagePanel.SetSortLabel"),
                    &[AsValue::String(list_title)],
                );
            }
        }

        // Reset scroll offset when switching tabs or opening a different vending machine;
        // also exit stale Compare/Inspect sub-modes when switching to a different vendor machine.
        let tab_changed = self.last_active_tab != Some(active_tab);
        let had_previous_vendor = self.last_vendor_name.is_some();
        let vendor_changed = self.last_vendor_name.as_deref() != Some(view.vendor_name.as_str());
        if tab_changed || vendor_changed {
            self.list_top = 0;
            self.last_active_tab = Some(active_tab);
            self.last_vendor_name = Some(view.vendor_name.clone());
            if had_previous_vendor && vendor_changed {
                self.movie_state.compare_active = false;
                self.movie_state.inspect_active = false;
                self.movie_state.inspected_item = None;
            }
        }

        // Clear any previously attached `owIcons` / `owThumbs` clips unconditionally so partial
        // SWFs (e.g. `iotd` without `storagePanel`) never leak clips across syncs.
        let prev_icons: Vec<String> = std::mem::take(&mut self.drawn_icon_clips);
        for icon_name in prev_icons {
            let _ = self.invoke_raw(
                player,
                &format!("owIcons.{icon_name}.removeMovieClip"),
                &[],
            );
        }
        let prev_thumbs: Vec<String> = std::mem::take(&mut self.drawn_thumb_clips);
        for thumb_name in prev_thumbs {
            let _ = self.invoke_raw(
                player,
                &format!("owThumbs.{thumb_name}.removeMovieClip"),
                &[],
            );
        }
        self.pending_thumb_fits.clear();

        // 2. Currency counters, Ammo Dump `ammo` panel, and Dr. Zed `healthBar`/`shieldBar`.
        let sel_idx = Self::effective_selected_index(view);
        let selected_row = view.rows.get(sel_idx).or_else(|| {
            (active_tab == VendorMovieTab::Buy)
                .then_some(view.featured.as_ref())
                .flatten()
        });
        let selected_status = selected_row
            .map(|r| evaluate_vendor_row_purchase_status(r, theme, active_tab, &self.details))
            .unwrap_or(VendorRowPurchaseStatus::SoldOut);
        self.sync_machine_status_panels(player, view, theme, selected_row)?;

        // 3. Scrollable item list rows & centered white uppercase section headers (`storagePanel`).
        let featured_selected = active_tab == VendorMovieTab::Buy
            && view.featured.is_some()
            && (view.rows.is_empty() || view.rows.get(sel_idx).is_some_and(|r| r.featured));
        self.sync_list_rows(
            player,
            view,
            active_tab,
            theme,
            featured_selected,
            effective_sort_mode,
        )?;

        // 4. Item of the Day (`vendingMachine.iotd`) — hidden during 3D Inspect or on Sell/BuyBack.
        if effective_inspect_active {
            self.last_iotd_frame_style = None;
            if self.boot_report.has_iotd {
                let _ = self.set_bool(player, "vendingMachine.iotd._visible", false);
            }
        } else {
            self.sync_item_of_the_day(player, view, active_tab, theme, featured_selected)?;
        }

        // 5. Selected item card (`{tpi}.mainCard`) + optional side-by-side `{tpi}.compareCard`.
        let mut selected_detail = if featured_selected {
            self.details
                .featured_detail
                .clone()
                .or_else(|| self.details.row_details.get(sel_idx).and_then(Clone::clone))
        } else {
            self.details.row_details.get(sel_idx).and_then(Clone::clone)
        };
        let compare_card = if effective_compare_active {
            self.details.compare_card.clone()
        } else {
            None
        };
        if let Some(ref cmp) = compare_card
            && !cmp.stat_deltas.is_empty()
        {
            match selected_detail.as_mut() {
                Some(det) => {
                    for stat in &mut det.stats {
                        stat.compare = cmp
                            .stat_deltas
                            .iter()
                            .find(|d| d.label.eq_ignore_ascii_case(&stat.label))
                            .map(|d| VendorCompareArrow::from(d.delta_kind))
                            .unwrap_or(VendorCompareArrow::None);
                    }
                }
                None => {
                    let stats = cmp
                        .stat_deltas
                        .iter()
                        .filter(|d| !d.key.eq_ignore_ascii_case("value"))
                        .take(7)
                        .map(|d| {
                            VendorCardStat::new(
                                d.label.clone(),
                                d.candidate_display.clone(),
                                "none",
                            )
                            .with_compare(VendorCompareArrow::from(d.delta_kind))
                        })
                        .collect();
                    selected_detail = Some(VendorCardDetail {
                        stats,
                        ..VendorCardDetail::default()
                    });
                }
            }
        }
        self.sync_item_card(
            player,
            selected_row,
            selected_detail.as_ref(),
            active_tab,
            theme,
            Some(selected_status),
        )?;
        self.sync_compare_card(player, compare_card.as_ref(), theme)?;

        // 6. Feedback toast animation (`vendingMachine.feedback.Trigger`).
        let next_toast = view
            .toast
            .as_ref()
            .map(|msg| (msg.clone(), view.toast_is_error));
        if self.last_toast != next_toast {
            self.last_toast = next_toast;
            if let Some(ref msg) = view.toast
                && is_feedback_transaction_toast(msg, view.toast_is_error)
                && self.boot_report.has_vending_machine
                && self.clip_exists(player, "vendingMachine.feedback")?
            {
                let (fb_frame, fb_label) =
                    format_vendor_feedback_trigger(msg, view.toast_is_error, active_tab);
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.feedback.Trigger",
                    &[
                        AsValue::String(fb_frame.to_string()),
                        AsValue::String(fb_label.to_string()),
                    ],
                );
            }
        }

        // 7. Live-confirmed `#A4E8F3` `SIZE="15"` footer tooltips matching active bindings/mode,
        //    dimming `[Enter] Purchase` when the selected item is unpurchasable (`04` & `05`).
        let action_enabled = selected_row.is_some() && selected_status.is_purchasable();
        let tooltip_html = format_vendor_tooltip_html_with_availability(
            active_tab,
            effective_sort_mode,
            effective_compare_active,
            effective_inspect_active,
            action_enabled,
        );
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

    fn sync_machine_status_panels(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
        theme: VendorShopTheme,
        selected_row: Option<&VendorRowView>,
    ) -> Result<(), MovieError> {
        if !self.boot_report.has_vending_machine {
            return Ok(());
        }
        let is_black_market = theme == VendorShopTheme::BlackMarket;
        let clamped_cash = view.player_money.min(MAX_VENDOR_DISPLAY_CREDITS);
        let clamped_eridium = self.player_eridium.min(MAX_VENDOR_DISPLAY_ERIDIUM);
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
                &format_cash_with_commas(clamped_cash),
            );
        }
        if self.clip_exists(player, "vendingMachine.eridium")? {
            let _ = self.set_bool(player, "vendingMachine.eridium._visible", is_black_market);
            let _ = self.invoke_raw(
                player,
                "vendingMachine.eridium.SetValue",
                &[AsValue::Number(f64::from(clamped_eridium))],
            );
            let _ = self.set_string(
                player,
                "vendingMachine.eridium.eridiumText",
                &VendorCurrencyKind::Eridium.format_amount(clamped_eridium as i32),
            );
        }

        // Bottom-left native `AMMO` panel on Ammo Dump machines (`04_real_vendor_ammo_buy.png`).
        if self.clip_exists(player, "vendingMachine.ammo")? {
            let show_ammo = theme == VendorShopTheme::Ammo && self.details.ammo_panel.is_some();
            let _ = self.set_bool(player, "vendingMachine.ammo._visible", show_ammo);
            if show_ammo
                && let Some(ammo) = self.details.ammo_panel
            {
                let pools = [
                    (VendorAmmoKind::Pistol, ammo.pistol),
                    (VendorAmmoKind::Ar, ammo.ar),
                    (VendorAmmoKind::Shotgun, ammo.shotgun),
                    (VendorAmmoKind::Smg, ammo.smg),
                    (VendorAmmoKind::Sniper, ammo.sniper),
                    (VendorAmmoKind::Launcher, ammo.launcher),
                    (VendorAmmoKind::Grenade, ammo.grenade),
                ];
                for (kind, entry) in pools {
                    let (clip, _) = kind.clip_and_highlight();
                    let cur_path = format!("vendingMachine.ammo.{clip}");
                    let max_path = format!("vendingMachine.ammo.{clip}_max");
                    let _ = self.set_bool(player, &format!("{cur_path}._visible"), true);
                    let _ = self.set_string(
                        player,
                        &format!("{cur_path}.text"),
                        &entry.current.max(0).to_string(),
                    );
                    let _ = self.set_bool(player, &format!("{max_path}._visible"), true);
                    let _ = self.set_string(
                        player,
                        &format!("{max_path}.text"),
                        &entry.max.max(0).to_string(),
                    );
                }
                let highlight_frame = ammo
                    .highlighted
                    .or_else(|| selected_row.and_then(infer_vendor_ammo_kind))
                    .map(|k| k.clip_and_highlight().1)
                    .unwrap_or("none");
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.ammo.highlight.gotoAndStop",
                    &[AsValue::String(highlight_frame.to_string())],
                );
            }
        }

        // Health & Shield bars on Dr. Zed machines (`VENDORS.md` §10).
        let hs = (theme == VendorShopTheme::Health)
            .then_some(self.details.health_shield)
            .flatten();
        if self.clip_exists(player, "vendingMachine.healthBar")? {
            let show_hp = hs.is_some_and(|h| h.health_max.is_finite() && h.health_max > 0.0);
            let _ = self.set_bool(player, "vendingMachine.healthBar._visible", show_hp);
            if show_hp
                && let Some(h) = hs
            {
                let cur = if h.health_current.is_finite() {
                    f64::from(h.health_current.clamp(0.0, h.health_max).floor())
                } else {
                    0.0
                };
                let max = f64::from(h.health_max.max(1.0).floor());
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.healthBar.SetHealth",
                    &[AsValue::Number(cur), AsValue::Number(max)],
                );
            }
        }
        if self.clip_exists(player, "vendingMachine.shieldBar")? {
            let show_sh = hs.is_some_and(|h| h.shield_max.is_finite() && h.shield_max > 0.0);
            let _ = self.set_bool(player, "vendingMachine.shieldBar._visible", show_sh);
            if show_sh
                && let Some(h) = hs
            {
                let cur = if h.shield_current.is_finite() {
                    f64::from(h.shield_current.clamp(0.0, h.shield_max).floor())
                } else {
                    0.0
                };
                let max = f64::from(h.shield_max.max(1.0).floor());
                let _ = self.invoke_raw(
                    player,
                    "vendingMachine.shieldBar.SetShield",
                    &[AsValue::Number(cur), AsValue::Number(max)],
                );
            }
        }
        Ok(())
    }

    fn sync_item_of_the_day(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
        active_tab: VendorMovieTab,
        theme: VendorShopTheme,
        featured_selected: bool,
    ) -> Result<(), MovieError> {
        if !self.boot_report.has_iotd {
            self.last_iotd_frame_style = None;
            return Ok(());
        }
        let show_iotd = self.iotd_should_be_visible(view, active_tab, theme);
        let _ = self.set_bool(player, "vendingMachine.iotd._visible", show_iotd);
        if !show_iotd {
            self.last_iotd_frame_style = None;
            return Ok(());
        }
        let frame = theme.frame_label();
        let _ = self.invoke_raw(
            player,
            "vendingMachine.iotd.SetBackground",
            &[AsValue::String(frame.to_string())],
        );
        // Live-confirmed 2026-12-12 (`04_real_vendor_ammo_buy.png`, `05_real_vendor_weapons_buy.png`):
        // header `"ITEM OF THE DAY"` and footer caption `"Time is running out!"`.
        let _ = self.invoke_raw(
            player,
            "vendingMachine.iotd.SetLocalizedStrings",
            &[
                AsValue::String("ITEM OF THE DAY".to_string()),
                AsValue::String("Time is running out!".to_string()),
            ],
        );
        let safe_countdown = sanitize_iotd_countdown_text(&view.countdown_text);
        let remaining_secs = parse_iotd_countdown_seconds(&safe_countdown);
        self.last_iotd_frame_style = Some(iotd_frame_style(remaining_secs, featured_selected));
        let _ = self.invoke_raw(
            player,
            "vendingMachine.iotd.SetTimeRemaining",
            &[AsValue::String(safe_countdown)],
        );

        if let Some(ref feat) = view.featured {
            let color_hex = rgb_f32_to_hex_u32(feat.rarity_color);
            let status =
                evaluate_vendor_row_purchase_status(feat, theme, active_tab, &self.details);
            let iotd_purchasable = status.is_purchasable();
            let iotd_alpha = if feat.sold_out || (!featured_selected && !iotd_purchasable) {
                UNAFFORDABLE_ROW_ALPHA
            } else {
                100.0
            };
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
            let _ = self.set_number(player, "vendingMachine.iotd.cell._alpha", iotd_alpha);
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
                        escape_flash_html(&format_vendor_price_for_theme(feat, theme))
                    ),
                );
            }
            let feat_detail = self.details.featured_detail.clone();
            self.draw_cell_artwork(
                player,
                "vendingMachine.iotd.cell.hitTestClip",
                feat,
                feat_detail.as_ref(),
                theme,
                iotd_purchasable,
            )?;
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
            let _ = self.set_number(player, "vendingMachine.iotd.cell._alpha", 100.0);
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
        Ok(())
    }

    fn sync_list_rows(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
        active_tab: VendorMovieTab,
        theme: VendorShopTheme,
        featured_selected: bool,
        sort_mode: Option<VendorSortMode>,
    ) -> Result<(), MovieError> {
        let Some(tpi) = self.tpi_prefix.clone() else {
            return Ok(());
        };
        let panel = format!("{tpi}.storagePanel");
        if !self.clip_exists(player, &panel)? {
            return Ok(());
        }

        let rows_container = format!("{panel}.owRows");
        // Clear previously attached dynamic cells, section headers, type icons & thumbnails.
        let prev_clips: Vec<(usize, String)> = std::mem::take(&mut self.drawn_row_clips);
        for (_, clip_name) in prev_clips {
            let _ = self.invoke_raw(
                player,
                &format!("{rows_container}.{clip_name}.removeMovieClip"),
                &[],
            );
        }
        let prev_headers: Vec<String> = std::mem::take(&mut self.drawn_header_clips);
        for hdr_name in prev_headers {
            let _ = self.invoke_raw(
                player,
                &format!("{rows_container}.{hdr_name}.removeMovieClip"),
                &[],
            );
        }

        let entries = build_vendor_list_entries_for_sort(&view.rows, theme, active_tab, sort_mode);
        let has_list_rows = entries
            .iter()
            .any(|e| matches!(e, VendorListEntry::Row { .. }));
        let is_empty_panel = !has_list_rows;
        self.using_dynamic_rows = false;
        let _ = self.invoke_raw(
            player,
            &format!("{panel}.SetEmptyPanelWidget"),
            &[
                AsValue::Bool(is_empty_panel),
                AsValue::Bool(is_empty_panel && active_tab == VendorMovieTab::Buy),
            ],
        );

        if is_empty_panel {
            self.list_top = 0;
            // Suppress synthetic `row0..row7` fallback hitboxes when the Buy shelf has 0 non-IOTD
            // items (e.g. only a featured IOTD row in `view.rows`).
            self.using_dynamic_rows = true;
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
                if scale.is_finite()
                    && scale > 0.01
                    && pitch.is_finite()
                    && pitch > 1.0
                    && list_h.is_finite()
                    && list_h >= 0.0
                {
                    let ratio = (list_h + VENDOR_ROW_GAP) / pitch;
                    let fits = if ratio.is_finite() && ratio > 0.0 {
                        (ratio.floor() as usize).max(1)
                    } else {
                        1
                    };
                    cell_layout = Some((cell, scale, pitch, fits));
                }
            }
        }

        let sel_idx = Self::effective_selected_index(view);
        if let Some((cell, scale, pitch, _fits)) = cell_layout {
            self.using_dynamic_rows = true;
            // Native BL2 `TwoPanelInterface` path: draw centered white uppercase section headers
            // (`inventory - storage panel - header`) + scaled `inventory - cell` rows.
            let budget_h = list_h + VENDOR_ROW_GAP;
            let selected_for_list = (!featured_selected).then_some(sel_idx);
            self.list_top = vendor_entry_scroll_top_px(
                &entries,
                selected_for_list,
                self.list_top,
                VENDOR_HEADER_PITCH,
                pitch,
                budget_h,
            );

            let mut y = 0.0;
            let mut k = self.list_top;
            while k < entries.len() {
                let entry = entries[k];
                let step_h = match entry {
                    VendorListEntry::Header(_) => VENDOR_HEADER_PITCH,
                    VendorListEntry::Row { .. } => pitch,
                };
                if y > 0.0 && y + step_h > budget_h + 1e-3 {
                    break;
                }
                // Never leave an orphan bottom section header without at least its first row.
                if matches!(entry, VendorListEntry::Header(_))
                    && y > 0.0
                    && entries
                        .get(k + 1)
                        .is_some_and(|next| matches!(next, VendorListEntry::Row { .. }))
                    && y + VENDOR_HEADER_PITCH + pitch > budget_h + 1e-3
                {
                    break;
                }
                match entry {
                    VendorListEntry::Header(label) => {
                        self.row_serial = self.row_serial.wrapping_add(1);
                        let hdr_name = format!("owHdr{}", self.row_serial);
                        let depth = 100.0 + ((self.row_serial % 10_000) as f64);
                        let hdr_path = format!("{rows_container}.{hdr_name}");
                        let _ = self.invoke_raw(
                            player,
                            &format!("{rows_container}.attachMovie"),
                            &[
                                AsValue::String("inventory - storage panel - header".to_string()),
                                AsValue::String(hdr_name.clone()),
                                AsValue::Number(depth),
                            ],
                        );
                        if self.clip_exists(player, &hdr_path)? {
                            let hdr_html = format!(
                                "<p align=\"center\"><font face=\"$WillowCompact\" size=\"18\" color=\"#FFFFFF\">{}</font></p>",
                                escape_flash_html(label)
                            );
                            let _ = self.set_html_text(
                                player,
                                &format!("{hdr_path}.textField"),
                                &hdr_html,
                            );
                            let hb = player.get_bounds_in(self.movie, &hdr_path, &hdr_path)?;
                            self.avm_calls_total += 1;
                            if let Some(b) = hb
                                && b.width() > 0.5
                            {
                                let hx = (list_w - b.width()) * 0.5 - b.x_min;
                                let hy = y - b.y_min;
                                let _ = self.set_number(player, &format!("{hdr_path}._x"), hx);
                                let _ = self.set_number(player, &format!("{hdr_path}._y"), hy);
                            } else {
                                let _ = self.set_number(player, &format!("{hdr_path}._y"), y);
                            }
                            self.drawn_header_clips.push(hdr_name);
                        }
                        y += VENDOR_HEADER_PITCH;
                    }
                    VendorListEntry::Row { row_index } => {
                        let row = &view.rows[row_index];
                        let cell_selected = !featured_selected && row_index == sel_idx;
                        let color_hex = rgb_f32_to_hex_u32(row.rarity_color);
                        let status = evaluate_vendor_row_purchase_status(
                            row,
                            theme,
                            active_tab,
                            &self.details,
                        );
                        let purchasable = status.is_purchasable();
                        // Keep selected cursor frame bright when only pool/backpack-full (`04` & `05`),
                        // while dimming unselected unpurchasable rows and sold-out/unaffordable cells.
                        let alpha = if row.sold_out
                            || (!cell_selected && !purchasable)
                            || !row.affordable
                        {
                            UNAFFORDABLE_ROW_ALPHA
                        } else {
                            100.0
                        };

                        self.row_serial = self.row_serial.wrapping_add(1);
                        let clip_name = format!("owRow{}", self.row_serial);
                        let depth = 100.0 + ((self.row_serial % 10_000) as f64);
                        let dynamic_path = format!("{rows_container}.{clip_name}");
                        let _ = self.invoke_raw(
                            player,
                            &format!("{rows_container}.attachMovie"),
                            &[
                                AsValue::String("inventory - cell".to_string()),
                                AsValue::String(clip_name.clone()),
                                AsValue::Number(depth),
                            ],
                        );
                        if self.clip_exists(player, &dynamic_path)? {
                            let _ = self.set_number(
                                player,
                                &format!("{dynamic_path}._xscale"),
                                scale * 100.0,
                            );
                            let _ = self.set_number(
                                player,
                                &format!("{dynamic_path}._yscale"),
                                scale * 100.0,
                            );
                            let _ = self.set_number(
                                player,
                                &format!("{dynamic_path}._x"),
                                -cell.x_min * scale,
                            );
                            let _ = self.set_number(
                                player,
                                &format!("{dynamic_path}._y"),
                                y - cell.y_min * scale,
                            );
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
                            let row_detail = self
                                .details
                                .row_details
                                .get(row_index)
                                .and_then(Clone::clone);
                            self.draw_cell_artwork(
                                player,
                                &format!("{dynamic_path}.hitTestClip"),
                                row,
                                row_detail.as_ref(),
                                theme,
                                purchasable,
                            )?;
                            self.drawn_row_clips.push((row_index, clip_name));
                        }
                        y += pitch;
                    }
                }
                k += 1;
            }
            if self.clip_exists(player, &format!("{panel}.moreUp"))? {
                let _ = self.set_bool(player, &format!("{panel}.moreUp._visible"), self.list_top > 0);
            }
            if self.clip_exists(player, &format!("{panel}.moreDown"))? {
                let _ = self.set_bool(
                    player,
                    &format!("{panel}.moreDown._visible"),
                    k < entries.len(),
                );
            }
            return Ok(());
        }

        // Synthetic mock SWF fallback (`storagePanel.row0..row7` fixed slots).
        self.list_top = vendor_scroll_top(
            view.rows.len(),
            sel_idx,
            self.list_top,
            VENDOR_VISIBLE_ROWS,
        );
        let end = self
            .list_top
            .saturating_add(VENDOR_VISIBLE_ROWS)
            .min(view.rows.len());
        if self.clip_exists(player, &format!("{panel}.moreUp"))? {
            let _ = self.set_bool(player, &format!("{panel}.moreUp._visible"), self.list_top > 0);
        }
        if self.clip_exists(player, &format!("{panel}.moreDown"))? {
            let _ = self.set_bool(
                player,
                &format!("{panel}.moreDown._visible"),
                end < view.rows.len(),
            );
        }
        for (slot, row_idx) in (self.list_top..end).enumerate() {
            let row = &view.rows[row_idx];
            let selected = !featured_selected && row_idx == sel_idx;
            let color_hex = rgb_f32_to_hex_u32(row.rarity_color);
            let status =
                evaluate_vendor_row_purchase_status(row, theme, active_tab, &self.details);
            let purchasable = status.is_purchasable();
            let alpha = if row.sold_out || (!selected && !purchasable) || !row.affordable {
                UNAFFORDABLE_ROW_ALPHA
            } else {
                100.0
            };
            let fixed_row = format!("{panel}.row{slot}");
            if self.clip_exists(player, &fixed_row)? {
                let _ = self.set_bool(player, &format!("{fixed_row}._visible"), true);
                let _ = self.set_number(player, &format!("{fixed_row}._alpha"), alpha);
                let _ = self.set_bool(player, &format!("{fixed_row}.selected"), selected);
                let _ = self.set_bool(player, &format!("{fixed_row}.affordable"), purchasable);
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
                    &format_vendor_price_for_theme(row, theme),
                );
            }
        }
        let drawn_slots = end.saturating_sub(self.list_top);
        for slot in drawn_slots..VENDOR_VISIBLE_ROWS {
            let fixed_row = format!("{panel}.row{slot}");
            if self.clip_exists(player, &fixed_row)? {
                let _ = self.set_bool(player, &format!("{fixed_row}._visible"), false);
            }
        }
        Ok(())
    }

    fn draw_cell_artwork(
        &mut self,
        player: &mut RuffleMoviePlayer,
        cell_path: &str,
        row: &VendorRowView,
        detail: Option<&VendorCardDetail>,
        theme: VendorShopTheme,
        purchasable: bool,
    ) -> Result<(), MovieError> {
        if row.sold_out {
            return Ok(());
        }
        // If Wave 2 is compositing GPU 3D thumbnails over `visual_layout()`, suppress the 2D
        // fallback icon in this cell so the 3D render sits cleanly inside the cell frame.
        if self.details.external_thumbnails_active
            || detail.is_some_and(|d| d.has_external_thumbnail)
        {
            return Ok(());
        }
        // If an explicit virtual PNG/SWF thumbnail URL is supplied, load it into `owThumbs`.
        if let Some(url) = detail
            .and_then(|d| d.thumbnail_url.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if self.draw_cell_virtual_thumbnail(player, cell_path, url, purchasable)? {
                return Ok(());
            }
        }
        // Otherwise draw the clean rarity-tinted `item card - weapon type` silhouette fallback.
        self.draw_cell_icon(player, cell_path, row, detail, theme, purchasable)
    }

    fn draw_cell_virtual_thumbnail(
        &mut self,
        player: &mut RuffleMoviePlayer,
        cell_path: &str,
        url: &str,
        affordable: bool,
    ) -> Result<bool, MovieError> {
        let Some(box_bounds) = self.read_bounds_root(player, cell_path)? else {
            return Ok(false);
        };
        if box_bounds.width() <= 1.0 || box_bounds.height() <= 1.0 {
            return Ok(false);
        }
        if !self.clip_exists(player, "owThumbs")? {
            let _ = self.invoke_raw(
                player,
                "createEmptyMovieClip",
                &[
                    AsValue::String("owThumbs".to_string()),
                    AsValue::Number(6100.0),
                ],
            );
        }
        self.row_serial = self.row_serial.wrapping_add(1);
        let name = format!("owThumb{}", self.row_serial);
        let depth = 100.0 + ((self.row_serial % 10_000) as f64);
        let thumb_path = format!("owThumbs.{name}");
        let _ = self.invoke_raw(
            player,
            "owThumbs.createEmptyMovieClip",
            &[AsValue::String(name.clone()), AsValue::Number(depth)],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{thumb_path}.loadMovie"),
            &[AsValue::String(url.to_string())],
        );
        let inset_x = box_bounds.width() * 0.08;
        let inset_y = box_bounds.height() * 0.08;
        let _ = self.set_number(player, &format!("{thumb_path}._x"), box_bounds.x_min + inset_x);
        let _ = self.set_number(player, &format!("{thumb_path}._y"), box_bounds.y_min + inset_y);
        let _ = self.set_number(
            player,
            &format!("{thumb_path}._width"),
            (box_bounds.width() - 2.0 * inset_x).max(1.0),
        );
        let _ = self.set_number(
            player,
            &format!("{thumb_path}._height"),
            (box_bounds.height() - 2.0 * inset_y).max(1.0),
        );
        let alpha = if affordable {
            100.0
        } else {
            UNAFFORDABLE_ROW_ALPHA
        };
        let _ = self.set_number(player, &format!("{thumb_path}._alpha"), alpha);
        self.drawn_thumb_clips.push(name.clone());
        // `loadMovie` completes asynchronously on a subsequent AVM1 frame; record target bounds so
        // settle frames re-apply `_x`/`_y`/`_width`/`_height` once loaded content has non-zero size.
        self.pending_thumb_fits.push((name, box_bounds));
        Ok(true)
    }

    fn fit_pending_virtual_thumbnails(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<(), MovieError> {
        if self.pending_thumb_fits.is_empty() {
            return Ok(());
        }
        let pending = std::mem::take(&mut self.pending_thumb_fits);
        let mut still_pending = Vec::new();
        for (name, box_bounds) in pending {
            let thumb_path = format!("owThumbs.{name}");
            let b = player.get_bounds_in(self.movie, &thumb_path, &thumb_path)?;
            self.avm_calls_total += 1;
            if let Some(loaded) = b
                && loaded.width() > 0.5
                && loaded.height() > 0.5
            {
                let inset_x = box_bounds.width() * 0.08;
                let inset_y = box_bounds.height() * 0.08;
                let _ = self.set_number(
                    player,
                    &format!("{thumb_path}._x"),
                    box_bounds.x_min + inset_x,
                );
                let _ = self.set_number(
                    player,
                    &format!("{thumb_path}._y"),
                    box_bounds.y_min + inset_y,
                );
                let _ = self.set_number(
                    player,
                    &format!("{thumb_path}._width"),
                    (box_bounds.width() - 2.0 * inset_x).max(1.0),
                );
                let _ = self.set_number(
                    player,
                    &format!("{thumb_path}._height"),
                    (box_bounds.height() - 2.0 * inset_y).max(1.0),
                );
            } else {
                still_pending.push((name, box_bounds));
            }
        }
        self.pending_thumb_fits = still_pending;
        Ok(())
    }

    fn draw_cell_icon(
        &mut self,
        player: &mut RuffleMoviePlayer,
        cell_path: &str,
        row: &VendorRowView,
        detail: Option<&VendorCardDetail>,
        theme: VendorShopTheme,
        purchasable: bool,
    ) -> Result<(), MovieError> {
        if !self.icons_ready || row.sold_out {
            return Ok(());
        }
        let frame_owned: Option<String> = detail
            .and_then(|d| d.type_icon.clone())
            .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("none"))
            .or_else(|| vendor_row_icon_frame(row, theme).map(str::to_string));
        let Some(frame) = frame_owned else {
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
                AsValue::String(frame),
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
        let alpha = if purchasable {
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
        detail: Option<&VendorCardDetail>,
        _active_tab: VendorMovieTab,
        theme: VendorShopTheme,
        purchase_status: Option<VendorRowPurchaseStatus>,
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
        self.sync_card_clip(player, &card, item, detail, theme, purchase_status)
    }

    fn sync_compare_card(
        &mut self,
        player: &mut RuffleMoviePlayer,
        compare: Option<&VendorCompareCardData>,
        theme: VendorShopTheme,
    ) -> Result<(), MovieError> {
        let Some(tpi) = self.tpi_prefix.clone() else {
            return Ok(());
        };
        let card = format!("{tpi}.compareCard");
        if !self.clip_exists(player, &card)? {
            return Ok(());
        }
        let Some(cmp) = compare else {
            let _ = self.set_bool(player, &format!("{card}._visible"), false);
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetVisible_"),
                &[AsValue::Bool(false)],
            );
            return Ok(());
        };
        if tpi == "owTPI.main"
            && let Some(home_x) = self.card_home_x
        {
            let _ = self.set_number(
                player,
                &format!("{card}._x"),
                home_x + VENDOR_CARD_SHIFT_X + VENDOR_COMPARE_CARD_OFFSET_X,
            );
        }
        self.sync_card_clip(
            player,
            &card,
            Some(&cmp.equipped_row),
            Some(&cmp.equipped_detail),
            theme,
            None,
        )
    }

    fn sync_card_clip(
        &mut self,
        player: &mut RuffleMoviePlayer,
        card: &str,
        item: Option<&VendorRowView>,
        detail: Option<&VendorCardDetail>,
        theme: VendorShopTheme,
        purchase_status: Option<VendorRowPurchaseStatus>,
    ) -> Result<(), MovieError> {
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

        let manufacturer = detail
            .map(|d| d.manufacturer.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let icon_frame: Option<String> = detail
            .and_then(|d| d.type_icon.clone())
            .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("none"))
            .or_else(|| vendor_row_icon_frame(item, theme).map(str::to_string));
        let element_icon = detail
            .and_then(|d| d.element.as_deref())
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e != "none")
            .unwrap_or_else(|| "none".to_string());

        let display_title = strip_vendor_sell_row_prefix(&item.title);
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetTitle"),
            &[
                AsValue::String(manufacturer.clone()),
                AsValue::String(escape_flash_html(display_title)),
                AsValue::Number(f64::from(color_hex)),
                AsValue::String(icon_frame.clone().unwrap_or_else(|| "none".to_string())),
                AsValue::String(element_icon.clone()),
                AsValue::Bool(false),
            ],
        );
        if self.clip_exists(player, &format!("{card}.manufacturer"))? {
            let has_mfg = !manufacturer.is_empty();
            let _ = self.set_bool(player, &format!("{card}.manufacturer._visible"), has_mfg);
            if has_mfg {
                let _ = self.invoke_raw(
                    player,
                    &format!("{card}.manufacturer.SetManufacturer"),
                    &[
                        AsValue::String(manufacturer),
                        AsValue::Number(f64::from(color_hex)),
                    ],
                );
            }
        }
        if self.clip_exists(player, &format!("{card}.typeIcon"))? {
            let _ = self.set_bool(
                player,
                &format!("{card}.typeIcon._visible"),
                icon_frame.is_some(),
            );
            if let Some(ref frame) = icon_frame {
                let _ = self.invoke_raw(
                    player,
                    &format!("{card}.typeIcon.SetFrameAndTint"),
                    &[
                        AsValue::String(frame.clone()),
                        AsValue::Number(f64::from(color_hex)),
                    ],
                );
            }
        }
        if self.clip_exists(player, &format!("{card}.elementalIcon"))? {
            let has_el = element_icon != "none";
            let _ = self.set_bool(player, &format!("{card}.elementalIcon._visible"), has_el);
        }

        // Exact `inventory_movie.rs` fix: Ruffle lacks Scaleform's `getLineLength`, so read
        // `titleLine.bottomScroll` and pass it to `SetRequiredTitleLines`.
        let title_lines = self.get_number(player, &format!("{card}.titleLine.bottomScroll"))?;
        if title_lines.is_finite() && (1.0..=2.0).contains(&title_lines) {
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetRequiredTitleLines"),
                &[AsValue::Number(title_lines.round())],
            );
        }

        // Clear all 7 top stat slots and hide unused compare arrows / aux fields.
        let _ = self.invoke_raw(player, &format!("{card}.TurnOffAllTopStats"), &[]);
        for idx in 0..7 {
            let row = format!("{card}.stat{}", idx + 1);
            if self.clip_exists(player, &row)? {
                let _ = self.set_bool(player, &format!("{row}.arrow._visible"), false);
                let _ = self.set_bool(player, &format!("{row}.auxField._visible"), false);
            }
        }

        let consumable_subtitle = detail
            .and_then(|d| d.consumable_subtitle.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| is_consumable_row(item, theme));

        if let Some(sub) = consumable_subtitle {
            // Ammo / Health consumable card (`04_real_vendor_ammo_buy.png`):
            // cyan subtitle band (`Ammunition` / `Health`) in `stat1`, no stat value or icon.
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetTopStat"),
                &[
                    AsValue::Number(0.0),
                    AsValue::String(sub.to_string()),
                    AsValue::String(String::new()),
                    AsValue::String("blank".to_string()),
                    AsValue::String(String::new()),
                    AsValue::String("none".to_string()),
                ],
            );
            let row = format!("{card}.stat1");
            if self.clip_exists(player, &row)? {
                let _ = self.set_html_text(
                    player,
                    &format!("{row}.labelField"),
                    &format_card_font(
                        &escape_flash_html(sub),
                        VENDOR_CARD_TEXT_SIZE,
                        VENDOR_CARD_SUBTITLE_COLOR,
                    ),
                );
                let _ = self.set_html_text(player, &format!("{row}.mainField"), "");
            }
        } else if let Some(stats) = detail.map(|d| d.stats.as_slice()).filter(|s| !s.is_empty()) {
            // Full real BL2 weapon / shield / grenade mod card (`05_real_vendor_weapons_buy.png`).
            for (idx, stat) in stats.iter().take(7).enumerate() {
                let arrow = stat.compare.as_label();
                let icon = if stat.icon.trim().is_empty() {
                    "none".to_string()
                } else {
                    stat.icon.clone()
                };
                let clean_stat_display = scrub_vendor_stat_value_text(&stat.display, stat.pellets);
                let _ = self.invoke_raw(
                    player,
                    &format!("{card}.SetTopStat"),
                    &[
                        AsValue::Number(idx as f64),
                        AsValue::String(stat.label.clone()),
                        AsValue::String(clean_stat_display),
                        AsValue::String(arrow.to_string()),
                        AsValue::String(String::new()),
                        AsValue::String(icon),
                    ],
                );
                let row = format!("{card}.stat{}", idx + 1);
                if self.clip_exists(player, &row)? {
                    let _ = self.set_html_text(
                        player,
                        &format!("{row}.labelField"),
                        &format_card_font(
                            &escape_flash_html(&stat.label),
                            VENDOR_CARD_TEXT_SIZE,
                            VENDOR_CARD_TEXT_COLOR,
                        ),
                    );
                    let main_html = format!("<b>{}</b>", format_vendor_stat_main_html(stat));
                    let _ = self.set_html_text(
                        player,
                        &format!("{row}.mainField"),
                        &format_card_font(
                            &main_html,
                            VENDOR_CARD_TEXT_SIZE,
                            VENDOR_CARD_TEXT_COLOR,
                        ),
                    );
                    let arrow_shown = matches!(
                        stat.compare,
                        VendorCompareArrow::Better | VendorCompareArrow::Worse
                    );
                    let _ = self.set_bool(player, &format!("{row}.arrow._visible"), arrow_shown);
                    let _ = self.set_bool(player, &format!("{row}.auxField._visible"), false);

                    // Right-align stat value against arrow column (`inventory_movie.rs:4051-4069`).
                    let main_key = format!("{row}.mainField");
                    let base_x = match self.card_stat_main_x.get(&main_key).copied() {
                        Some(x) => Some(x),
                        None => {
                            let x = self.get_number(player, &format!("{main_key}._x"))?;
                            if x.is_finite() {
                                self.card_stat_main_x.insert(main_key.clone(), x);
                                Some(x)
                            } else {
                                None
                            }
                        }
                    };
                    if let Some(bx) = base_x {
                        let aw = self.get_number(player, &format!("{row}.arrow._width"))?;
                        let arrow_w = if aw.is_finite() { aw } else { 0.0 };
                        let target_x = bx
                            + arrow_w
                            - if arrow_shown {
                                arrow_w + VENDOR_ARROW_VALUE_GAP
                            } else {
                                0.0
                            };
                        let _ = self.set_number(player, &format!("{main_key}._x"), target_x);
                    }
                }
            }
        } else if !item.rarity_name.trim().is_empty() {
            // Clean fallback when existing `play.rs` calls `sync_view` without `VendorCardDetail`:
            // show rarity subtype without duplicating price (price sits in bottom `$` box).
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetTopStat"),
                &[
                    AsValue::Number(0.0),
                    AsValue::String(item.rarity_name.clone()),
                    AsValue::String(String::new()),
                    AsValue::String("blank".to_string()),
                    AsValue::String(String::new()),
                    AsValue::String("none".to_string()),
                ],
            );
            let row = format!("{card}.stat1");
            if self.clip_exists(player, &row)? {
                let _ = self.set_html_text(
                    player,
                    &format!("{row}.labelField"),
                    &format_card_font(
                        &escape_flash_html(&item.rarity_name),
                        VENDOR_CARD_TEXT_SIZE,
                        VENDOR_CARD_SUBTITLE_COLOR,
                    ),
                );
                let _ = self.set_html_text(player, &format!("{row}.mainField"), "");
            }
        }

        // Format bulleted perks / description in `mainCard.funstats`.
        let (fun_html, has_fun_stats) = if let Some(markup) = detail
            .and_then(|d| d.fun_stats_markup.as_deref())
            .filter(|m| !m.is_empty())
        {
            (markup.to_string(), true)
        } else if let Some(lines) = detail.map(|d| d.fun_stats.as_slice()).filter(|l| !l.is_empty())
        {
            let mut out = String::new();
            for line in lines {
                let col = line.color_hex.unwrap_or(VENDOR_CARD_TEXT_COLOR) & 0x00FF_FFFF;
                let prefix = if line.bulleted { "• " } else { "" };
                out.push_str(&format!(
                    "<font face=\"$WillowBody\" size=\"15\" color=\"#{col:06x}\">{prefix}{}</font>\n",
                    escape_flash_html(&line.text)
                ));
            }
            (out, true)
        } else {
            let mut out = String::new();
            let sub = item.subtitle.trim();
            if !sub.is_empty() {
                let cleaned = sub.trim_start_matches('•').trim();
                out.push_str(&format!(
                    "<font face=\"$WillowBody\" size=\"15\" color=\"#FFFFFF\">• {}</font>",
                    escape_flash_html(cleaned)
                ));
            }
            let is_eridium_row =
                VendorCurrencyKind::infer_from_row(item, theme) == VendorCurrencyKind::Eridium;
            let status_note = if let Some(label) = purchase_status.and_then(VendorRowPurchaseStatus::status_label) {
                Some((label, ROW_PRICE_ERROR_COLOR))
            } else if item.sold_out {
                Some(("SOLD OUT", ROW_PRICE_ERROR_COLOR))
            } else if !item.affordable {
                Some((
                    if is_eridium_row {
                        "INSUFFICIENT ERIDIUM"
                    } else {
                        "INSUFFICIENT FUNDS"
                    },
                    ROW_PRICE_ERROR_COLOR,
                ))
            } else {
                None
            };
            if let Some((note, col)) = status_note {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&format!(
                    "<font face=\"$WillowBody\" size=\"14\" color=\"{col}\">{note}</font>"
                ));
            }
            let has = !out.is_empty();
            (out, has)
        };
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetFunStats"),
            &[AsValue::String(fun_html)],
        );

        // Level requirement top banner (`LEVEL REQUIREMENT: <N>` for equippable gear > level 1).
        let req_level = detail.and_then(|d| d.level_requirement).or_else(|| {
            if consumable_subtitle.is_some() {
                None
            } else {
                infer_level_from_subtitle(&item.subtitle)
            }
        });
        let show_level = req_level.is_some_and(|lv| lv > 1);
        let level_met = req_level.is_none_or(|lv| lv <= self.details.player_level);
        let level_text = match req_level.filter(|&lv| lv > 1) {
            Some(lv) => format!("LEVEL REQUIREMENT: {lv}"),
            None => String::new(),
        };
        let _ = self.invoke_raw(
            player,
            &format!("{card}.SetLevelRequirement"),
            &[
                AsValue::Bool(show_level),
                AsValue::Bool(level_met),
                AsValue::Bool(false),
                AsValue::String(level_text),
            ],
        );

        // Rolling bottom-center `$<price>` / Eridium value plate (`04` & `05`).
        let is_eridium =
            VendorCurrencyKind::infer_from_row(item, theme) == VendorCurrencyKind::Eridium;
        let has_price = !item.sold_out && item.price > 0;
        let price_val = if has_price {
            f64::from(item.price.max(0))
        } else {
            0.0
        };
        if is_eridium {
            let _ = self.invoke_raw(player, &format!("{card}.SetValue"), &[AsValue::Number(0.0)]);
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetEridiumValue"),
                &[AsValue::Number(price_val)],
            );
            if self.clip_exists(player, &format!("{card}.valueClip"))? {
                let _ = self.set_bool(player, &format!("{card}.valueClip._visible"), false);
            }
            if self.clip_exists(player, &format!("{card}.eridiumCounter"))? {
                let _ = self.set_bool(player, &format!("{card}.eridiumCounter._visible"), has_price);
            }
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
            if self.clip_exists(player, &format!("{card}.valueClip"))? {
                let _ = self.set_bool(player, &format!("{card}.valueClip._visible"), has_price);
            }
            if self.clip_exists(player, &format!("{card}.eridiumCounter"))? {
                let _ = self.set_bool(player, &format!("{card}.eridiumCounter._visible"), false);
            }
        }

        // Size card and grow past `funstats.textHeight` so `manufacturer` / `typeIcon` /
        // `elementalIcon` NEVER overlap `funstats` text (`inventory_movie.rs:4141-4168`).
        let _ = self.invoke_raw(player, &format!("{card}.SetHeight"), &[]);
        self.fit_card_fun_stats(player, &card, has_fun_stats)?;
        Ok(())
    }

    fn fit_card_fun_stats(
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
        let mut extra = (text_height - VENDOR_FUN_STATS_OVERLAP).max(0.0);

        // Also guard against direct vertical collision between `funstats` bottom and any visible
        // bottom card child (`manufacturer`, `typeIcon`, `elementalIcon`) so silhouettes and logos
        // never intersect perk text even when `typeIcon` is hidden (e.g. Class Mods).
        let fun_y = self.get_number(player, &format!("{card}.funstats._y"))?;
        if fun_y.is_finite() {
            let mut min_child_y: Option<f64> = None;
            for child in ["manufacturer", "typeIcon", "elementalIcon"] {
                let vis = self.get_bool_opt(player, &format!("{card}.{child}._visible"))?;
                if vis == Some(false) {
                    continue;
                }
                let cy = self.get_number(player, &format!("{card}.{child}._y"))?;
                if cy.is_finite() {
                    min_child_y = Some(min_child_y.map_or(cy, |cur| cur.min(cy)));
                }
            }
            if let Some(child_y) = min_child_y {
                let fun_bottom = fun_y + text_height + 6.0;
                let needed = (fun_bottom - child_y).max(0.0);
                if needed > extra {
                    extra = needed;
                }
            }
        }

        if extra > 0.0 {
            for child in ["manufacturer", "typeIcon", "elementalIcon"] {
                let cy = self.get_number(player, &format!("{card}.{child}._y"))?;
                if cy.is_finite() {
                    let _ = self.set_number(player, &format!("{card}.{child}._y"), cy + extra);
                }
            }
            let _ = self.invoke_raw(
                player,
                &format!("{card}.SetDirectHeight"),
                &[AsValue::Number(dyn_height + extra)],
            );
        }
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let probe_clip = self
            .tpi_prefix
            .clone()
            .unwrap_or_else(|| "vendingMachine".to_string());
        let yrot = self.get_number(player, &format!("{probe_clip}._yrotation"))?;
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_VENDOR_Y_ROTATION_DEG
        };
        // Center the 3D ECHO glass rotation origin at stage center (`640, 360`) rather than
        // `owTPI.main._y` (`21.9`), matching BL2's symmetric curved vending glass (`04` & `05`).
        self.tilt = Menu3dTilt::from_movie_pose(
            deg,
            VENDOR_STAGE_WIDTH * 0.5,
            VENDOR_STAGE_HEIGHT * 0.5,
        );
        self.visual_layout.tilt = self.tilt;
        Ok(())
    }

    fn refresh_hit_targets(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &VendorOverlayView,
        active_tab: VendorMovieTab,
    ) -> Result<(), MovieError> {
        self.hit_rects.clear();
        self.visual_layout.tilt = self.tilt;
        self.visual_layout.stock_cells.clear();
        self.visual_layout.iotd_cell = None;
        self.visual_layout.list_clip_rect = None;
        self.visual_layout.card_occluders.clear();
        self.visual_layout.is_compare_or_inspect =
            self.is_compare_active() || self.is_inspect_active();
        let tpi = self.tpi_prefix.clone();

        // 1. Tabs (`leftIcon` = Buy Back, `middleIcon` = Purchase, `rightIcon` = Sell).
        let tab_specs = [
            ("leftIcon", VendorMovieTab::BuyBack, FALLBACK_TAB_BUYBACK_RECT),
            ("middleIcon", VendorMovieTab::Buy, FALLBACK_TAB_BUY_RECT),
            ("rightIcon", VendorMovieTab::Sell, FALLBACK_TAB_SELL_RECT),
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

        let theme = VendorShopTheme::from_vendor_view(view);
        let sel_idx = Self::effective_selected_index(view);
        let show_iotd = self.iotd_should_be_visible(view, active_tab, theme);
        let featured_selected = active_tab == VendorMovieTab::Buy
            && view.featured.is_some()
            && (view.rows.is_empty() || view.rows.get(sel_idx).is_some_and(|r| r.featured));

        // 2. Item of the Day panel + exported `iotd_cell` slot for 3D thumbnails.
        if show_iotd
            && let Some(ref feat) = view.featured
        {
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
            let feat_idx = view.rows.iter().position(|r| r.featured);
            let iotd_purchasable =
                evaluate_vendor_row_purchase_status(feat, theme, active_tab, &self.details)
                    .is_purchasable();
            self.visual_layout.iotd_cell = Some(VendorCellVisualSlot {
                row_index: feat_idx,
                screen_rect: rect,
                rarity_color: feat.rarity_color,
                selected: featured_selected,
                affordable: iotd_purchasable,
                sold_out: feat.sold_out,
                featured: true,
            });
        }

        // 3. Visible list rows + exported `stock_cells`, `list_clip_rect`, and `card_occluders`.
        if let Some(ref p) = tpi {
            if let Some(list_b) = self.read_bounds_root(player, &format!("{p}.storagePanel.list"))?
                && list_b.width() > 1.0
                && list_b.height() > 1.0
            {
                self.visual_layout.list_clip_rect = Some(self.tilt.project_rect_f32(list_b));
            }
            if let Some(card_b) = self.read_bounds_root(player, &format!("{p}.mainCard.bkgd"))?
                && card_b.width() > 1.0
                && card_b.height() > 1.0
            {
                self.visual_layout
                    .card_occluders
                    .push(project_card_occluder_to_stage(self.tilt, card_b));
            }
            if self.is_compare_active()
                && self.details.compare_card.is_some()
                && let Some(cmp_b) =
                    self.read_bounds_root(player, &format!("{p}.compareCard.bkgd"))?
                && cmp_b.width() > 1.0
                && cmp_b.height() > 1.0
            {
                self.visual_layout
                    .card_occluders
                    .push(project_card_occluder_to_stage(self.tilt, cmp_b));
            }
        }

        if !self.drawn_row_clips.is_empty()
            && let Some(ref p) = tpi
        {
            for (slot, (row_idx, clip_name)) in self.drawn_row_clips.clone().iter().enumerate() {
                let hit_path = format!("{p}.storagePanel.owRows.{clip_name}.hitTestClip");
                let row_path = format!("{p}.storagePanel.owRows.{clip_name}");
                let live = match self.read_bounds_root(player, &hit_path)? {
                    Some(b) => Some(b),
                    None => self.read_bounds_root(player, &row_path)?,
                };
                let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
                let fallback = [
                    FALLBACK_LIST_X0,
                    y0,
                    FALLBACK_LIST_X1,
                    y0 + FALLBACK_LIST_ROW_HEIGHT,
                ];
                let rect = live
                    .map(|b| self.tilt.project_rect_f32(b))
                    .unwrap_or(fallback);
                self.hit_rects.push(VendorHitRect {
                    action: VendorClickAction::SelectRow(*row_idx),
                    screen_rect: rect,
                });
                if let Some(row) = view.rows.get(*row_idx) {
                    let purchasable = evaluate_vendor_row_purchase_status(
                        row,
                        theme,
                        active_tab,
                        &self.details,
                    )
                    .is_purchasable();
                    self.visual_layout.stock_cells.push(VendorCellVisualSlot {
                        row_index: Some(*row_idx),
                        screen_rect: rect,
                        rarity_color: row.rarity_color,
                        selected: !featured_selected && *row_idx == sel_idx,
                        affordable: purchasable,
                        sold_out: row.sold_out,
                        featured: row.featured,
                    });
                }
            }
        } else if !self.using_dynamic_rows {
            let end = (self.list_top + VENDOR_VISIBLE_ROWS).min(view.rows.len());
            for (slot, row_idx) in (self.list_top..end).enumerate() {
                let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
                let rect = [
                    FALLBACK_LIST_X0,
                    y0,
                    FALLBACK_LIST_X1,
                    y0 + FALLBACK_LIST_ROW_HEIGHT,
                ];
                self.hit_rects.push(VendorHitRect {
                    action: VendorClickAction::SelectRow(row_idx),
                    screen_rect: rect,
                });
                if let Some(row) = view.rows.get(row_idx) {
                    let purchasable = evaluate_vendor_row_purchase_status(
                        row,
                        theme,
                        active_tab,
                        &self.details,
                    )
                    .is_purchasable();
                    self.visual_layout.stock_cells.push(VendorCellVisualSlot {
                        row_index: Some(row_idx),
                        screen_rect: rect,
                        rarity_color: row.rarity_color,
                        selected: !featured_selected && row_idx == sel_idx,
                        affordable: purchasable,
                        sold_out: row.sold_out,
                        featured: row.featured,
                    });
                }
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

    fn get_bool_opt(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<Option<bool>, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::Bool(b) => Some(b),
            AsValue::Number(n) if n.is_finite() => Some(n != 0.0),
            _ => None,
        })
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
        for stem in [
            "ammo_repeater",
            "ammo_ar",
            "ammo_shotgun",
            "ammo_smg",
            "ammo_sniper",
            "ammo_rocket",
            "ammo_grenade",
        ] {
            init_child(&mut asm, &["vendingMachine", "ammo"], stem);
            init_child(
                &mut asm,
                &["vendingMachine", "ammo"],
                &format!("{stem}_max"),
            );
        }
        init_child(&mut asm, &["vendingMachine", "ammo"], "highlight");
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
            &["vendingMachine", "ammo", "highlight"],
            "gotoAndStop",
            &["f"],
            &[("rec_ammo_hl", "f")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "healthBar"],
            "SetHealth",
            &["c", "m"],
            &[("rec_hp_cur", "c"), ("rec_hp_max", "m")],
        );
        define_recorder(
            &mut asm,
            &["vendingMachine", "shieldBar"],
            "SetShield",
            &["c", "m"],
            &[("rec_sh_cur", "c"), ("rec_sh_max", "m")],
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
            "SetLocalizedStrings",
            &["h", "v"],
            &[("rec_iotd_hdr", "h"), ("rec_iotd_sub", "v")],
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
            init_child(&mut asm, &["twoPanelInterface", "mainCard"], "titleLine");
            init_child(&mut asm, &["twoPanelInterface", "mainCard"], "valueClip");
            init_child(&mut asm, &["twoPanelInterface", "mainCard"], "eridiumCounter");
            init_child(&mut asm, &["twoPanelInterface", "mainCard"], "manufacturer");
            init_child(&mut asm, &["twoPanelInterface", "mainCard"], "typeIcon");
            init_child(&mut asm, &["twoPanelInterface", "mainCard"], "elementalIcon");
            init_child(&mut asm, &["twoPanelInterface", "mainCard"], "funstats");
            for s in 1..=7 {
                let sn = format!("stat{s}");
                init_child(&mut asm, &["twoPanelInterface", "mainCard"], &sn);
                init_child(&mut asm, &["twoPanelInterface", "mainCard", &sn], "labelField");
                init_child(&mut asm, &["twoPanelInterface", "mainCard", &sn], "mainField");
                init_child(&mut asm, &["twoPanelInterface", "mainCard", &sn], "auxField");
                init_child(&mut asm, &["twoPanelInterface", "mainCard", &sn], "arrow");
            }
            init_child(&mut asm, &["twoPanelInterface"], "compareCard");
            init_child(&mut asm, &["twoPanelInterface", "compareCard"], "titleLine");
            init_child(&mut asm, &["twoPanelInterface", "compareCard"], "valueClip");
            init_child(&mut asm, &["twoPanelInterface", "compareCard"], "eridiumCounter");
            init_child(&mut asm, &["twoPanelInterface", "compareCard"], "manufacturer");
            init_child(&mut asm, &["twoPanelInterface", "compareCard"], "typeIcon");
            init_child(&mut asm, &["twoPanelInterface", "compareCard"], "elementalIcon");
            init_child(&mut asm, &["twoPanelInterface", "compareCard"], "funstats");
            for s in 1..=7 {
                let sn = format!("stat{s}");
                init_child(&mut asm, &["twoPanelInterface", "compareCard"], &sn);
                init_child(&mut asm, &["twoPanelInterface", "compareCard", &sn], "labelField");
                init_child(&mut asm, &["twoPanelInterface", "compareCard", &sn], "mainField");
                init_child(&mut asm, &["twoPanelInterface", "compareCard", &sn], "auxField");
                init_child(&mut asm, &["twoPanelInterface", "compareCard", &sn], "arrow");
            }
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
                "SetStorageInfoCardTitle",
                &["t"],
                &[("rec_bp_title", "t")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface"],
                "SetStorageInfoCardData",
                &["d"],
                &[("rec_bp_data", "d")],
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
                &["twoPanelInterface", "storagePanel"],
                "SetSortLabel",
                &["lbl"],
                &[("rec_list_title", "lbl")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "mainCard"],
                "SetTitle",
                &["m", "t", "c", "ty", "e", "eq"],
                &[
                    ("rec_card_mfg", "m"),
                    ("rec_card_title", "t"),
                    ("rec_card_color", "c"),
                    ("rec_card_elem", "e"),
                ],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "mainCard"],
                "SetTopStat",
                &["i", "l", "v", "a", "aux", "ic"],
                &[
                    ("rec_stat_idx", "i"),
                    ("rec_stat_lbl", "l"),
                    ("rec_stat_val", "v"),
                    ("rec_stat_arrow", "a"),
                    ("rec_stat_icon", "ic"),
                ],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "mainCard"],
                "SetLevelRequirement",
                &["has", "met", "used", "txt"],
                &[("rec_lvl_has", "has"), ("rec_lvl_txt", "txt")],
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
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "compareCard"],
                "SetTitle",
                &["m", "t", "c", "ty", "e", "eq"],
                &[
                    ("rec_cmp_mfg", "m"),
                    ("rec_cmp_title", "t"),
                    ("rec_cmp_color", "c"),
                    ("rec_cmp_elem", "e"),
                ],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "compareCard"],
                "SetTopStat",
                &["i", "l", "v", "a", "aux", "ic"],
                &[
                    ("rec_cmp_stat_idx", "i"),
                    ("rec_cmp_stat_lbl", "l"),
                    ("rec_cmp_stat_val", "v"),
                    ("rec_cmp_stat_arrow", "a"),
                ],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "compareCard"],
                "SetValue",
                &["v"],
                &[("rec_cmp_value", "v")],
            );
            define_recorder(
                &mut asm,
                &["twoPanelInterface", "compareCard"],
                "SetFunStats",
                &["h"],
                &[("rec_cmp_fun", "h")],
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
            title: "Synth Featured Sniper".to_string(),
            subtitle: "LV 8 SYNTH SNIPER".to_string(),
            rarity_name: "Uncommon".to_string(),
            rarity_color: [0.2, 0.85, 0.25],
            price: 840,
            currency_symbol: "$".to_string(),
            featured: true,
            sold_out: false,
            affordable: true,
        };
        let row2 = VendorRowView {
            title: "Synth Shelf Rifle <A & B>".to_string(),
            subtitle: "LV 8 SYNTH RIFLE".to_string(),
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
            player_money: 2715,
            countdown_text: "19:40".to_string(),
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

    fn make_synthetic_ammo_view(selected_index: usize) -> VendorOverlayView {
        let mk = |title: &str, sub: &str, price: i32, featured: bool| VendorRowView {
            title: title.to_string(),
            subtitle: sub.to_string(),
            rarity_name: if featured { "Epic" } else { "Common" }.to_string(),
            rarity_color: if featured { [0.65, 0.25, 0.95] } else { [1.0, 1.0, 1.0] },
            price,
            currency_symbol: "$".to_string(),
            featured,
            sold_out: false,
            affordable: true,
        };
        let feat = mk("Synth Featured Grenade Mod", "LV 8 GRENADE MOD", 620, true);
        let ar = mk("Assault Rifle Ammo", "Contains 54 Assault Rifle bullets.", 10, false);
        let pistol = mk("Pistol Ammo", "Contains 54 Pistol bullets.", 10, false);
        let gren = mk("Grenades", "Contains 3 Grenades.", 55, false);
        let gmod = mk("Synth Frag Grenade Mod", "LV 7 GRENADE MOD", 240, false);
        VendorOverlayView {
            vendor_name: "Ammo Dump".to_string(),
            shop_kind_label: "AMMO & GRENADES".to_string(),
            tab: VendorTab::Buy,
            selected_index,
            player_money: 2715,
            countdown_text: "19:44".to_string(),
            featured: Some(feat.clone()),
            rows: vec![feat, ar, pistol, gren, gmod],
            toast: None,
            toast_is_error: false,
        }
    }

    #[test]
    fn pure_helpers_theme_headers_sections_scroll_and_tooltip_format() {
        assert_eq!(VendorShopTheme::from_shop_kind_label("WEAPONS").frame_label(), "weapons");
        assert_eq!(VendorShopTheme::from_shop_kind_label("AMMO & GRENADES").frame_label(), "ammo");
        assert_eq!(VendorShopTheme::from_shop_kind_label("HEALTH & SHIELDS").frame_label(), "medicine");
        assert_eq!(VendorShopTheme::from_shop_kind_label("BLACK MARKET (ERIDIUM)").frame_label(), "eridium");

        // Live-confirmed header & list panel labels (`04` & `05`).
        assert_eq!(VendorMovieTab::Buy.header_title(), "PURCHASE");
        assert_eq!(VendorMovieTab::Sell.header_title(), "SELL");
        assert_eq!(VendorMovieTab::BuyBack.header_title(), "BUY BACK");
        assert_eq!(VendorMovieTab::Buy.list_panel_title(), "SHOP");
        assert_eq!(VendorMovieTab::Sell.list_panel_title(), "BACKPACK");
        assert_eq!(VendorMovieTab::BuyBack.header_side(), "left");
        assert_eq!(VendorMovieTab::Buy.header_side(), "middle");
        assert_eq!(VendorMovieTab::Sell.header_side(), "right");

        // Grouped uppercase sections on Ammo Dump (excludes featured IOTD row from list).
        let ammo_view = make_synthetic_ammo_view(1);
        let entries =
            build_vendor_list_entries(&ammo_view.rows, VendorShopTheme::Ammo, VendorMovieTab::Buy);
        assert_eq!(
            entries,
            vec![
                VendorListEntry::Header("AMMO"),
                VendorListEntry::Row { row_index: 1 },
                VendorListEntry::Row { row_index: 2 },
                VendorListEntry::Header("GRENADES"),
                VendorListEntry::Row { row_index: 3 },
                VendorListEntry::Header("GRENADE MODS"),
                VendorListEntry::Row { row_index: 4 },
            ]
        );
        assert_eq!(
            infer_vendor_ammo_kind(&ammo_view.rows[1]),
            Some(VendorAmmoKind::Ar)
        );
        assert_eq!(
            infer_vendor_ammo_kind(&ammo_view.rows[3]),
            Some(VendorAmmoKind::Grenade)
        );
        assert_eq!(infer_vendor_ammo_kind(&ammo_view.rows[4]), None);

        assert_eq!(rgb_f32_to_hex_u32([1.0, 0.5, 0.0]), 0xFF8000);
        assert_eq!(hex_u32_to_css(0xFF8000), "#FF8000");

        assert_eq!(vendor_scroll_top(12, 0, 0, 8), 0);
        assert_eq!(vendor_scroll_top(12, 9, 0, 8), 2);
        assert_eq!(vendor_scroll_top(12, 1, 2, 8), 1);

        // Pixel-height scroll tests: fits == 1 with leading header guarantees selected row is drawn,
        // and multi-section list that fits inside budget_h never scrolls prematurely.
        let single_sec = vec![
            VendorListEntry::Header("AMMO"),
            VendorListEntry::Row { row_index: 0 },
        ];
        assert_eq!(
            vendor_entry_scroll_top_px(&single_sec, Some(0), 1, 24.0, 84.0, 90.0),
            1
        );
        let three_sec = vec![
            VendorListEntry::Header("AMMO"),
            VendorListEntry::Row { row_index: 0 },
            VendorListEntry::Header("GRENADES"),
            VendorListEntry::Row { row_index: 1 },
            VendorListEntry::Header("GRENADE MODS"),
            VendorListEntry::Row { row_index: 2 },
        ];
        // Total height = 3 * (24 + 84) = 324 <= 342 -> never scrolls!
        assert_eq!(
            vendor_entry_scroll_top_px(&three_sec, Some(2), 0, 24.0, 84.0, 342.0),
            0
        );
        // Tighter budget = 220 -> selecting row 2 scrolls just enough so row 2 + its header fit.
        let scrolled = vendor_entry_scroll_top_px(&three_sec, Some(2), 0, 24.0, 84.0, 220.0);
        assert!(scrolled > 0 && scrolled <= 4);

        let tip = format_vendor_tooltip_html(VendorMovieTab::Buy, None);
        assert!(tip.contains("#A4E8F3"));
        assert!(tip.contains("size=\"15\""));
        assert!(tip.contains("[Enter] Purchase"));
        assert!(tip.contains("[Delete] Sell Trash"));
        assert!(tip.contains("[E] Compare"));
        assert!(tip.contains("[Page Up]/[Page Down] Sort"));
        assert!(tip.contains("[F] Inspect"));
        assert!(tip.contains("[Escape] Cancel"));

        // Verbose toasts must NOT be prepended onto the bottom tooltip bar (keeps single-line 1280x720 fit).
        let tip_with_toast = format_vendor_tooltip_html(
            VendorMovieTab::BuyBack,
            Some("SOLD Long Hyperion Shotgun Title With Prefix (+$420)"),
        );
        assert_eq!(tip_with_toast, format_vendor_tooltip_html(VendorMovieTab::BuyBack, None));
        assert!(tip_with_toast.contains("[Enter] Buy Back"));
        assert!(!tip_with_toast.contains("SOLD"));
        assert!(!tip_with_toast.contains('|'));
        assert!(format_vendor_tooltip_html(VendorMovieTab::Sell, Some("SOLD ITEM")).contains("[Enter] Sell"));

        // Short authentic BL2 feedback banner strings + `"sold"` frame detection across tab switches.
        assert_eq!(
            format_vendor_feedback_trigger(
                "SOLD Long Hyperion Shotgun Title (+$420)",
                false,
                VendorMovieTab::BuyBack
            ),
            ("sold", "SOLD")
        );
        assert_eq!(
            format_vendor_feedback_trigger("sold synth weapon", false, VendorMovieTab::Buy),
            ("sold", "SOLD")
        );
        assert_eq!(
            format_vendor_feedback_trigger("EQUIPPED Synth Rifle", false, VendorMovieTab::Buy),
            ("purchased", "PURCHASED")
        );
        assert_eq!(
            format_vendor_feedback_trigger("BOUGHT BACK Synth Rifle", false, VendorMovieTab::BuyBack),
            ("purchased", "PURCHASED")
        );
        assert_eq!(
            format_vendor_feedback_trigger("SOLD OUT", true, VendorMovieTab::Buy),
            ("bad", "SOLD OUT")
        );
        assert_eq!(
            format_vendor_feedback_trigger("BACKPACK FULL", true, VendorMovieTab::Buy),
            ("bad", "BACKPACK FULL")
        );
        assert_eq!(
            format_vendor_feedback_trigger("INSUFFICIENT FUNDS", true, VendorMovieTab::Buy),
            ("bad", "INSUFFICIENT FUNDS")
        );
        assert_eq!(
            format_vendor_feedback_trigger("AMMO FULL", true, VendorMovieTab::Buy),
            ("bad", "AMMO FULL")
        );
        assert_eq!(
            format_vendor_feedback_trigger("HEALTH FULL", true, VendorMovieTab::Buy),
            ("bad", "HEALTH FULL")
        );

        // Dr. Zed grouped sections preserve HEALTH -> SHIELDS -> CLASS MODS -> RELICS order.
        let mk_zed = |title: &str, sub: &str, featured: bool| VendorRowView {
            title: title.to_string(),
            subtitle: sub.to_string(),
            rarity_name: "Common".to_string(),
            rarity_color: [1.0, 1.0, 1.0],
            price: 50,
            currency_symbol: "$".to_string(),
            featured,
            sold_out: false,
            affordable: true,
        };
        let zed_rows = vec![
            mk_zed("Synth IOTD Shield", "LV 8 SHIELD", true),
            mk_zed("Health Now!", "INSTANTLY HEALS 25%", false),
            mk_zed("Synth Adaptive Shield", "LV 8 SHIELD", false),
            mk_zed("Synth Siren Class Mod", "LV 8 CLASS MOD", false),
            mk_zed("Synth Vitality Relic", "LV 8 RELIC", false),
        ];
        assert_eq!(
            build_vendor_list_entries(&zed_rows, VendorShopTheme::Health, VendorMovieTab::Buy),
            vec![
                VendorListEntry::Header("HEALTH"),
                VendorListEntry::Row { row_index: 1 },
                VendorListEntry::Header("SHIELDS"),
                VendorListEntry::Row { row_index: 2 },
                VendorListEntry::Header("CLASS MODS"),
                VendorListEntry::Row { row_index: 3 },
                VendorListEntry::Header("RELICS"),
                VendorListEntry::Row { row_index: 4 },
            ]
        );

        let mut row = make_synthetic_view(VendorTab::Buy, 0).rows.remove(0);
        row.subtitle.clear();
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
        assert!(
            (f64::from(driver.menu_tilt().y_rotation_deg) - DEFAULT_VENDOR_Y_ROTATION_DEG).abs()
                < 0.01
        );

        let view = make_synthetic_view(VendorTab::Buy, 0);
        let weapon_detail = VendorCardDetail {
            manufacturer: "dahl".to_string(),
            type_icon: Some("Sniper".to_string()),
            element: Some("fire".to_string()),
            level_requirement: Some(8),
            stats: vec![
                VendorCardStat::new("Damage", "88", "weaponDamage")
                    .with_compare(VendorCompareArrow::Worse),
                VendorCardStat::new("Accuracy", "95.8", "weaponAccuracy")
                    .with_compare(VendorCompareArrow::Better),
                VendorCardStat::new("Fire Rate", "5.2", "weaponFireRate"),
                VendorCardStat::new("Reload Speed", "4.2", "weaponsReloadSpeed"),
                VendorCardStat::new("Magazine Size", "6", "weaponClipSize"),
                VendorCardStat::new("Burn Damage / sec.", "21.3", "elementFire"),
                VendorCardStat::new("Ignite Chance", "30.0%", "elementFire"),
            ],
            consumable_subtitle: None,
            fun_stats: vec![
                VendorFunStatLine::bullet("4.5x Weapon Zoom"),
                VendorFunStatLine::colored_bullet("Highly effective vs Flesh.", 0xFF9933),
            ],
            fun_stats_markup: None,
            thumbnail_url: None,
            has_external_thumbnail: false,
        };
        let details = VendorMovieDetails::default()
            .with_player_level(8)
            .with_eridium(12)
            .with_backpack(13, 12)
            .with_featured_detail(weapon_detail);
        assert!(
            driver
                .sync_view_with_details(&mut player, &view, &details)
                .expect("first sync must push")
        );

        assert_eq!(
            player.get_variable(handle, "rec_hdr_frame").unwrap(),
            AsValue::String("weapons".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_hdr_title").unwrap(),
            AsValue::String("PURCHASE".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_list_title").unwrap(),
            AsValue::String("SHOP".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_tab_side").unwrap(),
            AsValue::String("middle".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_bp_title").unwrap(),
            AsValue::String("BACKPACK".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_bp_data").unwrap(),
            AsValue::String("13/12".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_credits").unwrap(),
            AsValue::Number(2715.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_eridium").unwrap(),
            AsValue::Number(12.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_iotd_hdr").unwrap(),
            AsValue::String("ITEM OF THE DAY".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_iotd_sub").unwrap(),
            AsValue::String("Time is running out!".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_iotd_timer").unwrap(),
            AsValue::String("19:40".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_iotd_sel").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_mfg").unwrap(),
            AsValue::String("dahl".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_elem").unwrap(),
            AsValue::String("fire".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_title").unwrap(),
            AsValue::String("Synth Featured Sniper".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_lvl_has").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_lvl_txt").unwrap(),
            AsValue::String("LEVEL REQUIREMENT: 8".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_value").unwrap(),
            AsValue::Number(840.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_stat_lbl").unwrap(),
            AsValue::String("Ignite Chance".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_stat_icon").unwrap(),
            AsValue::String("elementFire".to_string())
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
                assert!(s.contains("[Enter] Purchase"), "got {s}");
                assert!(s.contains("[Delete] Sell Trash"), "got {s}");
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

        // Ammo Dump machine: shows native bottom-left `AMMO` panel with AR highlighted + clean
        // consumable `Ammunition` card.
        let ammo_view = make_synthetic_ammo_view(1);
        let ammo_details = VendorMovieDetails::default()
            .with_backpack(13, 12)
            .with_ammo_panel(VendorAmmoPanelSnapshot {
                pistol: VendorAmmoPoolEntry { current: 178, max: 200 },
                ar: VendorAmmoPoolEntry { current: 280, max: 280 },
                shotgun: VendorAmmoPoolEntry { current: 80, max: 80 },
                smg: VendorAmmoPoolEntry { current: 360, max: 360 },
                sniper: VendorAmmoPoolEntry { current: 48, max: 48 },
                launcher: VendorAmmoPoolEntry { current: 0, max: 12 },
                grenade: VendorAmmoPoolEntry { current: 3, max: 3 },
                highlighted: None,
            });
        assert!(
            driver
                .sync_view_with_details(&mut player, &ammo_view, &ammo_details)
                .unwrap()
        );
        assert_eq!(
            player.get_variable(handle, "vendingMachine.ammo._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "vendingMachine.ammo.ammo_ar.text")
                .unwrap(),
            AsValue::String("280".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_ammo_hl").unwrap(),
            AsValue::String("ar".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_stat_lbl").unwrap(),
            AsValue::String("Ammunition".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_value").unwrap(),
            AsValue::Number(10.0)
        );

        // Dr. Zed health machine: shows health & shield bars, hides ammo panel.
        let mut zed_view = make_synthetic_view(VendorTab::Buy, 0);
        zed_view.shop_kind_label = "HEALTH & SHIELDS".to_string();
        let zed_details = VendorMovieDetails::default().with_health_shield(
            VendorHealthShieldSnapshot {
                health_current: 145.0,
                health_max: 210.0,
                shield_current: 80.0,
                shield_max: 120.0,
            },
        );
        assert!(
            driver
                .sync_view_with_details(&mut player, &zed_view, &zed_details)
                .unwrap()
        );
        assert_eq!(
            player.get_variable(handle, "vendingMachine.ammo._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "vendingMachine.healthBar._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_hp_cur").unwrap(),
            AsValue::Number(145.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_sh_max").unwrap(),
            AsValue::Number(120.0)
        );

        // Switch to Sell tab + select row 1 + trigger toast feedback.
        let mut sell_view = make_synthetic_view(VendorTab::Sell, 1);
        sell_view.toast = Some("SOLD SYNTH ITEM".to_string());
        assert!(driver.sync_view(&mut player, &sell_view).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_tab_side").unwrap(),
            AsValue::String("right".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_hdr_title").unwrap(),
            AsValue::String("SELL".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_list_title").unwrap(),
            AsValue::String("BACKPACK".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_card_title").unwrap(),
            AsValue::String("Synth Shelf Rifle &lt;A &amp; B&gt;".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_fb_frame").unwrap(),
            AsValue::String("sold".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_fb_label").unwrap(),
            AsValue::String("SOLD".to_string())
        );

        // Switching immediately to BuyBack with a fresh `"SOLD ..."` toast must STILL trigger `"sold"` / `"SOLD"`
        // and keep the bottom tooltip bar clean without prepending the toast string.
        driver.set_active_tab_override(Some(VendorMovieTab::BuyBack));
        sell_view.toast = Some("SOLD Long Synth Hyperion Repeater (+$528)".to_string());
        assert!(driver.sync_view(&mut player, &sell_view).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_fb_frame").unwrap(),
            AsValue::String("sold".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_fb_label").unwrap(),
            AsValue::String("SOLD".to_string())
        );
        match player.get_variable(handle, "rec_tooltip").unwrap() {
            AsValue::String(s) => {
                assert!(s.contains("[Enter] Buy Back"), "got {s}");
                assert!(!s.contains("Hyperion"), "tooltip must not prepend toast, got {s}");
            }
            other => panic!("expected tooltip string, got {other:?}"),
        }
        driver.set_active_tab_override(None);

        // Same toast text with flipped `toast_is_error = true` must re-trigger `"bad"` feedback.
        sell_view.toast = Some("SOLD OUT".to_string());
        sell_view.toast_is_error = true;
        assert!(driver.sync_view(&mut player, &sell_view).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_fb_frame").unwrap(),
            AsValue::String("bad".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_fb_label").unwrap(),
            AsValue::String("SOLD OUT".to_string())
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
            driver.hit_test_click(cx(FALLBACK_TAB_BUYBACK_RECT), cy(FALLBACK_TAB_BUYBACK_RECT)),
            Some(VendorClickAction::SelectTab(VendorMovieTab::BuyBack))
        );
        assert_eq!(
            driver.hit_test_click(cx(FALLBACK_TAB_BUY_RECT), cy(FALLBACK_TAB_BUY_RECT)),
            Some(VendorClickAction::SelectTab(VendorMovieTab::Buy))
        );
        assert_eq!(
            driver.hit_test_click(cx(FALLBACK_TAB_SELL_RECT), cy(FALLBACK_TAB_SELL_RECT)),
            Some(VendorClickAction::SelectTab(VendorMovieTab::Sell))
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
        assert!(driver.visual_layout().iotd_cell.is_some());
        assert_eq!(driver.visual_layout().stock_cells.len(), 2);

        // Exclusive highlight check: when IOTD (row 0, featured=true) is selected, ONLY IOTD is highlighted.
        assert!(driver.visual_layout().iotd_cell.unwrap().selected);
        assert!(driver.visual_layout().stock_cells.iter().all(|c| !c.selected));
        assert_eq!(
            player.get_variable(handle, "rec_iotd_sel").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row0.selected")
                .unwrap(),
            AsValue::Bool(false)
        );

        // When non-featured SHOP row 1 is selected, ONLY SHOP row 1 is highlighted and IOTD is unselected!
        let shelf_view = make_synthetic_view(VendorTab::Buy, 1);
        assert!(driver.sync_view(&mut player, &shelf_view).unwrap());
        assert!(!driver.visual_layout().iotd_cell.unwrap().selected);
        assert_eq!(
            driver
                .visual_layout()
                .stock_cells
                .iter()
                .filter(|c| c.selected)
                .map(|c| c.row_index)
                .collect::<Vec<_>>(),
            vec![Some(1)]
        );
        assert_eq!(
            player.get_variable(handle, "rec_iotd_sel").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row1.selected")
                .unwrap(),
            AsValue::Bool(true)
        );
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

        // 1. Sync Ammo Dump machine with grouped AMMO / GRENADES / GRENADE MODS headers + ammo panel.
        let ammo_view = make_synthetic_ammo_view(1);
        let ammo_details = VendorMovieDetails::default()
            .with_backpack(13, 12)
            .with_ammo_panel(VendorAmmoPanelSnapshot {
                pistol: VendorAmmoPoolEntry { current: 178, max: 200 },
                ar: VendorAmmoPoolEntry { current: 280, max: 280 },
                shotgun: VendorAmmoPoolEntry { current: 80, max: 80 },
                smg: VendorAmmoPoolEntry { current: 360, max: 360 },
                sniper: VendorAmmoPoolEntry { current: 48, max: 48 },
                launcher: VendorAmmoPoolEntry { current: 0, max: 12 },
                grenade: VendorAmmoPoolEntry { current: 3, max: 3 },
                highlighted: None,
            });
        assert!(
            driver
                .sync_view_with_details(&mut player, &ammo_view, &ammo_details)
                .unwrap()
        );
        assert!(
            !driver.drawn_row_clips.is_empty(),
            "expected dynamic inventory - cell stock rows attached in owTPI.main.storagePanel.owRows"
        );
        assert!(
            !driver.drawn_header_clips.is_empty(),
            "expected white uppercase section headers attached in owTPI.main.storagePanel.owRows"
        );
        assert_eq!(
            player.get_variable(handle, "vendingMachine.ammo._visible").unwrap(),
            AsValue::Bool(true)
        );
        match player
            .get_variable(handle, "vendingMachine.iotd.bkgd.timeIsRunningOut.text")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("Time is running out!"), "got {s}")
            }
            other => panic!("expected IOTD timeIsRunningOut text, got {other:?}"),
        }
        match player
            .get_variable(handle, "owTPI.main.header.tabName.text")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.trim().eq_ignore_ascii_case("PURCHASE"), "got {s:?}"),
            other => panic!("expected header tabName, got {other:?}"),
        }
        match player
            .get_variable(handle, "owTPI.main.storagePanel.label.text")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.trim().eq_ignore_ascii_case("SHOP"), "got {s:?}"),
            other => panic!("expected storagePanel label SHOP, got {other:?}"),
        }

        // Verify settled bounds, card-vs-panel separation, and zero funstats/typeIcon overlap.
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
        assert!(
            driver.visual_layout().iotd_cell.is_some()
                && !driver.visual_layout().stock_cells.is_empty(),
            "visual_layout must export IOTD and visible stock cell rects for 3D thumbnails"
        );

        // 2. Sync Marcus Weapons machine with full 7-stat + elemental + perk weapon card.
        let wpn_view = make_synthetic_view(VendorTab::Buy, 0);
        let wpn_details = VendorMovieDetails::default()
            .with_player_level(8)
            .with_backpack(13, 12)
            .with_featured_detail(VendorCardDetail {
                manufacturer: "dahl".to_string(),
                type_icon: Some("Sniper".to_string()),
                element: Some("fire".to_string()),
                level_requirement: Some(8),
                stats: vec![
                    VendorCardStat::new("Damage", "88", "weaponDamage")
                        .with_compare(VendorCompareArrow::Worse),
                    VendorCardStat::new("Accuracy", "95.8", "weaponAccuracy")
                        .with_compare(VendorCompareArrow::Better),
                    VendorCardStat::new("Fire Rate", "5.2", "weaponFireRate"),
                    VendorCardStat::new("Reload Speed", "4.2", "weaponsReloadSpeed"),
                    VendorCardStat::new("Magazine Size", "6", "weaponClipSize"),
                    VendorCardStat::new("Burn Damage / sec.", "21.3", "elementFire"),
                    VendorCardStat::new("Ignite Chance", "30.0%", "elementFire"),
                ],
                consumable_subtitle: None,
                fun_stats: vec![
                    VendorFunStatLine::bullet("4.5x Weapon Zoom"),
                    VendorFunStatLine::bullet("Burst fire while zoomed."),
                    VendorFunStatLine::bullet("+120% Critical Hit Damage"),
                    VendorFunStatLine::colored_bullet("Highly effective vs Flesh.", 0xFF9933),
                ],
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: false,
            });
        assert!(
            driver
                .sync_view_with_details(&mut player, &wpn_view, &wpn_details)
                .unwrap()
        );
        let _ = player.advance(handle, 1.0 / 24.0).unwrap();
        let fun_y = match player
            .get_variable(handle, "owTPI.main.mainCard.funstats._y")
            .unwrap()
        {
            AsValue::Number(v) => v,
            other => panic!("expected funstats._y number, got {other:?}"),
        };
        let fun_h = match player
            .get_variable(handle, "owTPI.main.mainCard.funstats.textHeight")
            .unwrap()
        {
            AsValue::Number(v) => v,
            other => panic!("expected funstats.textHeight number, got {other:?}"),
        };
        let icon_y = match player
            .get_variable(handle, "owTPI.main.mainCard.typeIcon._y")
            .unwrap()
        {
            AsValue::Number(v) => v,
            other => panic!("expected typeIcon._y number, got {other:?}"),
        };
        assert!(
            icon_y >= fun_y + fun_h,
            "typeIcon must sit cleanly below funstats with zero text overlap: fun_y={fun_y} fun_h={fun_h} icon_y={icon_y}"
        );
    }

    #[test]
    fn black_market_eridium_currency_sdu_catalog_and_driver_sync() {
        assert_eq!(
            VendorShopTheme::from_shop_kind_label("Crazy Earl Black Market").currency_kind(),
            VendorCurrencyKind::Eridium
        );
        assert_eq!(
            VendorShopTheme::from_shop_kind_label("SDU Upgrades").frame_label(),
            "eridium"
        );
        assert_eq!(VendorCurrencyKind::Cash.format_amount(250), "$250");
        assert_eq!(VendorCurrencyKind::Eridium.format_amount(8), "ER 8");
        assert_eq!(VendorCurrencyKind::Eridium.format_amount(-5), "ER 0");
        assert!(VendorCurrencyKind::Eridium.can_afford(8, 0, 8));
        assert!(!VendorCurrencyKind::Eridium.can_afford(8, 9999, 7));

        // All 9 SDU categories exist with deterministic scaling and maxed-out gating.
        let mut catalog = BlackMarketCatalog::default_sanctuary();
        assert_eq!(catalog.rows.len(), 9);
        assert_eq!(BlackMarketSduKind::ALL.len(), 9);

        let mut eridium = 100u32;
        for expected_tier in 1..=DEFAULT_BLACK_MARKET_MAX_TIER {
            let cost_before = catalog.row(BlackMarketSduKind::Backpack).unwrap().next_cost_eridium;
            let updated = catalog
                .try_purchase(BlackMarketSduKind::Backpack, &mut eridium)
                .expect("purchase within budget");
            assert_eq!(updated.current_tier, expected_tier);
            assert_eq!(
                updated.current_capacity,
                BlackMarketSduKind::Backpack.base_capacity()
                    + u32::from(expected_tier) * BlackMarketSduKind::Backpack.capacity_step()
            );
            if expected_tier < DEFAULT_BLACK_MARKET_MAX_TIER {
                assert!(updated.next_cost_eridium > cost_before);
            }
        }
        // Maxed-out SDU rejects further purchase and renders SOLD OUT / MAXED.
        assert_eq!(
            catalog.try_purchase(BlackMarketSduKind::Backpack, &mut eridium),
            Err(BlackMarketPurchaseError::AlreadyMaxed)
        );
        let maxed_row = catalog
            .row(BlackMarketSduKind::Backpack)
            .unwrap()
            .to_vendor_row(eridium);
        assert!(maxed_row.sold_out);
        assert!(!maxed_row.affordable);
        assert_eq!(
            format_vendor_price_for_theme(&maxed_row, VendorShopTheme::BlackMarket),
            "SOLD OUT"
        );

        // Insufficient Eridium gating leaves balance untouched.
        let mut low_eridium = 2u32;
        assert_eq!(
            catalog.try_purchase(BlackMarketSduKind::Pistol, &mut low_eridium),
            Err(BlackMarketPurchaseError::InsufficientEridium {
                required: 4,
                available: 2,
            })
        );
        assert_eq!(low_eridium, 2);

        // Headless Ruffle driver syncs Black Market cleanly with Eridium panel visible & cash hidden.
        let swf = build_synthetic_vendor_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_VendingMachine/BlackMarket.swf", swf))
            .expect("load synthetic vendor swf");
        let mut driver = Bl2VendorMovieDriver::new(handle);
        assert!(
            driver
                .sync_black_market(&mut player, &catalog, 12, 2, None)
                .expect("sync black market")
        );
        assert_eq!(
            player.get_variable(handle, "vendingMachine.eridium._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "vendingMachine.credits._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "vendingMachine.iotd._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_eridium").unwrap(),
            AsValue::Number(12.0)
        );
        assert_eq!(
            player.get_variable(handle, "vendingMachine.eridium.eridiumText").unwrap(),
            AsValue::String("ER 12".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "twoPanelInterface.mainCard.eridiumCounter._visible").unwrap(),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn buy_back_ledger_iotd_countdown_safety_and_liars_berg_vs_sanctuary_scaling() {
        // Buy Back preserves exact full refund pricing and FIFO cap.
        let mut ledger = VendorBuyBackLedger::new();
        let sold_item = VendorRowView {
            title: "Synth Carbine".to_string(),
            subtitle: "LV 3 Rifle".to_string(),
            rarity_name: "Uncommon".to_string(),
            rarity_color: [0.15, 0.85, 0.3],
            price: 185,
            currency_symbol: "$".to_string(),
            featured: true,
            sold_out: true,
            affordable: false,
        };
        ledger.record_sale(sold_item, None);
        assert_eq!(ledger.len(), 1);
        let (rows_broke, _) = ledger.buy_back_rows(100);
        assert_eq!(rows_broke[0].price, 185);
        assert!(!rows_broke[0].sold_out);
        assert!(!rows_broke[0].featured);
        assert!(!rows_broke[0].affordable);

        let (rows_ok, _) = ledger.buy_back_rows(200);
        assert!(rows_ok[0].affordable);
        let mut money = 200u32;
        let bought = ledger.try_buy_back(0, &mut money).expect("buy back at exact refund");
        assert_eq!(bought.refund_price, 185);
        assert_eq!(money, 15);
        assert!(ledger.is_empty());

        // NaN / Inf / negative / overflow countdown timers clamp safely to finite MM:SS.
        assert_eq!(format_iotd_countdown_mm_ss(f32::NAN), "00:00");
        assert_eq!(format_iotd_countdown_mm_ss(f32::INFINITY), "00:00");
        assert_eq!(format_iotd_countdown_mm_ss(f32::NEG_INFINITY), "00:00");
        assert_eq!(format_iotd_countdown_mm_ss(-42.0), "00:00");
        assert_eq!(format_iotd_countdown_mm_ss(125.0), "02:05");
        assert_eq!(format_iotd_countdown_mm_ss(99_999.0), "99:59");
        assert_eq!(sanitize_iotd_countdown_text("19:40"), "19:40");
        assert_eq!(sanitize_iotd_countdown_text("NaN"), "00:00");
        assert_eq!(sanitize_iotd_countdown_text("-10"), "00:00");
        assert_eq!(sanitize_iotd_countdown_text("999:99"), "99:59");

        let urgent = iotd_frame_style(20.0, true);
        assert_eq!(urgent.background_style, "highlight");
        assert_eq!(urgent.urgency_color_hex, "#FF5555");
        let warn = iotd_frame_style(90.0, false);
        assert_eq!(warn.urgency_color_hex, "#FFD100");
        let calm = iotd_frame_style(600.0, false);
        assert_eq!(calm.urgency_color_hex, "#A4E8F3");

        // Liar's Berg (lv 2-3) vs Sanctuary (lv 7-9+) stock & card layout scaling.
        assert_eq!(VendorStockTier::for_level(2), VendorStockTier::LiarsBerg);
        assert_eq!(VendorStockTier::for_level(3), VendorStockTier::LiarsBerg);
        assert_eq!(VendorStockTier::for_level(8), VendorStockTier::SanctuaryMid);
        let lv2_price = VendorStockTier::scale_stock_price(100, 2);
        let lv8_price = VendorStockTier::scale_stock_price(100, 8);
        assert!(lv8_price > lv2_price && lv2_price > 100);

        let liars_row = VendorRowView {
            title: "Basic Pistol".to_string(),
            subtitle: "LV 2 Pistol".to_string(),
            rarity_name: "Common".to_string(),
            rarity_color: [1.0, 1.0, 1.0],
            price: lv2_price,
            currency_symbol: "$".to_string(),
            featured: false,
            sold_out: false,
            affordable: true,
        };
        let sanctuary_row = VendorRowView {
            title: "Precision Elemental Sniper Rifle".to_string(),
            subtitle: "LV 9 Sniper".to_string(),
            rarity_name: "Rare".to_string(),
            rarity_color: [0.2, 0.5, 1.0],
            price: lv8_price,
            currency_symbol: "$".to_string(),
            featured: true,
            sold_out: false,
            affordable: true,
        };
        let sanctuary_detail = VendorCardDetail {
            level_requirement: Some(9),
            stats: (0..7)
                .map(|i| VendorCardStat::new(format!("Stat {i}"), "42", "none"))
                .collect(),
            fun_stats: vec![
                VendorFunStatLine::bullet("High zoom optics with steady recoil."),
                VendorFunStatLine::bullet("Elemental bonus against armored targets."),
            ],
            ..VendorCardDetail::default()
        };
        let m_liars = compute_vendor_card_layout(&liars_row, None, 3);
        let m_sanc = compute_vendor_card_layout(&sanctuary_row, Some(&sanctuary_detail), 8);
        assert_eq!(m_liars.stock_tier, VendorStockTier::LiarsBerg);
        assert!(m_liars.level_requirement_met);
        assert_eq!(m_sanc.stock_tier, VendorStockTier::SanctuaryMid);
        assert!(!m_sanc.level_requirement_met);
        assert_eq!(m_sanc.title_lines, 2);
        assert_eq!(m_sanc.visible_stat_rows, 7);
        assert!(m_sanc.extra_card_height_px > m_liars.extra_card_height_px);
    }

    #[test]
    fn vendor_movie_compare_sort_inspect_and_escape_driver_sync() {
        // 1. Tooltip bar prompts for default, sorted, compare, and 3D inspect modes.
        let tip_default = format_vendor_tooltip_html_for_state(VendorMovieTab::Buy, None, false, false);
        assert!(tip_default.contains("[Enter] Purchase"));
        assert!(tip_default.contains("[Delete] Sell Trash"));
        assert!(tip_default.contains("[E] Compare"));
        assert!(tip_default.contains("[Page Up]/[Page Down] Sort"));
        assert!(tip_default.contains("[F] Inspect"));
        assert!(tip_default.contains("[Escape] Cancel"));

        let tip_sorted = format_vendor_tooltip_html_for_state(
            VendorMovieTab::Sell,
            Some(VendorSortMode::Rarity),
            false,
            false,
        );
        assert!(tip_sorted.contains("[Enter] Sell"));
        assert!(tip_sorted.contains("[Page Up]/[Page Down] Sort: RARITY"));

        let tip_compare = format_vendor_tooltip_html_for_state(
            VendorMovieTab::Buy,
            Some(VendorSortMode::Value),
            true,
            false,
        );
        assert!(tip_compare.contains("[Enter] Purchase"));
        assert!(tip_compare.contains("[E] End Compare"));
        assert!(tip_compare.contains("[Left]/[Right] Cycle Slot"));
        assert!(tip_compare.contains("[Escape] Back"));

        let tip_inspect = format_vendor_tooltip_html_for_state(
            VendorMovieTab::Buy,
            None,
            false,
            true,
        );
        assert!(tip_inspect.contains("[Drag/Arrows] Rotate"));
        assert!(tip_inspect.contains("[Wheel/+/-] Zoom"));
        assert!(tip_inspect.contains("[F] Exit Inspect"));
        assert!(tip_inspect.contains("[Escape] Back"));

        // Sell Trash & Compare feedback triggers.
        assert_eq!(
            format_vendor_feedback_trigger("SOLD 3 TRASH ITEMS (+$240)", false, VendorMovieTab::Buy),
            ("sold", "SOLD")
        );
        assert_eq!(
            format_vendor_feedback_trigger("NO TRASH TO SELL", true, VendorMovieTab::Buy),
            ("bad", "NO TRASH")
        );
        assert_eq!(
            format_sell_trash_toast(0, 0),
            "No Trash Items to Sell"
        );
        assert_eq!(
            format_sell_trash_toast(1, 75),
            "Sold 1 Trash Item for $75"
        );
        assert_eq!(
            format_sell_trash_toast(3, 240),
            "Sold 3 Trash Items for $240"
        );
        assert_eq!(
            format_vendor_feedback_trigger(
                &format_sell_trash_toast(0, 0),
                true,
                VendorMovieTab::Buy
            ),
            ("bad", "NO TRASH")
        );
        assert_eq!(
            format_vendor_feedback_trigger(
                &format_sell_trash_toast(3, 240),
                false,
                VendorMovieTab::Buy
            ),
            ("sold", "SOLD")
        );
        assert_eq!(
            format_vendor_feedback_trigger("NOTHING TO COMPARE", true, VendorMovieTab::Buy),
            ("bad", "CANNOT COMPARE")
        );

        // Non-Type sort modes preserve exact sorted row sequence without re-bucketing by category.
        let ammo_view = make_synthetic_ammo_view(1);
        let sorted_entries = build_vendor_list_entries_for_sort(
            &ammo_view.rows,
            VendorShopTheme::Ammo,
            VendorMovieTab::Buy,
            Some(VendorSortMode::Value),
        );
        assert_eq!(
            sorted_entries,
            vec![
                VendorListEntry::Header("BY VALUE"),
                VendorListEntry::Row { row_index: 1 },
                VendorListEntry::Row { row_index: 2 },
                VendorListEntry::Row { row_index: 3 },
                VendorListEntry::Row { row_index: 4 },
            ]
        );

        // 2. Headless Ruffle synthetic SWF: Compare Mode renders compareCard, Sort updates
        //    SetSortLabel, and Inspect hides storagePanel/iotd + clamps orbit/zoom + Esc hierarchy.
        let swf = build_synthetic_vendor_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_VendingMachine/VendorCompareSortInspect.swf",
                swf,
            ))
            .expect("load synthetic vendor SWF");
        let mut driver = Bl2VendorMovieDriver::new(handle);
        let view = make_synthetic_view(VendorTab::Buy, 1);

        // Baseline sync: compareCard hidden, storagePanel visible, sort label plain "SHOP".
        assert!(driver.sync_view(&mut player, &view).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.compareCard._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_list_title").unwrap(),
            AsValue::String("SHOP".to_string())
        );

        // Cycle sort forward (PgDn -> Rarity -> Value) and back (PgUp -> Rarity): header reflects active sort.
        assert_eq!(driver.cycle_sort_next(), VendorSortMode::Rarity);
        assert!(driver.sync_view(&mut player, &view).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_list_title").unwrap(),
            AsValue::String("SHOP - RARITY".to_string())
        );
        assert_eq!(driver.cycle_sort_next(), VendorSortMode::Value);
        assert!(driver.sync_view(&mut player, &view).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_list_title").unwrap(),
            AsValue::String("SHOP - VALUE".to_string())
        );
        assert_eq!(driver.cycle_sort_prev(), VendorSortMode::Rarity);

        // Activate Compare Mode with concrete equipped weapon stat deltas (Damage Better, Reload Speed Better!).
        let equipped_slot = crate::loadout::LoadoutSlot::new(
            "Equipped Starter Pistol",
            "Dahl",
            crate::loadout::WeaponFamily::Pistol,
            "Common",
            8,
            crate::weapon::WeaponStats::new(40.0, 0.25, Some(1.0), Some(5000.0)),
            crate::loadout::GestaltParts::default(),
        );
        let mut cand_stats = crate::weapon::WeaponStats::new(85.0, 0.20, Some(1.0), Some(5000.0));
        cand_stats.reload_time = Some(1.5);
        cand_stats.clip_size = Some(16);
        let mut cand_slot = crate::loadout::LoadoutSlot::new(
            "Shop Carbine",
            "Hyperion",
            crate::loadout::WeaponFamily::AssaultRifle,
            "Rare",
            8,
            cand_stats,
            crate::loadout::GestaltParts::default(),
        );
        cand_slot.monetary_value = 240;

        let deltas = crate::vendors::compare_weapon_slots(&cand_slot, &equipped_slot);
        let snap = VendorCompareSnapshot {
            candidate_title: cand_slot.formatted_title(),
            candidate_subtitle: "LV 8 Hyperion Assault Rifle".to_string(),
            candidate_rarity_name: "Rare".to_string(),
            candidate_rarity_color: [0.15, 0.55, 1.0],
            candidate_level: 8,
            candidate_value: 240,
            equipped_slot_index: 0,
            equipped_slot_label: "EQUIPPED SLOT 1/2".to_string(),
            equipped_title: equipped_slot.formatted_title(),
            equipped_subtitle: "LV 8 Dahl Pistol".to_string(),
            equipped_rarity_name: "Common".to_string(),
            equipped_rarity_color: [1.0, 1.0, 1.0],
            equipped_level: 8,
            equipped_value: 45,
            equipped_manufacturer: "dahl".to_string(),
            equipped_type_icon: Some("Pistol".to_string()),
            equipped_element: None,
            equipped_stats: vec![
                VendorCompareCardStatRow {
                    label: "Damage".to_string(),
                    display: "40".to_string(),
                    icon: "weaponDamage".to_string(),
                    pellets: None,
                },
                VendorCompareCardStatRow {
                    label: "Reload Speed".to_string(),
                    display: "2.2".to_string(),
                    icon: "weaponsReloadSpeed".to_string(),
                    pellets: None,
                },
            ],
            equipped_fun_stats_markup: None,
            equipped_flavor: None,
            stat_deltas: deltas,
            cyclable_slot_count: 2,
        };
        let cmp_details = VendorMovieDetails::default()
            .with_sort_mode(VendorSortMode::Rarity)
            .with_compare_snapshot(&snap);
        assert!(driver.toggle_compare());
        assert!(driver.sync_view_with_details(&mut player, &view, &cmp_details).unwrap());
        assert!(driver.visual_layout().is_compare_or_inspect);
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.compareCard._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_cmp_title").unwrap(),
            AsValue::String("Dahl Equipped Starter Pistol".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_cmp_value").unwrap(),
            AsValue::Number(45.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_cmp_stat_lbl").unwrap(),
            AsValue::String("Reload Speed".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_cmp_stat_arrow").unwrap(),
            AsValue::String("down".to_string()),
            "equipped Reload Speed (2.2s) is slower than candidate (1.5s) -> down arrow on compareCard"
        );
        match player.get_variable(handle, "rec_tooltip").unwrap() {
            AsValue::String(s) => assert!(s.contains("[E] End Compare"), "got {s}"),
            other => panic!("expected compare tooltip, got {other:?}"),
        }

        // Toggle 3D Inspect Mode ON -> automatically exits Compare, hides storagePanel/iotd/compareCard,
        // exposes active VendorInspectTarget, and clamps yaw/pitch/zoom cleanly!
        let inspect_target = VendorInspectTarget::Weapon {
            title: cand_slot.formatted_title(),
            rarity_name: "Rare".to_string(),
            rarity_color: [0.15, 0.55, 1.0],
            slot: Box::new(cand_slot),
        };
        assert!(driver.toggle_inspect_with_item(Some(inspect_target.clone())));
        assert!(driver.is_inspect_active());
        assert!(!driver.is_compare_active());
        assert_eq!(driver.inspected_item(), Some(&inspect_target));
        assert!(driver.rotate_inspect(390.0, 95.0));
        assert!((driver.inspect_yaw_deg() - 30.0).abs() < 1e-4);
        assert!((driver.inspect_pitch_deg() - VENDOR_INSPECT_PITCH_MAX_DEG).abs() < 1e-4);
        assert!(driver.zoom_inspect(3.0));
        assert!((driver.inspect_zoom() - VENDOR_INSPECT_ZOOM_MAX).abs() < 1e-4);
        assert!(driver.zoom_inspect(-5.0));
        assert!((driver.inspect_zoom() - VENDOR_INSPECT_ZOOM_MIN).abs() < 1e-4);

        let no_cmp_details = VendorMovieDetails::default().with_sort_mode(VendorSortMode::Rarity);
        assert!(driver.sync_view_with_details(&mut player, &view, &no_cmp_details).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "vendingMachine.iotd._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.compareCard._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        match player.get_variable(handle, "rec_tooltip").unwrap() {
            AsValue::String(s) => assert!(s.contains("[F] Exit Inspect"), "got {s}"),
            other => panic!("expected inspect tooltip, got {other:?}"),
        }

        // Pressing Esc exits Inspect FIRST (does not close vendor) and restores storagePanel visibility!
        assert_eq!(driver.handle_escape(), VendorMovieEscapeOutcome::ExitedInspect);
        assert!(!driver.is_inspect_active());
        assert!(driver.inspected_item().is_none());
        assert!(driver.sync_view(&mut player, &view).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(driver.handle_escape(), VendorMovieEscapeOutcome::CloseVendor);
    }

    #[test]
    fn p5_06_banner_titles_pricing_ratios_currency_formatting_and_eridium_cap() {
        // 1. Canonical BL2 vendor banner titles & theme matching across all 4 Sanctuary machines.
        assert_eq!(VendorShopTheme::Weapons.banner_title(), "MARCUS MUNITIONS");
        assert_eq!(VendorShopTheme::Ammo.banner_title(), "AMMO DUMP");
        assert_eq!(VendorShopTheme::Health.banner_title(), "ZED'S MEDS");
        assert_eq!(VendorShopTheme::BlackMarket.banner_title(), "BLACK MARKET");
        assert_eq!(
            VendorShopTheme::from_shop_kind_label("Dr. Zed's Meds"),
            VendorShopTheme::Health
        );
        assert_eq!(
            VendorShopTheme::from_shop_kind_label("Marcus Munitions"),
            VendorShopTheme::Weapons
        );

        let mut generic_zed = make_synthetic_view(VendorTab::Buy, 0);
        generic_zed.vendor_name = "Dr. Zed's Meds".to_string();
        generic_zed.shop_kind_label = "SHOP".to_string();
        assert_eq!(
            VendorShopTheme::from_vendor_view(&generic_zed),
            VendorShopTheme::Health
        );

        let mut generic_earl = make_synthetic_view(VendorTab::Buy, 0);
        generic_earl.vendor_name = "Crazy Earl".to_string();
        generic_earl.shop_kind_label = "SHOP".to_string();
        assert_eq!(
            VendorShopTheme::from_vendor_view(&generic_earl),
            VendorShopTheme::BlackMarket
        );

        // 2. Live-confirmed BL2 1.12 level scaler & Sanctuary markup (`level * 0.14 + 4.1`).
        assert!((VendorStockTier::level_price_scale(1) - 1.0).abs() < 1e-6);
        assert!((VendorStockTier::level_price_scale(2) - 1.12).abs() < 1e-5);
        assert!(
            (VendorStockTier::level_price_scale(8) - ow_core::num::pow_f32(1.12_f32, 7.0)).abs()
                < 1e-5
        );
        assert!((VendorStockTier::sanctuary_buy_markup(8) - 5.22).abs() < 1e-5);
        assert_eq!(VendorStockTier::buy_price_from_monetary_value(2, 8), 10);
        assert_eq!(VendorStockTier::buy_price_from_monetary_value(161, 8), 840);
        assert!((VendorStockTier::sell_to_buy_ratio(8) - (1.0 / 5.22)).abs() < 1e-5);

        // 3. Cash thousands formatting & IOTD countdown/spotlight helpers.
        assert_eq!(format_cash_with_commas(0), "$0");
        assert_eq!(format_cash_with_commas(840), "$840");
        assert_eq!(format_cash_with_commas(2715), "$2,715");
        assert_eq!(format_cash_with_commas(1_234_567), "$1,234,567");
        assert_eq!(format_cash_with_commas(u32::MAX), "$99,999,999");

        assert_eq!(parse_iotd_countdown_seconds("19:44"), 1184.0);
        assert_eq!(parse_iotd_countdown_seconds("00:25"), 25.0);
        assert_eq!(parse_iotd_countdown_seconds("invalid"), 0.0);
        assert_eq!(iotd_frame_style(1184.0, true).background_style, "highlight");
        assert_eq!(iotd_frame_style(1184.0, false).background_style, "normal");
        assert_eq!(iotd_frame_style(1184.0, false).urgency_color_hex, "#A4E8F3");
        assert_eq!(iotd_frame_style(90.0, false).urgency_color_hex, "#FFD100");
        assert_eq!(iotd_frame_style(25.0, true).urgency_color_hex, "#FF5555");

        // 4. Eridium readout clamps at BL2's 500 cap (`GetCappedCurrencyAmount(1, ...)`).
        let swf = build_synthetic_vendor_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_VendingMachine/EridiumCap.swf",
                swf,
            ))
            .expect("load synthetic vendor SWF");
        let mut driver = Bl2VendorMovieDriver::new(handle);
        let catalog = BlackMarketCatalog::default_sanctuary();
        assert!(
            driver
                .sync_black_market(&mut player, &catalog, 999, 0, None)
                .unwrap()
        );
        assert_eq!(driver.active_banner_title(), Some("BLACK MARKET"));
        assert_eq!(
            player.get_variable(handle, "rec_eridium").unwrap(),
            AsValue::Number(f64::from(MAX_VENDOR_DISPLAY_ERIDIUM))
        );
        assert_eq!(
            player
                .get_variable(handle, "vendingMachine.eridium.eridiumText")
                .unwrap(),
            AsValue::String("ER 500".to_string())
        );
    }

    #[test]
    fn p5_06_ammo_full_backpack_full_dimming_tooltip_and_sort_toast_guard() {
        let ammo_panel = VendorAmmoPanelSnapshot {
            pistol: VendorAmmoPoolEntry { current: 178, max: 200 },
            ar: VendorAmmoPoolEntry { current: 280, max: 280 },
            shotgun: VendorAmmoPoolEntry { current: 80, max: 80 },
            smg: VendorAmmoPoolEntry { current: 360, max: 360 },
            sniper: VendorAmmoPoolEntry { current: 48, max: 48 },
            launcher: VendorAmmoPoolEntry { current: 0, max: 12 },
            grenade: VendorAmmoPoolEntry { current: 3, max: 3 },
            highlighted: None,
        };
        assert!(!ammo_panel.is_full(VendorAmmoKind::Pistol));
        assert_eq!(ammo_panel.missing(VendorAmmoKind::Pistol), 22);
        assert!(ammo_panel.is_full(VendorAmmoKind::Ar));
        assert_eq!(ammo_panel.missing(VendorAmmoKind::Ar), 0);
        assert!(ammo_panel.is_full(VendorAmmoKind::Grenade));
        assert_eq!(ammo_panel.missing(VendorAmmoKind::Launcher), 12);

        // Tooltip purchase dimming matches real BL2 (`#707C84` disabled `[Enter] Purchase`).
        let tip_enabled = format_vendor_tooltip_html_with_availability(
            VendorMovieTab::Buy,
            None,
            false,
            false,
            true,
        );
        let tip_disabled = format_vendor_tooltip_html_with_availability(
            VendorMovieTab::Buy,
            None,
            false,
            false,
            false,
        );
        assert!(!tip_enabled.contains("#707C84"));
        assert!(tip_disabled.contains("color=\"#707C84\">[Enter] Purchase</font>"));
        assert!(tip_disabled.contains("[Delete] Sell Trash"));

        // Verify `evaluate_vendor_row_purchase_status` precedence (`SoldOut` -> `BackpackFull` ->
        // `InsufficientFunds`/`Eridium` -> `AmmoFull`/`HealthFull` -> `Purchasable`).
        let ammo_view = make_synthetic_ammo_view(1);
        let ammo_details = VendorMovieDetails::default()
            .with_backpack(13, 12)
            .with_ammo_panel(ammo_panel);
        assert_eq!(
            evaluate_vendor_row_purchase_status(
                &ammo_view.rows[1], // Assault Rifle Ammo (280/280 full)
                VendorShopTheme::Ammo,
                VendorMovieTab::Buy,
                &ammo_details,
            ),
            VendorRowPurchaseStatus::AmmoFull
        );
        assert_eq!(
            evaluate_vendor_row_purchase_status(
                &ammo_view.rows[2], // Pistol Ammo (178/200)
                VendorShopTheme::Ammo,
                VendorMovieTab::Buy,
                &ammo_details,
            ),
            VendorRowPurchaseStatus::Purchasable
        );
        assert_eq!(
            evaluate_vendor_row_purchase_status(
                &ammo_view.rows[3], // Grenades (3/3 full)
                VendorShopTheme::Ammo,
                VendorMovieTab::Buy,
                &ammo_details,
            ),
            VendorRowPurchaseStatus::AmmoFull
        );
        assert_eq!(
            evaluate_vendor_row_purchase_status(
                &ammo_view.rows[4], // Equippable Grenade Mod while backpack is 13/12
                VendorShopTheme::Ammo,
                VendorMovieTab::Buy,
                &ammo_details,
            ),
            VendorRowPurchaseStatus::BackpackFull
        );
        let mut sold_out_gmod = ammo_view.rows[4].clone();
        sold_out_gmod.sold_out = true;
        assert_eq!(
            evaluate_vendor_row_purchase_status(
                &sold_out_gmod,
                VendorShopTheme::Ammo,
                VendorMovieTab::Buy,
                &ammo_details,
            ),
            VendorRowPurchaseStatus::SoldOut
        );

        // Headless Ruffle synthetic SWF verification for Ammo Dump (`04`-style) & Weapons (`05`-style).
        let swf = build_synthetic_vendor_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_VendingMachine/ParityCheck.swf",
                swf,
            ))
            .expect("load synthetic vendor SWF");
        let mut driver = Bl2VendorMovieDriver::new(handle);

        // 1. Ammo Dump with selected full AR ammo (`row1`), available Pistol (`row2`), full Grenades
        //    (`row3`), and full-backpack Grenade Mod (`row4`) + cash `$2,715`.
        assert!(
            driver
                .sync_view_with_details(&mut player, &ammo_view, &ammo_details)
                .unwrap()
        );
        assert_eq!(driver.active_banner_title(), Some("AMMO DUMP"));
        assert_eq!(
            player
                .get_variable(handle, "vendingMachine.credits.cashText")
                .unwrap(),
            AsValue::String("$2,715".to_string())
        );
        // Selected AR row keeps full 100.0 frame alpha while unselected full/blocked rows dim to 45.0.
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row1._alpha")
                .unwrap(),
            AsValue::Number(100.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row2._alpha")
                .unwrap(),
            AsValue::Number(100.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row3._alpha")
                .unwrap(),
            AsValue::Number(UNAFFORDABLE_ROW_ALPHA)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.storagePanel.row4._alpha")
                .unwrap(),
            AsValue::Number(UNAFFORDABLE_ROW_ALPHA)
        );
        // Footer `[Enter] Purchase` is dimmed because selected AR ammo is full (`280/280`).
        match player.get_variable(handle, "rec_tooltip").unwrap() {
            AsValue::String(s) => assert!(
                s.contains("color=\"#707C84\">[Enter] Purchase</font>"),
                "expected dimmed [Enter] Purchase for full AR ammo, got {s}"
            ),
            other => panic!("expected tooltip string, got {other:?}"),
        }
        // `visual_layout` reflects live availability per slot (`Pistol` available; `AR`/`Grenade`/`GMod` blocked).
        let cell_aff = |idx: usize| -> bool {
            driver
                .visual_layout()
                .stock_cells
                .iter()
                .find(|c| c.row_index == Some(idx))
                .expect("stock cell")
                .affordable
        };
        assert!(!cell_aff(1));
        assert!(cell_aff(2));
        assert!(!cell_aff(3));
        assert!(!cell_aff(4));

        // 2. Weapons machine with `BACKPACK 13/12` full + `"SORT: RARITY"` informational toast must
        //    NOT fire `"purchased"` feedback stamp, and IOTD spotlight highlight tracks selection.
        let mut wpn_view = make_synthetic_view(VendorTab::Buy, 0);
        wpn_view.toast = Some("SORT: RARITY".to_string());
        let wpn_details = VendorMovieDetails::default()
            .with_player_level(8)
            .with_backpack(13, 12);
        assert!(
            driver
                .sync_view_with_details(&mut player, &wpn_view, &wpn_details)
                .unwrap()
        );
        assert_eq!(driver.active_banner_title(), Some("MARCUS MUNITIONS"));
        assert_eq!(
            driver.iotd_frame_style().map(|s| s.background_style),
            Some("highlight")
        );
        assert_eq!(
            player.get_variable(handle, "rec_fb_frame").unwrap(),
            AsValue::Undefined,
            "informational SORT toast must not trigger feedback stamp"
        );
        match player.get_variable(handle, "rec_tooltip").unwrap() {
            AsValue::String(s) => assert!(
                s.contains("color=\"#707C84\">[Enter] Purchase</font>"),
                "expected dimmed [Enter] Purchase when backpack is 13/12 full, got {s}"
            ),
            other => panic!("expected tooltip string, got {other:?}"),
        }

        // 3. Compare arrow clearing: switching from a compare snapshot with 2 stat arrows to one
        //    with only 1 stat arrow must clear the stale arrow on stat2 (`arrow._visible == false`).
        let mk_detail = || VendorCardDetail {
            manufacturer: "dahl".to_string(),
            type_icon: Some("Sniper".to_string()),
            element: None,
            level_requirement: Some(8),
            stats: vec![
                VendorCardStat::new("Damage", "88", "weaponDamage"),
                VendorCardStat::new("Accuracy", "95.8", "weaponAccuracy"),
            ],
            ..VendorCardDetail::default()
        };
        let mk_cmp = |slot_idx: usize, include_acc: bool| {
            let mut deltas = vec![crate::vendors::compute_vendor_stat_delta(
                "damage",
                "Damage",
                88.0,
                294.0,
                true,
                0,
                "88".to_string(),
                "42x7".to_string(),
            )];
            if include_acc {
                deltas.push(crate::vendors::compute_vendor_stat_delta(
                    "accuracy",
                    "Accuracy",
                    95.8,
                    52.0,
                    true,
                    1,
                    "95.8".to_string(),
                    "52.0".to_string(),
                ));
            }
            VendorCompareCardData {
                equipped_slot_index: slot_idx,
                equipped_slot_label: format!("EQUIPPED SLOT {}/2", slot_idx + 1),
                equipped_row: wpn_view.rows[0].clone(),
                equipped_detail: mk_detail(),
                stat_deltas: deltas,
                cyclable_slot_count: 2,
            }
        };
        let cmp_two_arrows = VendorMovieDetails::default()
            .with_featured_detail(mk_detail())
            .with_compare(mk_cmp(0, true));
        assert!(driver.toggle_compare());
        assert!(
            driver
                .sync_view_with_details(&mut player, &wpn_view, &cmp_two_arrows)
                .unwrap()
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.mainCard.stat2.arrow._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        let cmp_one_arrow = VendorMovieDetails::default()
            .with_featured_detail(mk_detail())
            .with_compare(mk_cmp(1, false));
        assert!(
            driver
                .sync_view_with_details(&mut player, &wpn_view, &cmp_one_arrow)
                .unwrap()
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.mainCard.stat2.arrow._visible")
                .unwrap(),
            AsValue::Bool(false),
            "stale stat2 compare arrow must clear when newly compared slot lacks that delta"
        );
        assert!(!driver.toggle_compare());

        // 4. Sell tab with `featured == None` hides `vendingMachine.iotd` and clears empty `mainCard`.
        let mut empty_sell = make_synthetic_view(VendorTab::Sell, 0);
        empty_sell.rows.clear();
        empty_sell.featured = None;
        empty_sell.toast = Some("SOLD 2 TRASH ITEMS (+$320)".to_string());
        assert!(
            driver
                .sync_view_with_details(&mut player, &empty_sell, &VendorMovieDetails::default())
                .unwrap()
        );
        assert_eq!(
            player
                .get_variable(handle, "vendingMachine.iotd._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "twoPanelInterface.mainCard._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_fb_frame").unwrap(),
            AsValue::String("sold".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_fb_label").unwrap(),
            AsValue::String("SOLD".to_string())
        );
    }

    #[test]
    fn p5_06_zero_avm_churn_idle_and_timer_only_fast_path() {
        let swf = build_synthetic_vendor_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_VendingMachine/TimerFastPath.swf",
                swf,
            ))
            .expect("load synthetic vendor SWF");
        let mut driver = Bl2VendorMovieDriver::new(handle);

        let mut view = make_synthetic_view(VendorTab::Buy, 0);
        view.countdown_text = "19:44".to_string();
        assert!(driver.sync_view(&mut player, &view).unwrap());

        // Settle completely.
        for _ in 0..usize::from(VENDOR_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_view(&mut player, &view).unwrap());
        }
        assert!(!driver.needs_settle_frames());

        // 1. Idle syncs (and whitespace-only equivalent countdowns) issue strictly 0 AVM1 calls.
        let calls_idle = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(!driver.sync_view(&mut player, &view).unwrap());
        }
        view.countdown_text = " 19:44 ".to_string();
        assert!(!driver.sync_view(&mut player, &view).unwrap());
        assert_eq!(
            driver.avm_calls_total(),
            calls_idle,
            "idle settled driver must issue strictly 0 AVM1 calls"
        );

        // 2. Ticking only the MM:SS countdown ("19:44" -> "19:43") uses the 1-AVM-call fast path
        //    (`SetTimeRemaining`) with zero list/header/card teardown and zero follow-up churn.
        view.countdown_text = "19:43".to_string();
        assert!(driver.sync_view(&mut player, &view).unwrap());
        assert_eq!(
            driver.avm_calls_total(),
            calls_idle + 1,
            "timer-only tick must issue strictly 1 AVM1 call (`SetTimeRemaining`)"
        );
        assert_eq!(
            player.get_variable(handle, "rec_iotd_timer").unwrap(),
            AsValue::String("19:43".to_string())
        );
        assert_eq!(
            driver.iotd_frame_style().map(|s| s.urgency_color_hex),
            Some("#A4E8F3")
        );
        let _ = player.advance(handle, 1.0 / 24.0).unwrap();
        assert!(!driver.sync_view(&mut player, &view).unwrap());
        assert_eq!(
            driver.avm_calls_total(),
            calls_idle + 1,
            "post-timer frame must not trigger extra settle AVM calls"
        );

        // 3. Ticking into urgent countdown ("00:25") updates urgency tint in strictly 1 AVM call.
        view.countdown_text = "00:25".to_string();
        assert!(driver.sync_view(&mut player, &view).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_idle + 2);
        assert_eq!(
            player.get_variable(handle, "rec_iotd_timer").unwrap(),
            AsValue::String("00:25".to_string())
        );
        assert_eq!(
            driver.iotd_frame_style().map(|s| s.urgency_color_hex),
            Some("#FF5555")
        );

        // 4. On Sell tab (IOTD hidden), countdown ticks issue strictly 0 AVM1 calls and return false.
        let mut sell_view = make_synthetic_view(VendorTab::Sell, 0);
        sell_view.countdown_text = "00:25".to_string();
        assert!(driver.sync_view(&mut player, &sell_view).unwrap());
        for _ in 0..usize::from(VENDOR_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_view(&mut player, &sell_view).unwrap());
        }
        let calls_sell_idle = driver.avm_calls_total();
        sell_view.countdown_text = "00:24".to_string();
        assert!(!driver.sync_view(&mut player, &sell_view).unwrap());
        assert_eq!(
            driver.avm_calls_total(),
            calls_sell_idle,
            "countdown tick while IOTD is hidden must issue strictly 0 AVM1 calls"
        );
    }

    #[test]
    fn wave6_strip_vendor_sell_row_prefix_cleans_bp_and_slot_tags() {
        assert_eq!(
            strip_vendor_sell_row_prefix("[BP] Synth Operational Sniper"),
            "Synth Operational Sniper"
        );
        assert_eq!(
            strip_vendor_sell_row_prefix("[BP/JUNK] Synth Rustic Repeater"),
            "Synth Rustic Repeater"
        );
        assert_eq!(
            strip_vendor_sell_row_prefix("[BP/FAV] Synth Fav Shield"),
            "Synth Fav Shield"
        );
        assert_eq!(
            strip_vendor_sell_row_prefix("[1] Synth Equipped Pistol"),
            "Synth Equipped Pistol"
        );
        assert_eq!(
            strip_vendor_sell_row_prefix("[4] Synth Slot Four"),
            "Synth Slot Four"
        );
        assert_eq!(
            strip_vendor_sell_row_prefix("Plain Item Title"),
            "Plain Item Title"
        );
    }
}
