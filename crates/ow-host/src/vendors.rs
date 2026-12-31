//! Owner: lane I2 (`lane/i2-sanctuary-loot-vendors`) + lane Q2 (`lane/q2-real-vendor-itempools-and-buyback`).
//! Interactive Sanctuary vending machines (Marcus Munitions, Ammo Dump, Dr. Zed's Meds, and Crazy Earl's Black Market)
//! backed by `ow_mission::vendors` (`MapView::machines`, `generate_inventory`, `Markup::SANCTUARY_LIVE`, `shop_price`,
//! `sell_price`, `capped_currency_amount`, `reset_interval_seconds`, `tick_shop_reset`), `ow_host::loadout` weapon
//! balance rolling, and `ow_host::gear_visuals::roll_gear_balance` non-weapon gear rolling.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-08-13-sanctuary-chests-loot-and-vendors.md`.
//!
//! **Verification status:**
//! - Machine locations, shop kinds, and 20-minute `MinutesBetweenShopResets` come from installed Sanctuary package
//!   data (`ow_mission::vendors::MapView`, `docs/verification/VENDORS.md` §§1-2).
//! - Shop buy price formula `trunc(monetary_value * (item_level * 0.14 + 4.1))` is confirmed live on 79/79 rows in
//!   `VENDORS.md` §3 (`Markup::SANCTUARY_LIVE`).
//! - Non-weapon base monetary values (`1.12^level * base_cost * part_total`) and ammo pack amounts (`Pistol 54`,
//!   `SMG 72`, `AR 54`, `Shotgun 24`, `Sniper 18`, `Launcher 12`, `Grenades 3`) match package data confirmed on
//!   63/63 rows in `VENDORS.md` §6.
//! - Live-confirmed 2026-12-12 (`04_real_vendor_ammo_buy.png`, `05_real_vendor_weapons_buy.png`): Ammo Dump shelf
//!   ordering puts `AMMO` -> `GRENADES` -> `GRENADE MODS`, and opening a vending machine highlights row 0 of the left
//!   `SHOP` list rather than `ITEM OF THE DAY` on the right.
//! - Real BL2 `ItemPool` stock rolling (`VendorsState::from_map_view_with_pools`, `ow_mission::vendors::generate_inventory`
//!   in `ParityMode::Off`, `FeaturedItemAwesomeLevel` fallback, balance-specific weapon/gear rolling, Ammo Dump / Dr. Zed
//!   standard-row floors, Dr. Zed `HEALTH` -> `SHIELDS` -> `CLASS MODS` -> `RELICS` shelf ordering, restock re-rolling),
//!   Buy Back ring (`MAX_BUY_BACK_ENTRIES = 20`, exact `MonetaryValue` pricing without markup), overlay layout, keyboard
//!   navigation, machine interaction AABB, sell refusal on last weapon, grenade ammo purchase without a dedicated
//!   grenade-reserve slot, and Black Market SDU preview are clean-room host rules (**UNVERIFIED** in the running game;
//!   `AGENTS.md` rule 7).

use std::path::{Path, PathBuf};

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_assets::movement::geom::V3;
use ow_assets::skeletal_lods;
use ow_assets::texture::{TextureAsset, TextureMip, read_texture};
use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, NumForms, WorldParts};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_core::fmt::fmt_f;
use ow_core::num::{pow_f32, pow_f64, sqrt_f64, trunc_i32_f64};
use ow_core::rand::{CrtRand, CrtStream, Rand15};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet, NotYet, ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_items::cards::{CURRENCIES, CardText, MISSION_BALANCE_CLASS, fun_stats_markup, presentation_line, weapon_card};
use ow_items::data::{WeaponSlot, WeaponSpec};
use ow_items::merge::RollData;
use ow_items::pools::{PoolData, PoolDrop};
use ow_items::registry::{
    CensusInput, Holder, ITEM_SLOTS, PathHolders, Pv, Registry, WEAPON_SLOTS, build_from_census, python_path_text,
};
use ow_items::roll::{RollCx, RollResult, RollWorld, Rolled, roll};
use ow_items::stats::{StatsData, Values, WeaponRecipe, item_stats, price_init, weapon_attributes};
use ow_items::value::{part_value_total, sale_value_cap};
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_mission::vendors::{
    GenerateInventoryOptions, GeneratedInventory, LevelView, Machine, MachineRead, MapView, Markup, ShopKind,
    ShopResetState, capped_currency_amount, generate_inventory, read_machine, reset_interval_seconds, roll_attachment,
    sell_price, shop_price, tick_shop_reset,
};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropId};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;
use ow_package::store::PackageStore;

use crate::doors::transform_aabb;
use crate::draw::{Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, MaterialSlot, MeshData};
use crate::fast_travel_station::{PaintZoneRamp, build_posed_mesh};
use crate::frame::{Placement as FramePlacement, rotator_axes};
use crate::gear_visuals::GearVisualSpec;
use crate::inventory::{
    BackpackItem, GearItem, GearSlotKind, GearStatRow, InventoryState, ItemMark, MAX_BACKPACK_CAPACITY,
    card_round_ceil, card_round_half_up, gear_item_from_vendor,
};
use crate::loadout::{
    LoadoutSlot, MAX_LOADOUT_SLOTS, PlayLoadout, WeaponFamily, WeaponRegistryScope, apply_weapon_card_to_slot,
    extract_gestalt_parts_from_data, normalize_card_element, normalize_rarity_name, rarity_color_for_band,
    roll_weapon_balance,
};
use crate::loot::{
    build_scoped_interactive_map_census, facing_toward, is_occluded_by_wall, is_opportunity_point_class,
    ray_aabb_distance, read_pv_location, read_pv_rotation,
};
use crate::material::{Blend, DEFAULT_CLIP, cap_texture_asset_mips};
use crate::scene::Scene;
use crate::sim::WorldAudioCue;
use crate::weapon::{DEFAULT_RELOAD_COMPLETE_PERCENT, DEFAULT_RELOAD_TIME, WeaponEvaluator, WeaponStats};

#[cfg(test)]
mod tests;

/// Maximum interaction distance (uu), matching `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`).
pub const VENDOR_INTERACT_DISTANCE: f64 = PLAYER_INTERACTION_DISTANCE as f64;

/// Default Sanctuary shop reset interval in minutes (`GlobalsDefinition.MinutesBetweenShopResets`, `VENDORS.md` §2).
pub const DEFAULT_RESET_MINUTES: f32 = 20.0;

/// Default item level used when stocking Sanctuary machines (player arrival level 8; **UNVERIFIED** host choice).
pub const DEFAULT_VENDOR_LEVEL: i32 = 8;

/// Live-confirmed Borderlands 2 economy per-level price scaler
/// (`GD_Economy.Universal.Att_UniversalPriceIncreasePerLevelScaler = 1.12`, confirmed on 63/63 rows in
/// `docs/verification/VENDORS.md` §6 and 69/69 weapon cards in `NATIVE_WEAPON_RULES.md` §6).
pub const BL2_ECONOMY_LEVEL_SCALER: f64 = 1.12;

/// Live-confirmed Borderlands 2 Sanctuary vending markup base offset
/// (`GD_Economy.VendingMachine.Att_BaseVendingMarkupIncrease = 4.1`, confirmed on 79/79 rows in `VENDORS.md` §3).
pub const BL2_VENDOR_MARKUP_BASE: f32 = 4.1;

/// Live-confirmed Borderlands 2 Sanctuary vending markup per-level slope
/// (`GD_Economy.VendingMachine.Att_SellExponentializer = 0.14`, confirmed on 79/79 rows in `VENDORS.md` §3).
pub const BL2_VENDOR_MARKUP_PER_LEVEL: f32 = 0.14;

/// Maximum Credits wallet cap (`WillowInventory.GetCappedCurrencyAmount(0, ...) = 99_999_999`;
/// `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §3.2).
pub const MAX_VENDOR_CREDITS_CAP: u32 = 99_999_999;

/// Maximum Eridium wallet cap (`WillowInventory.GetCappedCurrencyAmount(1, ...) = 500`;
/// `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §3.2).
pub const MAX_VENDOR_ERIDIUM_CAP: u32 = 500;

/// Maximum shop countdown value in seconds (`99:59`) clamped for UI display (`UNVERIFIED`).
const MAX_VENDOR_COUNTDOWN_SECONDS: i32 = 5999;

/// Maximum number of sold items retained in the buy-back ring
/// (`WillowInventoryManager.BuybackInventory` caps at 20, dropping oldest;
/// `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §3.2, **UNVERIFIED** in game).
pub const MAX_BUY_BACK_ENTRIES: usize = 20;

/// Fallback boosted `AwesomeLevel` applied to the Item of the Day (`FeaturedItem`) roll when the machine's
/// `FeaturedItemAwesomeLevel` init data is untagged or cannot be evaluated offline (**UNVERIFIED** host fallback).
pub const DEFAULT_FEATURED_AWESOME_LEVEL: i32 = 2;

/// Green compare tint for positive / better stat deltas (`UNVERIFIED` host palette matching `inventory_movie`).
pub const VENDOR_COMPARE_BETTER_HEX: u32 = 0x58E058;
/// Red compare tint for negative / worse stat deltas (`UNVERIFIED` host palette matching `inventory_movie`).
pub const VENDOR_COMPARE_WORSE_HEX: u32 = 0xE84848;
/// Neutral compare tint for equal / incomparable stat deltas (`UNVERIFIED` host palette matching `inventory_movie`).
pub const VENDOR_COMPARE_EQUAL_HEX: u32 = 0xB8C8D8;

/// Minimum 3D Inspect turntable pitch angle in degrees (`UNVERIFIED`, matches `inventory.rs`).
pub const VENDOR_INSPECT_PITCH_MIN_DEG: f32 = -70.0;
/// Maximum 3D Inspect turntable pitch angle in degrees (`UNVERIFIED`, matches `inventory.rs`).
pub const VENDOR_INSPECT_PITCH_MAX_DEG: f32 = 70.0;
/// Minimum 3D Inspect camera zoom multiplier (`UNVERIFIED`, matches `inventory.rs`).
pub const VENDOR_INSPECT_ZOOM_MIN: f32 = 0.6;
/// Maximum 3D Inspect camera zoom multiplier (`UNVERIFIED`, matches `inventory.rs`).
pub const VENDOR_INSPECT_ZOOM_MAX: f32 = 2.0;
/// Default 3D Inspect camera zoom multiplier (`UNVERIFIED`, matches `inventory.rs`).
pub const VENDOR_INSPECT_ZOOM_DEFAULT: f32 = 1.0;

/// Minimum cosine between camera forward and vector to vendor bounds for narrow-cone aim fallback (~20 deg).
const AIM_CONE_COS_MIN: f64 = 0.94;

/// Padding (uu) around vendor world AABBs for forgiving aim ray intersection.
const VENDOR_AIM_PAD: f64 = 12.0;

/// Local vending machine bounding box `(min, max)` in uu (**UNVERIFIED** host stand-in).
const VENDOR_LOCAL_MIN: [f32; 3] = [-46.0, -46.0, 0.0];
const VENDOR_LOCAL_MAX: [f32; 3] = [46.0, 46.0, 128.0];

/// `SkeletalMesh` object path for Marcus Munitions, Ammo Dump, and Dr. Zed's Meds cabinets.
pub const VENDING_MESH_PATH: &str = "Prop_VendingMachines.Meshes.Skel_WeaponVendingMachine";
/// Base diffuse `Texture2D` shared by `Master_VendingBody` material instances.
pub const VENDING_BODY_DIFFUSE_PATH: &str = "Prop_VendingMachines.Textures.GenericVendingMachine_Dif";
/// 3-zone paint + highlight/shadow mask `Texture2D` paired with [`VENDING_BODY_DIFFUSE_PATH`].
pub const VENDING_BODY_MASK_PATH: &str = "Prop_VendingMachines.Textures.GenericVendingMachine_Msk";

/// Cooked `MaterialInstanceConstant` path for Marcus Munitions (Weapons) cabinet body.
pub const VENDING_MARCUS_BODY_MAT: &str = "Prop_VendingMachines.Materials.Mati_MarcusVendingMachine";
/// Cooked `MaterialInstanceConstant` path for Marcus Munitions (Weapons) faceplate screen.
pub const VENDING_MARCUS_FACEPLATE_MAT: &str = "Prop_VendingMachines.Materials.Mati_MarcusVendingFaceplate";
/// Cooked faceplate diffuse `Texture2D` for Marcus Munitions (Weapons).
pub const VENDING_MARCUS_FACEPLATE_TEX: &str = "Prop_VendingMachines.Textures.VendFaceplate_MarcusWeap_Dif";

/// Cooked `MaterialInstanceConstant` path for Ammo Dump (Items) cabinet body.
pub const VENDING_AMMO_BODY_MAT: &str = "Prop_VendingMachines.Materials.Mati_AmmoVendingMachine";
/// Cooked `MaterialInstanceConstant` path for Ammo Dump (Items) faceplate screen.
pub const VENDING_AMMO_FACEPLATE_MAT: &str = "Prop_VendingMachines.Materials.Mati_AmmoVendingFaceplate";
/// Cooked faceplate diffuse `Texture2D` for Ammo Dump (Items).
pub const VENDING_AMMO_FACEPLATE_TEX: &str = "Prop_VendingMachines.Textures.VendFaceplate_MarcusAmmo_Dif";

/// Cooked `MaterialInstanceConstant` path for Dr. Zed's Meds (Health) cabinet body.
pub const VENDING_ZED_BODY_MAT: &str = "Prop_VendingMachines.Materials.Mati_ZedVendingMachine";
/// Cooked `MaterialInstanceConstant` path for Dr. Zed's Meds (Health) faceplate screen.
pub const VENDING_ZED_FACEPLATE_MAT: &str = "Prop_VendingMachines.Materials.Mati_ZedVendingFaceplate";
/// Cooked faceplate diffuse `Texture2D` for Dr. Zed's Meds (Health).
pub const VENDING_ZED_FACEPLATE_TEX: &str = "Prop_VendingMachines.Textures.VendFaceplate_Zed_Dif";

/// Cooked Hyperion Eye `MaterialInstanceConstant` assigned to section slot 2 of `Skel_WeaponVendingMachine`.
pub const VENDING_EYE_MAT: &str = "Common_Materials.Hyperion.Master_HyperionEye_INST";

/// Synthetic texture-key prefix served from [`VendorsState::textures`] in the host texture closure.
pub const VENDOR_TEXTURE_PREFIX: &str = "__vendors__/";

/// Maximum dimension (px) used when CPU-compositing per-kind vending cabinet diffuse maps (`UNVERIFIED`).
const VENDOR_TEXTURE_MAX_DIM: u32 = 512;
/// Upper bound on linear RGB components accepted from cooked `VectorParameterValues`.
const VENDOR_MAX_LINEAR_COLOR: f32 = 64.0;
/// Clean-room glowing cyan linear colour for the Hyperion Eye lens on `Skel_WeaponVendingMachine` (`UNVERIFIED`).
const VENDING_EYE_COLOR: [f32; 3] = [0.22, 0.88, 1.0];
const VENDING_EYE_EMISSIVE: [f32; 3] = [0.28, 1.10, 1.40];
/// Subtle clean-room self-illumination on vending machine faceplate screens (`UNVERIFIED`).
const VENDING_FACEPLATE_EMISSIVE: [f32; 3] = [0.16, 0.16, 0.16];

/// Decoded 3-zone (`A` / `B` / `C`) paint parameters read from a cooked `Master_VendingBody`
/// `MaterialInstanceConstant` (`Mati_MarcusVendingMachine`, `Mati_AmmoVendingMachine`,
/// `Mati_ZedVendingMachine`; **UNVERIFIED** against the stripped shader graph).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VendorBodyPaintParams {
    pub zone_a: PaintZoneRamp,
    pub zone_b: PaintZoneRamp,
    pub zone_c: PaintZoneRamp,
    pub color_d: [f32; 3],
    pub highlights_intensity: f32,
    pub shadows_intensity: f32,
    pub emissive_scale: [f32; 3],
}

/// Optional decoded 3D vending machine mesh, per-section material slot indices, per-kind paint tints,
/// and composited RGBA textures held by [`VendorsState`] (mirroring `FastTravelStationsState`).
#[derive(Debug, Clone, Default)]
struct VendorVisualAssets {
    mesh: Option<MeshData>,
    section_slots: Vec<usize>,
    textures: DetMap<String, TextureAsset>,
    body_fallback_tints: DetMap<u8, [f32; 3]>,
}

/// Active tab inside the interactive vendor overlay.
///
/// Note: `VendorTab` remains `{ Buy, Sell }` for strict intra-crate compatibility with existing exhaustive matches in
/// `overlay.rs`, `play.rs`, and `vendor_movie.rs`; full 3-tab (`Buy` / `Sell` / `BuyBack`) state is exposed via
/// [`VendorPage`] and [`VendorsState::page`], [`VendorsState::set_page`], and [`VendorsState::cycle_tab`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorTab {
    Buy,
    Sell,
}

/// Full 3-tab vendor page state (`Buy`, `Sell`, `BuyBack`) tracked by [`VendorsState`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorPage {
    Buy,
    Sell,
    BuyBack,
}

impl VendorPage {
    /// Converts a [`VendorPage`] to its legacy 2-tab [`VendorTab`] projection (`BuyBack` maps to `Buy` for legacy
    /// overlay callers that only render `Buy` and `Sell`).
    pub const fn as_legacy_tab(self) -> VendorTab {
        match self {
            VendorPage::Buy | VendorPage::BuyBack => VendorTab::Buy,
            VendorPage::Sell => VendorTab::Sell,
        }
    }
}

/// Deterministic sort mode cycled with `[PgUp]` / `[PgDn]` across vendor Buy, Sell, and Buy Back
/// lists (**UNVERIFIED** host vendor sort cycle; `AGENTS.md` rule 7).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VendorSortMode {
    #[default]
    Type,
    Rarity,
    Value,
    Level,
    Manufacturer,
}

impl VendorSortMode {
    /// Canonical `[PgDn]` cycle order across all 5 vendor sort modes (`UNVERIFIED`).
    pub const ALL: [VendorSortMode; 5] = [
        VendorSortMode::Type,
        VendorSortMode::Rarity,
        VendorSortMode::Value,
        VendorSortMode::Level,
        VendorSortMode::Manufacturer,
    ];

    /// Advances to the next sort mode (`[PgDn]`), wrapping `Manufacturer -> Type`.
    pub const fn next(self) -> Self {
        match self {
            VendorSortMode::Type => VendorSortMode::Rarity,
            VendorSortMode::Rarity => VendorSortMode::Value,
            VendorSortMode::Value => VendorSortMode::Level,
            VendorSortMode::Level => VendorSortMode::Manufacturer,
            VendorSortMode::Manufacturer => VendorSortMode::Type,
        }
    }

    /// Moves to the previous sort mode (`[PgUp]`), wrapping `Type -> Manufacturer`.
    pub const fn prev(self) -> Self {
        match self {
            VendorSortMode::Type => VendorSortMode::Manufacturer,
            VendorSortMode::Rarity => VendorSortMode::Type,
            VendorSortMode::Value => VendorSortMode::Rarity,
            VendorSortMode::Level => VendorSortMode::Value,
            VendorSortMode::Manufacturer => VendorSortMode::Level,
        }
    }

    /// Steps by `delta` (`+1` next / `-1` prev) with clean Euclidean wrap-around.
    pub const fn step(self, delta: i32) -> Self {
        let cur = match self {
            VendorSortMode::Type => 0i64,
            VendorSortMode::Rarity => 1i64,
            VendorSortMode::Value => 2i64,
            VendorSortMode::Level => 3i64,
            VendorSortMode::Manufacturer => 4i64,
        };
        let next = (cur + delta as i64).rem_euclid(Self::ALL.len() as i64) as usize;
        Self::ALL[next]
    }

    /// Uppercase display label rendered in the vendor header/footer sort badge (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            VendorSortMode::Type => "TYPE",
            VendorSortMode::Rarity => "RARITY",
            VendorSortMode::Value => "VALUE",
            VendorSortMode::Level => "LEVEL",
            VendorSortMode::Manufacturer => "MANUFACTURER",
        }
    }
}

/// Source slot backing one row on the vendor SELL tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorSellSource {
    /// Raw index into [`InventoryState::backpack`].
    Backpack(usize),
    /// Raw index into [`PlayLoadout::slots`].
    EquippedWeapon(usize),
}

/// Deterministic Sell-tab row descriptor tying a displayed Sell row back to its live backpack or
/// equipped loadout source slot (`UNVERIFIED` host sorting projection).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorSellEntry {
    pub source: VendorSellSource,
    pub title: String,
    pub subtitle: String,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub item_level: i32,
    pub monetary_value: i32,
    pub sell_price: i32,
    pub manufacturer: String,
    pub mark: ItemMark,
    pub type_rank: (u8, usize),
}

/// Semantic direction of a stat comparison delta (`Better` = green up-arrow, `Worse` = red
/// down-arrow; **UNVERIFIED** host comparison polarity).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VendorStatDeltaKind {
    #[default]
    None,
    Better,
    Worse,
    Equal,
}

impl VendorStatDeltaKind {
    /// Scaleform `ItemCard.SetTopStat` arrow frame label (`"up"`, `"down"`, `"blank"`).
    pub const fn arrow_label(self) -> &'static str {
        match self {
            VendorStatDeltaKind::Better => "up",
            VendorStatDeltaKind::Worse => "down",
            VendorStatDeltaKind::None | VendorStatDeltaKind::Equal => "blank",
        }
    }

    /// Display tint hex (`VENDOR_COMPARE_BETTER_HEX` green, `VENDOR_COMPARE_WORSE_HEX` red,
    /// `VENDOR_COMPARE_EQUAL_HEX` neutral; `UNVERIFIED`).
    pub const fn color_hex(self) -> u32 {
        match self {
            VendorStatDeltaKind::Better => VENDOR_COMPARE_BETTER_HEX,
            VendorStatDeltaKind::Worse => VENDOR_COMPARE_WORSE_HEX,
            VendorStatDeltaKind::None | VendorStatDeltaKind::Equal => VENDOR_COMPARE_EQUAL_HEX,
        }
    }

    pub const fn is_better(self) -> bool {
        matches!(self, VendorStatDeltaKind::Better)
    }

    pub const fn is_worse(self) -> bool {
        matches!(self, VendorStatDeltaKind::Worse)
    }
}

/// Exact stat delta computed between a candidate vendor/sell item and the player's equipped item
/// in the matching slot (**UNVERIFIED** host comparison model).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorCompareStatDelta {
    pub key: String,
    pub label: String,
    pub candidate_value: f64,
    pub equipped_value: f64,
    /// Signed numeric difference `candidate_value - equipped_value`.
    pub raw_delta: f64,
    /// True when higher values are better (`false` for Reload Speed & Recharge Delay where lower
    /// time in seconds is better / green up-arrow).
    pub higher_is_better: bool,
    pub delta_kind: VendorStatDeltaKind,
    pub candidate_display: String,
    pub equipped_display: String,
    pub formatted_delta: String,
    pub color_hex: u32,
}

/// Stat row snapshot for rendering the equipped item inside `{tpi}.compareCard` (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorCompareCardStatRow {
    pub label: String,
    pub display: String,
    pub icon: String,
    pub pellets: Option<u32>,
}

/// Complete side-by-side Compare Mode snapshot linking the selected vendor/sell item with the
/// player's compared equipped slot and exact stat deltas (**UNVERIFIED** host comparison state).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorCompareSnapshot {
    pub candidate_title: String,
    pub candidate_subtitle: String,
    pub candidate_rarity_name: String,
    pub candidate_rarity_color: [f32; 3],
    pub candidate_level: u32,
    pub candidate_value: i32,
    pub equipped_slot_index: usize,
    pub equipped_slot_label: String,
    pub equipped_title: String,
    pub equipped_subtitle: String,
    pub equipped_rarity_name: String,
    pub equipped_rarity_color: [f32; 3],
    pub equipped_level: u32,
    pub equipped_value: i32,
    pub equipped_manufacturer: String,
    pub equipped_type_icon: Option<String>,
    pub equipped_element: Option<String>,
    pub equipped_stats: Vec<VendorCompareCardStatRow>,
    pub equipped_fun_stats_markup: Option<String>,
    pub equipped_flavor: Option<String>,
    /// Exact stat deltas (Damage, Accuracy, Fire Rate, Reload Speed, Magazine Size, Capacity,
    /// Recharge Delay, Recharge Rate, Value, plus any extra gear stats).
    pub stat_deltas: Vec<VendorCompareStatDelta>,
    /// Total number of cyclable equipped slots for the compared item category.
    pub cyclable_slot_count: usize,
}

/// Outcome of batch-selling all backpack `ItemMark::Junk` (`Trash`) items (`[Delete]`; **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorSellTrashOutcome {
    pub sold_count: usize,
    pub total_cash_gained: u32,
    pub audio_cue: WorldAudioCue,
    pub toast: String,
    pub succeeded: bool,
}

/// 3D renderable item descriptor exposed while `[F]` Inspect mode is active so `play/drawer.rs`
/// and `inventory_scene.rs` / `inventory_thumbs.rs` can render the inspected item on the turntable
/// (**UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum VendorInspectTarget {
    Weapon {
        title: String,
        rarity_name: String,
        rarity_color: [f32; 3],
        slot: Box<LoadoutSlot>,
    },
    Gear {
        title: String,
        rarity_name: String,
        rarity_color: [f32; 3],
        slot_kind: GearSlotKind,
        visual: GearVisualSpec,
        item: Box<GearItem>,
    },
    Consumable {
        title: String,
        category: String,
        rarity_color: [f32; 3],
        visual: GearVisualSpec,
    },
}

impl VendorInspectTarget {
    /// Human-readable title of the inspected item.
    pub fn title(&self) -> &str {
        match self {
            VendorInspectTarget::Weapon { title, .. }
            | VendorInspectTarget::Gear { title, .. }
            | VendorInspectTarget::Consumable { title, .. } => title.as_str(),
        }
    }

    /// True when this target represents a 3D weapon rather than gear or consumable.
    pub const fn is_weapon(&self) -> bool {
        matches!(self, VendorInspectTarget::Weapon { .. })
    }
}

/// Outcome of pressing `[Esc]` while a vendor screen is open: exits `[F]` 3D Inspect first, then
/// `[E]` Compare mode, and only closes the vendor once neither sub-mode is active (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorEscapeAction {
    ExitedInspect,
    ExitedCompare,
    ClosedVendor(WorldAudioCue),
    AlreadyClosed,
}

/// Payload carried by one [`BuyBackEntry`], preserving the exact sold weapon or gear item.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum BuyBackItemKind {
    Weapon(Box<LoadoutSlot>),
    Gear(Box<GearItem>),
}

/// One recently sold item available for buy-back at its exact `monetary_value` (no shop markup;
/// `WillowVendingMachineBase.GetBuyBackList`, `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §3.2).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BuyBackEntry {
    pub title: String,
    pub subtitle: String,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub item_level: i32,
    pub monetary_value: i32,
    pub kind: BuyBackItemKind,
}

impl BuyBackEntry {
    /// Constructs a buy-back entry preserving a sold weapon and its exact `monetary_value`
    /// (**UNVERIFIED** host helper).
    pub fn from_weapon(slot: LoadoutSlot, monetary_value: i32) -> Self {
        Self {
            title: slot.formatted_title(),
            subtitle: format!("LV {} {} {}", slot.level, slot.manufacturer, slot.weapon_type.label()),
            rarity_name: slot.rarity_name.clone(),
            rarity_color: slot.rarity_color,
            item_level: i32::try_from(slot.level).unwrap_or(1).clamp(1, 80),
            monetary_value,
            kind: BuyBackItemKind::Weapon(Box::new(slot)),
        }
    }

    /// Constructs a buy-back entry preserving a sold gear item and its exact `monetary_value`
    /// (**UNVERIFIED** host helper).
    pub fn from_gear(gear: GearItem, monetary_value: i32) -> Self {
        Self {
            title: gear.title.clone(),
            subtitle: format!("LV {} {} {}", gear.level, gear.manufacturer, gear.slot.category_label()),
            rarity_name: gear.rarity_name.clone(),
            rarity_color: gear.rarity_color,
            item_level: i32::try_from(gear.level).unwrap_or(1).clamp(1, 80),
            monetary_value,
            kind: BuyBackItemKind::Gear(Box::new(gear)),
        }
    }
}

/// Telemetry recording whether a vending machine's stock was rolled from real BL2 `ItemPool` attachments
/// (`ow_mission::vendors::generate_inventory`) or fell back to deterministic stand-in stock.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PoolRollSummary {
    pub rolled_from_pools: bool,
    pub pool_drop_count: usize,
    pub featured_from_pool: bool,
    pub weapon_drops: usize,
    pub gear_drops: usize,
    pub ammo_drops: usize,
    pub health_drops: usize,
    pub fallback_count: usize,
}

/// Package-confirmed ammo shop row specification (`VENDORS.md` §6: exact live pack amounts `54/72/54/24/18/12/3` and
/// `Att_BaseCost_*` base costs).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmmoShopSpec {
    pub family: WeaponFamily,
    pub name: &'static str,
    pub amount: i32,
    pub base_cost: f64,
    pub is_grenade: bool,
}

/// Classification of one `ow_items::pools::PoolDrop` for conversion into a [`VendorStockItem`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PoolDropCategory {
    Weapon,
    Gear(GearSlotKind),
    Ammo(AmmoShopSpec),
    Health,
    Skip,
}

/// Currency type for a vendor stock row.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorCurrency {
    Credits,
    Eridium,
}

impl VendorCurrency {
    pub const fn symbol(self) -> &'static str {
        match self {
            VendorCurrency::Credits => "$",
            VendorCurrency::Eridium => "ERID ",
        }
    }
}

/// What a vendor stock item delivers when purchased.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum VendorItemKind {
    Weapon { slot: Box<LoadoutSlot> },
    Ammo { family: WeaponFamily, amount: i32 },
    Health { heal_fraction: f32 },
    Gear { category: String, description: String },
    BackpackSdu { extra_slots: usize, description: String },
    EridiumPreview { description: String },
}

/// One item offered on a vending machine's shelf (or as Item of the Day).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorStockItem {
    pub title: String,
    pub subtitle: String,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub item_level: i32,
    pub monetary_value: i32,
    pub price: i32,
    pub currency: VendorCurrency,
    pub featured: bool,
    pub infinite_stock: bool,
    pub sold_out: bool,
    pub kind: VendorItemKind,
}

/// One placed Sanctuary vending machine tracked by [`VendorsState`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorMachine {
    pub id: String,
    pub point: String,
    pub kind: ShopKind,
    pub display_name: String,
    pub location: [f32; 3],
    pub rotation: Rotator,
    pub world_min: [f32; 3],
    pub world_max: [f32; 3],
    pub stock: Vec<VendorStockItem>,
    pub restock_count: u32,
}

impl VendorStockItem {
    /// Constructs a synthetic vendor stock row for integration tests and host fixtures, sanitizing
    /// negative prices/values and non-finite rarity colors cleanly.
    #[allow(clippy::too_many_arguments)]
    pub fn synthetic(
        title: impl Into<String>,
        subtitle: impl Into<String>,
        rarity_name: impl Into<String>,
        rarity_color: [f32; 3],
        item_level: i32,
        monetary_value: i32,
        price: i32,
        currency: VendorCurrency,
        featured: bool,
        infinite_stock: bool,
        kind: VendorItemKind,
    ) -> Self {
        let safe_color = [
            if rarity_color[0].is_finite() { rarity_color[0].clamp(0.0, 1.0) } else { 1.0 },
            if rarity_color[1].is_finite() { rarity_color[1].clamp(0.0, 1.0) } else { 1.0 },
            if rarity_color[2].is_finite() { rarity_color[2].clamp(0.0, 1.0) } else { 1.0 },
        ];
        Self {
            title: title.into(),
            subtitle: subtitle.into(),
            rarity_name: rarity_name.into(),
            rarity_color: safe_color,
            item_level: item_level.clamp(1, 80),
            monetary_value: monetary_value.clamp(0, MAX_VENDOR_CREDITS_CAP as i32),
            price: price.clamp(0, MAX_VENDOR_CREDITS_CAP as i32),
            currency,
            featured,
            infinite_stock,
            sold_out: false,
            kind,
        }
    }
}

impl VendorMachine {
    /// Constructs a synthetic vending machine for integration tests and deterministic host fixtures.
    pub fn synthetic(
        id: impl Into<String>,
        kind: ShopKind,
        location: [f32; 3],
        stock: Vec<VendorStockItem>,
    ) -> Self {
        let id = id.into();
        let rotation = Rotator {
            pitch: 0,
            yaw: 0,
            roll: 0,
        };
        let affine = FramePlacement::new(location, rotation, 1.0, [1.0; 3])
            .affine()
            .unwrap_or(crate::frame::Affine::IDENTITY);
        let (world_min, world_max) = transform_aabb(VENDOR_LOCAL_MIN, VENDOR_LOCAL_MAX, &affine);
        Self {
            point: format!("TheWorld.PersistentLevel.{id}"),
            id,
            kind,
            display_name: vendor_display_name(kind).to_string(),
            location,
            rotation,
            world_min,
            world_max,
            stock,
            restock_count: 0,
        }
    }

    /// Returns the in-world interaction prompt string (`"[E] SHOP"`, live-confirmed in
    /// `docs/verification/CONTROLS.md:156` for BL2 vending machines; drives `p1.tools` frame `"shop"`).
    pub fn prompt_text(&self) -> String {
        "[E] SHOP".to_string()
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            ShopKind::Weapons => "WEAPONS",
            ShopKind::Items => "AMMO & GRENADES",
            ShopKind::Health => "HEALTH & SHIELDS",
            ShopKind::BlackMarket => "BLACK MARKET (ERIDIUM)",
            _ => "VENDING MACHINE",
        }
    }

    /// Canonical uppercase Borderlands 2 vendor machine banner (`MARCUS MUNITIONS`, `AMMO DUMP`,
    /// `ZED'S MEDS`, `BLACK MARKET`).
    pub fn banner_title(&self) -> &'static str {
        vendor_banner_title(self.kind)
    }
}

/// Real-game BL2 `WillowVendingMachineBase.GetItemStatus` purchase availability result
/// (`ow_mission/src/vendors.rs`: SoldOut -> BackpackFull -> InsufficientCurrency -> Ammo/HealthFull -> Purchasable;
/// host projection **UNVERIFIED** against running game except ammo/backpack disablement observed on
/// `04_real_vendor_ammo_buy.png` and `05_real_vendor_weapons_buy.png`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VendorItemStatus {
    Purchasable,
    SoldOut,
    BackpackFull,
    InsufficientFunds,
    InsufficientEridium,
    AmmoFull,
    HealthFull,
    SduMaxed,
    PreviewOnly,
}

impl VendorItemStatus {
    /// True only when the item can be purchased right now.
    pub const fn is_purchasable(self) -> bool {
        matches!(self, VendorItemStatus::Purchasable)
    }

    /// Authentic short refusal banner label matching BL2's `vendingMachine.feedback` clip.
    pub const fn denial_label(self) -> Option<&'static str> {
        match self {
            VendorItemStatus::Purchasable => None,
            VendorItemStatus::SoldOut => Some("SOLD OUT"),
            VendorItemStatus::BackpackFull => Some("BACKPACK FULL"),
            VendorItemStatus::InsufficientFunds => Some("INSUFFICIENT FUNDS"),
            VendorItemStatus::InsufficientEridium => Some("INSUFFICIENT ERIDIUM"),
            VendorItemStatus::AmmoFull => Some("AMMO FULL"),
            VendorItemStatus::HealthFull => Some("HEALTH FULL"),
            VendorItemStatus::SduMaxed => Some("MAX BACKPACK CAPACITY"),
            VendorItemStatus::PreviewOnly => Some("NEED ERIDIUM (SDU PREVIEW)"),
        }
    }
}

/// Exact ammo-pack refill calculation for one ammo row (`04_real_vendor_ammo_buy.png`, `VENDORS.md` §6).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VendorAmmoRefillAvailability {
    pub current: i32,
    pub max: i32,
    pub pack_amount: i32,
    pub pack_price: u32,
    pub missing: i32,
    pub packs_needed: u32,
    pub full_refill_cost: u32,
    pub is_full: bool,
    pub can_buy_one_pack: bool,
    pub can_afford_full_refill: bool,
}

/// Plain-data row rendered in the vendor overlay (`Snapshot::vendor_ui`, strictly `Send`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorRowView {
    pub title: String,
    pub subtitle: String,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub price: i32,
    pub currency_symbol: String,
    pub featured: bool,
    pub sold_out: bool,
    pub affordable: bool,
}

impl VendorRowView {
    /// Constructs a synthetic vendor row view for integration tests and host fixtures.
    #[allow(clippy::too_many_arguments)]
    pub fn synthetic(
        title: impl Into<String>,
        subtitle: impl Into<String>,
        rarity_name: impl Into<String>,
        rarity_color: [f32; 3],
        price: i32,
        currency_symbol: impl Into<String>,
        featured: bool,
        sold_out: bool,
        affordable: bool,
    ) -> Self {
        let safe_color = [
            if rarity_color[0].is_finite() { rarity_color[0].clamp(0.0, 1.0) } else { 1.0 },
            if rarity_color[1].is_finite() { rarity_color[1].clamp(0.0, 1.0) } else { 1.0 },
            if rarity_color[2].is_finite() { rarity_color[2].clamp(0.0, 1.0) } else { 1.0 },
        ];
        Self {
            title: title.into(),
            subtitle: subtitle.into(),
            rarity_name: rarity_name.into(),
            rarity_color: safe_color,
            price: price.clamp(0, MAX_VENDOR_CREDITS_CAP as i32),
            currency_symbol: currency_symbol.into(),
            featured,
            sold_out,
            affordable,
        }
    }
}

/// Plain-data view of the open vendor overlay sent over [`crate::sim::Snapshot::vendor_ui`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorOverlayView {
    pub vendor_name: String,
    pub shop_kind_label: String,
    pub tab: VendorTab,
    pub selected_index: usize,
    pub player_money: u32,
    pub countdown_text: String,
    pub featured: Option<VendorRowView>,
    pub rows: Vec<VendorRowView>,
    pub toast: Option<String>,
    pub toast_is_error: bool,
}

impl VendorOverlayView {
    /// Constructs a synthetic vendor overlay view for integration tests and host fixtures.
    #[allow(clippy::too_many_arguments)]
    pub fn synthetic(
        vendor_name: impl Into<String>,
        shop_kind_label: impl Into<String>,
        tab: VendorTab,
        selected_index: usize,
        player_money: u32,
        countdown_text: impl Into<String>,
        featured: Option<VendorRowView>,
        rows: Vec<VendorRowView>,
    ) -> Self {
        Self {
            vendor_name: vendor_name.into(),
            shop_kind_label: shop_kind_label.into(),
            tab,
            selected_index,
            player_money,
            countdown_text: countdown_text.into(),
            featured,
            rows,
            toast: None,
            toast_is_error: false,
        }
    }
}

/// Exact multi-pool quote returned by [`VendorsState::refill_all_ammo_quote`] for a machine's
/// **Refill All Ammo** button (**UNVERIFIED** host convenience helper).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorRefillAllQuote {
    pub pools_missing: usize,
    pub packs_to_buy: u32,
    pub total_cost: u32,
    pub affordable_packs: u32,
    pub affordable_cost: u32,
    pub all_full: bool,
    pub can_afford_all: bool,
}

/// Player context passed into vendor buy/sell confirmation so transactions validate live wallet, Eridium, ammo,
/// health, Maya's 4-slot loadout, and backpack inventory cleanly.
pub struct VendorTransactionContext<'a> {
    pub player_money: &'a mut u32,
    pub player_eridium: &'a mut u32,
    pub player_health: &'a mut f32,
    pub player_max_health: f32,
    pub ammo_reserves: &'a mut [i32; 6],
    pub ammo_caps: &'a [i32; 6],
    pub loadout: Option<&'a mut crate::loadout::PlayLoadout>,
    pub inventory: Option<&'a mut InventoryState>,
}

/// Outcome of confirming a buy or sell action inside the open vendor overlay.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorConfirmOutcome {
    pub audio_cue: WorldAudioCue,
    pub toast: String,
    pub succeeded: bool,
    /// True when Maya's 4-slot loadout changed (bought weapon equipped or weapon sold) and 3D visuals must sync.
    pub loadout_changed: bool,
    /// Optional newly equipped active weapon family when ammo/weapon changed.
    pub ammo_family_refilled: Option<WeaponFamily>,
    /// True when player health was restored.
    pub health_changed: bool,
}

/// Per-machine pool metadata retained so `step(dt)` shop restocks can re-roll real BL2 `ItemPool` attachments
/// when `VendorsState` was constructed with [`VendorsState::from_map_view_with_pools`].
#[derive(Debug, Clone)]
struct MachinePoolSpec {
    level_name: String,
    machine: Machine,
    featured_stage: Option<i32>,
    featured_awesome_level: Option<i32>,
}

/// Restock configuration stored on [`VendorsState`] when constructed with [`VendorsState::from_map_view_with_pools`].
#[derive(Debug, Clone)]
struct VendorPoolRestockState {
    cooked_dir: PathBuf,
    base_seed: u32,
    level_names: Vec<String>,
    machine_specs: Vec<Option<MachinePoolSpec>>,
}

/// Type alias for [`VendorsState`] (`VendorState` convenience name).
pub type VendorState = VendorsState;

/// Interactive Sanctuary vending machine controller owned by [`crate::play::PlayWorld`].
#[derive(Debug, Clone)]
pub struct VendorsState {
    machines: Vec<VendorMachine>,
    /// Optional package-rolled [`GearItem`] parallel to `machines[m_idx].stock[row_idx]`, preserving real stats,
    /// manufacturer, rarity, element, `fun_stats_markup`, and 3D `GearVisualSpec` for non-weapon vendor gear rows
    /// without altering `VendorItemKind` (preserving intra-crate exhaustive matches in `play.rs`).
    rolled_gear: Vec<Vec<Option<GearItem>>>,
    /// Per-machine pool rolling telemetry parallel to `machines`.
    pool_summaries: Vec<PoolRollSummary>,
    /// Recently sold weapons and gear items (newest first, capped at [`MAX_BUY_BACK_ENTRIES`]) priced at exact
    /// `MonetaryValue` with no shop markup.
    buy_back: Vec<BuyBackEntry>,
    /// Optional pool-restock configuration so 20-minute shop restocks re-roll real BL2 `ItemPool`s.
    pool_restock: Option<VendorPoolRestockState>,
    weapon_pool: Vec<LoadoutSlot>,
    minutes_between_resets: f32,
    reset_state: ShopResetState,
    item_level: i32,
    aimed: Option<usize>,
    active_prompt: Option<String>,
    open_machine: Option<usize>,
    tab: VendorTab,
    page: VendorPage,
    selected_index: usize,
    toast: Option<(String, bool, f32)>,
    /// Active `[PgUp]` / `[PgDn]` sort mode (`Type` -> `Rarity` -> `Value` -> `Level` -> `Manufacturer`; `UNVERIFIED`).
    sort_mode: VendorSortMode,
    /// True once the player or caller explicitly invokes sort cycling/selection (keeps raw default order untouched
    /// for backwards compatibility until sort is requested).
    sort_applied: bool,
    /// True while `[E]` side-by-side Compare Mode is open (`UNVERIFIED`).
    compare_active: bool,
    /// Currently compared equipped slot index (`0..4` for weapons, `4..8` for Shield/GrenadeMod/ClassMod/Relic).
    compare_equipped_slot: usize,
    /// True while `[F]` 3D item inspection mode is open (`UNVERIFIED`).
    inspect_active: bool,
    /// 3D Inspect turntable yaw angle in degrees (`0.0..360.0`; `UNVERIFIED`).
    inspect_yaw_deg: f32,
    /// 3D Inspect turntable pitch angle in degrees (`-70.0..=70.0`; `UNVERIFIED`).
    inspect_pitch_deg: f32,
    /// 3D Inspect camera zoom multiplier (`0.6..=2.0`; `UNVERIFIED`).
    inspect_zoom: f32,
    /// Active inspected 3D item descriptor exposed to `play/drawer.rs` / `inventory_scene.rs` (`UNVERIFIED`).
    inspect_target: Option<VendorInspectTarget>,
    /// Optional decoded 3D `Skel_WeaponVendingMachine` mesh + per-kind cooked MIC textures (`UNVERIFIED`).
    visuals: VendorVisualAssets,
}

impl Default for VendorsState {
    fn default() -> Self {
        Self::empty()
    }
}

impl VendorsState {
    pub fn empty() -> Self {
        Self {
            machines: Vec::new(),
            rolled_gear: Vec::new(),
            pool_summaries: Vec::new(),
            buy_back: Vec::new(),
            pool_restock: None,
            weapon_pool: Vec::new(),
            minutes_between_resets: DEFAULT_RESET_MINUTES,
            reset_state: ShopResetState::new(DEFAULT_RESET_MINUTES),
            item_level: DEFAULT_VENDOR_LEVEL,
            aimed: None,
            active_prompt: None,
            open_machine: None,
            tab: VendorTab::Buy,
            page: VendorPage::Buy,
            selected_index: 0,
            toast: None,
            sort_mode: VendorSortMode::Type,
            sort_applied: false,
            compare_active: false,
            compare_equipped_slot: 0,
            inspect_active: false,
            inspect_yaw_deg: 0.0,
            inspect_pitch_deg: 0.0,
            inspect_zoom: VENDOR_INSPECT_ZOOM_DEFAULT,
            inspect_target: None,
            visuals: VendorVisualAssets::default(),
        }
    }

    /// Loads every vending machine from `map_view.machines()` (`ow_mission::vendors::MapView`), reads
    /// `MinutesBetweenShopResets`, and rolls initial BL2 stock for each machine using `Markup::SANCTUARY_LIVE`
    /// and rolled BL2 weapons from `weapon_pool`.
    pub fn from_map_view(map_view: &MapView, item_level: i32, weapon_pool: Vec<LoadoutSlot>) -> Self {
        let minutes = map_view
            .minutes_between_resets()
            .ok()
            .filter(|m| m.is_finite() && *m > 0.0)
            .map(|m| m as f32)
            .unwrap_or(DEFAULT_RESET_MINUTES);
        let level = item_level.clamp(1, 80);
        let mut machines = Vec::new();
        let mut rolled_gear = Vec::new();
        let mut pool_summaries = Vec::new();
        for (lvl_idx, mread) in collect_map_view_machines(map_view) {
            let MachineRead::Machine(m) = mread else {
                continue;
            };
            let Some(lvl) = map_view.levels.get(lvl_idx) else {
                continue;
            };
            let Ok(Some(pv)) = lvl.props(&m.point) else {
                continue;
            };
            let Some(location) = read_pv_location(&pv) else {
                continue;
            };
            let rotation = read_pv_rotation(&pv);
            let machine = build_vendor_machine(&m, location, rotation, level, 0, &weapon_pool);
            rolled_gear.push(vec![None; machine.stock.len()]);
            pool_summaries.push(PoolRollSummary {
                rolled_from_pools: false,
                fallback_count: machine.stock.len(),
                ..PoolRollSummary::default()
            });
            machines.push(machine);
        }
        Self {
            machines,
            rolled_gear,
            pool_summaries,
            buy_back: Vec::new(),
            pool_restock: None,
            weapon_pool,
            minutes_between_resets: minutes,
            reset_state: ShopResetState::new(minutes),
            item_level: level,
            aimed: None,
            active_prompt: None,
            open_machine: None,
            tab: VendorTab::Buy,
            page: VendorPage::Buy,
            selected_index: 0,
            toast: None,
            sort_mode: VendorSortMode::Type,
            sort_applied: false,
            compare_active: false,
            compare_equipped_slot: 0,
            inspect_active: false,
            inspect_yaw_deg: 0.0,
            inspect_pitch_deg: 0.0,
            inspect_zoom: VENDOR_INSPECT_ZOOM_DEFAULT,
            inspect_target: None,
            visuals: VendorVisualAssets::default(),
        }
    }

    /// Loads every vending machine from `map_view.machines()` and rolls real BL2 stock through
    /// `ow_mission::vendors::generate_inventory` (`ParityMode::Off`) against each machine's `Inventory` and
    /// `FeaturedItem` attachment pools from `map_view` (**UNVERIFIED** in the running game).
    ///
    /// - Weapon drops roll their dropped `WeaponBalanceDefinition` directly from `cooked_dir` (falling back to
    ///   `fallback_weapon_pool` only when a dropped balance is not loaded in `cooked_dir`).
    /// - Non-weapon gear drops (Shields, Grenade Mods, Class Mods, Relics) roll their dropped balance via
    ///   [`crate::gear_visuals::roll_gear_balance`] into full [`GearItem`]s (real stats, manufacturer, rarity,
    ///   `fun_stats_markup`, and 3D `GearVisualSpec`), stored in [`VendorsState::rolled_gear_for`] and delivered
    ///   verbatim to Maya's backpack on purchase.
    /// - Ammo and Health drops map to live-confirmed `VENDORS.md` §6 pack sizes/costs, while guaranteeing Ammo Dump
    ///   keeps all 6 standard ammo rows, Dr. Zed keeps `Health Now!`, and Crazy Earl's Black Market keeps its
    ///   Eridium SDU stock intact.
    pub fn from_map_view_with_pools(
        map_view: &MapView,
        cooked_dir: &Path,
        item_level: i32,
        seed: u32,
        fallback_weapon_pool: Vec<LoadoutSlot>,
    ) -> Self {
        Self::from_map_view_with_pools_and_context(
            map_view,
            cooked_dir,
            item_level,
            seed,
            fallback_weapon_pool,
            None,
            None,
        )
    }

    /// Same as [`Self::from_map_view_with_pools`], optionally reusing a caller-supplied [`PackageStore`]
    /// (e.g. `defs.packages().preview_clone()`) and/or [`WeaponEvaluator`] so startup does not repeat full
    /// `CookedPCConsole` `DefStore` / `WeaponEvaluator` scans (lane PERF-FAST-LOAD-RAM, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn from_map_view_with_pools_and_context(
        map_view: &MapView,
        cooked_dir: &Path,
        item_level: i32,
        seed: u32,
        fallback_weapon_pool: Vec<LoadoutSlot>,
        shared_store: Option<PackageStore>,
        mut external_evaluator: Option<&mut WeaponEvaluator>,
    ) -> Self {
        let minutes = map_view
            .minutes_between_resets()
            .ok()
            .filter(|m| m.is_finite() && *m > 0.0)
            .map(|m| m as f32)
            .unwrap_or(DEFAULT_RESET_MINUTES);
        let level = item_level.clamp(1, 80);
        let level_names: Vec<String> = map_view.levels.iter().map(|l| l.name.clone()).collect();
        let (cooked, _) = resolve_cooked_and_content_root(cooked_dir);
        let include_dlc = level_names_need_dlc_startup(&cooked, &level_names);
        let visuals_store = shared_store.as_ref().map(PackageStore::preview_clone);
        let mut ctx = VendorPoolRollSession::open_with_options(
            cooked_dir,
            &level_names,
            include_dlc,
            shared_store,
        );

        let mut machines = Vec::new();
        let mut rolled_gear = Vec::new();
        let mut pool_summaries = Vec::new();
        let mut machine_specs = Vec::new();

        for (lvl_idx, mread) in collect_map_view_machines(map_view) {
            let MachineRead::Machine(m) = mread else {
                continue;
            };
            let Some(lvl) = map_view.levels.get(lvl_idx) else {
                continue;
            };
            let Ok(Some(pv)) = lvl.props(&m.point) else {
                continue;
            };
            let Some(location) = read_pv_location(&pv) else {
                continue;
            };
            let rotation = read_pv_rotation(&pv);
            let machine_idx = machines.len();
            let (featured_stage, featured_awesome_level) = read_featured_overrides(lvl, &m);
            let roll_seed = machine_roll_seed(seed, machine_idx, 0);

            let (stock, gear_sidecar, summary) = roll_machine_stock_from_pools(
                &m,
                &lvl.pools,
                ctx.as_mut(),
                external_evaluator.as_deref_mut(),
                cooked_dir,
                level,
                roll_seed,
                featured_stage,
                featured_awesome_level,
                &fallback_weapon_pool,
            );

            let affine = FramePlacement::new(location, rotation, 1.0, [1.0; 3])
                .affine()
                .unwrap_or(crate::frame::Affine::IDENTITY);
            let (world_min, world_max) = transform_aabb(VENDOR_LOCAL_MIN, VENDOR_LOCAL_MAX, &affine);
            machines.push(VendorMachine {
                id: m.id.clone(),
                point: m.point.clone(),
                kind: m.kind,
                display_name: vendor_display_name(m.kind).to_string(),
                location,
                rotation,
                world_min,
                world_max,
                stock,
                restock_count: 0,
            });
            rolled_gear.push(gear_sidecar);
            pool_summaries.push(summary);
            machine_specs.push(Some(MachinePoolSpec {
                level_name: lvl.name.clone(),
                machine: *m,
                featured_stage,
                featured_awesome_level,
            }));
        }

        // Release all temporary RollData / Registry / DefStore / WeaponEvaluator buffers immediately.
        drop(ctx);

        let mut visuals = VendorVisualAssets::default();
        if let Some(store) = visuals_store.as_ref() {
            load_vendor_visuals_from_store(store, &level_names, &cooked, &mut visuals);
        }

        Self {
            machines,
            rolled_gear,
            pool_summaries,
            buy_back: Vec::new(),
            pool_restock: Some(VendorPoolRestockState {
                cooked_dir: cooked_dir.to_path_buf(),
                base_seed: seed,
                level_names,
                machine_specs,
            }),
            weapon_pool: fallback_weapon_pool,
            minutes_between_resets: minutes,
            reset_state: ShopResetState::new(minutes),
            item_level: level,
            aimed: None,
            active_prompt: None,
            open_machine: None,
            tab: VendorTab::Buy,
            page: VendorPage::Buy,
            selected_index: 0,
            toast: None,
            sort_mode: VendorSortMode::Type,
            sort_applied: false,
            compare_active: false,
            compare_equipped_slot: 0,
            inspect_active: false,
            inspect_yaw_deg: 0.0,
            inspect_pitch_deg: 0.0,
            inspect_zoom: VENDOR_INSPECT_ZOOM_DEFAULT,
            inspect_target: None,
            visuals,
        }
    }

    /// Constructs a vendor state directly from caller-supplied machines (for deterministic synthetic tests).
    pub fn from_machines(
        machines: Vec<VendorMachine>,
        minutes_between_resets: f32,
        item_level: i32,
        weapon_pool: Vec<LoadoutSlot>,
    ) -> Self {
        let minutes = if minutes_between_resets.is_finite() && minutes_between_resets > 0.0 {
            minutes_between_resets
        } else {
            DEFAULT_RESET_MINUTES
        };
        let rolled_gear = machines.iter().map(|m| vec![None; m.stock.len()]).collect();
        let pool_summaries = machines
            .iter()
            .map(|m| PoolRollSummary {
                rolled_from_pools: false,
                fallback_count: m.stock.len(),
                ..PoolRollSummary::default()
            })
            .collect();
        Self {
            machines,
            rolled_gear,
            pool_summaries,
            buy_back: Vec::new(),
            pool_restock: None,
            weapon_pool,
            minutes_between_resets: minutes,
            reset_state: ShopResetState::new(minutes),
            item_level: item_level.clamp(1, 80),
            aimed: None,
            active_prompt: None,
            open_machine: None,
            tab: VendorTab::Buy,
            page: VendorPage::Buy,
            selected_index: 0,
            toast: None,
            sort_mode: VendorSortMode::Type,
            sort_applied: false,
            compare_active: false,
            compare_equipped_slot: 0,
            inspect_active: false,
            inspect_yaw_deg: 0.0,
            inspect_pitch_deg: 0.0,
            inspect_zoom: VENDOR_INSPECT_ZOOM_DEFAULT,
            inspect_target: None,
            visuals: VendorVisualAssets::default(),
        }
    }

    pub fn len(&self) -> usize {
        self.machines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.machines.is_empty()
    }

    pub fn machines(&self) -> &[VendorMachine] {
        &self.machines
    }

    pub fn aimed_index(&self) -> Option<usize> {
        self.aimed
    }

    pub fn active_prompt(&self) -> Option<&str> {
        self.active_prompt.as_deref()
    }

    pub fn is_open(&self) -> bool {
        self.open_machine.is_some()
    }

    pub fn open_machine_index(&self) -> Option<usize> {
        self.open_machine
    }

    pub fn tab(&self) -> VendorTab {
        self.tab
    }

    /// Full 3-tab vendor page (`Buy`, `Sell`, or `BuyBack`).
    pub fn page(&self) -> VendorPage {
        self.page
    }

    /// Returns `true` when the Buy Back tab is active.
    pub fn is_buy_back_tab(&self) -> bool {
        self.page == VendorPage::BuyBack
    }

    /// Recently sold items available on the Buy Back tab (newest first, capped at [`MAX_BUY_BACK_ENTRIES`]).
    pub fn buy_back_entries(&self) -> &[BuyBackEntry] {
        &self.buy_back
    }

    /// Per-machine pool rolling telemetry for machine `machine_idx`.
    pub fn pool_roll_summary(&self, machine_idx: usize) -> Option<&PoolRollSummary> {
        self.pool_summaries.get(machine_idx)
    }

    /// Pool rolling telemetry for all machines (parallel to [`VendorsState::machines`]).
    pub fn pool_roll_summaries(&self) -> &[PoolRollSummary] {
        &self.pool_summaries
    }

    /// Returns the package-rolled [`GearItem`] backing `(machine_idx, stock_idx)` when present (real stats,
    /// manufacturer, rarity, `fun_stats_markup`, and 3D `GearVisualSpec`).
    pub fn rolled_gear_for(&self, machine_idx: usize, stock_idx: usize) -> Option<&GearItem> {
        self.rolled_gear
            .get(machine_idx)
            .and_then(|rows| rows.get(stock_idx))
            .and_then(|slot| slot.as_ref())
    }

    /// Attaches or replaces the package-rolled [`GearItem`] backing `(machine_idx, stock_idx)` (used by tests and
    /// integration wiring). Returns `false` if either index is out of bounds.
    pub fn set_rolled_gear(&mut self, machine_idx: usize, stock_idx: usize, gear: GearItem) -> bool {
        let Some(machine) = self.machines.get(machine_idx) else {
            return false;
        };
        if stock_idx >= machine.stock.len() {
            return false;
        }
        if self.rolled_gear.len() <= machine_idx {
            self.rolled_gear.resize_with(self.machines.len(), Vec::new);
        }
        let rows = &mut self.rolled_gear[machine_idx];
        if rows.len() < machine.stock.len() {
            rows.resize(machine.stock.len(), None);
        }
        rows[stock_idx] = Some(gear);
        true
    }

    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    /// Current item level used when restocking machines (`1..=80`).
    pub const fn item_level(&self) -> i32 {
        self.item_level
    }

    /// Updates the item level used on subsequent shop restocks (clamped to `1..=80`).
    pub fn set_item_level(&mut self, level: i32) {
        self.item_level = level.clamp(1, 80);
    }

    pub fn seconds_until_reset(&self) -> f32 {
        self.reset_state.seconds_until_reset
    }

    pub fn reset_interval_seconds(&self) -> f32 {
        reset_interval_seconds(self.minutes_between_resets)
    }

    /// Updates wall-occluded aim targeting within [`VENDOR_INTERACT_DISTANCE`] (`350 uu`), returning the aimed
    /// machine index and `"[E] SHOP"` prompt (`docs/verification/CONTROLS.md:156`).
    pub fn update_aim(
        &mut self,
        world: &CollisionWorld,
        eye: V3,
        rotation: Rotator,
    ) -> Option<(usize, String)> {
        if self.machines.is_empty() || !eye.iter().all(|c| c.is_finite()) {
            self.aimed = None;
            self.active_prompt = None;
            return None;
        }
        let [fwd, _, _] = rotator_axes(rotation);
        let mut best_ray: Option<(f64, usize)> = None;
        let mut best_cone: Option<(f64, usize)> = None;

        for (idx, m) in self.machines.iter().enumerate() {
            if !m.world_min.iter().all(|v| v.is_finite())
                || !m.world_max.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let min_b = [
                f64::from(m.world_min[0].min(m.world_max[0])),
                f64::from(m.world_min[1].min(m.world_max[1])),
                f64::from(m.world_min[2].min(m.world_max[2])),
            ];
            let max_b = [
                f64::from(m.world_min[0].max(m.world_max[0])),
                f64::from(m.world_min[1].max(m.world_max[1])),
                f64::from(m.world_min[2].max(m.world_max[2])),
            ];
            let lo = [
                min_b[0] - VENDOR_AIM_PAD,
                min_b[1] - VENDOR_AIM_PAD,
                min_b[2] - VENDOR_AIM_PAD,
            ];
            let hi = [
                max_b[0] + VENDOR_AIM_PAD,
                max_b[1] + VENDOR_AIM_PAD,
                max_b[2] + VENDOR_AIM_PAD,
            ];
            let center = [
                0.5 * (min_b[0] + max_b[0]),
                0.5 * (min_b[1] + max_b[1]),
                0.5 * (min_b[2] + max_b[2]),
            ];

            if let Some(dist) = ray_aabb_distance(eye, fwd, lo, hi, VENDOR_INTERACT_DISTANCE) {
                let inside_ok = if dist <= 1e-4 {
                    facing_toward(eye, fwd, center)
                } else {
                    true
                };
                if inside_ok {
                    let target_pt = if dist > 1e-4 {
                        [eye[0] + fwd[0] * dist, eye[1] + fwd[1] * dist, eye[2] + fwd[2] * dist]
                    } else {
                        center
                    };
                    if !is_occluded_by_wall(world, eye, target_pt, None)
                        && best_ray.is_none_or(|(best_d, _)| dist < best_d)
                    {
                        best_ray = Some((dist, idx));
                    }
                    continue;
                }
            }

            let closest = [
                eye[0].clamp(min_b[0], max_b[0]),
                eye[1].clamp(min_b[1], max_b[1]),
                eye[2].clamp(min_b[2], max_b[2]),
            ];
            let dx = closest[0] - eye[0];
            let dy = closest[1] - eye[1];
            let dz = closest[2] - eye[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq <= VENDOR_INTERACT_DISTANCE * VENDOR_INTERACT_DISTANCE && dist_sq > 1e-6 {
                let dist = sqrt_f64(dist_sq);
                let cos_angle = (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist;
                if cos_angle >= AIM_CONE_COS_MIN
                    && !is_occluded_by_wall(world, eye, closest, None)
                    && best_cone.is_none_or(|(best_d, _)| dist < best_d)
                {
                    best_cone = Some((dist, idx));
                }
            }
        }

        let winner = best_ray.or(best_cone).map(|(_, idx)| idx);
        self.aimed = winner;
        self.active_prompt = winner.map(|idx| self.machines[idx].prompt_text());
        winner.map(|idx| (idx, self.machines[idx].prompt_text()))
    }

    /// Returns the default Buy-tab cursor index for `machine_idx`: the first non-featured `SHOP`
    /// shelf row (live-confirmed 2026-12-12 `04_real_vendor_ammo_buy.png` &
    /// `05_real_vendor_weapons_buy.png`), falling back to `0` when every row is featured or stock is
    /// empty.
    fn default_buy_selected_index(&self, machine_idx: usize) -> usize {
        let Some(machine) = self.machines.get(machine_idx) else {
            return 0;
        };
        let order = self.sorted_buy_indices(machine_idx);
        order
            .iter()
            .position(|&raw_idx| machine.stock.get(raw_idx).is_some_and(|item| !item.featured))
            .unwrap_or(0)
    }

    /// Opens the currently aimed vending machine overlay, resetting cursor & tab to BUY.
    pub fn open_aimed(&mut self) -> Option<WorldAudioCue> {
        let idx = self.aimed?;
        self.open_index(idx)
    }

    /// Opens vending machine `idx`, highlighting the first non-featured `SHOP` shelf row when one
    /// exists (falling back to `0`).
    pub fn open_index(&mut self, idx: usize) -> Option<WorldAudioCue> {
        if idx >= self.machines.len() {
            return None;
        }
        self.open_machine = Some(idx);
        self.tab = VendorTab::Buy;
        self.page = VendorPage::Buy;
        self.selected_index = self.default_buy_selected_index(idx);
        self.toast = None;
        self.compare_active = false;
        self.inspect_active = false;
        self.inspect_target = None;
        self.inspect_yaw_deg = 0.0;
        self.inspect_pitch_deg = 0.0;
        self.inspect_zoom = VENDOR_INSPECT_ZOOM_DEFAULT;
        Some(WorldAudioCue::VendorOpen)
    }

    /// Closes the open vending machine overlay, exiting Compare and 3D Inspect sub-modes cleanly.
    pub fn close(&mut self) -> Option<WorldAudioCue> {
        if self.open_machine.take().is_some() {
            self.toast = None;
            self.compare_active = false;
            self.inspect_active = false;
            self.inspect_target = None;
            Some(WorldAudioCue::VendorClose)
        } else {
            None
        }
    }

    /// Handles `[Esc]` with BL2's layered cancel hierarchy (`UNVERIFIED`): exits `[F]` 3D Inspect
    /// first, then `[E]` Compare mode, and closes the vendor only when neither sub-mode is active.
    pub fn handle_escape(&mut self) -> VendorEscapeAction {
        if !self.is_open() {
            return VendorEscapeAction::AlreadyClosed;
        }
        if self.inspect_active {
            self.inspect_active = false;
            self.inspect_target = None;
            return VendorEscapeAction::ExitedInspect;
        }
        if self.compare_active {
            self.compare_active = false;
            return VendorEscapeAction::ExitedCompare;
        }
        match self.close() {
            Some(cue) => VendorEscapeAction::ClosedVendor(cue),
            None => VendorEscapeAction::AlreadyClosed,
        }
    }

    /// Toggles between BUY and SELL tabs while the overlay is open, resetting cursor to row 0 of
    /// the active list (first non-featured `SHOP` row on `Buy`).
    ///
    /// Keeps 2-tab `Buy <-> Sell` toggling intact for existing callers/tests; use [`VendorsState::cycle_tab`] or
    /// [`VendorsState::set_page`] for full 3-tab `Buy <-> Sell <-> BuyBack` navigation.
    pub fn toggle_tab(&mut self) {
        let Some(m_idx) = self.open_machine else {
            return;
        };
        let next = match self.page {
            VendorPage::Buy => VendorPage::Sell,
            VendorPage::Sell | VendorPage::BuyBack => VendorPage::Buy,
        };
        self.page = next;
        self.tab = next.as_legacy_tab();
        self.compare_active = false;
        self.inspect_active = false;
        self.inspect_target = None;
        self.selected_index = match next {
            VendorPage::Buy => self.default_buy_selected_index(m_idx),
            VendorPage::Sell | VendorPage::BuyBack => 0,
        };
    }

    /// Directly selects a legacy 2-tab [`VendorTab`] (`Buy` or `Sell`) while open, resetting cursor
    /// to row 0 of the active list (first non-featured `SHOP` row on `Buy`).
    pub fn set_tab(&mut self, tab: VendorTab) {
        let Some(m_idx) = self.open_machine else {
            return;
        };
        self.tab = tab;
        self.page = match tab {
            VendorTab::Buy => VendorPage::Buy,
            VendorTab::Sell => VendorPage::Sell,
        };
        self.compare_active = false;
        self.inspect_active = false;
        self.inspect_target = None;
        self.selected_index = match self.page {
            VendorPage::Buy => self.default_buy_selected_index(m_idx),
            VendorPage::Sell | VendorPage::BuyBack => 0,
        };
    }

    /// Directly selects a 3-tab [`VendorPage`] (`Buy`, `Sell`, or `BuyBack`) while open, resetting
    /// cursor to row 0 of the active list (first non-featured `SHOP` row on `Buy`).
    pub fn set_page(&mut self, page: VendorPage) {
        let Some(m_idx) = self.open_machine else {
            return;
        };
        self.page = page;
        self.tab = page.as_legacy_tab();
        self.compare_active = false;
        self.inspect_active = false;
        self.inspect_target = None;
        self.selected_index = match page {
            VendorPage::Buy => self.default_buy_selected_index(m_idx),
            VendorPage::Sell | VendorPage::BuyBack => 0,
        };
    }

    /// Cycles across all 3 vendor tabs (`Buy -> Sell -> BuyBack -> Buy`) by `delta` while open, resetting cursor
    /// to row 0.
    pub fn cycle_tab(&mut self, delta: i32) {
        if !self.is_open() || delta == 0 {
            return;
        }
        const PAGES: [VendorPage; 3] = [VendorPage::Buy, VendorPage::Sell, VendorPage::BuyBack];
        let cur = match self.page {
            VendorPage::Buy => 0i64,
            VendorPage::Sell => 1i64,
            VendorPage::BuyBack => 2i64,
        };
        let next_idx = (cur + i64::from(delta)).rem_euclid(PAGES.len() as i64) as usize;
        self.set_page(PAGES[next_idx]);
    }

    /// Moves the selection cursor by `delta` (`-1` up, `+1` down) with wrap-around across active tab rows.
    /// Ignored while `[F]` 3D Inspect mode is active so inspecting an item never silently changes selection.
    pub fn move_selection(&mut self, delta: i32, loadout_len: usize) {
        if self.inspect_active {
            return;
        }
        let count = self.active_row_count(loadout_len);
        if count == 0 || delta == 0 {
            self.selected_index = 0;
            return;
        }
        let n = count as i64;
        let next = (self.selected_index as i64 + i64::from(delta)).rem_euclid(n) as usize;
        self.selected_index = next;
    }

    fn active_row_count(&self, loadout_len: usize) -> usize {
        let Some(idx) = self.open_machine else {
            return 0;
        };
        match self.page {
            VendorPage::Buy => self.machines.get(idx).map_or(0, |m| m.stock.len()),
            VendorPage::Sell => loadout_len,
            VendorPage::BuyBack => self.buy_back.len(),
        }
    }

    /// Confirms the selected BUY, SELL, or BUY BACK action, mutating wallet, ammo, health, backpack, or Maya's
    /// 4-slot loadout.
    pub fn confirm(&mut self, ctx: &mut VendorTransactionContext<'_>) -> Option<VendorConfirmOutcome> {
        let m_idx = self.open_machine?;
        if m_idx >= self.machines.len() {
            return None;
        }
        match self.page {
            VendorPage::Buy => self.confirm_buy(m_idx, ctx),
            VendorPage::Sell => self.confirm_sell(ctx),
            VendorPage::BuyBack => self.confirm_buy_back(ctx),
        }
    }

    fn confirm_buy(
        &mut self,
        m_idx: usize,
        ctx: &mut VendorTransactionContext<'_>,
    ) -> Option<VendorConfirmOutcome> {
        let order = self.sorted_buy_indices(m_idx);
        if order.is_empty() {
            return None;
        }
        let display_idx = self.selected_index.min(order.len() - 1);
        let idx = order[display_idx];
        let rolled_gear_for_row = self.rolled_gear_for(m_idx, idx).cloned();
        let machine = self.machines.get_mut(m_idx)?;
        let item = &mut machine.stock[idx];

        if item.sold_out {
            let msg = "SOLD OUT".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        if item.price < 0 {
            let msg = "INVALID PRICE".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        if let VendorItemKind::EridiumPreview { .. } = &item.kind {
            let msg = "NEED ERIDIUM (SDU PREVIEW)".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        if let VendorItemKind::BackpackSdu { extra_slots, .. } = &item.kind {
            let cost = u32::try_from(item.price.max(0)).unwrap_or(u32::MAX);
            let Some(inv) = ctx.inventory.as_mut() else {
                let msg = "INVENTORY UNAVAILABLE".to_string();
                self.set_toast(&msg, true);
                return Some(VendorConfirmOutcome {
                    audio_cue: WorldAudioCue::VendorDenied,
                    toast: msg,
                    succeeded: false,
                    loadout_changed: false,
                    ammo_family_refilled: None,
                    health_changed: false,
                });
            };
            if inv.capacity() >= MAX_BACKPACK_CAPACITY {
                item.sold_out = true;
                let msg = "MAX BACKPACK CAPACITY".to_string();
                self.set_toast(&msg, true);
                return Some(VendorConfirmOutcome {
                    audio_cue: WorldAudioCue::VendorDenied,
                    toast: msg,
                    succeeded: false,
                    loadout_changed: false,
                    ammo_family_refilled: None,
                    health_changed: false,
                });
            }
            if *ctx.player_eridium < cost {
                let msg = "INSUFFICIENT ERIDIUM".to_string();
                self.set_toast(&msg, true);
                return Some(VendorConfirmOutcome {
                    audio_cue: WorldAudioCue::VendorDenied,
                    toast: msg,
                    succeeded: false,
                    loadout_changed: false,
                    ammo_family_refilled: None,
                    health_changed: false,
                });
            }
            *ctx.player_eridium -= cost;
            let gained = inv.upgrade_capacity(*extra_slots);
            let new_cap = inv.capacity();
            if new_cap >= MAX_BACKPACK_CAPACITY {
                item.sold_out = true;
            }
            let msg = format!("BACKPACK UPGRADED +{gained} (CAP {new_cap})");
            self.set_toast(&msg, false);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorBuy,
                toast: msg,
                succeeded: true,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        // Validate in BL2's `WillowVendingMachineBase.GetItemStatus` order (`ow-mission/src/vendors.rs`):
        //   1. Backpack capacity for equippable weapons/gear
        //   2. Currency on hand (`price > GetCurrencyOnHand`)
        //   3. Immediate-use pool constraints (`AmmoFull` / `HealthFull`)
        let is_grenade_ammo_row = item.title.to_ascii_lowercase().contains("grenade");
        match &item.kind {
            VendorItemKind::Weapon { .. } => {
                if let Some(inv) = ctx.inventory.as_ref() {
                    let has_open_equipped_slot = ctx
                        .loadout
                        .as_ref()
                        .is_some_and(|lo| lo.slots.len() < MAX_LOADOUT_SLOTS);
                    if !has_open_equipped_slot && inv.is_full() {
                        let msg = "BACKPACK FULL".to_string();
                        self.set_toast(&msg, true);
                        return Some(VendorConfirmOutcome {
                            audio_cue: WorldAudioCue::VendorDenied,
                            toast: msg,
                            succeeded: false,
                            loadout_changed: false,
                            ammo_family_refilled: None,
                            health_changed: false,
                        });
                    }
                } else {
                    let has_open_equipped_slot = ctx
                        .loadout
                        .as_ref()
                        .is_some_and(|lo| lo.slots.len() < MAX_LOADOUT_SLOTS);
                    if !has_open_equipped_slot {
                        let msg = if ctx.loadout.is_some() {
                            "BACKPACK FULL".to_string()
                        } else {
                            "INVENTORY UNAVAILABLE".to_string()
                        };
                        self.set_toast(&msg, true);
                        return Some(VendorConfirmOutcome {
                            audio_cue: WorldAudioCue::VendorDenied,
                            toast: msg,
                            succeeded: false,
                            loadout_changed: false,
                            ammo_family_refilled: None,
                            health_changed: false,
                        });
                    }
                }
            }
            VendorItemKind::Gear { category, .. } => {
                match ctx.inventory.as_ref() {
                    Some(inv)
                        if (rolled_gear_for_row.is_some()
                            || GearSlotKind::from_category_hint(category).is_some())
                            && inv.is_full() =>
                    {
                        let msg = "BACKPACK FULL".to_string();
                        self.set_toast(&msg, true);
                        return Some(VendorConfirmOutcome {
                            audio_cue: WorldAudioCue::VendorDenied,
                            toast: msg,
                            succeeded: false,
                            loadout_changed: false,
                            ammo_family_refilled: None,
                            health_changed: false,
                        });
                    }
                    None => {
                        let msg = "INVENTORY UNAVAILABLE".to_string();
                        self.set_toast(&msg, true);
                        return Some(VendorConfirmOutcome {
                            audio_cue: WorldAudioCue::VendorDenied,
                            toast: msg,
                            succeeded: false,
                            loadout_changed: false,
                            ammo_family_refilled: None,
                            health_changed: false,
                        });
                    }
                    Some(_) => {}
                }
            }
            _ => {}
        }

        let price_u32 = u32::try_from(item.price.max(0)).unwrap_or(u32::MAX);
        let currency = item.currency;
        match currency {
            VendorCurrency::Credits => {
                if *ctx.player_money < price_u32 {
                    let msg = "INSUFFICIENT FUNDS".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
            }
            VendorCurrency::Eridium => {
                if *ctx.player_eridium < price_u32 {
                    let msg = "INSUFFICIENT ERIDIUM".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
            }
        }

        match &item.kind {
            VendorItemKind::Ammo { family, .. } => {
                if !is_grenade_ammo_row {
                    let fi = family_index(*family);
                    if ctx.ammo_reserves[fi] >= ctx.ammo_caps[fi] {
                        let msg = "AMMO FULL".to_string();
                        self.set_toast(&msg, true);
                        return Some(VendorConfirmOutcome {
                            audio_cue: WorldAudioCue::VendorDenied,
                            toast: msg,
                            succeeded: false,
                            loadout_changed: false,
                            ammo_family_refilled: None,
                            health_changed: false,
                        });
                    }
                }
            }
            VendorItemKind::Health { .. } => {
                if !ctx.player_health.is_finite()
                    || !ctx.player_max_health.is_finite()
                    || ctx.player_max_health <= 0.0
                    || *ctx.player_health >= ctx.player_max_health - 0.5
                {
                    let msg = "HEALTH FULL".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
            }
            _ => {}
        }

        // Deliver item cleanly first before finalizing funds/sold_out so zero cash loss or
        // item duplication can occur if storage rejects the insert.
        let title = item.title.clone();
        let rarity_name = item.rarity_name.clone();
        let item_level = u32::try_from(item.item_level.max(1)).unwrap_or(1);
        let monetary_value = item.monetary_value;
        let mut loadout_changed = false;
        let mut ammo_family_refilled = None;
        let mut health_changed = false;
        let mut delivery_failed: Option<&'static str> = None;
        let msg = match &item.kind {
            VendorItemKind::Ammo { family, amount } => {
                if !is_grenade_ammo_row {
                    let fi = family_index(*family);
                    let safe_amount = (*amount).max(1);
                    ctx.ammo_reserves[fi] = ctx.ammo_reserves[fi]
                        .saturating_add(safe_amount)
                        .min(ctx.ammo_caps[fi]);
                    ammo_family_refilled = Some(*family);
                }
                format!("BOUGHT {title}")
            }
            VendorItemKind::Health { heal_fraction } => {
                let frac = if heal_fraction.is_finite() {
                    heal_fraction.clamp(0.05, 1.0)
                } else {
                    0.25
                };
                let heal = (ctx.player_max_health * frac).max(1.0);
                *ctx.player_health = (*ctx.player_health + heal).min(ctx.player_max_health);
                health_changed = true;
                format!("HEALED +{} HP", heal.round() as i32)
            }
            VendorItemKind::Weapon { slot } => {
                let purchased = (**slot).clone();
                let delivered_to_backpack = if let Some(inv) = ctx.inventory.as_mut() {
                    if let Some(lo) = ctx.loadout.as_mut() {
                        if lo.slots.len() < MAX_LOADOUT_SLOTS {
                            let new_idx = lo.slots.len();
                            lo.slots.push(purchased);
                            inv.equipped_weapon_marks[new_idx] = ItemMark::None;
                            lo.select_slot(new_idx);
                            loadout_changed = true;
                            false
                        } else if inv.add_weapon_to_backpack(purchased).is_ok() {
                            true
                        } else {
                            delivery_failed = Some("BACKPACK FULL");
                            false
                        }
                    } else if inv.add_weapon_to_backpack(purchased).is_ok() {
                        true
                    } else {
                        delivery_failed = Some("BACKPACK FULL");
                        false
                    }
                } else if let Some(loadout) = ctx.loadout.as_mut()
                    && loadout.slots.len() < MAX_LOADOUT_SLOTS
                {
                    loadout.slots.push(purchased);
                    let new_idx = loadout.slots.len() - 1;
                    loadout.select_slot(new_idx);
                    loadout_changed = true;
                    false
                } else {
                    delivery_failed = Some("BACKPACK FULL");
                    false
                };
                if delivery_failed.is_none() && !item.infinite_stock {
                    item.sold_out = true;
                }
                if delivered_to_backpack {
                    format!("ADDED TO BACKPACK: {title}")
                } else {
                    format!("EQUIPPED {title}")
                }
            }
            VendorItemKind::Gear { category, description } => {
                let stored = if let Some(inv) = ctx.inventory.as_mut() {
                    if let Some(mut rolled) = rolled_gear_for_row {
                        rolled.id = 0;
                        inv.add_gear_to_backpack(rolled).is_ok()
                    } else if let Some(slot_kind) = GearSlotKind::from_category_hint(category) {
                        let id = inv.alloc_id();
                        let gear = gear_item_from_vendor(
                            id,
                            slot_kind,
                            &title,
                            &rarity_name,
                            item_level,
                            monetary_value,
                            description,
                        );
                        inv.add_gear_to_backpack(gear).is_ok()
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !stored {
                    delivery_failed = Some("BACKPACK FULL");
                } else if !item.infinite_stock {
                    item.sold_out = true;
                }
                if stored {
                    format!("ADDED TO BACKPACK: {title}")
                } else {
                    format!("BOUGHT {title}")
                }
            }
            VendorItemKind::BackpackSdu { .. } | VendorItemKind::EridiumPreview { .. } => {
                delivery_failed = Some("UNAVAILABLE");
                String::new()
            }
        };

        if let Some(err_msg) = delivery_failed {
            let msg = err_msg.to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        match currency {
            VendorCurrency::Credits => *ctx.player_money = ctx.player_money.saturating_sub(price_u32),
            VendorCurrency::Eridium => {
                *ctx.player_eridium = ctx.player_eridium.saturating_sub(price_u32)
            }
        }

        self.set_toast(&msg, false);
        Some(VendorConfirmOutcome {
            audio_cue: WorldAudioCue::VendorBuy,
            toast: msg,
            succeeded: true,
            loadout_changed,
            ammo_family_refilled,
            health_changed,
        })
    }

    fn confirm_sell(&mut self, ctx: &mut VendorTransactionContext<'_>) -> Option<VendorConfirmOutcome> {
        let entries = self.sorted_sell_entries(ctx.loadout.as_deref(), ctx.inventory.as_deref());
        let bp_len = ctx.inventory.as_ref().map_or(0, |inv| inv.backpack.len());
        let lo_len = ctx.loadout.as_ref().map_or(0, |lo| lo.slots.len());
        if entries.is_empty() {
            let msg = "NO ITEMS TO SELL".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        let display_idx = self.selected_index.min(entries.len() - 1);
        match entries[display_idx].source {
            VendorSellSource::Backpack(bp_idx) => {
                let inv = ctx.inventory.as_mut()?;
                let removed = inv.remove_backpack_at(bp_idx)?;
                let payout = sell_price(
                    removed.monetary_value().max(1),
                    i32::try_from(removed.level()).unwrap_or(i32::MAX).clamp(1, 80),
                )
                .unwrap_or(1);
                let cur_money_i32 = (*ctx.player_money).min(i32::MAX as u32) as i32;
                let new_money = capped_currency_amount(0, cur_money_i32.saturating_add(payout));
                *ctx.player_money = u32::try_from(new_money.max(0)).unwrap_or(*ctx.player_money);
                let remaining = inv.backpack.len() + lo_len;
                if self.selected_index >= remaining {
                    self.selected_index = remaining.saturating_sub(1);
                }
                let title = removed.title();
                match removed {
                    BackpackItem::Weapon { slot, .. } => self.record_buy_back_weapon(*slot, payout),
                    BackpackItem::Gear(gear) => self.record_buy_back_gear(gear, payout),
                }
                let msg = format!("SOLD {title} (+${payout})");
                self.set_toast(&msg, false);
                return Some(VendorConfirmOutcome {
                    audio_cue: WorldAudioCue::VendorSell,
                    toast: msg,
                    succeeded: true,
                    loadout_changed: false,
                    ammo_family_refilled: None,
                    health_changed: false,
                });
            }
            VendorSellSource::EquippedWeapon(eq_idx) => {
                let Some(loadout) = ctx.loadout.as_mut() else {
                    let msg = "NO WEAPONS TO SELL".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                };
                if loadout.slots.len() <= 1 {
                    let msg = "CANNOT SELL LAST WEAPON".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
                let eq_clamped = eq_idx.min(loadout.slots.len() - 1);
                let removed = loadout.slots.remove(eq_clamped);
                if let Some(inv) = ctx.inventory.as_mut() {
                    inv.remove_equipped_weapon_mark(eq_clamped);
                }
                if eq_clamped < loadout.active {
                    loadout.active = loadout.active.saturating_sub(1);
                } else if loadout.active >= loadout.slots.len() {
                    loadout.active = loadout.slots.len().saturating_sub(1);
                }
                let payout = sell_price(
                    removed.monetary_value.max(1),
                    i32::try_from(removed.level).unwrap_or(i32::MAX).clamp(1, 80),
                )
                .unwrap_or(1);
                let cur_money_i32 = (*ctx.player_money).min(i32::MAX as u32) as i32;
                let new_money = capped_currency_amount(0, cur_money_i32.saturating_add(payout));
                *ctx.player_money = u32::try_from(new_money.max(0)).unwrap_or(*ctx.player_money);
                let remaining = bp_len + loadout.slots.len();
                if self.selected_index >= remaining {
                    self.selected_index = remaining.saturating_sub(1);
                }
                let title = removed.formatted_title();
                self.record_buy_back_weapon(removed, payout);
                let msg = format!("SOLD {title} (+${payout})");
                self.set_toast(&msg, false);
                Some(VendorConfirmOutcome {
                    audio_cue: WorldAudioCue::VendorSell,
                    toast: msg,
                    succeeded: true,
                    loadout_changed: true,
                    ammo_family_refilled: None,
                    health_changed: false,
                })
            }
        }
    }

    fn record_buy_back_weapon(&mut self, slot: LoadoutSlot, monetary_value: i32) {
        let entry = BuyBackEntry {
            title: slot.formatted_title(),
            subtitle: format!("LV {} {} {}", slot.level, slot.manufacturer, slot.weapon_type.label()),
            rarity_name: slot.rarity_name.clone(),
            rarity_color: slot.rarity_color,
            item_level: i32::try_from(slot.level).unwrap_or(1).clamp(1, 80),
            monetary_value: monetary_value.max(1),
            kind: BuyBackItemKind::Weapon(Box::new(slot)),
        };
        self.push_buy_back_entry(entry);
    }

    fn record_buy_back_gear(&mut self, gear: GearItem, monetary_value: i32) {
        let entry = BuyBackEntry {
            title: gear.title.clone(),
            subtitle: format!("LV {} {} {}", gear.level, gear.manufacturer, gear.slot.category_label()),
            rarity_name: gear.rarity_name.clone(),
            rarity_color: gear.rarity_color,
            item_level: i32::try_from(gear.level).unwrap_or(1).clamp(1, 80),
            monetary_value: monetary_value.max(1),
            kind: BuyBackItemKind::Gear(Box::new(gear)),
        };
        self.push_buy_back_entry(entry);
    }

    fn push_buy_back_entry(&mut self, entry: BuyBackEntry) {
        self.buy_back.insert(0, entry);
        if self.buy_back.len() > MAX_BUY_BACK_ENTRIES {
            self.buy_back.truncate(MAX_BUY_BACK_ENTRIES);
        }
    }

    fn confirm_buy_back(&mut self, ctx: &mut VendorTransactionContext<'_>) -> Option<VendorConfirmOutcome> {
        if self.buy_back.is_empty() {
            let msg = "NO ITEMS TO BUY BACK".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        let order = self.sorted_buy_back_indices();
        if order.is_empty() {
            let msg = "NO ITEMS TO BUY BACK".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        let display_idx = self.selected_index.min(order.len() - 1);
        let idx = order[display_idx];
        let price_u32 = u32::try_from(self.buy_back[idx].monetary_value.max(0)).unwrap_or(u32::MAX);

        // Pre-validate capacity before deducting funds or popping the buy-back entry.
        match &self.buy_back[idx].kind {
            BuyBackItemKind::Weapon(_) => {
                if ctx.inventory.is_none() && ctx.loadout.is_none() {
                    let msg = "INVENTORY UNAVAILABLE".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
                let has_open_equipped_slot = ctx
                    .loadout
                    .as_ref()
                    .is_some_and(|lo| lo.slots.len() < MAX_LOADOUT_SLOTS);
                let backpack_full = ctx.inventory.as_ref().is_none_or(|inv| inv.is_full());
                if !has_open_equipped_slot && backpack_full {
                    let msg = "BACKPACK FULL".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
            }
            BuyBackItemKind::Gear(_) => match ctx.inventory.as_ref() {
                Some(inv) if inv.is_full() => {
                    let msg = "BACKPACK FULL".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
                None => {
                    let msg = "INVENTORY UNAVAILABLE".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
                Some(_) => {}
            },
        }

        if *ctx.player_money < price_u32 {
            let msg = "INSUFFICIENT FUNDS".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        let mut loadout_changed = false;
        let title = self.buy_back[idx].title.clone();
        let entry = self.buy_back.remove(idx);
        let mut restore_back: Option<BuyBackEntry> = None;
        match entry.kind {
            BuyBackItemKind::Weapon(slot) => {
                let restored = *slot;
                if let Some(inv) = ctx.inventory.as_mut() {
                    if let Some(lo) = ctx.loadout.as_mut() {
                        if lo.slots.len() < MAX_LOADOUT_SLOTS {
                            let new_idx = lo.slots.len();
                            lo.slots.push(restored);
                            inv.equipped_weapon_marks[new_idx] = ItemMark::None;
                            lo.select_slot(new_idx);
                            loadout_changed = true;
                        } else if let Err(returned) = inv.add_weapon_to_backpack(restored) {
                            restore_back = Some(BuyBackEntry {
                                kind: BuyBackItemKind::Weapon(Box::new(returned)),
                                ..entry
                            });
                        }
                    } else if let Err(returned) = inv.add_weapon_to_backpack(restored) {
                        restore_back = Some(BuyBackEntry {
                            kind: BuyBackItemKind::Weapon(Box::new(returned)),
                            ..entry
                        });
                    }
                } else if let Some(loadout) = ctx.loadout.as_mut()
                    && loadout.slots.len() < MAX_LOADOUT_SLOTS
                {
                    loadout.slots.push(restored);
                    let new_idx = loadout.slots.len() - 1;
                    loadout.select_slot(new_idx);
                    loadout_changed = true;
                } else {
                    restore_back = Some(BuyBackEntry {
                        kind: BuyBackItemKind::Weapon(Box::new(restored)),
                        ..entry
                    });
                }
            }
            BuyBackItemKind::Gear(mut gear) => {
                if let Some(inv) = ctx.inventory.as_mut() {
                    gear.id = 0;
                    if let Err(returned) = inv.add_gear_to_backpack(*gear) {
                        restore_back = Some(BuyBackEntry {
                            kind: BuyBackItemKind::Gear(Box::new(returned)),
                            ..entry
                        });
                    }
                } else {
                    restore_back = Some(BuyBackEntry {
                        kind: BuyBackItemKind::Gear(gear),
                        ..entry
                    });
                }
            }
        }

        if let Some(original) = restore_back {
            self.buy_back.insert(idx.min(self.buy_back.len()), original);
            let msg = "BACKPACK FULL".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        *ctx.player_money = ctx.player_money.saturating_sub(price_u32);
        if self.selected_index >= self.buy_back.len() {
            self.selected_index = self.buy_back.len().saturating_sub(1);
        }

        let msg = format!("BOUGHT BACK {title}");
        self.set_toast(&msg, false);
        Some(VendorConfirmOutcome {
            audio_cue: WorldAudioCue::VendorBuy,
            toast: msg,
            succeeded: true,
            loadout_changed,
            ammo_family_refilled: None,
            health_changed: false,
        })
    }

    fn set_toast(&mut self, message: &str, is_error: bool) {
        self.toast = Some((message.to_string(), is_error, 3.0));
    }

    /// Ticks the 20-minute shop restock countdown (`ow_mission::vendors::tick_shop_reset`) and toast timer.
    /// Restocks every machine cleanly when the timer expires (deferred while the player is actively shopping).
    pub fn step(&mut self, dt: f32) -> bool {
        if !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        if let Some((_, _, rem)) = self.toast.as_mut() {
            *rem -= dt;
            if *rem <= 0.0 {
                self.toast = None;
            }
        }
        if self.machines.is_empty() {
            return false;
        }
        let Ok(tick) = tick_shop_reset(
            self.reset_state,
            1.0,
            dt,
            self.minutes_between_resets,
            self.is_open(),
        ) else {
            return false;
        };
        self.reset_state = tick.state;
        if tick.reset_fired {
            let level = self.item_level;
            self.restock_all_machines(level, false);
            return true;
        }
        false
    }

    /// Immediately refreshes every vending machine's stock (Marcus, Dr. Zed, Ammo Dump, Black Market)
    /// to match `new_level` (clamped `1..=80`), resetting the restock timer and scaling fallback weapon
    /// rows when no live `ItemPool` session is attached so progression across Lv 2..10 updates right away
    /// (**UNVERIFIED** host level-up refresh rule).
    pub fn refresh_for_player_level(&mut self, new_level: u32) -> usize {
        let clamped_level = i32::try_from(new_level.clamp(1, 80)).unwrap_or(80);
        self.item_level = clamped_level;
        self.reset_state = ShopResetState::new(self.minutes_between_resets);
        if self.machines.is_empty() {
            return 0;
        }
        self.restock_all_machines(clamped_level, true)
    }

    /// Clears the internal buy-back ring upon map travel, returning the number of discarded entries
    /// (**UNVERIFIED** host map-travel cleanup rule).
    pub fn clear_buy_back_for_map_travel(&mut self) -> usize {
        let cleared = self.buy_back.len();
        self.buy_back.clear();
        if self.page == VendorPage::BuyBack {
            self.selected_index = 0;
        }
        cleared
    }

    fn restock_all_machines(&mut self, level: i32, scale_fallback_weapons: bool) -> usize {
        let restock_cfg = self.pool_restock.clone();
        let mut restock_map_view: Option<MapView> = None;
        let mut restock_session: Option<VendorPoolRollSession> = None;
        if let Some(cfg) = restock_cfg.as_ref()
            && cfg.cooked_dir.exists()
            && !cfg.level_names.is_empty()
        {
            let (cooked, content_root) = resolve_cooked_and_content_root(&cfg.cooked_dir);
            let name_refs: Vec<&str> = cfg.level_names.iter().map(String::as_str).collect();
            let census = build_scoped_interactive_map_census(&cooked, &name_refs);
            if let Some(persistent) = name_refs.first()
                && let Ok(mv) = MapView::open_for_mode(&census, &content_root, persistent, ParityMode::Off)
            {
                restock_session = VendorPoolRollSession::open(&cfg.cooked_dir, &cfg.level_names);
                restock_map_view = Some(mv);
            }
        }

        if self.rolled_gear.len() < self.machines.len() {
            self.rolled_gear.resize_with(self.machines.len(), Vec::new);
        }
        if self.pool_summaries.len() < self.machines.len() {
            self.pool_summaries
                .resize_with(self.machines.len(), PoolRollSummary::default);
        }

        let mut refreshed = 0usize;
        for (i, m) in self.machines.iter_mut().enumerate() {
            m.restock_count = m.restock_count.saturating_add(1);
            let mut rolled_real = false;
            if let (Some(cfg), Some(mv)) = (restock_cfg.as_ref(), restock_map_view.as_ref())
                && let Some(Some(spec)) = cfg.machine_specs.get(i)
                && let Some(lvl) = mv.levels.iter().find(|l| l.name == spec.level_name)
            {
                let roll_seed = machine_roll_seed(cfg.base_seed, i, m.restock_count);
                let (stock, gear_sidecar, summary) = roll_machine_stock_from_pools(
                    &spec.machine,
                    &lvl.pools,
                    restock_session.as_mut(),
                    None,
                    &cfg.cooked_dir,
                    level,
                    roll_seed,
                    spec.featured_stage,
                    spec.featured_awesome_level,
                    &self.weapon_pool,
                );
                m.stock = stock;
                self.rolled_gear[i] = gear_sidecar;
                self.pool_summaries[i] = summary;
                rolled_real = true;
            }
            if !rolled_real {
                let mut stock = roll_stock_for_kind(
                    m.kind,
                    level,
                    m.restock_count.wrapping_add(i as u32),
                    &self.weapon_pool,
                );
                if scale_fallback_weapons {
                    for item in &mut stock {
                        scale_fallback_stock_item_to_level(item, level);
                    }
                }
                m.stock = stock;
                self.rolled_gear[i] = vec![None; m.stock.len()];
                self.pool_summaries[i] = PoolRollSummary {
                    rolled_from_pools: false,
                    fallback_count: m.stock.len(),
                    ..PoolRollSummary::default()
                };
            }
            refreshed = refreshed.saturating_add(1);
        }
        refreshed
    }

    /// Builds the `Send` [`VendorOverlayView`] snapshot for [`crate::overlay::rects_vendor_overlay`], or `None` when
    /// no vendor menu is open.
    pub fn overlay_view(
        &self,
        player_money: u32,
        loadout: Option<&crate::loadout::PlayLoadout>,
    ) -> Option<VendorOverlayView> {
        self.overlay_view_with_inventory(player_money, 0, loadout, None)
    }

    /// Builds [`VendorOverlayView`] including Eridium affordability for Backpack SDUs and Backpack + Equipped rows
    /// on the SELL tab.
    pub fn overlay_view_with_inventory(
        &self,
        player_money: u32,
        player_eridium: u32,
        loadout: Option<&crate::loadout::PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> Option<VendorOverlayView> {
        self.overlay_view_inner(
            player_money,
            player_eridium,
            None,
            None,
            None,
            None,
            loadout,
            inventory,
            false,
        )
    }

    /// Evaluates [`VendorItemStatus`] for `item` in BL2's exact `WillowVendingMachineBase.GetItemStatus`
    /// precedence order (`SoldOut` -> `BackpackFull` -> `InsufficientFunds`/`Eridium` -> `AmmoFull`/`HealthFull` ->
    /// `Purchasable`).
    #[allow(clippy::too_many_arguments)]
    pub fn item_purchase_status(
        &self,
        item: &VendorStockItem,
        has_rolled_gear: bool,
        player_money: u32,
        player_eridium: u32,
        ammo_reserves: Option<&[i32; 6]>,
        ammo_caps: Option<&[i32; 6]>,
        grenade_counts: Option<(u32, u32)>,
        health: Option<(f32, f32)>,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> VendorItemStatus {
        if item.sold_out {
            return VendorItemStatus::SoldOut;
        }
        match &item.kind {
            VendorItemKind::EridiumPreview { .. } => return VendorItemStatus::PreviewOnly,
            VendorItemKind::BackpackSdu { .. } => {
                if inventory.is_some_and(|inv| inv.capacity() >= MAX_BACKPACK_CAPACITY) {
                    return VendorItemStatus::SduMaxed;
                }
                let cost = u32::try_from(item.price.max(0)).unwrap_or(u32::MAX);
                return if player_eridium >= cost {
                    VendorItemStatus::Purchasable
                } else {
                    VendorItemStatus::InsufficientEridium
                };
            }
            VendorItemKind::Weapon { .. } => {
                if let Some(inv) = inventory {
                    let has_open_slot = loadout.is_some_and(|lo| lo.slots.len() < MAX_LOADOUT_SLOTS);
                    if !has_open_slot && inv.is_full() {
                        return VendorItemStatus::BackpackFull;
                    }
                }
            }
            VendorItemKind::Gear { category, .. } => {
                if let Some(inv) = inventory
                    && (has_rolled_gear || GearSlotKind::from_category_hint(category).is_some())
                    && inv.is_full()
                {
                    return VendorItemStatus::BackpackFull;
                }
            }
            _ => {}
        }

        let cost = u32::try_from(item.price.max(0)).unwrap_or(u32::MAX);
        match item.currency {
            VendorCurrency::Credits => {
                if player_money < cost {
                    return VendorItemStatus::InsufficientFunds;
                }
            }
            VendorCurrency::Eridium => {
                if player_eridium < cost {
                    return VendorItemStatus::InsufficientEridium;
                }
            }
        }

        match &item.kind {
            VendorItemKind::Ammo { family, .. } => {
                let is_grenade = item.title.to_ascii_lowercase().contains("grenade");
                if is_grenade {
                    if let Some((cur, max)) = grenade_counts
                        && max > 0
                        && cur >= max
                    {
                        return VendorItemStatus::AmmoFull;
                    }
                } else if let (Some(reserves), Some(caps)) = (ammo_reserves, ammo_caps) {
                    let fi = family_index(*family);
                    if caps[fi] > 0 && reserves[fi] >= caps[fi] {
                        return VendorItemStatus::AmmoFull;
                    }
                }
            }
            VendorItemKind::Health { .. } => {
                if let Some((cur, max)) = health
                    && cur.is_finite()
                    && max.is_finite()
                    && max > 0.0
                    && cur >= max - 0.5
                {
                    return VendorItemStatus::HealthFull;
                }
            }
            _ => {}
        }
        VendorItemStatus::Purchasable
    }

    /// Computes exact ammo-pack full-refill availability and cost for `item` (`04_real_vendor_ammo_buy.png`,
    /// `VENDORS.md` §6), returning `None` for non-ammo rows.
    pub fn ammo_refill_availability(
        item: &VendorStockItem,
        player_money: u32,
        ammo_reserves: &[i32; 6],
        ammo_caps: &[i32; 6],
        grenade_counts: Option<(u32, u32)>,
    ) -> Option<VendorAmmoRefillAvailability> {
        let VendorItemKind::Ammo { family, amount } = &item.kind else {
            return None;
        };
        let pack_amount = (*amount).max(1);
        let pack_price = u32::try_from(item.price.max(0)).unwrap_or(u32::MAX);
        let is_grenade = item.title.to_ascii_lowercase().contains("grenade");
        let (current, max) = if is_grenade {
            let (g_cur, g_max) = grenade_counts?;
            (i32::try_from(g_cur).unwrap_or(i32::MAX), i32::try_from(g_max).unwrap_or(i32::MAX))
        } else {
            let fi = family_index(*family);
            (ammo_reserves[fi].max(0), ammo_caps[fi].max(0))
        };
        let missing = (max - current).max(0);
        let is_full = max <= 0 || missing == 0;
        let packs_needed = if is_full {
            0
        } else {
            u32::try_from(missing).unwrap_or(u32::MAX).div_ceil(pack_amount as u32)
        };
        let full_refill_cost = packs_needed.saturating_mul(pack_price);
        let can_buy_one_pack = !item.sold_out && !is_full && player_money >= pack_price;
        let can_afford_full_refill = !item.sold_out && !is_full && player_money >= full_refill_cost;
        Some(VendorAmmoRefillAvailability {
            current,
            max,
            pack_amount,
            pack_price,
            missing,
            packs_needed,
            full_refill_cost,
            is_full,
            can_buy_one_pack,
            can_afford_full_refill,
        })
    }

    /// Buys as many packs of the currently selected Ammo row as needed to top off its reserve pool
    /// (clamped by available `player_money` and pool cap), returning `None` when closed or not on an Ammo row
    /// (**UNVERIFIED** host convenience refill helper).
    pub fn confirm_buy_full_ammo_refill(
        &mut self,
        ctx: &mut VendorTransactionContext<'_>,
    ) -> Option<VendorConfirmOutcome> {
        let m_idx = self.open_machine?;
        if self.page != VendorPage::Buy {
            return None;
        }
        let order = self.sorted_buy_indices(m_idx);
        if order.is_empty() {
            return None;
        }
        let raw_idx = order[self.selected_index.min(order.len() - 1)];
        let item = self.machines.get(m_idx)?.stock.get(raw_idx)?.clone();
        let VendorItemKind::Ammo { family, amount } = item.kind else {
            return None;
        };
        if item.title.to_ascii_lowercase().contains("grenade") {
            return self.confirm_buy(m_idx, ctx);
        }
        let avail = Self::ammo_refill_availability(
            &item,
            *ctx.player_money,
            ctx.ammo_reserves,
            ctx.ammo_caps,
            None,
        )?;
        if item.sold_out {
            let msg = "SOLD OUT".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        if !avail.can_buy_one_pack {
            let msg = if *ctx.player_money < avail.pack_price {
                "INSUFFICIENT FUNDS".to_string()
            } else {
                "AMMO FULL".to_string()
            };
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        let affordable_packs = if avail.pack_price == 0 {
            avail.packs_needed
        } else {
            (*ctx.player_money / avail.pack_price).min(avail.packs_needed)
        };
        if affordable_packs == 0 {
            let msg = "INSUFFICIENT FUNDS".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        let packs_bought = affordable_packs;
        let total_cost = packs_bought.saturating_mul(avail.pack_price);
        *ctx.player_money = ctx.player_money.saturating_sub(total_cost);
        let fi = family_index(family);
        let added = i32::try_from(packs_bought)
            .unwrap_or(i32::MAX)
            .saturating_mul(amount.max(1));
        ctx.ammo_reserves[fi] = ctx.ammo_reserves[fi].saturating_add(added).min(ctx.ammo_caps[fi]);
        let msg = if packs_bought == 1 {
            format!("BOUGHT {}", item.title)
        } else {
            format!("REFILLED {} (x{packs_bought}, -${total_cost})", item.title)
        };
        self.set_toast(&msg, false);
        Some(VendorConfirmOutcome {
            audio_cue: WorldAudioCue::VendorBuy,
            toast: msg,
            succeeded: true,
            loadout_changed: false,
            ammo_family_refilled: Some(family),
            health_changed: false,
        })
    }

    /// Computes a quote for topping up every non-grenade ammo pool stocked by the open machine
    /// (**Refill All Ammo** button; **UNVERIFIED** host convenience helper).
    pub fn refill_all_ammo_quote(
        &self,
        player_money: u32,
        ammo_reserves: &[i32; 6],
        ammo_caps: &[i32; 6],
    ) -> Option<VendorRefillAllQuote> {
        let m_idx = self.open_machine?;
        let machine = self.machines.get(m_idx)?;
        let mut seen = [false; 6];
        let mut pools_missing = 0usize;
        let mut packs_to_buy = 0u32;
        let mut total_cost = 0u32;
        let mut remaining_money = player_money;
        let mut affordable_packs = 0u32;
        let mut affordable_cost = 0u32;
        let mut found_any_ammo_row = false;

        for item in &machine.stock {
            if item.sold_out {
                continue;
            }
            let VendorItemKind::Ammo { family, .. } = item.kind else {
                continue;
            };
            if item.title.to_ascii_lowercase().contains("grenade") {
                continue;
            }
            let fi = family_index(family);
            if seen[fi] {
                continue;
            }
            seen[fi] = true;
            found_any_ammo_row = true;
            let Some(avail) =
                Self::ammo_refill_availability(item, remaining_money, ammo_reserves, ammo_caps, None)
            else {
                continue;
            };
            if avail.is_full {
                continue;
            }
            pools_missing += 1;
            packs_to_buy = packs_to_buy.saturating_add(avail.packs_needed);
            total_cost = total_cost.saturating_add(avail.full_refill_cost);
            let buy_now = if avail.pack_price == 0 {
                avail.packs_needed
            } else {
                (remaining_money / avail.pack_price).min(avail.packs_needed)
            };
            let spend = buy_now.saturating_mul(avail.pack_price);
            affordable_packs = affordable_packs.saturating_add(buy_now);
            affordable_cost = affordable_cost.saturating_add(spend);
            remaining_money = remaining_money.saturating_sub(spend);
        }

        if !found_any_ammo_row {
            return None;
        }
        let all_full = pools_missing == 0;
        let can_afford_all = !all_full && affordable_packs == packs_to_buy;
        Some(VendorRefillAllQuote {
            pools_missing,
            packs_to_buy,
            total_cost,
            affordable_packs,
            affordable_cost,
            all_full,
            can_afford_all,
        })
    }

    /// Executes the **Refill All Ammo** button on the currently open machine, topping up every
    /// non-grenade ammo pool stocked by that machine without exceeding caps or driving cash
    /// negative (**UNVERIFIED** host convenience helper).
    pub fn confirm_refill_all_ammo(
        &mut self,
        ctx: &mut VendorTransactionContext<'_>,
    ) -> Option<VendorConfirmOutcome> {
        let m_idx = self.open_machine?;
        let quote = self.refill_all_ammo_quote(*ctx.player_money, ctx.ammo_reserves, ctx.ammo_caps)?;
        if quote.all_full {
            let msg = "AMMO FULL".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        if quote.affordable_packs == 0 {
            let msg = "INSUFFICIENT FUNDS".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        let stock_snapshot: Vec<VendorStockItem> = self.machines.get(m_idx)?.stock.clone();
        let mut seen = [false; 6];
        let mut total_packs = 0u32;
        let mut total_spent = 0u32;
        let mut first_family = None;

        for item in &stock_snapshot {
            if item.sold_out {
                continue;
            }
            let VendorItemKind::Ammo { family, amount } = item.kind else {
                continue;
            };
            if item.title.to_ascii_lowercase().contains("grenade") {
                continue;
            }
            let fi = family_index(family);
            if seen[fi] {
                continue;
            }
            seen[fi] = true;
            let Some(avail) = Self::ammo_refill_availability(
                item,
                *ctx.player_money,
                ctx.ammo_reserves,
                ctx.ammo_caps,
                None,
            ) else {
                continue;
            };
            if avail.is_full {
                continue;
            }
            let buy_now = if avail.pack_price == 0 {
                avail.packs_needed
            } else {
                (*ctx.player_money / avail.pack_price).min(avail.packs_needed)
            };
            if buy_now == 0 {
                continue;
            }
            let spend = buy_now.saturating_mul(avail.pack_price);
            *ctx.player_money = ctx.player_money.saturating_sub(spend);
            let added = i32::try_from(buy_now)
                .unwrap_or(i32::MAX)
                .saturating_mul(amount.max(1));
            ctx.ammo_reserves[fi] =
                ctx.ammo_reserves[fi].saturating_add(added).min(ctx.ammo_caps[fi]);
            total_packs = total_packs.saturating_add(buy_now);
            total_spent = total_spent.saturating_add(spend);
            if first_family.is_none() {
                first_family = Some(family);
            }
        }

        let msg = if total_packs == quote.packs_to_buy {
            format!("REFILLED ALL AMMO (x{total_packs}, -${total_spent})")
        } else {
            format!("PARTIAL AMMO REFILL (x{total_packs}, -${total_spent})")
        };
        self.set_toast(&msg, false);
        Some(VendorConfirmOutcome {
            audio_cue: WorldAudioCue::VendorBuy,
            toast: msg,
            succeeded: true,
            loadout_changed: false,
            ammo_family_refilled: first_family,
            health_changed: false,
        })
    }

    /// Builds [`VendorOverlayView`] with full BL2 `WillowVendingMachineBase.GetItemStatus` availability
    /// (disabling ammo packs on full pools, Health Now! at full health, and equippables when backpack is full,
    /// matching `04_real_vendor_ammo_buy.png` and `05_real_vendor_weapons_buy.png`).
    #[allow(clippy::too_many_arguments)]
    pub fn overlay_view_with_player_state(
        &self,
        player_money: u32,
        player_eridium: u32,
        ammo_reserves: &[i32; 6],
        ammo_caps: &[i32; 6],
        grenade_counts: Option<(u32, u32)>,
        health: (f32, f32),
        loadout: Option<&crate::loadout::PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> Option<VendorOverlayView> {
        self.overlay_view_inner(
            player_money,
            player_eridium,
            Some(ammo_reserves),
            Some(ammo_caps),
            grenade_counts,
            Some(health),
            loadout,
            inventory,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn overlay_view_inner(
        &self,
        player_money: u32,
        player_eridium: u32,
        ammo_reserves: Option<&[i32; 6]>,
        ammo_caps: Option<&[i32; 6]>,
        grenade_counts: Option<(u32, u32)>,
        health: Option<(f32, f32)>,
        loadout: Option<&crate::loadout::PlayLoadout>,
        inventory: Option<&InventoryState>,
        enforce_full_item_status: bool,
    ) -> Option<VendorOverlayView> {
        let m_idx = self.open_machine?;
        let machine = self.machines.get(m_idx)?;
        let countdown_text = format_countdown_mm_ss(self.reset_state.seconds_until_reset);
        let (rows, featured) = match self.page {
            VendorPage::Buy => {
                let order = self.sorted_buy_indices(m_idx);
                let mut featured_row = None;
                let mut list = Vec::with_capacity(order.len());
                for raw_idx in order {
                    let item = &machine.stock[raw_idx];
                    let affordable = if enforce_full_item_status {
                        let has_rolled_gear = self.rolled_gear_for(m_idx, raw_idx).is_some();
                        self.item_purchase_status(
                            item,
                            has_rolled_gear,
                            player_money,
                            player_eridium,
                            ammo_reserves,
                            ammo_caps,
                            grenade_counts,
                            health,
                            loadout,
                            inventory,
                        )
                        .is_purchasable()
                    } else {
                        match (&item.kind, item.currency) {
                            (VendorItemKind::BackpackSdu { .. }, VendorCurrency::Eridium) => {
                                !item.sold_out
                                    && inventory.is_some_and(|inv| inv.capacity() < MAX_BACKPACK_CAPACITY)
                                    && i64::from(player_eridium) >= i64::from(item.price.max(0))
                            }
                            (_, VendorCurrency::Credits) => {
                                !item.sold_out
                                    && item.price >= 0
                                    && i64::from(player_money) >= i64::from(item.price)
                            }
                            (VendorItemKind::EridiumPreview { .. }, VendorCurrency::Eridium) => false,
                            (_, VendorCurrency::Eridium) => {
                                !item.sold_out
                                    && item.price >= 0
                                    && i64::from(player_eridium) >= i64::from(item.price)
                            }
                        }
                    };
                    let row = VendorRowView {
                        title: item.title.clone(),
                        subtitle: item.subtitle.clone(),
                        rarity_name: item.rarity_name.clone(),
                        rarity_color: item.rarity_color,
                        price: item.price,
                        currency_symbol: item.currency.symbol().to_string(),
                        featured: item.featured,
                        sold_out: item.sold_out,
                        affordable,
                    };
                    if item.featured && featured_row.is_none() {
                        featured_row = Some(row.clone());
                    }
                    list.push(row);
                }
                (list, featured_row)
            }
            VendorPage::Sell => {
                let entries = self.sorted_sell_entries(loadout, inventory);
                let list: Vec<VendorRowView> = entries
                    .into_iter()
                    .map(|entry| VendorRowView {
                        title: entry.title,
                        subtitle: entry.subtitle,
                        rarity_name: entry.rarity_name,
                        rarity_color: entry.rarity_color,
                        price: entry.sell_price,
                        currency_symbol: "$".to_string(),
                        featured: false,
                        sold_out: false,
                        affordable: true,
                    })
                    .collect();
                (list, None)
            }
            VendorPage::BuyBack => {
                let order = self.sorted_buy_back_indices();
                let list: Vec<VendorRowView> = order
                    .into_iter()
                    .map(|raw_idx| {
                        let entry = &self.buy_back[raw_idx];
                        let has_room = if enforce_full_item_status {
                            match &entry.kind {
                                BuyBackItemKind::Weapon(_) => {
                                    let open_slot = loadout
                                        .is_some_and(|lo| lo.slots.len() < MAX_LOADOUT_SLOTS);
                                    open_slot || inventory.is_none_or(|inv| !inv.is_full())
                                }
                                BuyBackItemKind::Gear(_) => inventory.is_none_or(|inv| !inv.is_full()),
                            }
                        } else {
                            true
                        };
                        VendorRowView {
                            title: entry.title.clone(),
                            subtitle: entry.subtitle.clone(),
                            rarity_name: entry.rarity_name.clone(),
                            rarity_color: entry.rarity_color,
                            price: entry.monetary_value,
                            currency_symbol: "$".to_string(),
                            featured: false,
                            sold_out: false,
                            affordable: has_room
                                && i64::from(player_money) >= i64::from(entry.monetary_value.max(0)),
                        }
                    })
                    .collect();
                (list, None)
            }
        };
        let selected_index = if rows.is_empty() {
            0
        } else {
            self.selected_index.min(rows.len() - 1)
        };
        Some(VendorOverlayView {
            vendor_name: machine.display_name.clone(),
            shop_kind_label: machine.kind_label().to_string(),
            tab: self.tab,
            selected_index,
            player_money,
            countdown_text,
            featured,
            rows,
            toast: self.toast.as_ref().map(|(msg, _, _)| msg.clone()),
            toast_is_error: self.toast.as_ref().is_some_and(|(_, err, _)| *err),
        })
    }

    // -------------------------------------------------------------------------------------------- Sort Modes ([PgUp] / [PgDn])

    /// Currently active [`VendorSortMode`] (`Type` by default; `UNVERIFIED`).
    pub const fn sort_mode(&self) -> VendorSortMode {
        self.sort_mode
    }

    /// True once sorting has been explicitly selected or cycled via `[PgUp]`/`[PgDn]`.
    pub const fn is_sort_applied(&self) -> bool {
        self.sort_applied
    }

    /// Activates `mode` deterministically across Buy, Sell, and Buy Back lists, resetting cursor to
    /// the top shelf row (`UNVERIFIED`).
    pub fn set_sort_mode(&mut self, mode: VendorSortMode) -> VendorSortMode {
        self.sort_mode = mode;
        self.sort_applied = true;
        if let Some(m_idx) = self.open_machine {
            self.selected_index = match self.page {
                VendorPage::Buy => self.default_buy_selected_index(m_idx),
                VendorPage::Sell | VendorPage::BuyBack => 0,
            };
            self.set_toast(&format!("SORT: {}", mode.label()), false);
        }
        mode
    }

    /// Advances to the next [`VendorSortMode`] (`[PgDn]`: `Type -> Rarity -> Value -> Level -> Manufacturer -> Type`).
    pub fn cycle_sort_next(&mut self) -> VendorSortMode {
        let next = self.sort_mode.next();
        self.set_sort_mode(next)
    }

    /// Moves to the previous [`VendorSortMode`] (`[PgUp]`: `Type -> Manufacturer -> Level -> Value -> Rarity -> Type`).
    pub fn cycle_sort_prev(&mut self) -> VendorSortMode {
        let prev = self.sort_mode.prev();
        self.set_sort_mode(prev)
    }

    /// Cycles [`VendorSortMode`] by `delta` (`+1` = `PgDn`, `-1` = `PgUp`) with clean wrap-around.
    pub fn cycle_sort(&mut self, delta: i32) -> VendorSortMode {
        if delta == 0 {
            return self.sort_mode;
        }
        let next = self.sort_mode.step(delta);
        self.set_sort_mode(next)
    }

    /// Returns raw stock indices for `machine_idx` in the active Buy-tab display order (preserving
    /// raw stock order until sort is explicitly selected, then applying [`Self::sort_mode`]).
    pub fn sorted_buy_indices(&self, machine_idx: usize) -> Vec<usize> {
        let Some(machine) = self.machines.get(machine_idx) else {
            return Vec::new();
        };
        if !self.sort_applied {
            return (0..machine.stock.len()).collect();
        }
        self.sorted_buy_indices_for_mode(machine_idx, self.sort_mode)
    }

    /// Returns raw stock indices for `machine_idx` sorted deterministically according to `mode`,
    /// keeping featured `ITEM OF THE DAY` rows at index 0 with stable tie-breaking (`UNVERIFIED`).
    pub fn sorted_buy_indices_for_mode(&self, machine_idx: usize, mode: VendorSortMode) -> Vec<usize> {
        let Some(machine) = self.machines.get(machine_idx) else {
            return Vec::new();
        };
        let sidecar = self
            .rolled_gear
            .get(machine_idx)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        sort_vendor_stock_indices(&machine.stock, sidecar, mode)
    }

    /// Returns Sell-tab entries in the active display order (preserving backpack-then-equipped raw
    /// order until sort is explicitly selected, then applying [`Self::sort_mode`]).
    pub fn sorted_sell_entries(
        &self,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> Vec<VendorSellEntry> {
        if !self.sort_applied {
            return collect_raw_sell_entries(loadout, inventory);
        }
        sort_vendor_sell_entries(loadout, inventory, self.sort_mode)
    }

    /// Returns Sell-tab entries sorted deterministically according to `mode` (`UNVERIFIED`).
    pub fn sorted_sell_entries_for_mode(
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
        mode: VendorSortMode,
    ) -> Vec<VendorSellEntry> {
        sort_vendor_sell_entries(loadout, inventory, mode)
    }

    /// Returns raw Buy Back indices in the active display order (newest-first until sort is
    /// explicitly selected, then applying [`Self::sort_mode`]).
    pub fn sorted_buy_back_indices(&self) -> Vec<usize> {
        if !self.sort_applied {
            return (0..self.buy_back.len()).collect();
        }
        sort_buy_back_indices(&self.buy_back, self.sort_mode)
    }

    /// Returns raw Buy Back indices sorted deterministically according to `mode` (`UNVERIFIED`).
    pub fn sorted_buy_back_indices_for_mode(&self, mode: VendorSortMode) -> Vec<usize> {
        sort_buy_back_indices(&self.buy_back, mode)
    }

    // -------------------------------------------------------------------------------------------- Batch Sell All Trash ([Del])

    /// Counts eligible backpack `ItemMark::Junk` (`Trash`) items and computes their exact total
    /// sell payout (strictly excluding equipped weapons/gear, Favorite items, and unmarked items).
    pub fn trash_summary(inventory: &InventoryState) -> (usize, u32) {
        let mut count = 0usize;
        let mut payout_total = 0u32;
        for item in &inventory.backpack {
            if item.mark() != ItemMark::Junk {
                continue;
            }
            let payout = sell_price(
                item.monetary_value().max(1),
                i32::try_from(item.level()).unwrap_or(i32::MAX).clamp(1, 80),
            )
            .unwrap_or(1)
            .max(1);
            count += 1;
            payout_total = payout_total.saturating_add(u32::try_from(payout).unwrap_or(0));
        }
        (count, payout_total)
    }

    /// Sells EVERY backpack weapon & gear item marked as `ItemMark::Junk` (`Trash`) in one batch,
    /// strictly skipping equipped items, `Favorite`-marked items, and unmarked (`None`) items.
    ///
    /// Credits exact cash payout to `player_money`, appends every sold item to the Buy Back ring
    /// (clearing its Trash mark so undo/buy-back does not immediately re-flag it), sets a crisp
    /// feedback toast, and returns `(sold_count, total_cash_gained)` (**UNVERIFIED**).
    pub fn sell_all_trash(
        &mut self,
        player_money: &mut u32,
        inventory: &mut InventoryState,
    ) -> (usize, u32) {
        if !self.is_open() {
            return (0, 0);
        }
        let mut sold_count: usize = 0;
        let mut total_cash_gained: u32 = 0;
        let mut idx = 0usize;
        while idx < inventory.backpack.len() {
            if inventory.backpack[idx].mark() != ItemMark::Junk {
                idx += 1;
                continue;
            }
            let Some(removed) = inventory.remove_backpack_at(idx) else {
                break;
            };
            let payout = sell_price(
                removed.monetary_value().max(1),
                i32::try_from(removed.level()).unwrap_or(i32::MAX).clamp(1, 80),
            )
            .unwrap_or(1)
            .max(1);
            let before = *player_money;
            let cur_money_i32 = (*player_money).min(i32::MAX as u32) as i32;
            let next_money = capped_currency_amount(0, cur_money_i32.saturating_add(payout));
            *player_money = u32::try_from(next_money.max(0)).unwrap_or(*player_money);
            let gained = (*player_money).saturating_sub(before);
            total_cash_gained = total_cash_gained.saturating_add(gained);
            sold_count += 1;

            match removed {
                BackpackItem::Weapon { slot, .. } => self.record_buy_back_weapon(*slot, payout),
                BackpackItem::Gear(mut gear) => {
                    gear.mark = ItemMark::None;
                    self.record_buy_back_gear(gear, payout);
                }
            }
        }

        if sold_count == 0 {
            self.set_toast("NO TRASH TO SELL", true);
            return (0, 0);
        }

        if self.page == VendorPage::Sell {
            self.compare_active = false;
            self.inspect_active = false;
            self.inspect_target = None;
            if self.selected_index >= inventory.backpack.len() && inventory.backpack.is_empty() {
                self.selected_index = 0;
            }
        }

        let item_word = if sold_count == 1 { "ITEM" } else { "ITEMS" };
        let msg = format!("SOLD {sold_count} TRASH {item_word} (+${total_cash_gained})");
        self.set_toast(&msg, false);
        (sold_count, total_cash_gained)
    }

    /// Context-aware `[Delete]` Sell All Trash helper returning [`VendorSellTrashOutcome`] with
    /// `(sold_count, total_cash_gained)`, exact [`WorldAudioCue::VendorSell`] / `VendorDenied`,
    /// toast message, and safe Sell-tab cursor clamping (`UNVERIFIED`).
    pub fn sell_all_trash_with_outcome(
        &mut self,
        ctx: &mut VendorTransactionContext<'_>,
    ) -> Option<VendorSellTrashOutcome> {
        let _ = self.open_machine?;
        let Some(inv) = ctx.inventory.as_mut() else {
            let msg = "INVENTORY UNAVAILABLE".to_string();
            self.set_toast(&msg, true);
            return Some(VendorSellTrashOutcome {
                sold_count: 0,
                total_cash_gained: 0,
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
            });
        };
        let (sold_count, total_cash_gained) = self.sell_all_trash(ctx.player_money, inv);
        if self.page == VendorPage::Sell {
            let lo_len = ctx.loadout.as_ref().map_or(0, |lo| lo.slots.len());
            let remaining = inv.backpack.len() + lo_len;
            if self.selected_index >= remaining {
                self.selected_index = remaining.saturating_sub(1);
            }
        }
        let succeeded = sold_count > 0;
        let toast = self
            .toast
            .as_ref()
            .map(|(m, _, _)| m.clone())
            .unwrap_or_else(|| "NO TRASH TO SELL".to_string());
        Some(VendorSellTrashOutcome {
            sold_count,
            total_cash_gained,
            audio_cue: if succeeded {
                WorldAudioCue::VendorSell
            } else {
                WorldAudioCue::VendorDenied
            },
            toast,
            succeeded,
        })
    }

    // -------------------------------------------------------------------------------------------- Compare Mode ([E])

    /// True while side-by-side `[E]` Compare Mode is active on the open vendor screen (`UNVERIFIED`).
    pub const fn is_compare_active(&self) -> bool {
        self.compare_active
    }

    /// Currently compared equipped slot index (`0..4` weapons, `4..8` Shield/GrenadeMod/ClassMod/Relic).
    pub const fn compare_equipped_slot(&self) -> usize {
        self.compare_equipped_slot
    }

    /// Exits Compare Mode if active (`true` when it was active).
    pub fn close_compare(&mut self) -> bool {
        if self.compare_active {
            self.compare_active = false;
            true
        } else {
            false
        }
    }

    /// Toggles `[E]` side-by-side Compare Mode between the selected vendor/sell/buy-back item and
    /// the player's matching equipped weapon or gear slot (`UNVERIFIED`).
    ///
    /// Returns the new `compare_active` state (`false` if closed, non-comparable consumable, or no
    /// matching equipped item exists).
    pub fn toggle_compare(
        &mut self,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> bool {
        if !self.is_open() {
            self.compare_active = false;
            return false;
        }
        if self.compare_active {
            self.compare_active = false;
            return false;
        }
        let Some(candidate) = self.selected_compare_candidate(loadout, inventory) else {
            self.set_toast("NOTHING TO COMPARE", true);
            return false;
        };
        let default_slot = match &candidate {
            SelectedCompareCandidate::Weapon { equipped_sell_slot, .. } => {
                let Some(lo) = loadout.filter(|l| !l.slots.is_empty()) else {
                    self.set_toast("NO EQUIPPED WEAPON", true);
                    return false;
                };
                if let Some(self_slot) = equipped_sell_slot
                    && lo.slots.len() > 1
                {
                    (*self_slot + 1) % lo.slots.len()
                } else {
                    lo.active_index().min(lo.slots.len() - 1)
                }
            }
            SelectedCompareCandidate::Gear { item, .. } => {
                let Some(inv) = inventory else {
                    self.set_toast("NO EQUIPPED GEAR", true);
                    return false;
                };
                if inv.equipped_gear[item.slot.index()].is_some() {
                    MAX_LOADOUT_SLOTS + item.slot.index()
                } else if let Some(first_occ) = inv.equipped_gear.iter().position(Option::is_some) {
                    MAX_LOADOUT_SLOTS + first_occ
                } else {
                    self.set_toast("NO EQUIPPED GEAR", true);
                    return false;
                }
            }
        };
        self.inspect_active = false;
        self.inspect_target = None;
        self.compare_equipped_slot = default_slot;
        self.compare_active = true;
        true
    }

    /// Cycles the compared equipped slot by `delta` (`Left`/`Right` or `Up`/`Down` while Compare
    /// Mode is active), wrapping cleanly across occupied equipped slots (`UNVERIFIED`).
    pub fn cycle_compare_slot(
        &mut self,
        delta: i32,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> Option<usize> {
        if !self.is_open() || !self.compare_active {
            return None;
        }
        let candidate = self.selected_compare_candidate(loadout, inventory)?;
        match candidate {
            SelectedCompareCandidate::Weapon { .. } => {
                let count = loadout.map_or(0, |lo| lo.slots.len());
                if count == 0 {
                    return None;
                }
                let cur = self.compare_equipped_slot.min(count - 1);
                let next = (cur as i64 + i64::from(delta)).rem_euclid(count as i64) as usize;
                self.compare_equipped_slot = next;
                Some(next)
            }
            SelectedCompareCandidate::Gear { .. } => {
                let inv = inventory?;
                let occupied: Vec<usize> = inv
                    .equipped_gear
                    .iter()
                    .enumerate()
                    .filter_map(|(i, slot)| slot.is_some().then_some(MAX_LOADOUT_SLOTS + i))
                    .collect();
                if occupied.is_empty() {
                    return None;
                }
                let pos = occupied
                    .iter()
                    .position(|&s| s == self.compare_equipped_slot)
                    .unwrap_or(0);
                let next_pos =
                    (pos as i64 + i64::from(delta)).rem_euclid(occupied.len() as i64) as usize;
                self.compare_equipped_slot = occupied[next_pos];
                Some(self.compare_equipped_slot)
            }
        }
    }

    /// Builds the live [`VendorCompareSnapshot`] when Compare Mode is active, or `None` when
    /// inactive or no matching equipped slot exists (`UNVERIFIED`).
    pub fn compare_snapshot(
        &self,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> Option<VendorCompareSnapshot> {
        if !self.is_open() || !self.compare_active {
            return None;
        }
        self.build_compare_snapshot_for_selected(loadout, inventory, Some(self.compare_equipped_slot))
    }

    /// Computes a [`VendorCompareSnapshot`] for the currently selected vendor/sell/buy-back item
    /// against `equipped_slot_override` (or the default matching equipped slot when `None`).
    pub fn build_compare_snapshot_for_selected(
        &self,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
        equipped_slot_override: Option<usize>,
    ) -> Option<VendorCompareSnapshot> {
        let candidate = self.selected_compare_candidate(loadout, inventory)?;
        match candidate {
            SelectedCompareCandidate::Weapon {
                title,
                subtitle,
                rarity_name,
                rarity_color,
                level,
                value,
                slot: cand_slot,
                ..
            } => {
                let lo = loadout.filter(|l| !l.slots.is_empty())?;
                let eq_idx = equipped_slot_override
                    .filter(|&i| i < lo.slots.len())
                    .unwrap_or_else(|| lo.active_index().min(lo.slots.len() - 1));
                let eq_slot = &lo.slots[eq_idx];
                let stat_deltas = compare_weapon_slots(&cand_slot, eq_slot);
                let equipped_stats = build_weapon_compare_card_rows(eq_slot);
                let equipped_flavor = if eq_slot.card_text_lines.is_empty() {
                    None
                } else {
                    Some(eq_slot.card_text_lines.join("; "))
                };
                Some(VendorCompareSnapshot {
                    candidate_title: title,
                    candidate_subtitle: subtitle,
                    candidate_rarity_name: rarity_name,
                    candidate_rarity_color: rarity_color,
                    candidate_level: level,
                    candidate_value: value,
                    equipped_slot_index: eq_idx,
                    equipped_slot_label: format!("EQUIPPED SLOT {}/{}", eq_idx + 1, lo.slots.len()),
                    equipped_title: eq_slot.formatted_title(),
                    equipped_subtitle: format!(
                        "LV {} {} {}",
                        eq_slot.level,
                        eq_slot.manufacturer,
                        eq_slot.weapon_type.label()
                    ),
                    equipped_rarity_name: eq_slot.rarity_name.clone(),
                    equipped_rarity_color: eq_slot.rarity_color,
                    equipped_level: eq_slot.level,
                    equipped_value: eq_slot.monetary_value,
                    equipped_manufacturer: eq_slot.manufacturer.trim().to_ascii_lowercase(),
                    equipped_type_icon: Some(weapon_family_type_icon(eq_slot.weapon_type).to_string()),
                    equipped_element: eq_slot
                        .card_element
                        .as_deref()
                        .and_then(normalize_card_element),
                    equipped_stats,
                    equipped_fun_stats_markup: eq_slot.card_fun_stats_markup.clone(),
                    equipped_flavor,
                    stat_deltas,
                    cyclable_slot_count: lo.slots.len(),
                })
            }
            SelectedCompareCandidate::Gear {
                title,
                subtitle,
                rarity_name,
                rarity_color,
                level,
                value,
                item: cand_gear,
            } => {
                let inv = inventory?;
                let occupied_count = inv.equipped_gear.iter().filter(|g| g.is_some()).count();
                if occupied_count == 0 {
                    return None;
                }
                let desired_gear_idx = equipped_slot_override
                    .and_then(|slot| slot.checked_sub(MAX_LOADOUT_SLOTS))
                    .filter(|&i| i < inv.equipped_gear.len() && inv.equipped_gear[i].is_some())
                    .or_else(|| {
                        inv.equipped_gear[cand_gear.slot.index()]
                            .is_some()
                            .then_some(cand_gear.slot.index())
                    })
                    .or_else(|| inv.equipped_gear.iter().position(Option::is_some))?;
                let eq_gear = inv.equipped_gear[desired_gear_idx].as_ref()?;
                let stat_deltas = compare_gear_items(&cand_gear, eq_gear);
                let equipped_stats: Vec<VendorCompareCardStatRow> = eq_gear
                    .stats
                    .iter()
                    .map(|s| VendorCompareCardStatRow {
                        label: s.label.clone(),
                        display: s.display.clone(),
                        icon: crate::inventory::gear_stat_icon(&s.key).to_string(),
                        pellets: None,
                    })
                    .collect();
                Some(VendorCompareSnapshot {
                    candidate_title: title,
                    candidate_subtitle: subtitle,
                    candidate_rarity_name: rarity_name,
                    candidate_rarity_color: rarity_color,
                    candidate_level: level,
                    candidate_value: value,
                    equipped_slot_index: MAX_LOADOUT_SLOTS + desired_gear_idx,
                    equipped_slot_label: format!("EQUIPPED {}", eq_gear.slot.label().to_ascii_uppercase()),
                    equipped_title: eq_gear.title.clone(),
                    equipped_subtitle: format!(
                        "LV {} {} {}",
                        eq_gear.level,
                        eq_gear.manufacturer,
                        eq_gear.slot.label()
                    ),
                    equipped_rarity_name: eq_gear.rarity_name.clone(),
                    equipped_rarity_color: eq_gear.rarity_color,
                    equipped_level: eq_gear.level,
                    equipped_value: eq_gear.monetary_value,
                    equipped_manufacturer: eq_gear.manufacturer.trim().to_ascii_lowercase(),
                    equipped_type_icon: Some(eq_gear.slot.movie_type_icon().to_string()),
                    equipped_element: eq_gear.element.clone(),
                    equipped_stats,
                    equipped_fun_stats_markup: eq_gear.fun_stats_markup.clone(),
                    equipped_flavor: eq_gear.flavor.clone(),
                    stat_deltas,
                    cyclable_slot_count: occupied_count,
                })
            }
        }
    }

    fn selected_compare_candidate(
        &self,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> Option<SelectedCompareCandidate> {
        let m_idx = self.open_machine?;
        match self.page {
            VendorPage::Buy => {
                let machine = self.machines.get(m_idx)?;
                let order = self.sorted_buy_indices(m_idx);
                if order.is_empty() {
                    return None;
                }
                let raw_idx = order[self.selected_index.min(order.len() - 1)];
                let stock = machine.stock.get(raw_idx)?;
                if let Some(gear) = self.rolled_gear_for(m_idx, raw_idx) {
                    return Some(SelectedCompareCandidate::Gear {
                        title: stock.title.clone(),
                        subtitle: stock.subtitle.clone(),
                        rarity_name: stock.rarity_name.clone(),
                        rarity_color: stock.rarity_color,
                        level: gear.level,
                        value: stock.price,
                        item: gear.clone(),
                    });
                }
                match &stock.kind {
                    VendorItemKind::Weapon { slot } => Some(SelectedCompareCandidate::Weapon {
                        title: stock.title.clone(),
                        subtitle: stock.subtitle.clone(),
                        rarity_name: stock.rarity_name.clone(),
                        rarity_color: stock.rarity_color,
                        level: slot.level,
                        value: stock.price,
                        slot: (**slot).clone(),
                        equipped_sell_slot: None,
                    }),
                    VendorItemKind::Gear { category, description } => {
                        let slot_kind = GearSlotKind::from_category_hint(category)?;
                        let gear = gear_item_from_vendor(
                            0,
                            slot_kind,
                            &stock.title,
                            &stock.rarity_name,
                            u32::try_from(stock.item_level.max(1)).unwrap_or(1),
                            stock.monetary_value,
                            description,
                        );
                        Some(SelectedCompareCandidate::Gear {
                            title: stock.title.clone(),
                            subtitle: stock.subtitle.clone(),
                            rarity_name: stock.rarity_name.clone(),
                            rarity_color: stock.rarity_color,
                            level: gear.level,
                            value: stock.price,
                            item: gear,
                        })
                    }
                    VendorItemKind::Ammo { .. }
                    | VendorItemKind::Health { .. }
                    | VendorItemKind::BackpackSdu { .. }
                    | VendorItemKind::EridiumPreview { .. } => None,
                }
            }
            VendorPage::Sell => {
                let entries = self.sorted_sell_entries(loadout, inventory);
                if entries.is_empty() {
                    return None;
                }
                let entry = &entries[self.selected_index.min(entries.len() - 1)];
                match entry.source {
                    VendorSellSource::Backpack(bp_idx) => {
                        let item = inventory?.backpack.get(bp_idx)?;
                        match item {
                            BackpackItem::Weapon { slot, .. } => Some(SelectedCompareCandidate::Weapon {
                                title: slot.formatted_title(),
                                subtitle: entry.subtitle.clone(),
                                rarity_name: slot.rarity_name.clone(),
                                rarity_color: slot.rarity_color,
                                level: slot.level,
                                value: entry.sell_price,
                                slot: (**slot).clone(),
                                equipped_sell_slot: None,
                            }),
                            BackpackItem::Gear(gear) => Some(SelectedCompareCandidate::Gear {
                                title: gear.title.clone(),
                                subtitle: entry.subtitle.clone(),
                                rarity_name: gear.rarity_name.clone(),
                                rarity_color: gear.rarity_color,
                                level: gear.level,
                                value: entry.sell_price,
                                item: gear.clone(),
                            }),
                        }
                    }
                    VendorSellSource::EquippedWeapon(eq_idx) => {
                        let slot = loadout?.slots.get(eq_idx)?;
                        Some(SelectedCompareCandidate::Weapon {
                            title: slot.formatted_title(),
                            subtitle: entry.subtitle.clone(),
                            rarity_name: slot.rarity_name.clone(),
                            rarity_color: slot.rarity_color,
                            level: slot.level,
                            value: entry.sell_price,
                            slot: slot.clone(),
                            equipped_sell_slot: Some(eq_idx),
                        })
                    }
                }
            }
            VendorPage::BuyBack => {
                let order = self.sorted_buy_back_indices();
                if order.is_empty() {
                    return None;
                }
                let entry = self.buy_back.get(order[self.selected_index.min(order.len() - 1)])?;
                match &entry.kind {
                    BuyBackItemKind::Weapon(slot) => Some(SelectedCompareCandidate::Weapon {
                        title: entry.title.clone(),
                        subtitle: entry.subtitle.clone(),
                        rarity_name: entry.rarity_name.clone(),
                        rarity_color: entry.rarity_color,
                        level: slot.level,
                        value: entry.monetary_value,
                        slot: (**slot).clone(),
                        equipped_sell_slot: None,
                    }),
                    BuyBackItemKind::Gear(gear) => Some(SelectedCompareCandidate::Gear {
                        title: entry.title.clone(),
                        subtitle: entry.subtitle.clone(),
                        rarity_name: entry.rarity_name.clone(),
                        rarity_color: entry.rarity_color,
                        level: gear.level,
                        value: entry.monetary_value,
                        item: (**gear).clone(),
                    }),
                }
            }
        }
    }

    // -------------------------------------------------------------------------------------------- 3D Inspect Mode ([F])

    /// True while `[F]` 3D item inspection mode is active (`UNVERIFIED`).
    pub const fn is_inspect_active(&self) -> bool {
        self.inspect_active
    }

    /// Current 3D Inspect turntable yaw angle in degrees (`0.0..360.0`; `UNVERIFIED`).
    pub const fn inspect_yaw_deg(&self) -> f32 {
        self.inspect_yaw_deg
    }

    /// Current 3D Inspect turntable pitch angle in degrees (`-70.0..=70.0`; `UNVERIFIED`).
    pub const fn inspect_pitch_deg(&self) -> f32 {
        self.inspect_pitch_deg
    }

    /// Current 3D Inspect camera zoom multiplier (`0.6..=2.0`; `UNVERIFIED`).
    pub const fn inspect_zoom(&self) -> f32 {
        self.inspect_zoom
    }

    /// Active inspected 3D item descriptor for `play/drawer.rs` / `inventory_scene.rs`, when open.
    pub fn inspected_item(&self) -> Option<&VendorInspectTarget> {
        self.inspect_active
            .then_some(self.inspect_target.as_ref())
            .flatten()
    }

    /// Builds the 3D [`VendorInspectTarget`] for the currently selected Buy, Sell, or Buy Back row.
    pub fn selected_inspect_target(
        &self,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> Option<VendorInspectTarget> {
        let m_idx = self.open_machine?;
        match self.page {
            VendorPage::Buy => {
                let machine = self.machines.get(m_idx)?;
                let order = self.sorted_buy_indices(m_idx);
                if order.is_empty() {
                    return None;
                }
                let raw_idx = order[self.selected_index.min(order.len() - 1)];
                let stock = machine.stock.get(raw_idx)?;
                if let Some(gear) = self.rolled_gear_for(m_idx, raw_idx) {
                    return Some(VendorInspectTarget::Gear {
                        title: stock.title.clone(),
                        rarity_name: stock.rarity_name.clone(),
                        rarity_color: stock.rarity_color,
                        slot_kind: gear.slot,
                        visual: gear.visual.clone(),
                        item: Box::new(gear.clone()),
                    });
                }
                match &stock.kind {
                    VendorItemKind::Weapon { slot } => Some(VendorInspectTarget::Weapon {
                        title: stock.title.clone(),
                        rarity_name: stock.rarity_name.clone(),
                        rarity_color: stock.rarity_color,
                        slot: slot.clone(),
                    }),
                    VendorItemKind::Gear { category, description } => {
                        let slot_kind = GearSlotKind::from_category_hint(category)
                            .unwrap_or(GearSlotKind::Relic);
                        let gear = gear_item_from_vendor(
                            0,
                            slot_kind,
                            &stock.title,
                            &stock.rarity_name,
                            u32::try_from(stock.item_level.max(1)).unwrap_or(1),
                            stock.monetary_value,
                            description,
                        );
                        Some(VendorInspectTarget::Gear {
                            title: stock.title.clone(),
                            rarity_name: stock.rarity_name.clone(),
                            rarity_color: stock.rarity_color,
                            slot_kind,
                            visual: gear.visual.clone(),
                            item: Box::new(gear),
                        })
                    }
                    VendorItemKind::Ammo { family, .. } => {
                        let is_grenade = stock.title.to_ascii_lowercase().contains("grenade");
                        Some(VendorInspectTarget::Consumable {
                            title: stock.title.clone(),
                            category: "Ammunition".to_string(),
                            rarity_color: stock.rarity_color,
                            visual: GearVisualSpec::ammo_pickup(*family, is_grenade),
                        })
                    }
                    VendorItemKind::Health { .. } => Some(VendorInspectTarget::Consumable {
                        title: stock.title.clone(),
                        category: "Health".to_string(),
                        rarity_color: stock.rarity_color,
                        visual: GearVisualSpec::health_vial(),
                    }),
                    VendorItemKind::BackpackSdu { .. } => Some(VendorInspectTarget::Consumable {
                        title: stock.title.clone(),
                        category: "Storage Deck Upgrade".to_string(),
                        rarity_color: stock.rarity_color,
                        visual: GearVisualSpec::eridium_container(),
                    }),
                    VendorItemKind::EridiumPreview { .. } => Some(VendorInspectTarget::Consumable {
                        title: stock.title.clone(),
                        category: "Black Market".to_string(),
                        rarity_color: stock.rarity_color,
                        visual: GearVisualSpec::eridium_bar(),
                    }),
                }
            }
            VendorPage::Sell => {
                let entries = self.sorted_sell_entries(loadout, inventory);
                if entries.is_empty() {
                    return None;
                }
                let entry = &entries[self.selected_index.min(entries.len() - 1)];
                match entry.source {
                    VendorSellSource::Backpack(bp_idx) => {
                        let item = inventory?.backpack.get(bp_idx)?;
                        match item {
                            BackpackItem::Weapon { slot, .. } => Some(VendorInspectTarget::Weapon {
                                title: slot.formatted_title(),
                                rarity_name: slot.rarity_name.clone(),
                                rarity_color: slot.rarity_color,
                                slot: slot.clone(),
                            }),
                            BackpackItem::Gear(gear) => Some(VendorInspectTarget::Gear {
                                title: gear.title.clone(),
                                rarity_name: gear.rarity_name.clone(),
                                rarity_color: gear.rarity_color,
                                slot_kind: gear.slot,
                                visual: gear.visual.clone(),
                                item: Box::new(gear.clone()),
                            }),
                        }
                    }
                    VendorSellSource::EquippedWeapon(eq_idx) => {
                        let slot = loadout?.slots.get(eq_idx)?;
                        Some(VendorInspectTarget::Weapon {
                            title: slot.formatted_title(),
                            rarity_name: slot.rarity_name.clone(),
                            rarity_color: slot.rarity_color,
                            slot: Box::new(slot.clone()),
                        })
                    }
                }
            }
            VendorPage::BuyBack => {
                let order = self.sorted_buy_back_indices();
                if order.is_empty() {
                    return None;
                }
                let entry = self.buy_back.get(order[self.selected_index.min(order.len() - 1)])?;
                match &entry.kind {
                    BuyBackItemKind::Weapon(slot) => Some(VendorInspectTarget::Weapon {
                        title: entry.title.clone(),
                        rarity_name: entry.rarity_name.clone(),
                        rarity_color: entry.rarity_color,
                        slot: slot.clone(),
                    }),
                    BuyBackItemKind::Gear(gear) => Some(VendorInspectTarget::Gear {
                        title: entry.title.clone(),
                        rarity_name: entry.rarity_name.clone(),
                        rarity_color: entry.rarity_color,
                        slot_kind: gear.slot,
                        visual: gear.visual.clone(),
                        item: gear.clone(),
                    }),
                }
            }
        }
    }

    /// Toggles `[F]` 3D item inspection mode, returning whether Inspect is now active (`UNVERIFIED`).
    pub fn toggle_inspect(
        &mut self,
        loadout: Option<&PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> bool {
        if !self.is_open() {
            self.inspect_active = false;
            self.inspect_target = None;
            return false;
        }
        if self.inspect_active {
            self.inspect_active = false;
            self.inspect_target = None;
            return false;
        }
        let Some(target) = self.selected_inspect_target(loadout, inventory) else {
            return false;
        };
        self.compare_active = false;
        self.inspect_active = true;
        self.inspect_yaw_deg = 0.0;
        self.inspect_pitch_deg = 0.0;
        self.inspect_zoom = VENDOR_INSPECT_ZOOM_DEFAULT;
        self.inspect_target = Some(target);
        true
    }

    /// Exits `[F]` 3D item inspection mode if open (`true` when it was active).
    pub fn close_inspect(&mut self) -> bool {
        if !self.inspect_active {
            return false;
        }
        self.inspect_active = false;
        self.inspect_target = None;
        true
    }

    /// Rotates the 3D Inspect turntable by `(dyaw, dpitch)` degrees (wrapping yaw into `[0.0, 360.0)`
    /// and clamping pitch into `[-70.0, 70.0]`, guarding against `NaN`/`Inf`; `UNVERIFIED`).
    pub fn rotate_inspect(&mut self, dyaw: f32, dpitch: f32) -> bool {
        if !self.is_open() || !self.inspect_active {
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

    /// Adjusts the 3D Inspect camera zoom by `delta`, clamping to `[0.6, 2.0]` and rejecting
    /// non-finite values (`UNVERIFIED`).
    pub fn zoom_inspect(&mut self, delta: f32) -> bool {
        if !self.is_open() || !self.inspect_active || !delta.is_finite() {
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

    // -------------------------------------------------------------------------------------------- 3D vending machine visuals & collision

    /// Synthetic texture key for the per-kind painted `Master_VendingBody` diffuse map, or `None` for
    /// non-cabinet shops (`ShopKind::BlackMarket`).
    pub fn body_texture_key(kind: ShopKind) -> Option<String> {
        let slug = shop_kind_slug(kind)?;
        Some(format!("{VENDOR_TEXTURE_PREFIX}body_{slug}"))
    }

    /// Synthetic texture key for the per-kind `Master_VendingFacePlate` diffuse map, or `None` for
    /// non-cabinet shops (`ShopKind::BlackMarket`).
    pub fn faceplate_texture_key(kind: ShopKind) -> Option<String> {
        let slug = shop_kind_slug(kind)?;
        Some(format!("{VENDOR_TEXTURE_PREFIX}faceplate_{slug}"))
    }

    /// Cooked `(body_material, faceplate_material, eye_material)` paths for a renderable vending cabinet kind.
    /// Returns `None` for `ShopKind::BlackMarket` (Crazy Earl's door slot uses static level geometry).
    pub const fn vendor_material_paths(kind: ShopKind) -> Option<(&'static str, &'static str, &'static str)> {
        match kind {
            ShopKind::Weapons => Some((
                VENDING_MARCUS_BODY_MAT,
                VENDING_MARCUS_FACEPLATE_MAT,
                VENDING_EYE_MAT,
            )),
            ShopKind::Items => Some((
                VENDING_AMMO_BODY_MAT,
                VENDING_AMMO_FACEPLATE_MAT,
                VENDING_EYE_MAT,
            )),
            ShopKind::Health => Some((
                VENDING_ZED_BODY_MAT,
                VENDING_ZED_FACEPLATE_MAT,
                VENDING_EYE_MAT,
            )),
            _ => None,
        }
    }

    /// Decoded static-pose LOD 0 `Skel_WeaponVendingMachine` mesh, if loaded.
    pub fn mesh(&self) -> Option<&MeshData> {
        self.visuals.mesh.as_ref()
    }

    /// Material slot index (`0 = body`, `1 = faceplate`, `2 = Hyperion eye`) per section of [`Self::mesh`].
    pub fn section_slots(&self) -> &[usize] {
        &self.visuals.section_slots
    }

    /// Decoded & paint-composited RGBA vending cabinet textures keyed by [`VENDOR_TEXTURE_PREFIX`] paths.
    pub fn textures(&self) -> &DetMap<String, TextureAsset> {
        &self.visuals.textures
    }

    /// Number of placed machines that render as 3D `Skel_WeaponVendingMachine` cabinets
    /// (`Weapons`, `Items`, and `Health`; excludes Crazy Earl's `BlackMarket` door slot).
    pub fn visual_machine_count(&self) -> usize {
        self.machines
            .iter()
            .filter(|m| Self::vendor_material_paths(m.kind).is_some())
            .count()
    }

    /// Attaches a synthetic or pre-decoded [`MeshData`] + [`TextureAsset`] map (mirroring
    /// `FastTravelStationsState::with_mesh_and_textures`, primarily for synthetic tests).
    pub fn with_mesh_and_textures(
        mut self,
        mesh: MeshData,
        section_slots: Vec<usize>,
        textures: DetMap<String, TextureAsset>,
    ) -> Self {
        self.visuals.mesh = Some(mesh);
        self.visuals.section_slots = section_slots;
        self.visuals.textures = textures;
        self
    }

    /// Natively decodes `Prop_VendingMachines.Meshes.Skel_WeaponVendingMachine` and per-kind cooked MICs
    /// (`Mati_MarcusVendingMachine`, `Mati_AmmoVendingMachine`, `Mati_ZedVendingMachine` + faceplates) from
    /// the loaded levels in `scene`, storing the static-pose mesh and composited textures on `self`.
    ///
    /// Returns `true` when `Skel_WeaponVendingMachine` was decoded, or `false` gracefully when absent in a
    /// synthetic or non-vending scene.
    pub fn load_visuals_from_scene(&mut self, scene: &Scene, defs: &DefStore) -> bool {
        let mut pkgs: Vec<(&str, &Package)> = Vec::with_capacity(scene.levels.len());
        for level in &scene.levels {
            pkgs.push((level.name.as_str(), defs.packages().get(level.package)));
        }
        load_vendor_visuals_from_packages(&pkgs, scene.assets.tfc_root.as_path(), &mut self.visuals)
    }

    /// Builder companion to [`Self::load_visuals_from_scene`].
    pub fn with_scene_visuals(mut self, scene: &Scene, defs: &DefStore) -> Self {
        if !self.load_visuals_from_scene(scene, defs) && self.visual_machine_count() > 0 {
            eprintln!(
                "ow-host(vendors): failed to decode {} for {} placed vending machine(s) on {}",
                VENDING_MESH_PATH,
                self.visual_machine_count(),
                scene.map,
            );
        }
        self
    }

    /// Appends every placed 3D vending machine cabinet (`Weapons`, `Items`, `Health`) onto `plan` using the
    /// decoded static-pose `Skel_WeaponVendingMachine` mesh and per-kind cooked MICs (`Mati_MarcusVendingMachine`,
    /// `Mati_AmmoVendingMachine`, `Mati_ZedVendingMachine` + faceplates + Hyperion eye).
    ///
    /// Graceful no-op when the mesh is absent or empty (e.g. synthetic scenes without vending packages) or when
    /// no renderable machines are present. `ShopKind::BlackMarket` (Crazy Earl's door slot) is skipped cleanly.
    ///
    /// **Status:** 3-zone paint compositing and faceplate/eye emissive levels are clean-room host approximations
    /// (**UNVERIFIED** in the running game).
    pub fn append_to_draw_plan(&self, plan: &mut DrawPlan) {
        let Some(mesh) = self
            .visuals
            .mesh
            .as_ref()
            .filter(|m| !m.vertices.is_empty() && !m.indices.is_empty() && !m.sections.is_empty())
        else {
            return;
        };
        if self.visual_machine_count() == 0 {
            return;
        }
        let Ok(mesh_id) = u32::try_from(plan.meshes.len()) else {
            return;
        };
        plan.meshes.push(mesh.clone());

        // Lazily push 3 MaterialSlots `(body, faceplate, eye)` once per ShopKind present.
        let mut kind_slots: DetMap<u8, [Option<u32>; 3]> = DetMap::new();

        for machine in &self.machines {
            let Some((body_mat, face_mat, eye_mat)) = Self::vendor_material_paths(machine.kind) else {
                continue;
            };
            let Some(kind_key) = shop_kind_key(machine.kind) else {
                continue;
            };
            let Some(world_affine) = FramePlacement::new(machine.location, machine.rotation, 1.0, [1.0; 3]).affine()
            else {
                continue;
            };

            let slot_ids = *kind_slots.entry(kind_key).or_insert_with(|| {
                let body_tex_key = Self::body_texture_key(machine.kind)
                    .filter(|k| self.visuals.textures.contains_key(k));
                let face_tex_key = Self::faceplate_texture_key(machine.kind)
                    .filter(|k| self.visuals.textures.contains_key(k));
                let fallback_body_rgb = self
                    .visuals
                    .body_fallback_tints
                    .get(&kind_key)
                    .copied()
                    .unwrap_or_else(|| default_vendor_body_tint(machine.kind));

                let body_id = u32::try_from(plan.slots.len()).ok();
                plan.slots.push(MaterialSlot {
                    path: body_mat.to_string(),
                    diffuse: vendor_texture_candidate(body_tex_key.as_deref()),
                    constant: body_tex_key.is_none().then_some(fallback_body_rgb),
                    blend: Blend::Opaque,
                    unlit: false,
                    clip: DEFAULT_CLIP,
                    sky: None,
                    normal_candidates: Vec::new(),
                    emissive_candidates: Vec::new(),
                    specular_candidates: Vec::new(),
                    diffuse_tint: [1.0, 1.0, 1.0],
                    emissive_color: [0.0, 0.0, 0.0],
                    specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                    specular_power: crate::material::DEFAULT_SPECULAR_POWER,
                    snow_overlay: [0.0; 4],
                    extra: None,
                });

                let face_id = u32::try_from(plan.slots.len()).ok();
                let face_tex_cands = vendor_texture_candidate(face_tex_key.as_deref());
                let face_emissive_color = if face_tex_key.is_some() {
                    VENDING_FACEPLATE_EMISSIVE
                } else {
                    [0.0, 0.0, 0.0]
                };
                plan.slots.push(MaterialSlot {
                    path: face_mat.to_string(),
                    diffuse: face_tex_cands.clone(),
                    constant: face_tex_key.is_none().then_some(fallback_body_rgb),
                    blend: Blend::Opaque,
                    unlit: false,
                    clip: DEFAULT_CLIP,
                    sky: None,
                    normal_candidates: Vec::new(),
                    // Modulate faceplate self-illumination by the faceplate texture itself rather
                    // than leaving `emissive_candidates` empty (which would fall back to
                    // `TexRef::White` and wash out dark faceplate pixels into flat grey haze).
                    emissive_candidates: face_tex_cands,
                    specular_candidates: Vec::new(),
                    diffuse_tint: [1.0, 1.0, 1.0],
                    emissive_color: face_emissive_color,
                    specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                    specular_power: crate::material::DEFAULT_SPECULAR_POWER,
                    snow_overlay: [0.0; 4],
                    extra: None,
                });

                let eye_id = u32::try_from(plan.slots.len()).ok();
                plan.slots.push(MaterialSlot {
                    path: eye_mat.to_string(),
                    diffuse: Vec::new(),
                    constant: Some(VENDING_EYE_COLOR),
                    blend: Blend::Opaque,
                    unlit: false,
                    clip: DEFAULT_CLIP,
                    sky: None,
                    normal_candidates: Vec::new(),
                    emissive_candidates: Vec::new(),
                    specular_candidates: Vec::new(),
                    diffuse_tint: VENDING_EYE_COLOR,
                    emissive_color: VENDING_EYE_EMISSIVE,
                    specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                    specular_power: crate::material::DEFAULT_SPECULAR_POWER,
                    snow_overlay: [0.0; 4],
                    extra: None,
                });

                [body_id, face_id, eye_id]
            });

            let mirrored = world_affine.mirrors();
            let instance = Instance::new(&world_affine);
            let bounds = (
                [
                    machine.world_min[0].min(machine.world_max[0]),
                    machine.world_min[1].min(machine.world_max[1]),
                    machine.world_min[2].min(machine.world_max[2]),
                ],
                [
                    machine.world_min[0].max(machine.world_max[0]),
                    machine.world_min[1].max(machine.world_max[1]),
                    machine.world_min[2].max(machine.world_max[2]),
                ],
            );

            let mut added_sections = 0usize;
            for (sec_idx, section) in mesh.sections.iter().enumerate() {
                if section.index_count == 0 {
                    continue;
                }
                let Ok(sec_u32) = u32::try_from(sec_idx) else {
                    continue;
                };
                let slot_idx = self.visuals.section_slots.get(sec_idx).copied().unwrap_or(sec_idx);
                let mat_id = slot_ids
                    .get(slot_idx)
                    .copied()
                    .flatten()
                    .or(slot_ids[0]);
                plan.batches.push(Batch::new(
                    BatchKey {
                        mesh: mesh_id,
                        section: sec_u32,
                        material: mat_id,
                        lighting: None,
                        two_sided: true,
                        mirrored,
                    },
                    vec![instance],
                    Some(bounds),
                ));
                added_sections += 1;
            }

            if added_sections > 0 {
                plan.stats.drawn += 1;
                plan.stats.instances += added_sections;
                plan.stats.by_blend[0] += added_sections;
            }
        }
    }

    /// Builds one solid convex collision box [`Brush`] per placed 3D vending machine cabinet (`Weapons`,
    /// `Items`, `Health`) matching `VENDOR_LOCAL_MIN` / `VENDOR_LOCAL_MAX` transformed into world space.
    ///
    /// Skips `ShopKind::BlackMarket` (Crazy Earl's door slot already collides with static level geometry)
    /// and ignores any machine with non-finite transforms cleanly.
    ///
    /// **Status:** `VENDOR_LOCAL_MIN`/`VENDOR_LOCAL_MAX` box extent is an **UNVERIFIED** host stand-in.
    pub fn collision_brushes(&self, source: u32) -> Vec<Brush> {
        const BOX_TRIS: [[u32; 3]; 12] = [
            [0, 2, 1], [1, 2, 3], // -Z bottom
            [4, 5, 6], [5, 7, 6], // +Z top
            [0, 1, 4], [1, 5, 4], // -Y face
            [2, 6, 3], [3, 6, 7], // +Y face
            [0, 4, 2], [2, 4, 6], // -X face
            [1, 3, 5], [3, 7, 5], // +X face
        ];
        let [x0, y0, z0] = VENDOR_LOCAL_MIN;
        let [x1, y1, z1] = VENDOR_LOCAL_MAX;
        let local_corners: [[f64; 3]; 8] = [
            [f64::from(x0), f64::from(y0), f64::from(z0)],
            [f64::from(x1), f64::from(y0), f64::from(z0)],
            [f64::from(x0), f64::from(y1), f64::from(z0)],
            [f64::from(x1), f64::from(y1), f64::from(z0)],
            [f64::from(x0), f64::from(y0), f64::from(z1)],
            [f64::from(x1), f64::from(y0), f64::from(z1)],
            [f64::from(x0), f64::from(y1), f64::from(z1)],
            [f64::from(x1), f64::from(y1), f64::from(z1)],
        ];

        let mut brushes = Vec::with_capacity(self.visual_machine_count());
        for machine in &self.machines {
            if Self::vendor_material_paths(machine.kind).is_none() {
                continue;
            }
            let Some(affine) = FramePlacement::new(machine.location, machine.rotation, 1.0, [1.0; 3]).affine() else {
                continue;
            };
            let world_corners: [V3; 8] = std::array::from_fn(|i| affine.point(local_corners[i]));
            if let Ok(brush) = Brush::from_hull(&world_corners, &BOX_TRIS, source) {
                brushes.push(brush);
            }
        }
        brushes
    }
}

#[derive(Debug, Clone)]
enum SelectedCompareCandidate {
    Weapon {
        title: String,
        subtitle: String,
        rarity_name: String,
        rarity_color: [f32; 3],
        level: u32,
        value: i32,
        slot: LoadoutSlot,
        equipped_sell_slot: Option<usize>,
    },
    Gear {
        title: String,
        subtitle: String,
        rarity_name: String,
        rarity_color: [f32; 3],
        level: u32,
        value: i32,
        item: GearItem,
    },
}

const fn weapon_family_type_icon(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::Pistol => "Pistol",
        WeaponFamily::Smg => "SMG",
        WeaponFamily::AssaultRifle => "ar",
        WeaponFamily::Shotgun => "Shotgun",
        WeaponFamily::SniperRifle => "Sniper",
        WeaponFamily::Launcher => "Rocket",
    }
}

/// Deterministic rarity rank used by [`VendorSortMode::Rarity`] (higher = rarer; **UNVERIFIED**
/// host display ranking).
pub fn vendor_rarity_rank(rarity_name: &str) -> u8 {
    let lower = rarity_name.trim().to_ascii_lowercase();
    if lower.contains("pearl") {
        7
    } else if lower.contains("seraph") || lower.contains("effervescent") {
        6
    } else if lower.contains("legend") || lower.contains("orange") {
        5
    } else if lower.contains("e-tech") || lower.contains("etech") || lower.contains("magenta") {
        4
    } else if lower.contains("epic") || lower.contains("very rare") || lower.contains("purple") {
        3
    } else if lower.contains("rare") || lower.contains("blue") {
        2
    } else if lower.contains("uncommon") || lower.contains("green") {
        1
    } else {
        0
    }
}

fn infer_stock_manufacturer(item: &VendorStockItem, rolled_gear: Option<&GearItem>) -> String {
    if let Some(gear) = rolled_gear
        && !gear.manufacturer.trim().is_empty()
    {
        return gear.manufacturer.trim().to_string();
    }
    if let VendorItemKind::Weapon { slot } = &item.kind
        && !slot.manufacturer.trim().is_empty()
    {
        return slot.manufacturer.trim().to_string();
    }
    const KNOWN_BRANDS: [&str; 10] = [
        "Anshin", "Bandit", "Dahl", "Hyperion", "Jakobs", "Maliwan", "Pangolin", "Tediore",
        "Torgue", "Vladof",
    ];
    let hay = format!("{} {}", item.title, item.subtitle);
    let hay_lower = hay.to_ascii_lowercase();
    for brand in KNOWN_BRANDS {
        if hay_lower.contains(&brand.to_ascii_lowercase()) {
            return brand.to_string();
        }
    }
    String::new()
}

fn stock_item_type_rank(item: &VendorStockItem, rolled_gear: Option<&GearItem>) -> (u8, usize) {
    match &item.kind {
        VendorItemKind::Ammo { family, .. } => {
            if item.title.to_ascii_lowercase().contains("grenade") {
                (1, 0)
            } else {
                (0, family_index(*family))
            }
        }
        VendorItemKind::Health { .. } => (2, 0),
        VendorItemKind::Weapon { slot } => (3, family_index(slot.weapon_type)),
        VendorItemKind::Gear { .. } => {
            let slot_rank = infer_health_gear_slot(item, rolled_gear)
                .map_or(4, GearSlotKind::index);
            (4, slot_rank)
        }
        VendorItemKind::BackpackSdu { .. } => (5, 0),
        VendorItemKind::EridiumPreview { .. } => (6, 0),
    }
}

/// Deterministically sorts raw indices into `stock` according to `mode`, keeping featured
/// `ITEM OF THE DAY` rows at the front and breaking ties stably by title + original index
/// (**UNVERIFIED** host sort comparator).
pub fn sort_vendor_stock_indices(
    stock: &[VendorStockItem],
    rolled_gear: &[Option<GearItem>],
    mode: VendorSortMode,
) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..stock.len()).collect();
    indices.sort_by(|&a_idx, &b_idx| {
        let a = &stock[a_idx];
        let b = &stock[b_idx];
        let a_gear = rolled_gear.get(a_idx).and_then(Option::as_ref);
        let b_gear = rolled_gear.get(b_idx).and_then(Option::as_ref);
        // Featured IOTD stays pinned at the front so `vendingMachine.iotd` remains independent.
        let feat_cmp = b.featured.cmp(&a.featured);
        if feat_cmp != std::cmp::Ordering::Equal {
            return feat_cmp;
        }
        let a_rar = vendor_rarity_rank(&a.rarity_name);
        let b_rar = vendor_rarity_rank(&b.rarity_name);
        let a_title = a.title.to_ascii_lowercase();
        let b_title = b.title.to_ascii_lowercase();
        let primary = match mode {
            VendorSortMode::Type => stock_item_type_rank(a, a_gear)
                .cmp(&stock_item_type_rank(b, b_gear))
                .then_with(|| b_rar.cmp(&a_rar))
                .then_with(|| b.price.cmp(&a.price)),
            VendorSortMode::Rarity => b_rar
                .cmp(&a_rar)
                .then_with(|| b.price.cmp(&a.price))
                .then_with(|| b.item_level.cmp(&a.item_level)),
            VendorSortMode::Value => b
                .price
                .cmp(&a.price)
                .then_with(|| b.monetary_value.cmp(&a.monetary_value))
                .then_with(|| b_rar.cmp(&a_rar)),
            VendorSortMode::Level => b
                .item_level
                .cmp(&a.item_level)
                .then_with(|| b_rar.cmp(&a_rar))
                .then_with(|| b.price.cmp(&a.price)),
            VendorSortMode::Manufacturer => {
                let am = infer_stock_manufacturer(a, a_gear).to_ascii_lowercase();
                let bm = infer_stock_manufacturer(b, b_gear).to_ascii_lowercase();
                am.is_empty()
                    .cmp(&bm.is_empty())
                    .then_with(|| am.cmp(&bm))
                    .then_with(|| b_rar.cmp(&a_rar))
            }
        };
        primary
            .then_with(|| a_title.cmp(&b_title))
            .then_with(|| a_idx.cmp(&b_idx))
    });
    indices
}

fn collect_raw_sell_entries(
    loadout: Option<&PlayLoadout>,
    inventory: Option<&InventoryState>,
) -> Vec<VendorSellEntry> {
    let mut entries = Vec::new();
    if let Some(inv) = inventory {
        for (bp_idx, item) in inv.backpack.iter().enumerate() {
            let val = sell_price(item.monetary_value().max(1), item.level() as i32).unwrap_or(1);
            let tag = match item.mark() {
                ItemMark::Junk => "[BP/JUNK]",
                ItemMark::Favorite => "[BP/FAV]",
                ItemMark::None => "[BP]",
            };
            let type_rank = match item {
                BackpackItem::Weapon { slot, .. } => (0u8, family_index(slot.weapon_type)),
                BackpackItem::Gear(gear) => (1u8, gear.slot.index()),
            };
            entries.push(VendorSellEntry {
                source: VendorSellSource::Backpack(bp_idx),
                title: format!("{tag} {}", item.title()),
                subtitle: format!(
                    "LV {} {} {}",
                    item.level(),
                    item.manufacturer(),
                    item.category_label()
                ),
                rarity_name: item.rarity_name().to_string(),
                rarity_color: item.rarity_color(),
                item_level: i32::try_from(item.level()).unwrap_or(1).clamp(1, 80),
                monetary_value: item.monetary_value(),
                sell_price: val,
                manufacturer: item.manufacturer().to_string(),
                mark: item.mark(),
                type_rank,
            });
        }
    }
    if let Some(lo) = loadout {
        for (i, s) in lo.slots.iter().enumerate() {
            let val = sell_price(s.monetary_value.max(1), s.level as i32).unwrap_or(1);
            let mark = inventory
                .and_then(|inv| inv.equipped_weapon_marks.get(i).copied())
                .unwrap_or(ItemMark::None);
            entries.push(VendorSellEntry {
                source: VendorSellSource::EquippedWeapon(i),
                title: format!("[{}] {}", i + 1, s.formatted_title()),
                subtitle: format!("LV {} {} {}", s.level, s.manufacturer, s.weapon_type.label()),
                rarity_name: s.rarity_name.clone(),
                rarity_color: s.rarity_color,
                item_level: i32::try_from(s.level).unwrap_or(1).clamp(1, 80),
                monetary_value: s.monetary_value,
                sell_price: val,
                manufacturer: s.manufacturer.clone(),
                mark,
                type_rank: (0u8, family_index(s.weapon_type)),
            });
        }
    }
    entries
}

/// Builds and deterministically sorts all Sell-tab entries (backpack + equipped weapons) according
/// to `mode` with stable tie-breaking (**UNVERIFIED** host sort comparator).
pub fn sort_vendor_sell_entries(
    loadout: Option<&PlayLoadout>,
    inventory: Option<&InventoryState>,
    mode: VendorSortMode,
) -> Vec<VendorSellEntry> {
    let raw = collect_raw_sell_entries(loadout, inventory);
    let mut indexed: Vec<(usize, VendorSellEntry)> = raw.into_iter().enumerate().collect();
    indexed.sort_by(|(a_ord, a), (b_ord, b)| {
        let a_rar = vendor_rarity_rank(&a.rarity_name);
        let b_rar = vendor_rarity_rank(&b.rarity_name);
        let a_title = a.title.to_ascii_lowercase();
        let b_title = b.title.to_ascii_lowercase();
        let primary = match mode {
            VendorSortMode::Type => a
                .type_rank
                .cmp(&b.type_rank)
                .then_with(|| b_rar.cmp(&a_rar))
                .then_with(|| b.sell_price.cmp(&a.sell_price)),
            VendorSortMode::Rarity => b_rar
                .cmp(&a_rar)
                .then_with(|| b.sell_price.cmp(&a.sell_price))
                .then_with(|| b.item_level.cmp(&a.item_level)),
            VendorSortMode::Value => b
                .sell_price
                .cmp(&a.sell_price)
                .then_with(|| b.monetary_value.cmp(&a.monetary_value))
                .then_with(|| b_rar.cmp(&a_rar)),
            VendorSortMode::Level => b
                .item_level
                .cmp(&a.item_level)
                .then_with(|| b_rar.cmp(&a_rar))
                .then_with(|| b.sell_price.cmp(&a.sell_price)),
            VendorSortMode::Manufacturer => {
                let am = a.manufacturer.trim().to_ascii_lowercase();
                let bm = b.manufacturer.trim().to_ascii_lowercase();
                am.is_empty()
                    .cmp(&bm.is_empty())
                    .then_with(|| am.cmp(&bm))
                    .then_with(|| b_rar.cmp(&a_rar))
            }
        };
        primary
            .then_with(|| a_title.cmp(&b_title))
            .then_with(|| a_ord.cmp(b_ord))
    });
    indexed.into_iter().map(|(_, entry)| entry).collect()
}

/// Deterministically sorts raw indices into `entries` (Buy Back list) according to `mode` with
/// stable tie-breaking (**UNVERIFIED**).
pub fn sort_buy_back_indices(entries: &[BuyBackEntry], mode: VendorSortMode) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..entries.len()).collect();
    indices.sort_by(|&a_idx, &b_idx| {
        let a = &entries[a_idx];
        let b = &entries[b_idx];
        let a_rar = vendor_rarity_rank(&a.rarity_name);
        let b_rar = vendor_rarity_rank(&b.rarity_name);
        let a_type = match &a.kind {
            BuyBackItemKind::Weapon(s) => (0u8, family_index(s.weapon_type)),
            BuyBackItemKind::Gear(g) => (1u8, g.slot.index()),
        };
        let b_type = match &b.kind {
            BuyBackItemKind::Weapon(s) => (0u8, family_index(s.weapon_type)),
            BuyBackItemKind::Gear(g) => (1u8, g.slot.index()),
        };
        let a_mfg = match &a.kind {
            BuyBackItemKind::Weapon(s) => s.manufacturer.trim().to_ascii_lowercase(),
            BuyBackItemKind::Gear(g) => g.manufacturer.trim().to_ascii_lowercase(),
        };
        let b_mfg = match &b.kind {
            BuyBackItemKind::Weapon(s) => s.manufacturer.trim().to_ascii_lowercase(),
            BuyBackItemKind::Gear(g) => g.manufacturer.trim().to_ascii_lowercase(),
        };
        let primary = match mode {
            VendorSortMode::Type => a_type
                .cmp(&b_type)
                .then_with(|| b_rar.cmp(&a_rar))
                .then_with(|| b.monetary_value.cmp(&a.monetary_value)),
            VendorSortMode::Rarity => b_rar
                .cmp(&a_rar)
                .then_with(|| b.monetary_value.cmp(&a.monetary_value))
                .then_with(|| b.item_level.cmp(&a.item_level)),
            VendorSortMode::Value => b
                .monetary_value
                .cmp(&a.monetary_value)
                .then_with(|| b_rar.cmp(&a_rar)),
            VendorSortMode::Level => b
                .item_level
                .cmp(&a.item_level)
                .then_with(|| b_rar.cmp(&a_rar))
                .then_with(|| b.monetary_value.cmp(&a.monetary_value)),
            VendorSortMode::Manufacturer => a_mfg
                .is_empty()
                .cmp(&b_mfg.is_empty())
                .then_with(|| a_mfg.cmp(&b_mfg))
                .then_with(|| b_rar.cmp(&a_rar)),
        };
        primary
            .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
            .then_with(|| a_idx.cmp(&b_idx))
    });
    indices
}

fn format_signed_delta_fixed(value: f64, decimals: u8) -> String {
    if !value.is_finite() {
        return String::new();
    }
    let dec = decimals.min(2);
    let scale: i64 = match dec {
        0 => 1,
        1 => 10,
        _ => 100,
    };
    let scaled_f = (value * scale as f64).round();
    if !scaled_f.is_finite() {
        return String::new();
    }
    let clamped = scaled_f.clamp(-1.0e12, 1.0e12) as i64;
    if clamped == 0 {
        return match dec {
            0 => "0".to_string(),
            1 => "0.0".to_string(),
            _ => "0.00".to_string(),
        };
    }
    let sign = if clamped > 0 { "+" } else { "-" };
    let mag = clamped.unsigned_abs();
    let whole = mag / (scale as u64);
    let frac = mag % (scale as u64);
    match dec {
        0 => format!("{sign}{whole}"),
        1 => format!("{sign}{whole}.{frac}"),
        _ => format!("{sign}{whole}.{frac:02}"),
    }
}

/// Computes one [`VendorCompareStatDelta`] with exact green (`Better`) / red (`Worse`) polarity,
/// guarding against `NaN`/`Inf` (`UNVERIFIED`).
#[allow(clippy::too_many_arguments)]
pub fn compute_vendor_stat_delta(
    key: &str,
    label: &str,
    candidate_value: f64,
    equipped_value: f64,
    higher_is_better: bool,
    decimals: u8,
    candidate_display: String,
    equipped_display: String,
) -> VendorCompareStatDelta {
    let raw_delta = candidate_value - equipped_value;
    if !candidate_value.is_finite() || !equipped_value.is_finite() || !raw_delta.is_finite() {
        return VendorCompareStatDelta {
            key: key.to_string(),
            label: label.to_string(),
            candidate_value: 0.0,
            equipped_value: 0.0,
            raw_delta: 0.0,
            higher_is_better,
            delta_kind: VendorStatDeltaKind::None,
            candidate_display,
            equipped_display,
            formatted_delta: String::new(),
            color_hex: VENDOR_COMPARE_EQUAL_HEX,
        };
    }
    let delta_kind = if raw_delta.abs() < 1.0e-4 {
        VendorStatDeltaKind::Equal
    } else if (higher_is_better && raw_delta > 0.0) || (!higher_is_better && raw_delta < 0.0) {
        VendorStatDeltaKind::Better
    } else {
        VendorStatDeltaKind::Worse
    };
    VendorCompareStatDelta {
        key: key.to_string(),
        label: label.to_string(),
        candidate_value,
        equipped_value,
        raw_delta,
        higher_is_better,
        delta_kind,
        candidate_display,
        equipped_display,
        formatted_delta: format_signed_delta_fixed(raw_delta, decimals),
        color_hex: delta_kind.color_hex(),
    }
}

fn weapon_card_numbers(slot: &LoadoutSlot) -> (f64, Option<u32>, f64, f64, f64, f64) {
    let ws = &slot.stats;
    let dmg = if ws.damage.is_finite() {
        ws.damage.ceil().max(0.0)
    } else {
        0.0
    };
    let pellets = ws
        .projectiles
        .filter(|p| p.is_finite() && *p > 1.5)
        .map(|p| p.round() as u32);
    let acc = slot
        .card_accuracy
        .filter(|v| v.is_finite())
        .map(f64::from)
        .unwrap_or_else(|| {
            if !ws.spread_degrees.is_finite() || ws.spread_degrees <= 0.0 {
                100.0
            } else {
                (100.0 - ws.spread_degrees * 10.0).clamp(0.0, 100.0)
            }
        });
    let fire_rate = if ws.fire_interval.is_finite() && ws.fire_interval > 1.0e-4 {
        1.0 / ws.fire_interval
    } else {
        0.0
    };
    let reload = ws
        .reload_time
        .filter(|v| v.is_finite())
        .unwrap_or(DEFAULT_RELOAD_TIME);
    let mag = f64::from(ws.clip_size.unwrap_or(0).max(0));
    (dmg, pellets, acc, fire_rate, reload, mag)
}

fn build_weapon_compare_card_rows(slot: &LoadoutSlot) -> Vec<VendorCompareCardStatRow> {
    let (dmg, pellets, acc, fire_rate, reload, mag) = weapon_card_numbers(slot);
    let dmg_display = match pellets {
        Some(n) => format!("{}x{n}", fmt_f(dmg, 0)),
        None => fmt_f(dmg, 0),
    };
    let mut rows = vec![
        VendorCompareCardStatRow {
            label: "Damage".to_string(),
            display: dmg_display,
            icon: "weaponDamage".to_string(),
            pellets,
        },
        VendorCompareCardStatRow {
            label: "Accuracy".to_string(),
            display: fmt_f(acc, 1),
            icon: "weaponAccuracy".to_string(),
            pellets: None,
        },
        VendorCompareCardStatRow {
            label: "Fire Rate".to_string(),
            display: fmt_f(fire_rate, 1),
            icon: "weaponFireRate".to_string(),
            pellets: None,
        },
        VendorCompareCardStatRow {
            label: "Reload Speed".to_string(),
            display: fmt_f(reload, 1),
            icon: "weaponsReloadSpeed".to_string(),
            pellets: None,
        },
        VendorCompareCardStatRow {
            label: "Magazine Size".to_string(),
            display: fmt_f(mag, 0),
            icon: "weaponClipSize".to_string(),
            pellets: None,
        },
    ];
    let elem = slot
        .card_element
        .as_deref()
        .and_then(normalize_card_element);
    let status_meta: Option<(Option<&'static str>, &'static str, &'static str)> = match elem.as_deref() {
        Some("fire") => Some((Some("Burn Damage / sec."), "Ignite Chance", "elementFire")),
        Some("shock") => Some((Some("Shock Damage / sec."), "Electrocute Chance", "elementShock")),
        Some("corrosive") => Some((Some("Corrode Damage / sec."), "Corrode Chance", "elementCorrosive")),
        Some("slag") => Some((None, "Chance to Slag", "elementSlag")),
        _ => None,
    };
    if let Some((dps_label, chance_label, icon)) = status_meta {
        if let (Some(label), Some(raw_dps)) = (
            dps_label,
            slot.card_status_dps.filter(|v| v.is_finite() && *v > 0.0),
        ) {
            rows.push(VendorCompareCardStatRow {
                label: label.to_string(),
                display: fmt_f(f64::from(raw_dps), 1),
                icon: icon.to_string(),
                pellets: None,
            });
        }
        if let Some(raw_chance) = slot.card_status_chance.filter(|v| v.is_finite() && *v > 0.0) {
            rows.push(VendorCompareCardStatRow {
                label: chance_label.to_string(),
                display: format!("{}%", fmt_f(f64::from(raw_chance), 1)),
                icon: icon.to_string(),
                pellets: None,
            });
        }
    }
    rows
}

/// Computes exact side-by-side stat deltas between `candidate` and `equipped` weapons across
/// Damage (total `ceil(dmg) * pellets`), Accuracy, Fire Rate, Reload Speed (lower seconds =
/// Better/green!), Magazine Size, and Value (**UNVERIFIED** host comparison rules).
pub fn compare_weapon_slots(
    candidate: &LoadoutSlot,
    equipped: &LoadoutSlot,
) -> Vec<VendorCompareStatDelta> {
    let (c_dmg, c_pel, c_acc, c_fr, c_rel, c_mag) = weapon_card_numbers(candidate);
    let (e_dmg, e_pel, e_acc, e_fr, e_rel, e_mag) = weapon_card_numbers(equipped);
    let c_dmg_disp = match c_pel {
        Some(n) => format!("{}x{n}", fmt_f(c_dmg, 0)),
        None => fmt_f(c_dmg, 0),
    };
    let e_dmg_disp = match e_pel {
        Some(n) => format!("{}x{n}", fmt_f(e_dmg, 0)),
        None => fmt_f(e_dmg, 0),
    };
    let c_total_dmg = c_dmg * f64::from(c_pel.unwrap_or(1));
    let e_total_dmg = e_dmg * f64::from(e_pel.unwrap_or(1));
    let c_val = candidate.monetary_value.max(0);
    let e_val = equipped.monetary_value.max(0);
    vec![
        compute_vendor_stat_delta(
            "damage",
            "Damage",
            c_total_dmg,
            e_total_dmg,
            true,
            0,
            c_dmg_disp,
            e_dmg_disp,
        ),
        compute_vendor_stat_delta(
            "accuracy",
            "Accuracy",
            c_acc,
            e_acc,
            true,
            1,
            fmt_f(c_acc, 1),
            fmt_f(e_acc, 1),
        ),
        compute_vendor_stat_delta(
            "fire_rate",
            "Fire Rate",
            c_fr,
            e_fr,
            true,
            1,
            fmt_f(c_fr, 1),
            fmt_f(e_fr, 1),
        ),
        compute_vendor_stat_delta(
            "reload_speed",
            "Reload Speed",
            c_rel,
            e_rel,
            false,
            1,
            fmt_f(c_rel, 1),
            fmt_f(e_rel, 1),
        ),
        compute_vendor_stat_delta(
            "magazine_size",
            "Magazine Size",
            c_mag,
            e_mag,
            true,
            0,
            fmt_f(c_mag, 0),
            fmt_f(e_mag, 0),
        ),
        compute_vendor_stat_delta(
            "value",
            "Value",
            f64::from(c_val),
            f64::from(e_val),
            true,
            0,
            format!("${c_val}"),
            format!("${e_val}"),
        ),
    ]
}

fn default_gear_stat_higher_is_better(key: &str, label: &str) -> bool {
    let k = key.trim().to_ascii_lowercase();
    let l = label.trim().to_ascii_lowercase();
    if k.contains("delay")
        || l.contains("delay")
        || k.contains("fuse")
        || l.contains("fuse")
        || k.contains("reload")
        || l.contains("reload")
    {
        false
    } else {
        true
    }
}

/// Computes exact side-by-side stat deltas between `candidate` and `equipped` gear items across
/// matching stats (`Capacity`, `Recharge Rate`, `Recharge Delay` where lower = Better/green,
/// grenade/class/relic stats) plus `Value` (**UNVERIFIED** host comparison rules).
pub fn compare_gear_items(
    candidate: &GearItem,
    equipped: &GearItem,
) -> Vec<VendorCompareStatDelta> {
    let mut deltas = Vec::with_capacity(candidate.stats.len() + 1);
    for st in &candidate.stats {
        if let Some(eq_st) = equipped.stats.iter().find(|es| {
            (!st.key.is_empty() && es.key.eq_ignore_ascii_case(&st.key))
                || (!st.label.is_empty() && es.label.eq_ignore_ascii_case(&st.label))
        }) {
            let hib = st
                .higher_is_better
                .or(eq_st.higher_is_better)
                .unwrap_or_else(|| default_gear_stat_higher_is_better(&st.key, &st.label));
            deltas.push(compute_vendor_stat_delta(
                &st.key,
                &st.label,
                f64::from(st.value),
                f64::from(eq_st.value),
                hib,
                st.decimals,
                st.display.clone(),
                eq_st.display.clone(),
            ));
        }
    }
    let c_val = candidate.monetary_value.max(0);
    let e_val = equipped.monetary_value.max(0);
    deltas.push(compute_vendor_stat_delta(
        "value",
        "Value",
        f64::from(c_val),
        f64::from(e_val),
        true,
        0,
        format!("${c_val}"),
        format!("${e_val}"),
    ));
    deltas
}

/// Maps a [`WeaponFamily`] to its fixed index (`0..6`) in host reserve ammo arrays.
pub const fn family_index(family: WeaponFamily) -> usize {
    match family {
        WeaponFamily::Pistol => 0,
        WeaponFamily::Smg => 1,
        WeaponFamily::AssaultRifle => 2,
        WeaponFamily::Shotgun => 3,
        WeaponFamily::SniperRifle => 4,
        WeaponFamily::Launcher => 5,
    }
}

/// Formats seconds remaining until shop restock as `MM:SS`, clamped to `00:00..=99:59`.
pub fn format_countdown_mm_ss(seconds: f32) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        trunc_i32_f64(f64::from(seconds)).clamp(0, MAX_VENDOR_COUNTDOWN_SECONDS)
    } else {
        0
    };
    let mins = total / 60;
    let secs = total % 60;
    format!("{mins:02}:{secs:02}")
}

/// Computes the exact BL2 non-weapon item `MonetaryValue` (`VENDORS.md` §6: `trunc(part_total * 1.12^level * base_cost)`),
/// sanitizing non-finite (`NaN`/`±Inf`) or non-positive inputs and capping to [`MAX_VENDOR_CREDITS_CAP`].
pub fn bl2_non_weapon_monetary_value(level: i32, base_cost: f64, part_total: f64) -> i32 {
    if !base_cost.is_finite() || base_cost <= 0.0 || !part_total.is_finite() || part_total <= 0.0 {
        return 1;
    }
    let lvl = f64::from(level.clamp(1, 80));
    let raw = part_total * pow_f64(BL2_ECONOMY_LEVEL_SCALER, lvl) * base_cost;
    if !raw.is_finite() || raw <= 0.0 {
        return 1;
    }
    let clamped = raw.min(f64::from(MAX_VENDOR_CREDITS_CAP));
    let val = trunc_i32_f64(clamped);
    val.clamp(1, MAX_VENDOR_CREDITS_CAP as i32)
}

/// Computes the exact BL2 Sanctuary shop buy price (`VENDORS.md` §3: `trunc(monetary_value * (level * 0.14 + 4.1))`,
/// capped at `99_999_999` Credits).
pub fn bl2_sanctuary_buy_price(monetary_value: i32, item_level: i32) -> i32 {
    let mv = monetary_value.clamp(1, MAX_VENDOR_CREDITS_CAP as i32);
    let factor = Markup::SANCTUARY_LIVE.at(item_level.clamp(1, 80));
    let raw = shop_price(mv, factor).unwrap_or(mv);
    capped_currency_amount(0, raw).clamp(1, MAX_VENDOR_CREDITS_CAP as i32)
}

/// Exact BL2 Sanctuary shop buy-to-sell markup ratio at `item_level` (`level * 0.14 + 4.1`, confirmed 79/79 live in
/// `VENDORS.md` §3; e.g. `5.22x` at Level 8 Sanctuary).
pub fn bl2_buy_to_sell_ratio(item_level: i32) -> f32 {
    Markup::SANCTUARY_LIVE.at(item_level.clamp(1, 80))
}

/// Exact BL2 player sell / buy-back value (`1.0x` of `MonetaryValue`, zero vendor discount or markup;
/// `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §3.2).
pub fn bl2_sell_price_for_value(monetary_value: i32) -> i32 {
    let mv = monetary_value.clamp(1, MAX_VENDOR_CREDITS_CAP as i32);
    sell_price(mv, 1)
        .unwrap_or(mv)
        .clamp(1, MAX_VENDOR_CREDITS_CAP as i32)
}

/// Discovers every placed vending machine opportunity point across `map_view.levels`, matching
/// BOTH `WillowGame.WillowPopulationOpportunityPoint` (Sanctuary) and
/// `GearboxFramework.PopulationOpportunityPoint` (`SouthernShelf_P`, `Ice_P`, and Sanctuary's
/// `Sanctuary_Dynamic:PopulationOpportunityPoint_0` Dr. Zed machine observed live in `VENDORS.md` §1).
///
/// Skips `Default__*` templates, explicit `bHidden = True` points, and duplicate `(level, point)` entries.
pub fn collect_map_view_machines(map_view: &MapView) -> Vec<(usize, MachineRead)> {
    let mut out = Vec::new();
    let mut seen: DetSet<(String, String)> = DetSet::new();
    for (i, level) in map_view.levels.iter().enumerate() {
        for (path, class) in &level.exports {
            if path.matches('.').count() != 2 || !path.starts_with("TheWorld.PersistentLevel.") {
                continue;
            }
            if path.split('.').any(|seg| seg.starts_with("Default__")) {
                continue;
            }
            if !is_opportunity_point_class(class) {
                continue;
            }
            if !seen.insert((level.name.clone(), path.clone())) {
                continue;
            }
            let name = path.rsplit('.').next().unwrap_or(path);
            let id = format!("{}:{name}", level.name);
            let point = match level.props(path) {
                Ok(Some(p)) => p,
                Ok(None) => continue,
                Err(e) => {
                    out.push((
                        i,
                        MachineRead::Skipped(format!("{id}: the point did not decode: {e}")),
                    ));
                    continue;
                }
            };
            if point.at("bHidden").truthy() {
                continue;
            }
            match read_machine(level, &id, path, &point) {
                MachineRead::NotAShop => {}
                read => out.push((i, read)),
            }
        }
    }
    out
}

/// Human-readable Sanctuary vending machine name for each [`ShopKind`].
pub const fn vendor_display_name(kind: ShopKind) -> &'static str {
    match kind {
        ShopKind::Weapons => "Marcus Munitions",
        ShopKind::Items => "Ammo Dump",
        ShopKind::Health => "Dr. Zed's Meds",
        ShopKind::BlackMarket => "Crazy Earl's Black Market",
        _ => "Vending Machine",
    }
}

/// Canonical uppercase Borderlands 2 vendor machine header banner for each [`ShopKind`]
/// (`MARCUS MUNITIONS`, `AMMO DUMP`, `ZED'S MEDS`, `BLACK MARKET`).
pub const fn vendor_banner_title(kind: ShopKind) -> &'static str {
    match kind {
        ShopKind::Weapons => "MARCUS MUNITIONS",
        ShopKind::Items => "AMMO DUMP",
        ShopKind::Health => "ZED'S MEDS",
        ShopKind::BlackMarket => "BLACK MARKET",
        _ => "VENDING MACHINE",
    }
}

/// Live-confirmed BL2 Ammo Dump card body line (`04_real_vendor_ammo_buy.png`, `VENDORS.md` §6).
fn bl2_ammo_pack_description(family: WeaponFamily, amount: i32, is_grenade: bool) -> String {
    if is_grenade {
        return format!("Contains {amount} Grenades.");
    }
    match family {
        WeaponFamily::Pistol => format!("Contains {amount} Pistol bullets."),
        WeaponFamily::Smg => format!("Contains {amount} SMG bullets."),
        WeaponFamily::AssaultRifle => format!("Contains {amount} Assault Rifle bullets."),
        WeaponFamily::Shotgun => format!("Contains {amount} Shotgun shells."),
        WeaponFamily::SniperRifle => format!("Contains {amount} Sniper Rifle bullets."),
        WeaponFamily::Launcher => format!("Contains {amount} Rockets."),
    }
}

fn build_vendor_machine(
    machine: &Machine,
    location: [f32; 3],
    rotation: Rotator,
    item_level: i32,
    restock_seed: u32,
    weapon_pool: &[LoadoutSlot],
) -> VendorMachine {
    let affine = FramePlacement::new(location, rotation, 1.0, [1.0; 3])
        .affine()
        .unwrap_or(crate::frame::Affine::IDENTITY);
    let (world_min, world_max) = transform_aabb(VENDOR_LOCAL_MIN, VENDOR_LOCAL_MAX, &affine);
    let id_seed = hash_u32(&machine.id).wrapping_add(restock_seed);
    let stock = roll_stock_for_kind(machine.kind, item_level, id_seed, weapon_pool);
    VendorMachine {
        id: machine.id.clone(),
        point: machine.point.clone(),
        kind: machine.kind,
        display_name: vendor_display_name(machine.kind).to_string(),
        location,
        rotation,
        world_min,
        world_max,
        stock,
        restock_count: 0,
    }
}

/// Rolls authentic BL2 shelf + Item of the Day stock for one machine kind using `Markup::SANCTUARY_LIVE` and
/// `VENDORS.md` §§2, 3, 6 formulas (**UNVERIFIED** fallback roll order; non-featured shelf rows are sorted into
/// authentic BL2 category order).
pub fn roll_stock_for_kind(
    kind: ShopKind,
    item_level: i32,
    seed: u32,
    weapon_pool: &[LoadoutSlot],
) -> Vec<VendorStockItem> {
    let lvl = item_level.clamp(1, 80);
    let mut stock = match kind {
        ShopKind::Weapons => {
            let mut stock = Vec::new();
            let count = 8usize.min(weapon_pool.len());
            if count > 0 {
                let start = (seed as usize) % weapon_pool.len();
                for i in 0..count {
                    let mut slot = weapon_pool[(start + i) % weapon_pool.len()].clone();
                    let w_lvl = i32::try_from(slot.level).unwrap_or(lvl).clamp(1, 80);
                    if i == 0 {
                        let iotd_rarity = ensure_iotd_min_rarity_name(&slot.rarity_name).to_string();
                        slot.rarity_color = rarity_color_for_band(&iotd_rarity);
                        slot.rarity_name = iotd_rarity;
                    }
                    let mv = slot.monetary_value.max(1);
                    let price = bl2_sanctuary_buy_price(mv, w_lvl);
                    let dmg = if slot.stats.damage.is_finite() {
                        slot.stats.damage.round().max(0.0) as i32
                    } else {
                        0
                    };
                    let clip = slot.stats.clip_size.unwrap_or(0);
                    stock.push(VendorStockItem {
                        title: slot.formatted_title(),
                        subtitle: if i == 0 {
                            format!(
                                "LV {} {} {} | DMG {} MAG {} | ITEM OF THE DAY",
                                slot.level,
                                slot.manufacturer,
                                slot.weapon_type.label(),
                                dmg,
                                clip
                            )
                        } else {
                            format!(
                                "LV {} {} {} | DMG {} MAG {}",
                                slot.level,
                                slot.manufacturer,
                                slot.weapon_type.label(),
                                dmg,
                                clip
                            )
                        },
                        rarity_name: slot.rarity_name.clone(),
                        rarity_color: slot.rarity_color,
                        item_level: w_lvl,
                        monetary_value: mv,
                        price,
                        currency: VendorCurrency::Credits,
                        featured: i == 0,
                        infinite_stock: false,
                        sold_out: false,
                        kind: VendorItemKind::Weapon { slot: Box::new(slot) },
                    });
                }
            }
            stock
        }
        ShopKind::Items => {
            let mut stock = Vec::new();
            // Item of the Day: guaranteed Rare (Blue) or higher Grenade Mod (UNVERIFIED Wave 15B floor).
            let gm_mv = bl2_non_weapon_monetary_value(lvl, 25.0, 2.25);
            let iotd_rarity = ensure_iotd_min_rarity_name("Rare");
            stock.push(VendorStockItem {
                title: "Lobbed Explosive Grenade".to_string(),
                subtitle: format!("LV {lvl} GRENADE MOD | ITEM OF THE DAY"),
                rarity_name: iotd_rarity.to_string(),
                rarity_color: rarity_color_for_band(iotd_rarity),
                item_level: lvl,
                monetary_value: gm_mv,
                price: bl2_sanctuary_buy_price(gm_mv, lvl),
                currency: VendorCurrency::Credits,
                featured: true,
                infinite_stock: false,
                sold_out: false,
                kind: VendorItemKind::Gear {
                    category: "Grenade Mod".to_string(),
                    description: "Standard explosive grenade mod".to_string(),
                },
            });
            // Exact BL2 shop ammo rows (VENDORS.md §6: Pistol 54, SMG 72, AR 54, Shotgun 24, Sniper 18, Launcher 12).
            let ammo_rows: [(WeaponFamily, &str, i32, f64); 6] = [
                (WeaponFamily::Pistol, "Pistol Ammo", 54, 0.9),
                (WeaponFamily::Smg, "SMG Ammo", 72, 0.9),
                (WeaponFamily::AssaultRifle, "Assault Rifle Ammo", 54, 0.9),
                (WeaponFamily::Shotgun, "Shotgun Shells", 24, 0.9),
                (WeaponFamily::SniperRifle, "Sniper Ammo", 18, 0.9),
                (WeaponFamily::Launcher, "Rocket Ammo", 12, 10.0),
            ];
            for (family, name, amount, base_cost) in ammo_rows {
                let mv = bl2_non_weapon_monetary_value(lvl, base_cost, 1.0);
                stock.push(VendorStockItem {
                    title: format!("{name} (+{amount})"),
                    subtitle: bl2_ammo_pack_description(family, amount, false),
                    rarity_name: "Common".to_string(),
                    rarity_color: rarity_color_for_band("Common"),
                    item_level: lvl,
                    monetary_value: mv,
                    price: bl2_sanctuary_buy_price(mv, lvl),
                    currency: VendorCurrency::Credits,
                    featured: false,
                    infinite_stock: true,
                    sold_out: false,
                    kind: VendorItemKind::Ammo { family, amount },
                });
            }
            // Additional shelf grenade mods (Common, base_cost 25, part_total 0.9216).
            let common_gm_mv = bl2_non_weapon_monetary_value(lvl, 25.0, 0.9216);
            for name in ["Longbow Grenade", "Homing Grenade", "Rubberized Grenade"] {
                stock.push(VendorStockItem {
                    title: name.to_string(),
                    subtitle: format!("LV {lvl} GRENADE MOD"),
                    rarity_name: "Common".to_string(),
                    rarity_color: rarity_color_for_band("Common"),
                    item_level: lvl,
                    monetary_value: common_gm_mv,
                    price: bl2_sanctuary_buy_price(common_gm_mv, lvl),
                    currency: VendorCurrency::Credits,
                    featured: false,
                    infinite_stock: false,
                    sold_out: false,
                    kind: VendorItemKind::Gear {
                        category: "Grenade Mod".to_string(),
                        description: name.to_string(),
                    },
                });
            }
            stock
        }
        ShopKind::Health => {
            let mut stock = Vec::new();
            // Item of the Day: Rare Shield (VENDORS.md §6: base_cost 28, part_total 2.6).
            let rare_sh_mv = bl2_non_weapon_monetary_value(lvl, 28.0, 2.6);
            stock.push(VendorStockItem {
                title: "Pangolin Turtle Shield".to_string(),
                subtitle: format!("LV {lvl} SHIELD | ITEM OF THE DAY"),
                rarity_name: "Rare".to_string(),
                rarity_color: rarity_color_for_band("Rare"),
                item_level: lvl,
                monetary_value: rare_sh_mv,
                price: bl2_sanctuary_buy_price(rare_sh_mv, lvl),
                currency: VendorCurrency::Credits,
                featured: true,
                infinite_stock: false,
                sold_out: false,
                kind: VendorItemKind::Gear {
                    category: "Shield".to_string(),
                    description: "High-capacity shield".to_string(),
                },
            });
            // Health Now! (VENDORS.md §6: base_cost 3, heals 25% of Max Health, infinite stock).
            let hp_mv = bl2_non_weapon_monetary_value(lvl, 3.0, 1.0);
            stock.push(VendorStockItem {
                title: "Health Now!".to_string(),
                subtitle: "INSTANTLY HEALS 25% OF MAX HEALTH".to_string(),
                rarity_name: "Health".to_string(),
                rarity_color: [0.98, 0.24, 0.28],
                item_level: lvl,
                monetary_value: hp_mv,
                price: bl2_sanctuary_buy_price(hp_mv, lvl),
                currency: VendorCurrency::Credits,
                featured: false,
                infinite_stock: true,
                sold_out: false,
                kind: VendorItemKind::Health { heal_fraction: 0.25 },
            });
            // Shelf shields (VENDORS.md §6: base_cost 28, part_total 0.96 Common / 1.6 Uncommon).
            let shields: [(&str, &str, f64); 6] = [
                ("Anshin Adaptive Shield", "Uncommon", 1.6),
                ("Tediore Quick Shield", "Common", 0.96),
                ("Dahl Booster Shield", "Common", 0.96),
                ("Maliwan Spike Shield", "Uncommon", 1.6),
                ("Bandit Roid Shield", "Common", 0.96),
                ("Vladof Absorb Shield", "Uncommon", 1.6),
            ];
            for (name, rarity, part_total) in shields {
                let mv = bl2_non_weapon_monetary_value(lvl, 28.0, part_total);
                stock.push(VendorStockItem {
                    title: name.to_string(),
                    subtitle: format!("LV {lvl} SHIELD"),
                    rarity_name: rarity.to_string(),
                    rarity_color: rarity_color_for_band(rarity),
                    item_level: lvl,
                    monetary_value: mv,
                    price: bl2_sanctuary_buy_price(mv, lvl),
                    currency: VendorCurrency::Credits,
                    featured: false,
                    infinite_stock: false,
                    sold_out: false,
                    kind: VendorItemKind::Gear {
                        category: "Shield".to_string(),
                        description: name.to_string(),
                    },
                });
            }
            stock
        }
        ShopKind::BlackMarket => {
            let sdus: [(&str, &str, i32, bool); 6] = [
                ("Backpack SDU", "+3 BACKPACK INVENTORY SLOTS (4 ERIDIUM)", 4, true),
                ("Pistol Ammo SDU", "+100 MAX PISTOL AMMO (ERIDIUM PREVIEW)", 4, false),
                ("SMG Ammo SDU", "+120 MAX SMG AMMO (ERIDIUM PREVIEW)", 4, false),
                ("Assault Rifle Ammo SDU", "+140 MAX AR AMMO (ERIDIUM PREVIEW)", 4, false),
                ("Shotgun Ammo SDU", "+20 MAX SHOTGUN SHELLS (ERIDIUM PREVIEW)", 4, false),
                ("Bank Vault SDU", "+2 SANCTUARY BANK SLOTS (ERIDIUM PREVIEW)", 4, false),
            ];
            sdus.into_iter()
                .map(|(title, subtitle, eridium_cost, is_backpack)| VendorStockItem {
                    title: title.to_string(),
                    subtitle: subtitle.to_string(),
                    rarity_name: "Eridium".to_string(),
                    rarity_color: [0.76, 0.34, 0.98],
                    item_level: lvl,
                    monetary_value: eridium_cost,
                    price: eridium_cost,
                    currency: VendorCurrency::Eridium,
                    // Black Market sells SDU upgrades without an Item of the Day so `Backpack SDU`
                    // sits at row 0 of `SHOP` (**UNVERIFIED** host layout).
                    featured: false,
                    infinite_stock: false,
                    sold_out: false,
                    kind: if is_backpack {
                        VendorItemKind::BackpackSdu {
                            extra_slots: 3,
                            description: subtitle.to_string(),
                        }
                    } else {
                        VendorItemKind::EridiumPreview {
                            description: subtitle.to_string(),
                        }
                    },
                })
                .collect()
        }
        _ => Vec::new(),
    };
    sort_vendor_stock(kind, &mut stock);
    stock
}

fn infer_health_gear_slot(item: &VendorStockItem, rolled_gear: Option<&GearItem>) -> Option<GearSlotKind> {
    if let Some(gear) = rolled_gear {
        return Some(gear.slot);
    }
    if let VendorItemKind::Gear { category, .. } = &item.kind
        && let Some(slot) = GearSlotKind::from_category_hint(category)
    {
        return Some(slot);
    }
    let hay = format!(
        "{} {}",
        item.title.to_ascii_lowercase(),
        item.subtitle.to_ascii_lowercase()
    );
    if hay.contains("class mod") {
        Some(GearSlotKind::ClassMod)
    } else if hay.contains("relic") || hay.contains("artifact") {
        Some(GearSlotKind::Relic)
    } else if hay.contains("shield") {
        Some(GearSlotKind::Shield)
    } else if hay.contains("grenade") {
        Some(GearSlotKind::GrenadeMod)
    } else {
        None
    }
}

/// Returns `(primary_group, secondary_rank)` for sorting vendor stock into authentic BL2 shelf order:
/// - Featured `ITEM OF THE DAY` rows stay at index 0 (`(0, 0)`).
/// - `ShopKind::Items` (Ammo Dump, live-confirmed `04_real_vendor_ammo_buy.png`):
///   `AMMO` (canonical Pistol, SMG, AR, Shotgun, Sniper, Rocket) -> `GRENADES` -> `GRENADE MODS`.
/// - `ShopKind::Health` (Dr. Zed's Meds; `RELICS` placement **UNVERIFIED**):
///   `HEALTH` -> `SHIELDS` -> `CLASS MODS` -> `RELICS`.
fn vendor_shelf_sort_key(
    kind: ShopKind,
    item: &VendorStockItem,
    rolled_gear: Option<&GearItem>,
) -> (u8, usize) {
    if item.featured {
        return (0, 0);
    }
    match kind {
        ShopKind::Items => match &item.kind {
            VendorItemKind::Ammo { family, .. } => {
                if item.title.to_ascii_lowercase().contains("grenade") {
                    (2, 0)
                } else {
                    (1, family_index(*family))
                }
            }
            VendorItemKind::Gear { .. } => (3, 0),
            _ => (4, 0),
        },
        ShopKind::Health => match &item.kind {
            VendorItemKind::Health { .. } => (1, 0),
            VendorItemKind::Gear { .. } => match infer_health_gear_slot(item, rolled_gear) {
                Some(GearSlotKind::Shield) => (2, 0),
                Some(GearSlotKind::ClassMod) => (3, 0),
                Some(GearSlotKind::Relic) => (4, 0),
                Some(GearSlotKind::GrenadeMod) | None => (5, 0),
            },
            _ => (5, 0),
        },
        _ => (1, 0),
    }
}

/// Sorts `stock` and its parallel `rolled_gear` sidecar in strict 1:1 lockstep into authentic BL2
/// vending machine shelf order, keeping any `featured` Item of the Day row at the front and
/// preserving relative roll order within each category.
pub(crate) fn sort_vendor_stock_with_gear(
    kind: ShopKind,
    stock: &mut Vec<VendorStockItem>,
    sidecar: &mut Vec<Option<GearItem>>,
) {
    if sidecar.len() != stock.len() {
        sidecar.resize(stock.len(), None);
    }
    let mut paired: Vec<(VendorStockItem, Option<GearItem>)> =
        stock.drain(..).zip(sidecar.drain(..)).collect();
    paired.sort_by_key(|(item, gear)| vendor_shelf_sort_key(kind, item, gear.as_ref()));
    for (item, gear) in paired {
        stock.push(item);
        sidecar.push(gear);
    }
}

/// Sorts `stock` (without a `rolled_gear` sidecar) into authentic BL2 vending machine shelf order.
fn sort_vendor_stock(kind: ShopKind, stock: &mut [VendorStockItem]) {
    stock.sort_by_key(|item| vendor_shelf_sort_key(kind, item, None));
}

fn hash_u32(s: &str) -> u32 {
    let mut h = 2_166_136_261u32;
    for b in s.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16_777_619);
    }
    h
}

// ---------------------------------------------------------------------------------------------------------------
// Real BL2 ItemPool Stock Rolling & PoolDrop Conversion (Lane Q2-REAL-VENDOR-ITEMPOOLS-AND-BUYBACK)
// ---------------------------------------------------------------------------------------------------------------

/// Live-confirmed `VENDORS.md` §6 standard weapon-family ammo rows (guaranteed present on Ammo Dump).
const STANDARD_AMMO_SPECS: [AmmoShopSpec; 6] = [
    AmmoShopSpec {
        family: WeaponFamily::Pistol,
        name: "Pistol Ammo",
        amount: 54,
        base_cost: 0.9,
        is_grenade: false,
    },
    AmmoShopSpec {
        family: WeaponFamily::Smg,
        name: "SMG Ammo",
        amount: 72,
        base_cost: 0.9,
        is_grenade: false,
    },
    AmmoShopSpec {
        family: WeaponFamily::AssaultRifle,
        name: "Assault Rifle Ammo",
        amount: 54,
        base_cost: 0.9,
        is_grenade: false,
    },
    AmmoShopSpec {
        family: WeaponFamily::Shotgun,
        name: "Shotgun Shells",
        amount: 24,
        base_cost: 0.9,
        is_grenade: false,
    },
    AmmoShopSpec {
        family: WeaponFamily::SniperRifle,
        name: "Sniper Ammo",
        amount: 18,
        base_cost: 0.9,
        is_grenade: false,
    },
    AmmoShopSpec {
        family: WeaponFamily::Launcher,
        name: "Rocket Ammo",
        amount: 12,
        base_cost: 10.0,
        is_grenade: false,
    },
];

/// Live-confirmed `VENDORS.md` §6 grenade ammo pack specification (`3` grenades, base cost `5.0`).
const GRENADE_AMMO_SPEC: AmmoShopSpec = AmmoShopSpec {
    family: WeaponFamily::Launcher,
    name: "Grenade Ammo",
    amount: 3,
    base_cost: 5.0,
    is_grenade: true,
};

/// Single-precision reciprocal `1.0f32 / 32767.0f32` matching `ow_mission::vendors::generate_inventory`.
const VENDOR_RECIP_32767: f32 = 1.0f32 / 32767.0f32;

/// Deterministic non-zero 32-bit seed derived from `(base_seed, machine_idx, restock_count)`.
fn machine_roll_seed(base_seed: u32, machine_idx: usize, restock_count: u32) -> u32 {
    let mut x = base_seed
        .wrapping_add((machine_idx as u32).wrapping_mul(0x9E37_79B9))
        .wrapping_add(restock_count.wrapping_mul(0x85EB_CA6B));
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    if x == 0 { 1 } else { x }
}

fn drop_roll_seed(machine_seed: u32, drop_idx: usize, featured: bool) -> u64 {
    let tag = if featured { 0xA5A5_5A5Au64 } else { 0x1357_9BDFu64 };
    (u64::from(machine_seed) << 32)
        ^ tag
        ^ (drop_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// Classifies a rolled `PoolDrop` by its balance path, UE3 class name, and pool chain (`VENDORS.md` §6;
/// **UNVERIFIED** fallback heuristics when class metadata is absent).
pub fn classify_pool_drop(balance_path: &str, balance_class: &str, chain: &[String]) -> PoolDropCategory {
    let lower = balance_path.to_ascii_lowercase();
    let short_cls = balance_class.rsplit('.').next().unwrap_or(balance_class);
    let cls_lower = short_cls.to_ascii_lowercase();

    // Skip unsupported Ammo SDU / CustomItem definitions (VENDORS.md §6: no MonetaryValue calculator).
    if lower.contains("ammosdu") || lower.contains("customitem_ammo") || lower.contains("gd_customitems") {
        return PoolDropCategory::Skip;
    }

    // Health Now! (`GD_BuffDrinks.A_Item.BuffDrink_HealingInstant` / `ItemGrade_HealthDrops`).
    if lower.contains("healthdrops")
        || lower.contains("buffdrink_healing")
        || lower.contains("healinginstant")
        || lower.contains("healthvial")
        || lower.contains("health_instant")
        || lower.contains("healthnow")
    {
        return PoolDropCategory::Health;
    }

    // Ammo packs (`GD_Ammodrops.Shop.ItemGrade_AmmoShop_*` / `AmmoShop_*`). Checked before grenade mods so
    // `ItemGrade_AmmoShop_Grenade` maps to Grenade Ammo (+3), not a Grenade Mod!
    if lower.contains("ammodrops")
        || lower.contains("ammoshop")
        || lower.contains("ammo_")
        || lower.contains("_ammo")
    {
        if let Some(spec) = ammo_spec_from_text(&lower) {
            return PoolDropCategory::Ammo(spec);
        }
    }

    // Weapons.
    if cls_lower == "weaponbalancedefinition"
        || cls_lower == "missionweaponbalancedefinition"
        || lower.contains("gd_weap_")
        || lower.contains("weaponbalance")
        || (lower.contains("weap_") && !lower.contains("weap_grenades"))
    {
        return PoolDropCategory::Weapon;
    }

    // Non-weapon gear: Class Mods, Relics/Artifacts, Shields, Grenade Mods.
    if cls_lower == "classmodbalancedefinition"
        || lower.contains("classmod")
        || lower.contains("gd_classmods")
        || lower.contains("com_")
    {
        return PoolDropCategory::Gear(GearSlotKind::ClassMod);
    }
    if cls_lower == "artifactbalancedefinition"
        || lower.contains("artifact")
        || lower.contains("relic")
        || lower.contains("gd_artifacts")
    {
        return PoolDropCategory::Gear(GearSlotKind::Relic);
    }
    if lower.contains("shield") || lower.contains("gd_shields") || lower.contains("item_shields") {
        return PoolDropCategory::Gear(GearSlotKind::Shield);
    }
    if lower.contains("grenademod")
        || lower.contains("gd_grenademods")
        || lower.contains("gm_")
        || lower.contains("grenade")
    {
        return PoolDropCategory::Gear(GearSlotKind::GrenadeMod);
    }

    // Chain-based fallback for synthetic or minimally named pool fixtures.
    for pool in chain {
        let p = pool.to_ascii_lowercase();
        if p.contains("healthdrops")
            || p.contains("healing")
            || p.contains("healthvial")
            || p.contains("healthnow")
            || (p.contains("health") && !p.contains("healthshop"))
        {
            return PoolDropCategory::Health;
        }
        if p.contains("ammo") {
            if let Some(spec) = ammo_spec_from_text(&p) {
                return PoolDropCategory::Ammo(spec);
            }
        }
        if p.contains("weapon") || p.contains("gun") {
            return PoolDropCategory::Weapon;
        }
        if p.contains("classmod") {
            return PoolDropCategory::Gear(GearSlotKind::ClassMod);
        }
        if p.contains("artifact") || p.contains("relic") {
            return PoolDropCategory::Gear(GearSlotKind::Relic);
        }
        if p.contains("shield") {
            return PoolDropCategory::Gear(GearSlotKind::Shield);
        }
        if p.contains("grenade") {
            return PoolDropCategory::Gear(GearSlotKind::GrenadeMod);
        }
    }

    PoolDropCategory::Skip
}

fn ammo_spec_from_text(lower: &str) -> Option<AmmoShopSpec> {
    if lower.contains("grenade") {
        return Some(GRENADE_AMMO_SPEC);
    }
    if lower.contains("pistol") || lower.contains("repeater") {
        return Some(STANDARD_AMMO_SPECS[0]);
    }
    if lower.contains("smg") || lower.contains("submachine") {
        return Some(STANDARD_AMMO_SPECS[1]);
    }
    // Check "sniper" before "rifle" so `SniperRifle` / `Sniper_Rifle` never misclassifies as Assault Rifle.
    if lower.contains("sniper") {
        return Some(STANDARD_AMMO_SPECS[4]);
    }
    if lower.contains("combatrifle")
        || lower.contains("assaultrifle")
        || lower.contains("assault_rifle")
        || lower.contains("rifle")
        || lower.contains("_ar")
    {
        return Some(STANDARD_AMMO_SPECS[2]);
    }
    if lower.contains("shotgun") || lower.contains("shell") {
        return Some(STANDARD_AMMO_SPECS[3]);
    }
    if lower.contains("launcher") || lower.contains("rocket") {
        return Some(STANDARD_AMMO_SPECS[5]);
    }
    None
}

/// Builds a [`VendorStockItem`] from a rolled [`LoadoutSlot`] weapon using live-confirmed [`bl2_sanctuary_buy_price`].
pub fn stock_item_from_weapon_slot(slot: LoadoutSlot, fallback_level: i32, featured: bool) -> VendorStockItem {
    let w_lvl = i32::try_from(slot.level).unwrap_or(fallback_level).clamp(1, 80);
    let mv = slot.monetary_value.max(1);
    let price = bl2_sanctuary_buy_price(mv, w_lvl);
    let dmg = slot.stats.damage.round() as i32;
    let clip = slot.stats.clip_size.unwrap_or(0);
    let subtitle = if featured {
        format!(
            "LV {} {} {} | DMG {} MAG {} | ITEM OF THE DAY",
            slot.level,
            slot.manufacturer,
            slot.weapon_type.label(),
            dmg,
            clip
        )
    } else {
        format!(
            "LV {} {} {} | DMG {} MAG {}",
            slot.level,
            slot.manufacturer,
            slot.weapon_type.label(),
            dmg,
            clip
        )
    };
    VendorStockItem {
        title: slot.formatted_title(),
        subtitle,
        rarity_name: slot.rarity_name.clone(),
        rarity_color: slot.rarity_color,
        item_level: w_lvl,
        monetary_value: mv,
        price,
        currency: VendorCurrency::Credits,
        featured,
        infinite_stock: false,
        sold_out: false,
        kind: VendorItemKind::Weapon { slot: Box::new(slot) },
    }
}

/// Builds a [`VendorStockItem`] from a package-rolled [`GearItem`] (Shield, Grenade Mod, Class Mod, or Relic)
/// using its real `monetary_value`, rarity, manufacturer, and live-confirmed [`bl2_sanctuary_buy_price`].
pub fn stock_item_from_rolled_gear(gear: &GearItem, featured: bool) -> VendorStockItem {
    let g_lvl = i32::try_from(gear.level).unwrap_or(1).clamp(1, 80);
    let mv = gear.monetary_value.max(1);
    let price = bl2_sanctuary_buy_price(mv, g_lvl);
    let cat_upper = gear.slot.label().to_ascii_uppercase();
    let subtitle = if featured {
        format!("LV {g_lvl} {} {cat_upper} | ITEM OF THE DAY", gear.manufacturer)
    } else {
        format!("LV {g_lvl} {} {cat_upper}", gear.manufacturer)
    };
    let description = gear
        .stats
        .iter()
        .take(3)
        .map(|s| format!("{} {}", s.label, s.display))
        .collect::<Vec<_>>()
        .join(" | ");
    VendorStockItem {
        title: gear.title.clone(),
        subtitle,
        rarity_name: gear.rarity_name.clone(),
        rarity_color: gear.rarity_color,
        item_level: g_lvl,
        monetary_value: mv,
        price,
        currency: VendorCurrency::Credits,
        featured,
        infinite_stock: false,
        sold_out: false,
        kind: VendorItemKind::Gear {
            category: gear.slot.label().to_string(),
            description: if description.is_empty() {
                gear.title.clone()
            } else {
                description
            },
        },
    }
}

/// Builds a [`VendorStockItem`] for an ammo pack using `VENDORS.md` §6 live-confirmed pack amounts and base costs.
pub fn stock_item_from_ammo_spec(spec: AmmoShopSpec, item_level: i32, featured: bool) -> VendorStockItem {
    let lvl = item_level.clamp(1, 80);
    let mv = bl2_non_weapon_monetary_value(lvl, spec.base_cost, 1.0);
    let subtitle = bl2_ammo_pack_description(spec.family, spec.amount, spec.is_grenade);
    VendorStockItem {
        title: format!("{} (+{})", spec.name, spec.amount),
        subtitle,
        rarity_name: "Common".to_string(),
        rarity_color: rarity_color_for_band("Common"),
        item_level: lvl,
        monetary_value: mv,
        price: bl2_sanctuary_buy_price(mv, lvl),
        currency: VendorCurrency::Credits,
        featured,
        infinite_stock: true,
        sold_out: false,
        kind: VendorItemKind::Ammo {
            family: spec.family,
            amount: spec.amount,
        },
    }
}

/// Builds the `Health Now!` [`VendorStockItem`] (`VENDORS.md` §6: `base_cost 3`, `heal_fraction 0.25`, infinite stock).
pub fn stock_item_from_health(item_level: i32, featured: bool) -> VendorStockItem {
    let lvl = item_level.clamp(1, 80);
    let mv = bl2_non_weapon_monetary_value(lvl, 3.0, 1.0);
    VendorStockItem {
        title: "Health Now!".to_string(),
        subtitle: "INSTANTLY HEALS 25% OF MAX HEALTH".to_string(),
        rarity_name: "Health".to_string(),
        rarity_color: [0.98, 0.24, 0.28],
        item_level: lvl,
        monetary_value: mv,
        price: bl2_sanctuary_buy_price(mv, lvl),
        currency: VendorCurrency::Credits,
        featured,
        infinite_stock: true,
        sold_out: false,
        kind: VendorItemKind::Health { heal_fraction: 0.25 },
    }
}

/// Converts one [`PoolDrop`] plus optional pre-rolled [`LoadoutSlot`] / [`GearItem`] into a
/// `(VendorStockItem, Option<GearItem>)` pair, returning `None` for skipped/unusable drops.
pub fn stock_item_from_pool_drop(
    drop: &PoolDrop,
    balance_class: &str,
    item_level: i32,
    featured: bool,
    rolled_weapon: Option<LoadoutSlot>,
    rolled_gear: Option<GearItem>,
) -> Option<(VendorStockItem, Option<GearItem>)> {
    stock_item_from_balance_drop(
        &drop.balance,
        balance_class,
        &drop.chain,
        item_level,
        featured,
        rolled_weapon,
        rolled_gear,
    )
}

/// Converts a dropped balance path, UE3 class name, and pool chain plus optional pre-rolled
/// [`LoadoutSlot`] / [`GearItem`] into a `(VendorStockItem, Option<GearItem>)` pair.
pub fn stock_item_from_balance_drop(
    balance_path: &str,
    balance_class: &str,
    chain: &[String],
    item_level: i32,
    featured: bool,
    rolled_weapon: Option<LoadoutSlot>,
    rolled_gear: Option<GearItem>,
) -> Option<(VendorStockItem, Option<GearItem>)> {
    let lvl = item_level.clamp(1, 80);
    match classify_pool_drop(balance_path, balance_class, chain) {
        PoolDropCategory::Weapon => {
            let slot = rolled_weapon?;
            Some((stock_item_from_weapon_slot(slot, lvl, featured), None))
        }
        PoolDropCategory::Gear(slot_kind) => {
            if let Some(gear) = rolled_gear {
                let stock = stock_item_from_rolled_gear(&gear, featured);
                Some((stock, Some(gear)))
            } else {
                // Fallback synthetic gear stand-in when the dropped balance cannot be rolled from packages.
                let (base_cost, part_total) = match slot_kind {
                    GearSlotKind::Shield => (28.0, if featured { 2.6 } else { 1.6 }),
                    GearSlotKind::GrenadeMod => (25.0, if featured { 1.536 } else { 0.9216 }),
                    GearSlotKind::ClassMod => (40.0, if featured { 1.6 } else { 0.96 }),
                    // UNVERIFIED stand-in Relic base cost (`VENDORS.md` §6 does not list a Relic base cost).
                    GearSlotKind::Relic => (30.0, if featured { 1.6 } else { 0.96 }),
                };
                let rarity = if featured { "Rare" } else { "Uncommon" };
                let mv = bl2_non_weapon_monetary_value(lvl, base_cost, part_total);
                let leaf = balance_path.rsplit('.').next().unwrap_or(balance_path).replace('_', " ");
                let title = if leaf.trim().is_empty() {
                    slot_kind.label().to_string()
                } else {
                    leaf
                };
                let gear = gear_item_from_vendor(
                    0,
                    slot_kind,
                    &title,
                    rarity,
                    u32::try_from(lvl).unwrap_or(1),
                    mv,
                    balance_path,
                );
                let stock = stock_item_from_rolled_gear(&gear, featured);
                Some((stock, Some(gear)))
            }
        }
        PoolDropCategory::Ammo(spec) => Some((stock_item_from_ammo_spec(spec, lvl, featured), None)),
        PoolDropCategory::Health => Some((stock_item_from_health(lvl, featured), None)),
        PoolDropCategory::Skip => None,
    }
}

/// Minimal offline [`AttrWorld`] backed by an optional shared [`DefStore`] for `ow_mission::vendors::generate_inventory`
/// in `ParityMode::Off` (**UNVERIFIED** host harness).
struct VendorPoolAttrWorld {
    space: ObjectSpace,
    defs: Option<DefStore>,
    slots: GlobalSlots,
    globals_cached: Option<ObjRef>,
}

impl VendorPoolAttrWorld {
    fn new(defs: Option<DefStore>) -> Self {
        Self {
            space: ObjectSpace::new(),
            defs,
            slots: GlobalSlots::default(),
            globals_cached: None,
        }
    }
}

impl AttrWorld for VendorPoolAttrWorld {
    fn parts(&mut self) -> WorldParts<'_> {
        WorldParts::new(&mut self.space, self.defs.as_mut())
    }

    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        if let Some(g) = self.globals_cached {
            return Ok(g);
        }
        if let Some(defs) = self.defs.as_mut()
            && let Ok(path) = ObjectPath::parse("GD_Globals.General.Globals")
            && let Ok(Some(obj)) = defs.find(&mut self.space, &path)
        {
            self.globals_cached = Some(obj);
            return Ok(obj);
        }
        Err(NotYet::layer_absent("vendor pool globals", "ow-host::vendors", "VENDORS.md").into())
    }

    fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(self.globals().ok())
    }

    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(None)
    }

    fn global_slots(&mut self) -> &mut GlobalSlots {
        &mut self.slots
    }

    fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
        Ok(())
    }

    fn rng(&mut self, _: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        Err(NotYet::layer_absent("vendor pool rng", "ow-host::vendors", "VENDORS.md").into())
    }
}

/// Known BL2 DLC level prefixes (case-insensitive) that need `DLC/*_Startup_SF.upk` packages scanned into
/// [`VendorPoolRollSession`] (**UNVERIFIED** host heuristic).
const DLC_LEVEL_PREFIXES: &[&str] = &[
    "orchid_",
    "iris_",
    "sage_",
    "aster_",
    "anemone_",
    "allium_",
    "gladiolus_",
    "lobelia_",
    "lilac_",
    "hunger_",
    "xmas_",
    "halloween_",
    "easter_",
    "weddingday_",
    "testingzone_",
    "distillery_",
    "mercenaryday_",
];

/// Returns `true` only when `level_names` includes a DLC map (matching a DLC prefix or absent from base `cooked`),
/// allowing base-game maps such as `Sanctuary_P` and `SouthernShelf_P` to skip scanning all 20+ DLC
/// `*_Startup_SF.upk` packages (**UNVERIFIED** host heuristic).
pub(crate) fn level_names_need_dlc_startup(cooked: &Path, level_names: &[String]) -> bool {
    if level_names.is_empty() {
        return false;
    }
    for name in level_names {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if DLC_LEVEL_PREFIXES.iter().any(|prefix| lower.starts_with(prefix)) {
            return true;
        }
        let file_name = if lower.ends_with(".upk") {
            trimmed.to_string()
        } else {
            format!("{trimmed}.upk")
        };
        if ow_core::install::resolve_child(cooked, &file_name)
            .ok()
            .flatten()
            .is_none()
        {
            return true;
        }
    }
    false
}

/// Shared rolling session opened once per [`VendorsState::from_map_view_with_pools`] or restock pass so `Startup.upk`,
/// level packages, `RollData`, `Registry`, `DefStore`, and (lazily) `WeaponEvaluator` are not reloaded per drop.
struct VendorPoolRollSession {
    cooked: PathBuf,
    data: RollData,
    reg: Registry,
    sys: AttributeSystem,
    attr_world: VendorPoolAttrWorld,
    evaluator: Option<WeaponEvaluator>,
    evaluator_tried: bool,
}

impl VendorPoolRollSession {
    fn open(cooked_or_install: &Path, level_names: &[String]) -> Option<Self> {
        let (cooked, _) = resolve_cooked_and_content_root(cooked_or_install);
        let include_dlc = level_names_need_dlc_startup(&cooked, level_names);
        Self::open_with_options(cooked_or_install, level_names, include_dlc, None)
    }

    fn open_with_options(
        cooked_or_install: &Path,
        level_names: &[String],
        include_dlc: bool,
        shared_store: Option<PackageStore>,
    ) -> Option<Self> {
        let (cooked, content_root) = resolve_cooked_and_content_root(cooked_or_install);
        if !cooked.exists() {
            return None;
        }

        let mut pkg_files: Vec<PathBuf> = Vec::new();
        let mut push_unique = |p: PathBuf| {
            if !pkg_files.iter().any(|existing| existing == &p) && p.is_file() {
                pkg_files.push(p);
            }
        };

        // Include level packages first (holding map-local shop ammo/health balances), then Startup.upk.
        // Only scan DLC *_Startup_SF.upk packages when `include_dlc` is true (DLC maps).
        for name in level_names {
            let file_name = format!("{name}.upk");
            if let Ok(Some(p)) = ow_core::install::resolve_child(&cooked, &file_name) {
                push_unique(p);
            }
        }
        if let Ok(Some(startup)) = ow_core::install::resolve_child(&cooked, "Startup.upk") {
            push_unique(startup);
        }
        if include_dlc {
            collect_dlc_startup_packages(&content_root, &mut push_unique);
        }

        if pkg_files.is_empty() {
            return None;
        }

        let census_input = build_census_input_from_files(&content_root, &pkg_files);
        if census_input.paths.is_empty() {
            return None;
        }
        let data = RollData::new(&census_input).ok()?;
        let root_text = python_path_text(&census_input.root.to_string_lossy());
        let reg = build_from_census(census_input, &root_text);
        let sys = AttributeSystem::standard().ok()?;
        let defs = match shared_store {
            Some(store) => Some(DefStore::new(store, IdentityPolicy::FirstInScanOrder, ParityMode::Off)),
            None => DefStore::open(cooked.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).ok(),
        };

        Some(Self {
            cooked,
            data,
            reg,
            sys,
            attr_world: VendorPoolAttrWorld::new(defs),
            evaluator: None,
            evaluator_tried: false,
        })
    }

    fn roll_weapon_drop(
        &mut self,
        balance_path: &str,
        item_level: i32,
        seed: u64,
        cooked_dir: &Path,
        external_evaluator: Option<&mut WeaponEvaluator>,
    ) -> Option<LoadoutSlot> {
        let lvl = item_level.clamp(1, 80);
        let mut already_in_reg = false;
        if let Ok(obj_path) = ObjectPath::parse(balance_path)
            && let Some(snap) = vendor_balance_snapshot(lvl, 0)
        {
            already_in_reg = self.reg.balance(balance_path).is_some();
            let seed_u32 = ((seed ^ (seed >> 32)) as u32).max(1);
            let mut rng = CrtRand::new(seed_u32);
            let mut rw = RollWorld::new(&mut self.attr_world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &self.sys, &self.data, ParityMode::Reference);
            if let Ok(RollResult::Item(item)) = roll(&self.reg, &obj_path, &mut cx)
                && item.kind == "weapon"
            {
                let slot = if let Some(ext_eval) = external_evaluator {
                    build_vendor_weapon_slot_with_eval(*item, &self.data, Some(ext_eval))
                } else {
                    if !self.evaluator_tried {
                        self.evaluator = WeaponEvaluator::open(&self.cooked).ok();
                        self.evaluator_tried = true;
                    }
                    build_vendor_weapon_slot_with_eval(*item, &self.data, self.evaluator.as_mut())
                };
                if let Some(slot) = slot {
                    return Some(slot);
                }
            }
        }
        if already_in_reg {
            // Balance was already loaded in `self.reg` and rejected (e.g. non-rollable at this level);
            // skip redundant disk rescan of `Startup.upk`.
            return None;
        }
        // Fallback to one-shot `loadout::roll_weapon_balance` when the balance wasn't in the startup+map registry.
        let lvl_u32 = u32::try_from(lvl).unwrap_or(DEFAULT_VENDOR_LEVEL as u32);
        roll_weapon_balance(cooked_dir, WeaponRegistryScope::BaseStartupOnly, balance_path, lvl_u32, seed).ok()
    }

    /// Rolls a non-weapon gear drop (Shield, Grenade Mod, Class Mod, or Relic) directly from this session's
    /// already-loaded `Registry` and `RollData` with zero extra `.upk` disk reads (lane PERF-FAST-LOAD-RAM,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    fn roll_gear_drop(
        &mut self,
        balance_path: &str,
        expected_slot: GearSlotKind,
        item_level: i32,
        seed: u64,
    ) -> Option<GearItem> {
        if self.reg.balance(balance_path).is_none() {
            return None;
        }
        let lvl = item_level.clamp(1, 80);
        let obj_path = ObjectPath::parse(balance_path).ok()?;
        let snap = vendor_balance_snapshot(lvl, 0)?;
        let seed_u32 = ((seed ^ (seed >> 32)) as u32).max(1);
        let mut rng = CrtRand::new(seed_u32);
        let mut rw = RollWorld::new(&mut self.attr_world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &self.sys, &self.data, ParityMode::Reference);
        let Ok(RollResult::Item(rolled)) = roll(&self.reg, &obj_path, &mut cx) else {
            return None;
        };
        let slot_kind = match rolled.kind.to_ascii_lowercase().as_str() {
            "shield" => GearSlotKind::Shield,
            "grenade" | "grenade_mod" | "grenademod" => GearSlotKind::GrenadeMod,
            "class_mod" | "classmod" => GearSlotKind::ClassMod,
            "artifact" | "relic" => GearSlotKind::Relic,
            _ => expected_slot,
        };
        Some(build_vendor_gear_item(slot_kind, *rolled, &self.data))
    }
}

fn resolve_cooked_and_content_root(path: &Path) -> (PathBuf, PathBuf) {
    if let Ok(Some(cooked)) = ow_core::install::cooked_folder(path) {
        let content = ow_core::install::content_root(path).unwrap_or_else(|_| path.to_path_buf());
        return (cooked, content);
    }
    if ow_core::install::ends_with(path, "WillowGame/CookedPCConsole")
        && let Some(content) = path.parent().and_then(Path::parent)
    {
        return (path.to_path_buf(), content.to_path_buf());
    }
    let content = ow_core::install::content_root(path).unwrap_or_else(|_| path.to_path_buf());
    (path.to_path_buf(), content)
}

fn collect_dlc_startup_packages(content_root: &Path, push: &mut impl FnMut(PathBuf)) {
    let Ok(Some(dlc_dir)) = ow_core::install::resolve_child(content_root, "DLC") else {
        return;
    };
    fn walk(dir: &Path, depth: u32, push: &mut impl FnMut(PathBuf)) {
        if depth > 5 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut children: Vec<(String, PathBuf, bool)> = entries
            .flatten()
            .map(|e| {
                let p = e.path();
                let key = e.file_name().to_string_lossy().to_ascii_lowercase();
                let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                (key, p, is_dir)
            })
            .collect();
        children.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (name, p, is_dir) in children {
            if is_dir {
                walk(&p, depth + 1, push);
            } else if name.ends_with("_startup_sf.upk") {
                push(p);
            }
        }
    }
    walk(&dlc_dir, 0, push);
}

fn scan_vendor_census_file(file: &Path) -> Option<(PathBuf, Vec<(String, String, i32)>)> {
    let pkg = Package::load(file).ok()?;
    let mut rows = Vec::with_capacity(pkg.exports.len());
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else {
            break;
        };
        let Ok(obj) = pkg.object(exp) else {
            continue;
        };
        let class = if obj.class == 0 {
            "Core.Class".to_string()
        } else {
            match pkg.path_of(obj.class) {
                Ok(c) => c,
                Err(_) => continue,
            }
        };
        let Ok(path) = pkg.path_of(exp) else {
            continue;
        };
        rows.push((path, class, exp));
    }
    Some((file.to_path_buf(), rows))
}

fn build_census_input_from_files(root: &Path, files: &[PathBuf]) -> CensusInput {
    let mut input = CensusInput::new(root.to_path_buf());
    let mut by_path: DetMap<String, Vec<Holder>> = DetMap::new();
    let mut order: Vec<String> = Vec::new();

    let scanned: Vec<Option<(PathBuf, Vec<(String, String, i32)>)>> = if files.len() <= 2 {
        files.iter().map(|f| scan_vendor_census_file(f)).collect()
    } else {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4)
            .min(files.len());
        let chunk_size = files.len().div_ceil(workers);
        std::thread::scope(|s| {
            let handles: Vec<_> = files
                .chunks(chunk_size)
                .map(|chunk| {
                    s.spawn(move || {
                        chunk
                            .iter()
                            .map(|f| scan_vendor_census_file(f))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let mut merged = Vec::with_capacity(files.len());
            for handle in handles {
                if let Ok(chunk_rows) = handle.join() {
                    merged.extend(chunk_rows);
                }
            }
            merged
        })
    };

    for entry in scanned.into_iter().flatten() {
        let (file, rows) = entry;
        input.files.push(file.clone());
        for (path, class, exp) in rows {
            let holders = by_path.entry(path.clone()).or_insert_with(|| {
                order.push(path);
                Vec::new()
            });
            holders.push(Holder::new(file.clone(), class, exp));
        }
    }
    for path in order {
        if let Some(holders) = by_path.remove(&path) {
            input.paths.push(PathHolders::new(path, holders));
        }
    }
    input
}

fn vendor_balance_snapshot(level: i32, awesome_level: i32) -> Option<BalanceSnapshot> {
    let lvl = level.clamp(1, 80);
    BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(lvl),
        GameStage(lvl),
        AwesomeLevel::new(awesome_level.max(0)),
        LevelCapUpgrades::ALL,
    )
    .ok()
}

fn eval_const_init_i32(pv: &Pv) -> Option<i32> {
    if matches!(pv, Pv::Null) {
        return None;
    }
    if let Some(n) = pv.number()
        && n.is_finite()
    {
        return Some(trunc_i32_f64(n));
    }
    // Check constant AttributeInitializationData (`BaseValueConstant * BaseValueScaleConstant`) only when no
    // external attribute or init definition is required.
    let has_attr = pv
        .at("BaseValueAttribute")
        .as_str()
        .is_some_and(|s| !s.is_empty() && s != "None");
    let has_init = pv
        .at("InitializationDefinition")
        .as_str()
        .is_some_and(|s| !s.is_empty() && s != "None");
    if has_attr || has_init {
        return None;
    }
    let base = match pv.at("BaseValueConstant") {
        Pv::Null => 0.0,
        other => other.number()?,
    };
    let scale = pv.at("BaseValueScaleConstant").number().unwrap_or(1.0);
    let val = base * scale;
    val.is_finite().then(|| trunc_i32_f64(val))
}

/// Reads optional `FeaturedItemGameStage` and `FeaturedItemAwesomeLevel` from the machine's factory or definition
/// object in `level.lookup`, falling back to `DEFAULT_FEATURED_AWESOME_LEVEL` when untagged or unevaluable
/// (**UNVERIFIED** fallback).
fn read_featured_overrides(level: &LevelView, machine: &Machine) -> (Option<i32>, Option<i32>) {
    let factory = level.lookup.get(&machine.factory);
    let def = machine.definition.as_deref().and_then(|d| level.lookup.get(d));

    let read_field = |name: &str| -> Option<i32> {
        factory
            .as_ref()
            .and_then(|f| eval_const_init_i32(f.at(name)))
            .or_else(|| def.as_ref().and_then(|d| eval_const_init_i32(d.at(name))))
    };

    let stage = read_field("FeaturedItemGameStage").filter(|s| *s > 0);
    let awesome = read_field("FeaturedItemAwesomeLevel").or(Some(DEFAULT_FEATURED_AWESOME_LEVEL));
    (stage, awesome)
}

fn roll_attachments_fallback(
    attachments: &[ow_mission::vendors::Attachment],
    pools: &PoolData,
    reg: &Registry,
    cx: &mut RollCx,
) -> Vec<PoolDrop> {
    let mut out = Vec::new();
    for att in attachments {
        let Ok(rng) = cx.eval.world.rng(CrtStream::LootPool) else {
            break;
        };
        let r = rng.rand15();
        let roll_val = f32::from(r) * VENDOR_RECIP_32767;
        // Evaluate constant probability cleanly; fall back to 1.0 when PoolProbability references runtime-only attrs
        // so attachments still roll deterministically (**UNVERIFIED** offline fallback).
        let prob = eval_const_init_f32(&att.probability).unwrap_or(1.0);
        if prob > 0.0
            && roll_val <= prob
            && let Ok(drops) = roll_attachment(pools, reg, att, cx)
        {
            out.extend(drops);
        }
    }
    out
}

fn eval_const_init_f32(pv: &Pv) -> Option<f32> {
    if matches!(pv, Pv::Null) {
        return Some(0.0);
    }
    if let Some(n) = pv.number()
        && n.is_finite()
    {
        return Some(n as f32);
    }
    let has_attr = pv
        .at("BaseValueAttribute")
        .as_str()
        .is_some_and(|s| !s.is_empty() && s != "None");
    let has_init = pv
        .at("InitializationDefinition")
        .as_str()
        .is_some_and(|s| !s.is_empty() && s != "None");
    if has_attr || has_init {
        return None;
    }
    let base = match pv.at("BaseValueConstant") {
        Pv::Null => 0.0,
        other => other.number()?,
    };
    let scale = pv.at("BaseValueScaleConstant").number().unwrap_or(1.0);
    let val = (base * scale) as f32;
    val.is_finite().then_some(val)
}

#[allow(clippy::too_many_arguments)]
fn roll_machine_stock_from_pools(
    machine: &Machine,
    pools: &PoolData,
    mut session: Option<&mut VendorPoolRollSession>,
    mut external_evaluator: Option<&mut WeaponEvaluator>,
    cooked_dir: &Path,
    item_level: i32,
    roll_seed: u32,
    featured_stage: Option<i32>,
    featured_awesome_level: Option<i32>,
    fallback_weapon_pool: &[LoadoutSlot],
) -> (Vec<VendorStockItem>, Vec<Option<GearItem>>, PoolRollSummary) {
    let lvl = item_level.clamp(1, 80);

    // Black Market uses the Eridium upgrade manager, not ItemPools: preserve SDU stock intact.
    if machine.kind == ShopKind::BlackMarket {
        let stock = roll_stock_for_kind(ShopKind::BlackMarket, lvl, roll_seed, fallback_weapon_pool);
        let sidecar = vec![None; stock.len()];
        let summary = PoolRollSummary {
            rolled_from_pools: false,
            fallback_count: stock.len(),
            ..PoolRollSummary::default()
        };
        return (stock, sidecar, summary);
    }

    // Attempt real `ow_mission::vendors::generate_inventory` (ParityMode::Off) when a rolling session is available.
    let generated: Option<GeneratedInventory> = if let Some(sess) = session.as_deref_mut()
        && let Some(snap) = vendor_balance_snapshot(lvl, 0)
    {
        let mut rng = CrtRand::new(roll_seed);
        let mut rw = RollWorld::new(&mut sess.attr_world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sess.sys, &sess.data, ParityMode::Off);
        let options = GenerateInventoryOptions {
            has_inventory_config: !machine.inventory.is_empty(),
            featured_stage,
            featured_awesome_level,
            is_completed_mission_item: None,
        };
        let mut inv_opt = match generate_inventory(machine, pools, &sess.reg, &mut cx, &options) {
            Ok(rolled_inv) => Some(rolled_inv),
            Err(_) => {
                // Per-attachment fallback via `roll_attachment` (which supplies `ClassDropContext` for class-mod pools).
                let mut fb = GeneratedInventory::default();
                let shelf_drops = roll_attachments_fallback(&machine.inventory, pools, &sess.reg, &mut cx);
                for d in shelf_drops {
                    if fb.shelf.len() < ow_mission::vendors::SHELF_SLOTS {
                        fb.shelf.push(d);
                    } else {
                        fb.shelf_overflow += 1;
                    }
                }
                if !machine.featured.is_empty() {
                    let mut override_snap = *cx.balance;
                    if let Some(st) = featured_stage {
                        override_snap.stage = GameStage(st);
                    }
                    if let Some(aw) = featured_awesome_level {
                        override_snap.awesome = AwesomeLevel::new(aw);
                    }
                    let feat_drops = cx
                        .with_balance(&override_snap, |temp_cx| {
                            Ok::<_, ()>(roll_attachments_fallback(&machine.featured, pools, &sess.reg, temp_cx))
                        })
                        .unwrap_or_default();
                    let mut iter = feat_drops.into_iter();
                    fb.featured = iter.next();
                    fb.featured_overflow = iter.count();
                }
                (!fb.shelf.is_empty() || fb.featured.is_some()).then_some(fb)
            }
        };

        // `generate_inventory` calls `roll_pool` with `class_drops: None`, so runtime-filled global class-mod pools
        // (`GD_Itempools.ClassModPools.*`, nested inside Dr. Zed's shop pools) may weigh 0 offline. When Dr. Zed
        // produced no class-mod drop and `pools.class_drops_initialized()` is true, re-roll the shelf attachments
        // through `roll_attachment` (which attaches `default_class_drop_context`) so real class mods can roll
        // (**UNVERIFIED** offline bridge).
        if let Some(ref mut rolled_inv) = inv_opt
            && machine.kind == ShopKind::Health
            && pools.class_drops_initialized()
        {
            let has_class_mod = rolled_inv.shelf.iter().chain(rolled_inv.featured.iter()).any(|d| {
                matches!(
                    classify_pool_drop(&d.balance, pools.class_of(&d.balance), &d.chain),
                    PoolDropCategory::Gear(GearSlotKind::ClassMod)
                )
            });
            if !has_class_mod {
                let mut alt_rng = CrtRand::new(roll_seed.wrapping_add(0x434D));
                let mut alt_rw = RollWorld::new(&mut sess.attr_world, &mut alt_rng, false);
                let mut alt_cx =
                    RollCx::new(&snap, EvalCx::new(&mut alt_rw), &sess.sys, &sess.data, ParityMode::Off);
                let alt_shelf = roll_attachments_fallback(&machine.inventory, pools, &sess.reg, &mut alt_cx);
                let alt_has_cm = alt_shelf.iter().any(|d| {
                    matches!(
                        classify_pool_drop(&d.balance, pools.class_of(&d.balance), &d.chain),
                        PoolDropCategory::Gear(GearSlotKind::ClassMod)
                    )
                });
                if alt_has_cm {
                    rolled_inv.shelf = alt_shelf.into_iter().take(ow_mission::vendors::SHELF_SLOTS).collect();
                }
            }
        }
        inv_opt
    } else {
        None
    };

    let Some(rolled_inv) = generated else {
        let stock = roll_stock_for_kind(machine.kind, lvl, roll_seed, fallback_weapon_pool);
        let sidecar = vec![None; stock.len()];
        let summary = PoolRollSummary {
            rolled_from_pools: false,
            fallback_count: stock.len(),
            ..PoolRollSummary::default()
        };
        return (stock, sidecar, summary);
    };

    let mut stock: Vec<VendorStockItem> = Vec::new();
    let mut sidecar: Vec<Option<GearItem>> = Vec::new();
    let mut summary = PoolRollSummary {
        rolled_from_pools: true,
        ..PoolRollSummary::default()
    };
    let mut seen_ammo: [bool; 7] = [false; 7];
    let mut seen_health = false;
    let mut fallback_weapon_cursor = (roll_seed as usize) % fallback_weapon_pool.len().max(1);

    let all_drops: Vec<(bool, PoolDrop)> = rolled_inv
        .featured
        .into_iter()
        .map(|d| (true, d))
        .chain(rolled_inv.shelf.into_iter().map(|d| (false, d)))
        .collect();

    for (drop_idx, (is_featured, drop)) in all_drops.into_iter().enumerate() {
        let mut bal_class = pools.class_of(&drop.balance).to_string();
        if bal_class.is_empty()
            && let Some(sess) = session.as_deref()
        {
            bal_class = sess.data.class_of(&drop.balance);
        }
        let category = classify_pool_drop(&drop.balance, &bal_class, &drop.chain);
        let d_seed = drop_roll_seed(roll_seed, drop_idx, is_featured);
        let drop_lvl = if is_featured {
            featured_stage.unwrap_or(lvl).clamp(1, 80)
        } else {
            lvl
        };

        match category {
            PoolDropCategory::Skip => continue,
            PoolDropCategory::Ammo(spec) => {
                let slot_bit = if spec.is_grenade { 6 } else { family_index(spec.family) };
                if seen_ammo[slot_bit] {
                    continue;
                }
                seen_ammo[slot_bit] = true;
                if let Some((item, gear)) = stock_item_from_pool_drop(&drop, &bal_class, drop_lvl, is_featured, None, None) {
                    stock.push(item);
                    sidecar.push(gear);
                    summary.pool_drop_count += 1;
                    summary.ammo_drops += 1;
                    if is_featured {
                        summary.featured_from_pool = true;
                    }
                }
            }
            PoolDropCategory::Health => {
                if seen_health {
                    continue;
                }
                seen_health = true;
                if let Some((item, gear)) = stock_item_from_pool_drop(&drop, &bal_class, drop_lvl, is_featured, None, None) {
                    stock.push(item);
                    sidecar.push(gear);
                    summary.pool_drop_count += 1;
                    summary.health_drops += 1;
                    if is_featured {
                        summary.featured_from_pool = true;
                    }
                }
            }
            PoolDropCategory::Weapon => {
                let mut rolled_slot = session.as_deref_mut().and_then(|s| {
                    s.roll_weapon_drop(
                        &drop.balance,
                        drop_lvl,
                        d_seed,
                        cooked_dir,
                        external_evaluator.as_deref_mut(),
                    )
                });
                let mut used_fallback = false;
                if rolled_slot.is_none() && !fallback_weapon_pool.is_empty() {
                    rolled_slot = Some(fallback_weapon_pool[fallback_weapon_cursor % fallback_weapon_pool.len()].clone());
                    fallback_weapon_cursor = fallback_weapon_cursor.wrapping_add(1);
                    used_fallback = true;
                }
                if let Some((item, gear)) =
                    stock_item_from_pool_drop(&drop, &bal_class, drop_lvl, is_featured, rolled_slot, None)
                {
                    stock.push(item);
                    sidecar.push(gear);
                    summary.pool_drop_count += 1;
                    summary.weapon_drops += 1;
                    if used_fallback {
                        summary.fallback_count += 1;
                    }
                    if is_featured {
                        summary.featured_from_pool = true;
                    }
                }
            }
            PoolDropCategory::Gear(slot_kind) => {
                let rolled_gear = session
                    .as_deref_mut()
                    .and_then(|s| s.roll_gear_drop(&drop.balance, slot_kind, drop_lvl, d_seed));
                let used_fallback = rolled_gear.is_none();
                if let Some((item, gear)) =
                    stock_item_from_pool_drop(&drop, &bal_class, drop_lvl, is_featured, None, rolled_gear)
                {
                    stock.push(item);
                    sidecar.push(gear);
                    summary.pool_drop_count += 1;
                    summary.gear_drops += 1;
                    if used_fallback {
                        summary.fallback_count += 1;
                    }
                    if is_featured {
                        summary.featured_from_pool = true;
                    }
                }
            }
        }
    }

    // Guarantee Ammo Dump keeps all 6 standard ammo rows even if a pool attachment rolled empty.
    if machine.kind == ShopKind::Items {
        for (idx, spec) in STANDARD_AMMO_SPECS.iter().enumerate() {
            if !seen_ammo[idx] {
                stock.push(stock_item_from_ammo_spec(*spec, lvl, false));
                sidecar.push(None);
                summary.fallback_count += 1;
            }
        }
    }

    // Guarantee Dr. Zed keeps `Health Now!` even if its pool attachment rolled empty.
    if machine.kind == ShopKind::Health && !seen_health {
        let insert_pos = if stock.first().is_some_and(|r| r.featured) { 1 } else { 0 };
        stock.insert(insert_pos, stock_item_from_health(lvl, false));
        sidecar.insert(insert_pos, None);
        summary.fallback_count += 1;
    }

    // If pools yielded zero real drops (e.g. missing packages), fall back cleanly to deterministic stock.
    if summary.pool_drop_count == 0 {
        let fb = roll_stock_for_kind(machine.kind, lvl, roll_seed, fallback_weapon_pool);
        let fb_len = fb.len();
        let fb_sidecar = vec![None; fb_len];
        return (
            fb,
            fb_sidecar,
            PoolRollSummary {
                rolled_from_pools: false,
                fallback_count: fb_len,
                ..PoolRollSummary::default()
            },
        );
    }

    // Sort non-featured shelf rows into authentic BL2 category order while keeping `sidecar` in
    // strict 1:1 lockstep with `stock` and leaving any `featured` Item of the Day row at index 0.
    sort_vendor_stock_with_gear(machine.kind, &mut stock, &mut sidecar);

    (stock, sidecar, summary)
}

fn short_obj_name(path: &str) -> &str {
    path.rsplit(['.', ':']).next().unwrap_or(path)
}

fn build_vendor_weapon_slot_with_eval(
    rolled: Rolled,
    data: &RollData,
    evaluator: Option<&mut WeaponEvaluator>,
) -> Option<LoadoutSlot> {
    let mut spec = WeaponSpec::default();
    spec.definition = rolled.definition.clone();
    spec.balance = Some(rolled.balance.clone());
    spec.manufacturer = rolled.manufacturer.clone();
    spec.parts = rolled
        .slots
        .iter()
        .map(|s| (s.slot.clone(), s.part.clone()))
        .collect();
    spec.prefix = rolled.prefix.clone();
    spec.title = rolled.title.clone();
    spec.level = i32::try_from(rolled.level).unwrap_or(1).clamp(1, 80);

    let recipe = WeaponRecipe::from_rolled(&rolled);
    let stats = evaluate_vendor_weapon_stats(evaluator, &spec, data, &recipe)?;
    let family = WeaponFamily::classify(Some(data), Some(&rolled.balance), Some(&rolled.definition));
    let mut typed_parts = Vec::new();
    for (slot_name, part_path) in &spec.parts {
        if let Some(idx) = WEAPON_SLOTS.iter().position(|s| *s == slot_name.as_str())
            && let Some(slot) = WeaponSlot::from_index(idx)
        {
            typed_parts.push((slot, part_path.clone()));
        }
    }
    let gestalt = extract_gestalt_parts_from_data(data, &rolled.definition, &typed_parts);

    let maker = rolled
        .manufacturer
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(|p| {
            if let Some(props) = data.get(p)
                && let Some(name) = props.at("ManufacturerName").as_str()
                && !name.trim().is_empty()
            {
                return name.trim().to_string();
            }
            let tail = short_obj_name(p);
            for prefix in ["Manufacturer_", "Mfg_", "MFG_"] {
                if let Some(rest) = tail.strip_prefix(prefix)
                    && !rest.is_empty()
                {
                    return rest.to_string();
                }
            }
            tail.to_string()
        })
        .unwrap_or_else(|| "Unknown".to_string());

    let part_text = |p: Option<&str>| -> Option<String> {
        let p = p.filter(|s| !s.is_empty())?;
        data.get(p)
            .and_then(|d| d.at("PartName").as_str().map(str::trim).map(str::to_string))
            .filter(|s| !s.is_empty())
    };
    let name_pieces: Vec<String> = [part_text(rolled.prefix.as_deref()), part_text(rolled.title.as_deref())]
        .into_iter()
        .flatten()
        .collect();
    let display_name = if !name_pieces.is_empty() {
        name_pieces.join(" ")
    } else if !rolled.balance.is_empty() {
        short_obj_name(&rolled.balance).replace('_', " ")
    } else {
        family.label().to_string()
    };

    let rarity_name = normalize_rarity_name(rolled.rarity.band.as_deref());
    let item_level = u32::try_from(rolled.level.clamp(1, 80)).unwrap_or(1);
    let mut slot = LoadoutSlot::new(display_name, maker, family, rarity_name, item_level, stats, gestalt);
    let cls = data.class_of(&rolled.balance);
    let short_cls = cls.rsplit('.').next().unwrap_or(&cls);
    slot.mission_weapon = short_cls == MISSION_BALANCE_CLASS;

    let stats_data = StatsData::new(data);
    if let Ok(card) = weapon_card(&stats_data, &recipe, i64::from(item_level), &CardText::default()) {
        apply_weapon_card_to_slot(&mut slot, &card);
    }
    slot.grade_index = rolled.grade.map_or(0, |g| i32::try_from(g).unwrap_or(i32::MAX));
    slot.balance_path = Some(rolled.balance);
    slot.weapon_type_path = Some(rolled.definition);
    Some(slot)
}

fn evaluate_vendor_weapon_stats(
    evaluator: Option<&mut WeaponEvaluator>,
    spec: &WeaponSpec,
    data: &RollData,
    recipe: &WeaponRecipe,
) -> Option<WeaponStats> {
    if let Some(eval) = evaluator
        && let Ok(mut ws) = eval.evaluate(spec)
    {
        if (ws.clip_size.is_none() || ws.reload_time.is_none())
            && let Some(fb) = vendor_stats_from_attributes(data, recipe, i64::from(spec.level))
        {
            if ws.clip_size.is_none() {
                ws.clip_size = fb.clip_size;
                ws.initial_clip = fb.clip_size;
            }
            if ws.reload_time.is_none() {
                ws.reload_time = fb.reload_time;
            }
        }
        return Some(ws);
    }
    vendor_stats_from_attributes(data, recipe, i64::from(spec.level))
}

fn vendor_stats_from_attributes(data: &RollData, recipe: &WeaponRecipe, level: i64) -> Option<WeaponStats> {
    let stats_data = StatsData::new(data);
    let mut values = Values::new(&stats_data, recipe.maker(), level);
    let attrs = weapon_attributes(&mut values, recipe).ok()?;
    let damage = attrs.stat("WeaponDamage").filter(|v| v.is_finite() && *v >= 0.0)?;
    let fire_interval = attrs
        .stat("WeaponFireInterval")
        .filter(|v| v.is_finite() && *v > 0.0)?;
    let projectiles = attrs.stat("WeaponProjectilesPerShot").filter(|v| v.is_finite() && *v > 0.0);
    let spread_degrees = attrs
        .stat("WeaponSpread")
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);
    let clip_size = attrs
        .stat("WeaponClipSize")
        .filter(|v| v.is_finite() && *v >= 1.0)
        .map(trunc_i32_f64)
        .filter(|c| *c > 0);
    let reload_time = attrs.stat("WeaponReloadSpeed").filter(|v| v.is_finite() && *v > 0.0);
    let shot_cost = attrs
        .stat("WeaponShotCost")
        .filter(|v| v.is_finite())
        .map(trunc_i32_f64)
        .unwrap_or(1);
    let automatic_burst_count = attrs
        .stat("WeaponAutomaticBurstCount")
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(trunc_i32_f64)
        .unwrap_or(0);
    let burst_interval = attrs
        .stat("WeaponBurstInterval")
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);
    let range = data
        .get(&recipe.weapon_type)
        .and_then(|p| p.at("WeaponRange").number())
        .filter(|r| r.is_finite() && *r > 0.0);

    let mut ws = WeaponStats::new(damage, fire_interval, projectiles, range);
    ws.automatic_burst_count = automatic_burst_count;
    ws.burst_interval = burst_interval;
    ws.spread_degrees = spread_degrees;
    ws.clip_size = clip_size;
    ws.shot_cost = shot_cost;
    ws.reload_time = reload_time;
    ws.reload_complete_percent = DEFAULT_RELOAD_COMPLETE_PERCENT;
    ws.initial_clip = clip_size;
    ws.initial_total_ammo = None;
    Some(ws)
}

/// Builds a host [`GearItem`] from a rolled vendor balance item.
///
/// Fallback stat display formulas and level scaling used when rolled part attributes are absent
/// remain **UNVERIFIED** host stand-ins (AI-assisted (Antigravity / Gemini 4 Neon)).
fn build_vendor_gear_item(kind: GearSlotKind, rolled: Rolled, data: &RollData) -> GearItem {
    let stats_data = StatsData::new(data);
    let level = u32::try_from(rolled.level.clamp(1, 80)).unwrap_or(1);
    let rarity_name = normalize_rarity_name(rolled.rarity.band.as_deref());

    let maker = rolled
        .manufacturer
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(|p| {
            if let Some(props) = data.get(p)
                && let Some(name) = props.at("ManufacturerName").as_str()
                && !name.trim().is_empty()
            {
                return name.trim().to_string();
            }
            let tail = short_obj_name(p);
            for prefix in ["Manufacturer_", "Mfg_", "MFG_"] {
                if let Some(rest) = tail.strip_prefix(prefix)
                    && !rest.is_empty()
                {
                    return rest.to_string();
                }
            }
            tail.to_string()
        })
        .unwrap_or_else(|| "Anshin".to_string());

    let part_text = |p: Option<&str>| -> Option<String> {
        let p = p.filter(|s| !s.is_empty())?;
        data.get(p)
            .and_then(|d| d.at("PartName").as_str().map(str::trim).map(str::to_string))
            .filter(|s| !s.is_empty())
    };
    let name_pieces: Vec<String> = [part_text(rolled.prefix.as_deref()), part_text(rolled.title.as_deref())]
        .into_iter()
        .flatten()
        .collect();
    let title = if !name_pieces.is_empty() {
        name_pieces.join(" ")
    } else if !rolled.definition.is_empty() {
        short_obj_name(&rolled.definition).replace('_', " ")
    } else {
        kind.label().to_string()
    };

    let part_refs: Vec<&str> = rolled.slots.iter().map(|s| s.part.as_str()).collect();
    let name_refs: Vec<&str> = [rolled.prefix.as_deref(), rolled.title.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let mut value_sources = part_refs.clone();
    value_sources.extend(name_refs.iter().copied());
    let part_total = rolled
        .value_total
        .or_else(|| part_value_total(data, &rolled.definition, &value_sources))
        .map(f64::from);

    let base_cost = match kind {
        GearSlotKind::Shield => 28.0,
        GearSlotKind::GrenadeMod => 25.0,
        GearSlotKind::ClassMod => 40.0,
        GearSlotKind::Relic => 32.0,
    };
    let mut monetary_value: Option<i32> = None;
    if let Ok(def_props) = stats_data.props(&rolled.definition) {
        let init = def_props.at("MonetaryValue");
        if matches!(init, Pv::Map(_)) {
            let pt = part_total.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
            let known = vec![
                ("D_Attributes.GameplayAttributes.ExpLevel".to_string(), f64::from(level)),
                (ow_items::stats::PART_PRICE_TOTAL.to_string(), pt),
            ];
            let mut unresolved = DetSet::new();
            if let Ok(Some(raw)) = price_init(&stats_data, init, &known, &mut unresolved, 0)
                && raw.is_finite()
                && raw > 0.0
            {
                let currency = def_props.at("FormOfCurrency").as_str().filter(|s| !s.is_empty());
                let cap = sale_value_cap(Some(currency.unwrap_or("CURRENCY_Credits")), &CURRENCIES);
                let capped = (raw.trunc() as i64).min(cap).clamp(1, i64::from(i32::MAX));
                monetary_value = Some(capped as i32);
            }
        }
    }
    let monetary_value = monetary_value.unwrap_or_else(|| {
        // Package-confirmed `VENDORS.md` §6 rarity part totals (Shields/ClassMods: 0.96/1.6/2.6/3.6/5.6;
        // Grenade Mods: 0.9216/1.536/2.496/3.456/5.376 = 0.96x two-part modifier).
        let mult = part_total.filter(|v| v.is_finite() && *v > 0.0).unwrap_or_else(|| {
            let base_rarity = match rarity_name.to_ascii_lowercase().as_str() {
                "uncommon" | "green" => 1.6,
                "rare" | "blue" => 2.6,
                "epic" | "veryrare" | "very_rare" | "purple" => 3.6,
                "legendary" | "orange" | "seraph" | "pearlescent" => 5.6,
                _ => 0.96,
            };
            if kind == GearSlotKind::GrenadeMod {
                base_rarity * 0.96
            } else {
                base_rarity
            }
        });
        bl2_non_weapon_monetary_value(level as i32, base_cost, mult)
    });

    let rarity_mult = match rarity_name.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => 1.12,
        "rare" | "blue" => 1.24,
        "epic" | "veryrare" | "very_rare" | "purple" => 1.38,
        "legendary" | "orange" | "seraph" | "pearlescent" => 1.55,
        _ => 1.0,
    };
    let combat_level_scale = pow_f64(1.13, f64::from(level));

    let stats_rows: Vec<GearStatRow> = match kind {
        GearSlotKind::Shield => {
            let (mut cap, mut rate, mut delay) =
                if let Ok(strict) = item_stats(&stats_data, &rolled.definition, &part_refs, &name_refs, rolled.level) {
                    let vals = strict.shield();
                    (
                        vals.first().map(|(_, v)| *v).unwrap_or(0.0),
                        vals.get(1).map(|(_, v)| *v).unwrap_or(0.0),
                        vals.get(2).map(|(_, v)| *v).unwrap_or(0.0),
                    )
                } else {
                    (0.0, 0.0, 0.0)
                };
            if !cap.is_finite() || cap <= 0.0 {
                // Exponential `1.13^level` fallback matching Sanctuary live shield scaling (`UNVERIFIED`).
                cap = 95.0 * combat_level_scale * rarity_mult;
            }
            if !rate.is_finite() || rate <= 0.0 {
                rate = 14.0 * combat_level_scale * rarity_mult;
            }
            if !delay.is_finite() || delay <= 0.0 {
                delay = (3.4 - (rarity_mult - 1.0) * 1.2).max(1.2);
            }
            let cap_r = card_round_ceil(cap as f32);
            let rate_r = card_round_ceil(rate as f32);
            let delay_r = card_round_half_up(delay as f32, 1);
            vec![
                GearStatRow::new("capacity", "Capacity", cap_r, fmt_f(f64::from(cap_r), 0), 0, Some(true)),
                GearStatRow::new(
                    "rechargerate",
                    "Recharge Rate",
                    rate_r,
                    fmt_f(f64::from(rate_r), 0),
                    0,
                    Some(true),
                ),
                GearStatRow::new(
                    "rechargedelay",
                    "Recharge Delay",
                    delay_r,
                    fmt_f(f64::from(delay_r), 1),
                    1,
                    Some(false),
                ),
            ]
        }
        GearSlotKind::GrenadeMod => {
            // `100.0 * 1.13^level` matches live Sanctuary GameStage 8 `WillowGrenadeMod` base damage
            // (`265.84442`, `sanctuary_wave_de_ground_truth.json`; fallback rarity/radius/fuse `UNVERIFIED`).
            let dmg = card_round_ceil((100.0 * combat_level_scale * rarity_mult) as f32);
            let radius = card_round_ceil((506.0 + (rarity_mult - 1.0) * 132.0) as f32);
            let fuse = card_round_half_up((2.2 - (rarity_mult - 1.0) * 0.6).max(0.5) as f32, 1);
            vec![
                GearStatRow::new("damage", "Grenade Damage", dmg, fmt_f(f64::from(dmg), 0), 0, Some(true)),
                GearStatRow::new(
                    "blastradius",
                    "Blast Radius",
                    radius,
                    fmt_f(f64::from(radius), 0),
                    0,
                    Some(true),
                ),
                GearStatRow::new("fusetime", "Fuse Time", fuse, fmt_f(f64::from(fuse), 1), 1, Some(false)),
            ]
        }
        GearSlotKind::ClassMod => {
            let pct = card_round_half_up(((8.0 + f64::from(level) * 0.6) * rarity_mult) as f32, 1);
            vec![GearStatRow::new(
                "classmodbonus",
                "Class Mod Bonus",
                pct,
                format!("+{}%", fmt_f(f64::from(pct), 1)),
                1,
                Some(true),
            )]
        }
        GearSlotKind::Relic => {
            let pct = card_round_half_up(((6.0 + f64::from(level) * 0.5) * rarity_mult) as f32, 1);
            vec![GearStatRow::new(
                "relicbonus",
                "Relic Bonus",
                pct,
                format!("+{}%", fmt_f(f64::from(pct), 1)),
                1,
                Some(true),
            )]
        }
    };

    // Extract custom presentation card text lines from definition & parts when present.
    let mut text_lines = Vec::new();
    let card_text = CardText::default();
    let mut seen_presentations: DetSet<String> = DetSet::new();
    for source_path in std::iter::once(rolled.definition.as_str()).chain(part_refs.iter().copied()) {
        if let Some(props) = data.get(source_path) {
            for item in props.at("CustomPresentations").items() {
                if let Some(pres) = item.as_str()
                    && !pres.is_empty()
                    && seen_presentations.insert(pres.to_string())
                    && let Ok(Some(line)) = presentation_line(&stats_data, pres, &card_text)
                {
                    text_lines.push(line);
                }
            }
        }
    }
    let markup = fun_stats_markup(&text_lines);
    let flavor = if !text_lines.is_empty() {
        Some(
            text_lines
                .into_iter()
                .map(|l| l.text)
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("; "),
        )
    } else {
        None
    };

    // Extract 3D visual hints directly from `RollData` (zero extra package reads), falling back to a
    // category-matched `Startup.upk` visual spec when omitted.
    let mut gestalt_def_path: Option<String> = None;
    let mut gestalt_fragments: Vec<String> = Vec::new();
    let mut skeletal_mesh_path: Option<String> = None;
    let mut material_path: Option<String> = None;
    if let Some(def_props) = data.get(&rolled.definition) {
        gestalt_def_path = def_props
            .at("GestaltMesh")
            .as_str()
            .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
            .map(str::to_string);
        skeletal_mesh_path = def_props
            .at("SkeletalMesh")
            .as_str()
            .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
            .map(str::to_string);
        material_path = def_props
            .at("GestaltModeMaterial")
            .as_str()
            .or_else(|| def_props.at("Material").as_str())
            .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
            .map(str::to_string);
    }
    for slot_name in ITEM_SLOTS {
        let Some(pick) = rolled.slots.iter().find(|s| s.slot == slot_name) else {
            continue;
        };
        if let Some(p) = data.get(&pick.part) {
            if let Some(frag) = p
                .at("GestaltModeSkeletalMeshName")
                .as_str()
                .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
                && !gestalt_fragments.iter().any(|f| f == frag)
            {
                gestalt_fragments.push(frag.to_string());
            }
            if skeletal_mesh_path.is_none()
                && let Some(sk) = p
                    .at("NongestaltSkeletalMesh")
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                skeletal_mesh_path = Some(sk.to_string());
            }
            if let Some(mat) = p
                .at("GestaltModeMaterial")
                .as_str()
                .or_else(|| p.at("Material").as_str())
                .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("None"))
            {
                material_path = Some(mat.to_string());
            }
        }
    }
    let visual = if gestalt_def_path.is_some() && !gestalt_fragments.is_empty() || skeletal_mesh_path.is_some() {
        GearVisualSpec {
            gestalt_def_path,
            gestalt_mesh_path: None,
            gestalt_fragments,
            skeletal_mesh_path,
            material_path,
        }
    } else {
        match kind {
            GearSlotKind::Shield => GearVisualSpec::starter_anshin_shield(),
            GearSlotKind::GrenadeMod => GearVisualSpec::starter_maliwan_grenade(),
            GearSlotKind::ClassMod => GearVisualSpec::starter_siren_class_mod(),
            GearSlotKind::Relic => GearVisualSpec::starter_proficiency_relic(),
        }
    };

    let element = part_refs.iter().find_map(|p| {
        let lower = p.to_ascii_lowercase();
        if lower.contains("fire") || lower.contains("incendiary") {
            Some("Incendiary".to_string())
        } else if lower.contains("shock") {
            Some("Shock".to_string())
        } else if lower.contains("corrosive") {
            Some("Corrosive".to_string())
        } else if lower.contains("slag") {
            Some("Slag".to_string())
        } else if lower.contains("explosive") {
            Some("Explosive".to_string())
        } else {
            None
        }
    });
    let grade_index = rolled.grade.map_or(0, |g| i32::try_from(g).unwrap_or(i32::MAX));

    GearItem::new(0, kind, title, maker, rarity_name, level, monetary_value, stats_rows, flavor)
        .with_visual(visual)
        .with_element(element)
        .with_fun_stats_markup(markup)
        .with_balance_path(Some(rolled.balance))
        .with_definition_path(Some(rolled.definition))
        .with_grade_index(grade_index)
}

// ------------------------------------------------------------------------------------------------
// Wave 15B: Item-of-the-Day Rarity Floor, Saturating Lv 1..=80 Pricing & Refresh Timer Helpers
// ------------------------------------------------------------------------------------------------

/// Minimum rarity rank for Vendor Item-of-the-Day rows (`Rare` / Blue = `2` in [`vendor_rarity_rank`];
/// **UNVERIFIED** host rule).
pub const VENDOR_IOTD_MIN_RARITY_RANK: u8 = 2;

/// Exponential per-level scaling base (`1.13^(lvl - 1)`) for Wave 15B saturating vendor cash
/// pricing (**UNVERIFIED** host scaling curve).
pub const VENDOR_EXPONENTIAL_LEVEL_BASE: f64 = 1.13;

/// Ensures an Item-of-the-Day rarity label is at least `Rare` (Blue), upgrading `Common`/`Uncommon`
/// (and unknown labels) to `"Rare"` while preserving higher tiers (`Epic`, `Very Rare`, `Legendary`,
/// `Seraph`, `Pearlescent`, etc.; **UNVERIFIED** host rule).
pub fn ensure_iotd_min_rarity_name(rarity_name: &str) -> &str {
    if vendor_rarity_rank(rarity_name) >= VENDOR_IOTD_MIN_RARITY_RANK {
        rarity_name
    } else {
        "Rare"
    }
}

/// Computes level-scaled vendor cash pricing using `base_price * 1.13^(level - 1)` clamped to
/// `level in 1..=80`, with finite guards and saturating `u32` math so Lv 80 never overflows
/// (**UNVERIFIED** host scaling curve).
pub fn vendor_level_scaled_price_u32(base_price: u32, level: u32) -> u32 {
    if base_price == 0 {
        return 0;
    }
    let exp = f64::from(level.clamp(1, 80).saturating_sub(1));
    let factor = pow_f64(VENDOR_EXPONENTIAL_LEVEL_BASE, exp);
    if !factor.is_finite() || factor <= 0.0 {
        return base_price;
    }
    let raw = f64::from(base_price) * factor;
    if !raw.is_finite() || raw >= f64::from(u32::MAX) {
        return u32::MAX;
    }
    raw.round().clamp(1.0, f64::from(u32::MAX)) as u32
}

/// Deterministic, finite-guarded vendor refresh countdown step clamped to
/// `0.0..=MAX_VENDOR_COUNTDOWN_SECONDS as f32` (**UNVERIFIED** host timer helper).
pub fn vendor_countdown_remaining_secs(seconds_until_reset: f32, dt: f32) -> f32 {
    let max_s = MAX_VENDOR_COUNTDOWN_SECONDS as f32;
    let cur = if seconds_until_reset.is_finite() {
        seconds_until_reset.clamp(0.0, max_s)
    } else {
        0.0
    };
    let step = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    (cur - step).clamp(0.0, max_s)
}

// ------------------------------------------------------------------------------------------------
// Wave 23: Bounded 12-Item LIFO Buyback Stack, Level-Up Scaling & Compare Summary (UNVERIFIED)
// ------------------------------------------------------------------------------------------------

/// Maximum entries retained in [`VendorBuybackStack`] (Wave 23 bounded LIFO stack; **UNVERIFIED**
/// host cap, cleared cleanly on map travel).
pub const MAX_BUYBACK_ITEMS: usize = 12;

/// Error returned when a [`VendorBuybackStack`] repurchase cannot complete (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorBuybackError {
    Empty,
    InvalidIndex,
    InvalidPrice,
    InsufficientFunds { required: u32, available: u32 },
}

/// Bounded LIFO buyback stack (`MAX_BUYBACK_ITEMS = 12`) supporting exact sell-price repurchase,
/// map-travel clearing, and overflow/underflow-safe currency deductions (**UNVERIFIED** host model).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VendorBuybackStack {
    entries: Vec<BuyBackEntry>,
}

impl VendorBuybackStack {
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

    /// Most recently sold item (top of the LIFO stack).
    pub fn peek_latest(&self) -> Option<&BuyBackEntry> {
        self.entries.last()
    }

    /// Returns entries ordered newest-first (`[0]` = most recently sold item).
    pub fn entries_newest_first(&self) -> Vec<&BuyBackEntry> {
        self.entries.iter().rev().collect()
    }

    /// Pushes a sold item onto the top of the LIFO stack, sanitizing its repurchase price into
    /// `0..=MAX_VENDOR_CREDITS_CAP as i32`. If at [`MAX_BUYBACK_ITEMS`], drops and returns the oldest
    /// evicted entry.
    pub fn push_sold(&mut self, mut entry: BuyBackEntry) -> Option<BuyBackEntry> {
        entry.item_level = entry.item_level.clamp(1, 80);
        entry.monetary_value = entry
            .monetary_value
            .clamp(0, MAX_VENDOR_CREDITS_CAP as i32);
        let evicted = if self.entries.len() >= MAX_BUYBACK_ITEMS {
            Some(self.entries.remove(0))
        } else {
            None
        };
        self.entries.push(entry);
        evicted
    }

    /// Repurchases the most recently sold item (LIFO) at its exact stored `monetary_value` with zero
    /// currency underflow/overflow. Leaves both stack and wallet unchanged on error.
    pub fn try_repurchase_latest(
        &mut self,
        player_money: &mut u32,
    ) -> Result<BuyBackEntry, VendorBuybackError> {
        if self.entries.is_empty() {
            return Err(VendorBuybackError::Empty);
        }
        self.try_repurchase_at(0, player_money)
    }

    /// Repurchases the item at `newest_first_index` (`0` = most recently sold) at its exact stored
    /// `monetary_value`. Leaves both stack and wallet unchanged on error.
    pub fn try_repurchase_at(
        &mut self,
        newest_first_index: usize,
        player_money: &mut u32,
    ) -> Result<BuyBackEntry, VendorBuybackError> {
        if self.entries.is_empty() {
            return Err(VendorBuybackError::Empty);
        }
        if newest_first_index >= self.entries.len() {
            return Err(VendorBuybackError::InvalidIndex);
        }
        let vec_idx = self.entries.len() - 1 - newest_first_index;
        let raw_price = self.entries[vec_idx].monetary_value;
        if raw_price < 0 {
            return Err(VendorBuybackError::InvalidPrice);
        }
        let required = u32::try_from(raw_price)
            .map_err(|_| VendorBuybackError::InvalidPrice)?;
        if *player_money < required {
            return Err(VendorBuybackError::InsufficientFunds {
                required,
                available: *player_money,
            });
        }
        *player_money = player_money.saturating_sub(required);
        Ok(self.entries.remove(vec_idx))
    }

    /// Clears all buyback items on map travel, returning how many entries were discarded.
    pub fn on_map_travel(&mut self) -> usize {
        let count = self.entries.len();
        self.entries.clear();
        count
    }

    /// Alias for [`Self::on_map_travel`] clearing all retained entries.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Scales an offline fallback weapon stock row to `target_level` (`1..=80`) so Marcus weapons
/// respond immediately when the player levels up during the First Hour (**UNVERIFIED**).
fn scale_fallback_stock_item_to_level(item: &mut VendorStockItem, target_level: i32) {
    let target = target_level.clamp(1, 80);
    if let VendorItemKind::Weapon { slot } = &mut item.kind {
        let old_lvl = i32::try_from(slot.level).unwrap_or(1).clamp(1, 80);
        if old_lvl != target || item.item_level != target {
            let ratio = pow_f64(VENDOR_EXPONENTIAL_LEVEL_BASE, f64::from(target - old_lvl));
            if ratio.is_finite() && ratio > 0.0 {
                if slot.stats.damage.is_finite() && slot.stats.damage > 0.0 {
                    let scaled_dmg = slot.stats.damage * ratio;
                    if scaled_dmg.is_finite() {
                        slot.stats.damage = scaled_dmg;
                    }
                }
                let scaled_mv = f64::from(slot.monetary_value.max(1)) * ratio;
                let mv = if scaled_mv.is_finite() {
                    trunc_i32_f64(scaled_mv.clamp(1.0, f64::from(MAX_VENDOR_CREDITS_CAP)))
                        .max(1)
                } else {
                    slot.monetary_value.clamp(1, MAX_VENDOR_CREDITS_CAP as i32)
                };
                slot.monetary_value = mv;
                slot.level = target as u32;
                item.item_level = target;
                item.monetary_value = mv;
                item.price = bl2_sanctuary_buy_price(mv, target)
                    .clamp(1, MAX_VENDOR_CREDITS_CAP as i32);
                let dmg_disp = if slot.stats.damage.is_finite() {
                    slot.stats.damage.round().max(0.0) as i32
                } else {
                    0
                };
                let clip = slot.stats.clip_size.unwrap_or(0);
                item.subtitle = if item.featured {
                    format!(
                        "LV {} {} {} | DMG {} MAG {} | ITEM OF THE DAY",
                        slot.level,
                        slot.manufacturer,
                        slot.weapon_type.label(),
                        dmg_disp,
                        clip
                    )
                } else {
                    format!(
                        "LV {} {} {} | DMG {} MAG {}",
                        slot.level,
                        slot.manufacturer,
                        slot.weapon_type.label(),
                        dmg_disp,
                        clip
                    )
                };
            }
        }
    }
}

/// Canonical stat category for [`VendorStatCompareSummary`] rows (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VendorCompareStatKind {
    Damage,
    Accuracy,
    FireRate,
    ReloadSpeed,
    MagazineSize,
    ShieldCapacity,
    ShieldRechargeRate,
    ShieldRechargeDelay,
    Value,
    Other,
}

impl VendorCompareStatKind {
    /// True when larger numbers are upgrades (`false` for `ReloadSpeed` and `ShieldRechargeDelay`).
    pub const fn higher_is_better(self) -> bool {
        !matches!(
            self,
            VendorCompareStatKind::ReloadSpeed | VendorCompareStatKind::ShieldRechargeDelay
        )
    }

    pub const fn label(self) -> &'static str {
        match self {
            VendorCompareStatKind::Damage => "Damage",
            VendorCompareStatKind::Accuracy => "Accuracy",
            VendorCompareStatKind::FireRate => "Fire Rate",
            VendorCompareStatKind::ReloadSpeed => "Reload Speed",
            VendorCompareStatKind::MagazineSize => "Magazine Size",
            VendorCompareStatKind::ShieldCapacity => "Capacity",
            VendorCompareStatKind::ShieldRechargeRate => "Recharge Rate",
            VendorCompareStatKind::ShieldRechargeDelay => "Recharge Delay",
            VendorCompareStatKind::Value => "Value",
            VendorCompareStatKind::Other => "Stat",
        }
    }

    /// Maps a [`VendorCompareStatDelta`] key/label string to its canonical stat kind.
    pub fn from_key_or_label(key: &str, label: &str) -> Self {
        let k = key.trim().to_ascii_lowercase();
        let l = label.trim().to_ascii_lowercase();
        if k.contains("recharge_delay")
            || k.contains("rechargedelay")
            || l.contains("recharge delay")
            || k.contains("delay")
        {
            VendorCompareStatKind::ShieldRechargeDelay
        } else if k.contains("recharge_rate")
            || k.contains("rechargerate")
            || l.contains("recharge rate")
        {
            VendorCompareStatKind::ShieldRechargeRate
        } else if k.contains("shield_cap") || k == "capacity" || l == "capacity" {
            VendorCompareStatKind::ShieldCapacity
        } else if k.contains("reload") || l.contains("reload") {
            VendorCompareStatKind::ReloadSpeed
        } else if k.contains("damage") || l.contains("damage") {
            VendorCompareStatKind::Damage
        } else if k.contains("accuracy") || l.contains("accuracy") {
            VendorCompareStatKind::Accuracy
        } else if k.contains("fire_rate") || k.contains("firerate") || l.contains("fire rate") {
            VendorCompareStatKind::FireRate
        } else if k.contains("mag") || l.contains("magazine") {
            VendorCompareStatKind::MagazineSize
        } else if k == "value" || l == "value" {
            VendorCompareStatKind::Value
        } else {
            VendorCompareStatKind::Other
        }
    }
}

/// One compact vendor row comparison indicator (green up / red down / neutral) (**UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct VendorStatCompareRow {
    pub stat: VendorCompareStatKind,
    pub label: String,
    pub arrow: VendorStatDeltaKind,
    pub arrow_glyph: &'static str,
    pub color_hex: u32,
    pub candidate_value: f64,
    pub equipped_value: f64,
    pub delta: f64,
    pub higher_is_better: bool,
}

impl VendorStatCompareRow {
    fn from_stat_delta(d: &VendorCompareStatDelta) -> Self {
        let stat = VendorCompareStatKind::from_key_or_label(&d.key, &d.label);
        let arrow_glyph = match d.delta_kind {
            VendorStatDeltaKind::Better => "▲",
            VendorStatDeltaKind::Worse => "▼",
            VendorStatDeltaKind::Equal | VendorStatDeltaKind::None => "—",
        };
        Self {
            stat,
            label: d.label.clone(),
            arrow: d.delta_kind,
            arrow_glyph,
            color_hex: d.delta_kind.color_hex(),
            candidate_value: d.candidate_value,
            equipped_value: d.equipped_value,
            delta: d.raw_delta,
            higher_is_better: d.higher_is_better,
        }
    }
}

/// Compact per-row upgrade/downgrade arrow summary for weapon and shield vendor rows,
/// inverting `ShieldRechargeDelay` (and `ReloadSpeed`) so lower time = green upgrade arrow
/// (**UNVERIFIED** host comparison summary).
#[derive(Debug, Clone, PartialEq)]
pub struct VendorStatCompareSummary {
    pub rows: Vec<VendorStatCompareRow>,
    pub upgrades: usize,
    pub downgrades: usize,
    pub neutrals: usize,
    pub overall_arrow: VendorStatDeltaKind,
    pub overall_color_hex: u32,
}

impl VendorStatCompareSummary {
    /// Builds a summary from precomputed [`VendorCompareStatDelta`] rows.
    pub fn from_deltas(deltas: &[VendorCompareStatDelta]) -> Self {
        let rows: Vec<VendorStatCompareRow> = deltas
            .iter()
            .map(VendorStatCompareRow::from_stat_delta)
            .collect();
        let mut upgrades = 0usize;
        let mut downgrades = 0usize;
        let mut neutrals = 0usize;
        for row in &rows {
            match row.arrow {
                VendorStatDeltaKind::Better => upgrades = upgrades.saturating_add(1),
                VendorStatDeltaKind::Worse => downgrades = downgrades.saturating_add(1),
                VendorStatDeltaKind::Equal | VendorStatDeltaKind::None => {
                    neutrals = neutrals.saturating_add(1);
                }
            }
        }
        let overall_arrow = if rows.is_empty() {
            VendorStatDeltaKind::None
        } else if upgrades > downgrades {
            VendorStatDeltaKind::Better
        } else if downgrades > upgrades {
            VendorStatDeltaKind::Worse
        } else {
            VendorStatDeltaKind::Equal
        };
        Self {
            rows,
            upgrades,
            downgrades,
            neutrals,
            overall_arrow,
            overall_color_hex: overall_arrow.color_hex(),
        }
    }

    /// Compares two weapon slots across Damage, Accuracy, Fire Rate, Reload Speed (lower = better),
    /// Magazine Size, and Value.
    pub fn from_weapons(candidate: &LoadoutSlot, equipped: &LoadoutSlot) -> Self {
        let deltas = compare_weapon_slots(candidate, equipped);
        Self::from_deltas(&deltas)
    }

    /// Compares two shields explicitly inverting `ShieldRechargeDelay` so a shorter delay produces
    /// a green upgrade arrow (`VendorStatDeltaKind::Better`).
    pub fn from_shields(
        candidate_capacity: f64,
        candidate_recharge_rate: f64,
        candidate_recharge_delay: f64,
        equipped_capacity: f64,
        equipped_recharge_rate: f64,
        equipped_recharge_delay: f64,
    ) -> Self {
        let deltas = vec![
            compute_vendor_stat_delta(
                "shield_capacity",
                VendorCompareStatKind::ShieldCapacity.label(),
                candidate_capacity,
                equipped_capacity,
                VendorCompareStatKind::ShieldCapacity.higher_is_better(),
                0,
                fmt_f(if candidate_capacity.is_finite() { candidate_capacity } else { 0.0 }, 0),
                fmt_f(if equipped_capacity.is_finite() { equipped_capacity } else { 0.0 }, 0),
            ),
            compute_vendor_stat_delta(
                "shield_recharge_rate",
                VendorCompareStatKind::ShieldRechargeRate.label(),
                candidate_recharge_rate,
                equipped_recharge_rate,
                VendorCompareStatKind::ShieldRechargeRate.higher_is_better(),
                0,
                fmt_f(if candidate_recharge_rate.is_finite() { candidate_recharge_rate } else { 0.0 }, 0),
                fmt_f(if equipped_recharge_rate.is_finite() { equipped_recharge_rate } else { 0.0 }, 0),
            ),
            compute_vendor_stat_delta(
                "shield_recharge_delay",
                VendorCompareStatKind::ShieldRechargeDelay.label(),
                candidate_recharge_delay,
                equipped_recharge_delay,
                VendorCompareStatKind::ShieldRechargeDelay.higher_is_better(),
                2,
                fmt_f(if candidate_recharge_delay.is_finite() { candidate_recharge_delay } else { 0.0 }, 2),
                fmt_f(if equipped_recharge_delay.is_finite() { equipped_recharge_delay } else { 0.0 }, 2),
            ),
        ];
        Self::from_deltas(&deltas)
    }

    /// Compares two gear items (shields, grenade mods, class mods, relics), honoring
    /// `higher_is_better` and lower-is-better polarity for delay/reload/fuse stats.
    pub fn from_gear(candidate: &GearItem, equipped: &GearItem) -> Self {
        let deltas = compare_gear_items(candidate, equipped);
        Self::from_deltas(&deltas)
    }

    /// Looks up the first comparison row matching `stat`.
    pub fn row_for(&self, stat: VendorCompareStatKind) -> Option<&VendorStatCompareRow> {
        self.rows.iter().find(|r| r.stat == stat)
    }
}

#[cfg(test)]
mod perf_fast_load_tests {
    use super::*;

    #[test]
    fn level_names_need_dlc_startup_skips_base_maps_and_detects_dlc_maps() {
        let dir = std::env::temp_dir().join(format!(
            "ow-vendors-dlc-detect-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Sanctuary_P.upk"), b"base").unwrap();
        std::fs::write(dir.join("Menumap.upk"), b"base").unwrap();

        assert!(!level_names_need_dlc_startup(
            &dir,
            &["Sanctuary_P".to_string(), "Menumap".to_string()],
        ));
        assert!(level_names_need_dlc_startup(
            &dir,
            &["Orchid_OasisTown_P".to_string()],
        ));
        assert!(level_names_need_dlc_startup(
            &dir,
            &["CastleKeep_P".to_string()],
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ------------------------------------------------------------------------------------------------ 3D vending machine decode & paint helpers

fn shop_kind_slug(kind: ShopKind) -> Option<&'static str> {
    match kind {
        ShopKind::Weapons => Some("weapons"),
        ShopKind::Items => Some("items"),
        ShopKind::Health => Some("health"),
        _ => None,
    }
}

fn shop_kind_key(kind: ShopKind) -> Option<u8> {
    match kind {
        ShopKind::Weapons => Some(0),
        ShopKind::Items => Some(1),
        ShopKind::Health => Some(2),
        _ => None,
    }
}

/// Clean-room linear fallback tint per cabinet kind used only when no decoded body texture is available (`UNVERIFIED`).
fn default_vendor_body_tint(kind: ShopKind) -> [f32; 3] {
    match kind {
        ShopKind::Weapons => [0.58, 0.24, 0.16],
        ShopKind::Items => [0.28, 0.56, 0.24],
        ShopKind::Health => [0.34, 0.56, 0.78],
        _ => [0.55, 0.55, 0.55],
    }
}

fn vendor_texture_candidate(key: Option<&str>) -> Vec<DiffuseCandidate> {
    match key {
        Some(path) if !path.is_empty() => vec![DiffuseCandidate {
            path: path.to_string(),
            priority: 100,
            stub: false,
        }],
        _ => Vec::new(),
    }
}

fn vendor_material_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text(
        "VectorParameterValues=StructProperty:VectorParameterValue\n\
         ScalarParameterValues=StructProperty:ScalarParameterValue\n\
         TextureParameterValues=StructProperty:TextureParameterValue\n",
    );
    typer
}

fn find_vendor_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn parse_vendor_linear_rgb(val: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let comp = |k: &str| match find_vendor_struct_field(fields, k) {
        Some(PropValue::Float(v)) if v.is_finite() && *v >= 0.0 => {
            Some(v.clamp(0.0, VENDOR_MAX_LINEAR_COLOR))
        }
        _ => None,
    };
    Some([comp("R")?, comp("G")?, comp("B")?])
}

/// Reads 3-zone (`A`/`B`/`C`) paint parameters and `p_EmissiveScale` from a cooked `Master_VendingBody`
/// `MaterialInstanceConstant` (`Mati_MarcusVendingMachine`, `Mati_AmmoVendingMachine`, `Mati_ZedVendingMachine`).
pub fn read_vendor_body_paint_params(pkg: &Package, export_idx: i32) -> Option<VendorBodyPaintParams> {
    let typer = vendor_material_typer();
    let walked = props::read_tagged(pkg, export_idx, PropertyPrefix::Ordinary.bytes(), &typer).ok()?;
    parse_vendor_body_paint_params(&walked.entries)
}

/// Parses `VectorParameterValues` / `ScalarParameterValues` from a `Master_VendingBody` instance into
/// [`VendorBodyPaintParams`].
pub fn parse_vendor_body_paint_params(entries: &[PropEntry]) -> Option<VendorBodyPaintParams> {
    let mut vectors: Vec<(String, [f32; 3])> = Vec::new();
    let mut scalars: Vec<(String, f32)> = Vec::new();

    for entry in entries {
        if entry.name.eq_ignore_ascii_case("VectorParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) = find_vendor_struct_field(fields, "ParameterName")
                    && let Some(val) = find_vendor_struct_field(fields, "ParameterValue")
                    && let Some(rgb) = parse_vendor_linear_rgb(val)
                {
                    vectors.push((param_name.clone(), rgb));
                }
            }
        } else if entry.name.eq_ignore_ascii_case("ScalarParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) = find_vendor_struct_field(fields, "ParameterName")
                    && let Some(PropValue::Float(v)) = find_vendor_struct_field(fields, "ParameterValue")
                    && v.is_finite()
                {
                    scalars.push((param_name.clone(), *v));
                }
            }
        }
    }

    if vectors.is_empty() {
        return None;
    }

    let find_vec = |name: &str, fb: [f32; 3]| -> [f32; 3] {
        vectors
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .unwrap_or(fb)
    };
    let find_sca = |name: &str, fb: f32| -> f32 {
        scalars
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .unwrap_or(fb)
    };

    let color_d = find_vec("p_ColorD", [1.0, 1.0, 1.0]);
    let zone = |prefix: &str| {
        let mid = find_vec(&format!("p_{prefix}ColorMidtone"), color_d);
        let hi = find_vec(&format!("p_{prefix}ColorHilight"), mid);
        let sh = find_vec(&format!("p_{prefix}ColorShadow"), mid);
        PaintZoneRamp {
            shadow: sh,
            midtone: mid,
            hilight: hi,
        }
    };

    Some(VendorBodyPaintParams {
        zone_a: zone("A"),
        zone_b: zone("B"),
        zone_c: zone("C"),
        color_d,
        highlights_intensity: find_sca("p_HighlightsIntensity", 1.0).clamp(0.0, 4.0),
        shadows_intensity: find_sca("p_ShadowsIntensity", 1.0).clamp(0.0, 4.0),
        emissive_scale: find_vec("p_EmissiveScale", [0.0, 0.0, 0.0]),
    })
}

fn vendor_srgb_u8_to_linear(v: u8) -> f32 {
    let s = f32::from(v) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        pow_f32((s + 0.055) / 1.055, 2.4)
    }
}

fn vendor_linear_to_srgb_u8(v: f32) -> u8 {
    let c = v.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * pow_f32(c, 1.0 / 2.4) - 0.055
    };
    trunc_i32_f64(f64::from(s.clamp(0.0, 1.0)) * 255.0 + 0.5).clamp(0, 255) as u8
}

fn vendor_lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let inv = 1.0 - t;
    [a[0] * inv + b[0] * t, a[1] * inv + b[1] * t, a[2] * inv + b[2] * t]
}

fn vendor_best_mip(tex: &TextureAsset) -> Option<&TextureMip> {
    tex.mips
        .iter()
        .filter(|m| {
            m.width > 0
                && m.height > 0
                && (m.width as usize)
                    .checked_mul(m.height as usize)
                    .and_then(|n| n.checked_mul(4))
                    .is_some_and(|need| m.rgba.len() >= need)
        })
        .max_by_key(|m| u64::from(m.width) * u64::from(m.height))
}

/// Composites `Master_VendingBody`'s 3-zone (`A`/`B`/`C`) paint model onto a decoded
/// `GenericVendingMachine_Dif` [`TextureAsset`] using the stacked `GenericVendingMachine_Msk` texture:
/// - Upper half (`v * 0.5`): `R = highlight map`, `G = shadow map`
/// - Lower half (`v * 0.5 + 0.5`): `R = Zone A`, `G = Zone B`, `B = Zone C`
///
/// Unmasked pixels stay untouched so bare steel trim and hazard wear retain their authored diffuse detail
/// (**UNVERIFIED** clean-room host approximation of the stripped `Master_VendingBody` shader graph).
pub fn composite_vendor_body_paint(
    diffuse: &mut TextureAsset,
    mask: &TextureAsset,
    params: &VendorBodyPaintParams,
) {
    let srgb_to_linear: [f32; 256] = std::array::from_fn(|i| vendor_srgb_u8_to_linear(i as u8));
    const LUT_STEPS: usize = 4096;
    let linear_to_srgb_lut: Vec<u8> = (0..=LUT_STEPS)
        .map(|i| vendor_linear_to_srgb_u8(i as f32 / LUT_STEPS as f32))
        .collect();
    let to_srgb = |v: f32| -> u8 {
        let q = trunc_i32_f64(f64::from(v.clamp(0.0, 1.0)) * (LUT_STEPS as f64) + 0.5);
        linear_to_srgb_lut[q.clamp(0, LUT_STEPS as i32) as usize]
    };

    for d_mip in &mut diffuse.mips {
        if d_mip.width == 0 || d_mip.height == 0 {
            continue;
        }
        let Some(m_mip) = mask
            .mips
            .iter()
            .find(|m| {
                m.width == d_mip.width
                    && m.height == d_mip.height
                    && (m.width as usize)
                        .checked_mul(m.height as usize)
                        .and_then(|n| n.checked_mul(4))
                        .is_some_and(|need| m.rgba.len() >= need)
            })
            .or_else(|| vendor_best_mip(mask))
        else {
            continue;
        };
        if m_mip.width == 0 || m_mip.height == 0 {
            continue;
        }
        let dw = d_mip.width as usize;
        let dh = d_mip.height as usize;
        let mw = m_mip.width as usize;
        let mh = m_mip.height as usize;
        let Some(d_needed) = dw.checked_mul(dh).and_then(|n| n.checked_mul(4)) else {
            continue;
        };
        let Some(m_needed) = mw.checked_mul(mh).and_then(|n| n.checked_mul(4)) else {
            continue;
        };
        if d_mip.rgba.len() < d_needed || m_mip.rgba.len() < m_needed {
            continue;
        }
        let same_dim = mw == dw && mh == dh;
        let half_mh = (mh / 2).max(1);

        for y in 0..dh {
            let my = if same_dim {
                y
            } else {
                ((y as u64 * mh as u64) / dh as u64) as usize
            };
            let my_light = (my / 2).min(half_mh - 1);
            let my_zone = (half_mh + my / 2).min(mh - 1);
            let light_row = my_light * mw;
            let zone_row = my_zone * mw;
            let d_row = y * dw;
            for x in 0..dw {
                let mx = if same_dim {
                    x
                } else {
                    ((x as u64 * mw as u64) / dw as u64) as usize
                };
                let z_off = (zone_row + mx) * 4;
                let za = f32::from(m_mip.rgba[z_off]) / 255.0;
                let zb = f32::from(m_mip.rgba[z_off + 1]) / 255.0;
                let zc = f32::from(m_mip.rgba[z_off + 2]) / 255.0;
                if za <= 1e-3 && zb <= 1e-3 && zc <= 1e-3 {
                    continue;
                }
                let l_off = (light_row + mx) * 4;
                let high = (f32::from(m_mip.rgba[l_off]) / 255.0 * params.highlights_intensity).clamp(0.0, 1.0);
                let low = (f32::from(m_mip.rgba[l_off + 1]) / 255.0 * params.shadows_intensity).clamp(0.0, 1.0);

                let mut paint = [1.0f32, 1.0, 1.0];
                if za > 1e-3 {
                    paint = vendor_lerp3(paint, params.zone_a.eval(high, low), za);
                }
                if zb > 1e-3 {
                    paint = vendor_lerp3(paint, params.zone_b.eval(high, low), zb);
                }
                if zc > 1e-3 {
                    paint = vendor_lerp3(paint, params.zone_c.eval(high, low), zc);
                }

                let d_off = (d_row + x) * 4;
                let dr = srgb_to_linear[usize::from(d_mip.rgba[d_off])] * paint[0];
                let dg = srgb_to_linear[usize::from(d_mip.rgba[d_off + 1])] * paint[1];
                let db = srgb_to_linear[usize::from(d_mip.rgba[d_off + 2])] * paint[2];
                d_mip.rgba[d_off] = to_srgb(dr);
                d_mip.rgba[d_off + 1] = to_srgb(dg);
                d_mip.rgba[d_off + 2] = to_srgb(db);
            }
        }
    }
}

fn load_vendor_visuals_from_store(
    store: &PackageStore,
    level_names: &[String],
    tfc_root: &Path,
    out: &mut VendorVisualAssets,
) -> bool {
    let mut loaded: Vec<(String, &Package)> = Vec::new();
    for name in level_names {
        if let Ok(pkg_name) = PackageName::parse(name)
            && let Ok(Some(pid)) = store.loaded_named(&pkg_name)
        {
            loaded.push((name.clone(), store.get(pid)));
        }
    }
    let refs: Vec<(&str, &Package)> = loaded.iter().map(|(n, p)| (n.as_str(), *p)).collect();
    load_vendor_visuals_from_packages(&refs, tfc_root, out)
}

fn load_vendor_visuals_from_packages(
    packages: &[(&str, &Package)],
    tfc_root: &Path,
    out: &mut VendorVisualAssets,
) -> bool {
    let find_export = |path: &str| -> Option<(&str, &Package, i32)> {
        for &(level_name, pkg) in packages {
            if let Ok(Some(exp)) = pkg.find_export(path) {
                return Some((level_name, pkg, exp));
            }
        }
        None
    };

    // 1. Decode `Prop_VendingMachines.Meshes.Skel_WeaponVendingMachine` LOD 0 in bind pose.
    let Some((mesh_level, mesh_pkg, mesh_exp)) = find_export(VENDING_MESH_PATH) else {
        return false;
    };
    let Ok(native_mesh) = skeletal_lods::lod0_to_skeletal_mesh(mesh_pkg, mesh_exp) else {
        return false;
    };
    let Ok((mesh, _positions, section_slots)) = build_posed_mesh(
        &format!("{mesh_level}:{VENDING_MESH_PATH}"),
        &native_mesh,
        None,
        None,
    ) else {
        return false;
    };
    out.mesh = Some(mesh);
    out.section_slots = section_slots;

    // 2. Decode shared body diffuse + mask textures (capped to 512 px for fast CPU compositing).
    let base_body_diff = find_export(VENDING_BODY_DIFFUSE_PATH).and_then(|(_, pkg, exp)| {
        read_texture(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes, tfc_root)
            .ok()
            .map(|t| cap_texture_asset_mips(t, VENDOR_TEXTURE_MAX_DIM))
    });
    let body_mask = find_export(VENDING_BODY_MASK_PATH).and_then(|(_, pkg, exp)| {
        read_texture(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes, tfc_root)
            .ok()
            .map(|t| cap_texture_asset_mips(t, VENDOR_TEXTURE_MAX_DIM))
    });

    // 3. Per-kind cooked MIC body paint + faceplate diffuse texture decoding.
    let kind_specs: [(ShopKind, &str, &str); 3] = [
        (ShopKind::Weapons, VENDING_MARCUS_BODY_MAT, VENDING_MARCUS_FACEPLATE_TEX),
        (ShopKind::Items, VENDING_AMMO_BODY_MAT, VENDING_AMMO_FACEPLATE_TEX),
        (ShopKind::Health, VENDING_ZED_BODY_MAT, VENDING_ZED_FACEPLATE_TEX),
    ];

    for (kind, body_mat_path, face_tex_path) in kind_specs {
        let paint_params =
            find_export(body_mat_path).and_then(|(_, pkg, exp)| read_vendor_body_paint_params(pkg, exp));
        if let (Some(key), Some(params)) = (shop_kind_key(kind), paint_params.as_ref()) {
            out.body_fallback_tints.insert(key, params.zone_a.midtone);
        }
        if let (Some(base_diff), Some(tex_key)) = (base_body_diff.as_ref(), VendorsState::body_texture_key(kind)) {
            let mut baked = base_diff.clone();
            if let (Some(mask), Some(params)) = (body_mask.as_ref(), paint_params.as_ref()) {
                composite_vendor_body_paint(&mut baked, mask, params);
            }
            baked.path = tex_key.clone();
            out.textures.insert(tex_key, baked);
        }
        if let Some((_, pkg, exp)) = find_export(face_tex_path)
            && let Ok(face_tex) =
                read_texture(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes, tfc_root)
            && let Some(face_key) = VendorsState::faceplate_texture_key(kind)
        {
            let mut face_tex = cap_texture_asset_mips(face_tex, VENDOR_TEXTURE_MAX_DIM);
            face_tex.path = face_key.clone();
            out.textures.insert(face_key, face_tex);
        }
    }

    true
}

#[cfg(test)]
mod vending_visuals_tests {
    use super::*;
    use ow_assets::movement::collide::Shape;
    use ow_assets::texture::PixelFormat;
    use crate::draw::{PlanStats, SectionRange, Vertex};

    fn synthetic_vendor_mesh() -> MeshData {
        let v = |p: [f32; 3]| Vertex {
            position: p,
            normal: [1.0, 0.0, 0.0],
            uv: [0.5, 0.5],
            lightmap_uv: [0.5, 0.5],
        };
        MeshData {
            path: format!("Synth:{VENDING_MESH_PATH}"),
            vertices: vec![
                v([-40.0, -40.0, 0.0]),
                v([40.0, -40.0, 0.0]),
                v([0.0, 40.0, 120.0]),
            ],
            indices: vec![0, 1, 2, 0, 1, 2, 0, 1, 2],
            sections: vec![
                SectionRange { first_index: 0, index_count: 3 },
                SectionRange { first_index: 3, index_count: 3 },
                SectionRange { first_index: 6, index_count: 3 },
            ],
            lightmap_uvs: false,
        }
    }

    fn synthetic_vendor_machine(id: &str, kind: ShopKind, location: [f32; 3], yaw: i32) -> VendorMachine {
        let rotation = Rotator { pitch: 0, yaw, roll: 0 };
        let affine = FramePlacement::new(location, rotation, 1.0, [1.0; 3])
            .affine()
            .unwrap_or(crate::frame::Affine::IDENTITY);
        let (world_min, world_max) = transform_aabb(VENDOR_LOCAL_MIN, VENDOR_LOCAL_MAX, &affine);
        VendorMachine {
            id: id.to_string(),
            point: format!("TheWorld.PersistentLevel.{id}"),
            kind,
            display_name: vendor_display_name(kind).to_string(),
            location,
            rotation,
            world_min,
            world_max,
            stock: Vec::new(),
            restock_count: 0,
        }
    }

    fn solid_tex(path: &str, w: u32, h: u32, rgba: Vec<u8>) -> TextureAsset {
        let bytes = u32::try_from(rgba.len()).unwrap_or(u32::MAX);
        let mut tex = crate::fast_travel_station::build_projector_lens_texture(path);
        tex.path = path.to_string();
        tex.format = PixelFormat::A8R8G8B8;
        tex.cache_name.clear();
        tex.serialized_mip_count = 1;
        tex.mips.truncate(1);
        let mip = &mut tex.mips[0];
        mip.index = 0;
        mip.flags = 0;
        mip.width = w;
        mip.height = h;
        mip.decoded_bytes = bytes;
        mip.stored_bytes = bytes;
        mip.offset = 0;
        mip.rgba = rgba;
        tex
    }

    fn empty_plan() -> DrawPlan {
        DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        }
    }

    #[test]
    fn append_to_draw_plan_is_graceful_noop_when_mesh_absent() {
        let machines = vec![
            synthetic_vendor_machine("V_Weapons", ShopKind::Weapons, [100.0, 0.0, 0.0], 0),
            synthetic_vendor_machine("V_Ammo", ShopKind::Items, [300.0, 0.0, 0.0], 16384),
        ];
        let state = VendorsState::from_machines(machines, 20.0, 8, Vec::new());
        assert!(state.mesh().is_none());
        let mut plan = empty_plan();
        state.append_to_draw_plan(&mut plan);
        assert!(plan.meshes.is_empty());
        assert!(plan.slots.is_empty());
        assert!(plan.batches.is_empty());
        assert_eq!(plan.stats.drawn, 0);
        assert_eq!(plan.stats.instances, 0);
    }

    #[test]
    fn append_to_draw_plan_assigns_per_kind_mics_faceplates_and_skips_black_market() {
        let machines = vec![
            synthetic_vendor_machine("V_Marcus_1", ShopKind::Weapons, [100.0, 0.0, 0.0], 0),
            synthetic_vendor_machine("V_Marcus_2", ShopKind::Weapons, [250.0, 0.0, 0.0], 16384),
            synthetic_vendor_machine("V_Ammo_1", ShopKind::Items, [400.0, 0.0, 0.0], 0),
            synthetic_vendor_machine("V_Zed_1", ShopKind::Health, [550.0, 0.0, 0.0], 32768),
            synthetic_vendor_machine("V_Earl_BM", ShopKind::BlackMarket, [700.0, 0.0, 0.0], 0),
        ];
        let mut textures = DetMap::new();
        for kind in [ShopKind::Weapons, ShopKind::Items, ShopKind::Health] {
            let bk = VendorsState::body_texture_key(kind).unwrap();
            let fk = VendorsState::faceplate_texture_key(kind).unwrap();
            textures.insert(bk.clone(), solid_tex(&bk, 2, 2, vec![200u8; 16]));
            textures.insert(fk.clone(), solid_tex(&fk, 2, 2, vec![180u8; 16]));
        }
        let state = VendorsState::from_machines(machines, 20.0, 8, Vec::new())
            .with_mesh_and_textures(synthetic_vendor_mesh(), vec![0, 1, 2], textures);

        assert_eq!(state.visual_machine_count(), 4);
        assert_eq!(VendorsState::vendor_material_paths(ShopKind::BlackMarket), None);

        let mut plan = empty_plan();
        state.append_to_draw_plan(&mut plan);

        assert_eq!(plan.meshes.len(), 1);
        // 3 distinct cabinet kinds * 3 material slots (body, faceplate, eye) = 9 slots.
        assert_eq!(plan.slots.len(), 9);
        // 4 renderable machines * 3 sections = 12 batches (BlackMarket skipped).
        assert_eq!(plan.batches.len(), 12);
        assert_eq!(plan.stats.drawn, 4);
        assert_eq!(plan.stats.instances, 12);
        assert_eq!(plan.stats.blend_count(Blend::Opaque), 12);

        let slot_paths: Vec<&str> = plan.slots.iter().map(|s| s.path.as_str()).collect();
        assert!(slot_paths.contains(&VENDING_MARCUS_BODY_MAT));
        assert!(slot_paths.contains(&VENDING_MARCUS_FACEPLATE_MAT));
        assert!(slot_paths.contains(&VENDING_AMMO_BODY_MAT));
        assert!(slot_paths.contains(&VENDING_AMMO_FACEPLATE_MAT));
        assert!(slot_paths.contains(&VENDING_ZED_BODY_MAT));
        assert!(slot_paths.contains(&VENDING_ZED_FACEPLATE_MAT));
        assert!(slot_paths.contains(&VENDING_EYE_MAT));

        // Marcus #1 and Marcus #2 share the same body/faceplate/eye MaterialSlot indices.
        assert_eq!(plan.batches[0].key.material, plan.batches[3].key.material);
        assert_eq!(plan.batches[1].key.material, plan.batches[4].key.material);
        // Ammo and Zed use distinct body/faceplate MaterialSlot indices from Marcus.
        assert_ne!(plan.batches[0].key.material, plan.batches[6].key.material);
        assert_ne!(plan.batches[0].key.material, plan.batches[9].key.material);
        assert_ne!(plan.batches[6].key.material, plan.batches[9].key.material);

        // Decoded synthetic texture keys are wired onto body & faceplate DiffuseCandidates.
        let marcus_body_slot = &plan.slots[plan.batches[0].key.material.unwrap() as usize];
        assert_eq!(
            marcus_body_slot.diffuse[0].path,
            VendorsState::body_texture_key(ShopKind::Weapons).unwrap()
        );
        let zed_face_slot = &plan.slots[plan.batches[10].key.material.unwrap() as usize];
        assert_eq!(
            zed_face_slot.diffuse[0].path,
            VendorsState::faceplate_texture_key(ShopKind::Health).unwrap()
        );
        assert_eq!(
            zed_face_slot.emissive_candidates.len(),
            1,
            "faceplate self-illumination must bind faceplate texture instead of flat white haze"
        );
        assert_eq!(
            zed_face_slot.emissive_candidates[0].path,
            VendorsState::faceplate_texture_key(ShopKind::Health).unwrap()
        );
        assert_eq!(zed_face_slot.emissive_color, VENDING_FACEPLATE_EMISSIVE);

        // When no faceplate texture is loaded, emissive_color stays zero so dark screens never wash out.
        let untextured = VendorsState::from_machines(
            vec![synthetic_vendor_machine("V_Untex", ShopKind::Weapons, [100.0, 0.0, 0.0], 0)],
            20.0,
            8,
            Vec::new(),
        )
        .with_mesh_and_textures(synthetic_vendor_mesh(), vec![0, 1, 2], DetMap::new());
        let mut untex_plan = empty_plan();
        untextured.append_to_draw_plan(&mut untex_plan);
        let untex_face_slot = &untex_plan.slots[untex_plan.batches[1].key.material.unwrap() as usize];
        assert!(untex_face_slot.emissive_candidates.is_empty());
        assert_eq!(untex_face_slot.emissive_color, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn collision_brushes_build_solid_boxes_matching_vendor_local_bounds_and_skip_black_market() {
        let machines = vec![
            synthetic_vendor_machine("V_Weapons", ShopKind::Weapons, [500.0, 200.0, 0.0], 0),
            synthetic_vendor_machine("V_Ammo_Rot", ShopKind::Items, [900.0, 200.0, 0.0], 16384),
            synthetic_vendor_machine("V_Earl", ShopKind::BlackMarket, [1300.0, 200.0, 0.0], 0),
        ];
        let state = VendorsState::from_machines(machines, 20.0, 8, Vec::new());
        let brushes = state.collision_brushes(77);
        assert_eq!(brushes.len(), 2, "only non-BlackMarket vending cabinets emit collision boxes");
        assert!(brushes.iter().all(|b| b.source == 77));

        let cw = CollisionWorld::new(brushes);
        let pawn = Shape::Cylinder { radius: 20.0, half_height: 40.0 };

        // Walking horizontally into the Marcus machine at (500, 200, 0..128) is blocked before X=500-46-20=434.
        let hit_front = cw.trace(&pawn, [300.0, 200.0, 64.0], [600.0, 200.0, 64.0]);
        assert!(hit_front.blocked());
        assert!(hit_front.end[0] <= 435.0 && hit_front.end[0] >= 430.0);

        // Walking past Crazy Earl's BlackMarket coordinate is NOT blocked by a cabinet box.
        let miss_earl = cw.trace(&pawn, [1150.0, 200.0, 64.0], [1450.0, 200.0, 64.0]);
        assert!(!miss_earl.blocked());
    }

    #[test]
    fn composite_vendor_body_paint_applies_three_zone_ramps_and_preserves_unmasked_pixels() {
        // 4x2 diffuse (neutral white) + 4x2 stacked mask:
        //   row 0 (upper half = light/shadow): midtone (R=0, G=0) everywhere
        //   row 1 (lower half = RGB zone mask):
        //     x=0: Zone A (255,0,0), x=1: Zone B (0,255,0), x=2: Zone C (0,0,255), x=3: unmasked (0,0,0)
        let mut diff = solid_tex("diff", 4, 2, vec![255u8; 4 * 2 * 4]);
        let mut mask_rgba = vec![0u8; 4 * 2 * 4];
        // lower half row y=1
        mask_rgba[(4 + 0) * 4] = 255; // Zone A
        mask_rgba[(4 + 1) * 4 + 1] = 255; // Zone B
        mask_rgba[(4 + 2) * 4 + 2] = 255; // Zone C
        let mask = solid_tex("mask", 4, 2, mask_rgba);

        let params = VendorBodyPaintParams {
            zone_a: PaintZoneRamp { shadow: [0.2, 0.0, 0.0], midtone: [0.8, 0.1, 0.1], hilight: [1.0, 0.2, 0.2] },
            zone_b: PaintZoneRamp { shadow: [0.0, 0.2, 0.0], midtone: [0.1, 0.8, 0.1], hilight: [0.2, 1.0, 0.2] },
            zone_c: PaintZoneRamp { shadow: [0.0, 0.0, 0.2], midtone: [0.1, 0.1, 0.8], hilight: [0.2, 0.2, 1.0] },
            color_d: [1.0, 1.0, 1.0],
            highlights_intensity: 1.0,
            shadows_intensity: 1.0,
            emissive_scale: [1.0, 0.5, 0.0],
        };
        composite_vendor_body_paint(&mut diff, &mask, &params);
        let px = &diff.mips[0].rgba;
        // x=0 -> Zone A red-dominant
        assert!(px[0] > px[1] && px[0] > px[2], "Zone A should be red-dominant: {:?}", &px[0..4]);
        // x=1 -> Zone B green-dominant
        assert!(px[5] > px[4] && px[5] > px[6], "Zone B should be green-dominant: {:?}", &px[4..8]);
        // x=2 -> Zone C blue-dominant
        assert!(px[10] > px[8] && px[10] > px[9], "Zone C should be blue-dominant: {:?}", &px[8..12]);
        // x=3 -> unmasked stays white (255, 255, 255)
        assert_eq!(&px[12..15], &[255, 255, 255]);
    }
}

#[cfg(test)]
mod p5_06_vendor_ground_truth_parity_tests {
    use super::*;

    fn synthetic_machine_with_stock(kind: ShopKind, level: i32) -> VendorMachine {
        let lv = u32::try_from(level.max(1)).unwrap_or(1);
        let weapon_pool = vec![
            LoadoutSlot::new(
                "Synth Rifle",
                "Dahl",
                WeaponFamily::AssaultRifle,
                "Common",
                lv,
                WeaponStats::new(45.0, 0.2, Some(1.0), Some(5000.0)),
                crate::loadout::GestaltParts::default(),
            ),
            LoadoutSlot::new(
                "Synth Sniper",
                "Dahl",
                WeaponFamily::SniperRifle,
                "Uncommon",
                lv,
                WeaponStats::new(88.0, 0.192, Some(1.0), Some(9000.0)),
                crate::loadout::GestaltParts::default(),
            ),
        ];
        let loc = [100.0, 0.0, 0.0];
        let rotation = Rotator { pitch: 0, yaw: 0, roll: 0 };
        let affine = FramePlacement::new(loc, rotation, 1.0, [1.0; 3])
            .affine()
            .unwrap_or(crate::frame::Affine::IDENTITY);
        let (world_min, world_max) = transform_aabb(VENDOR_LOCAL_MIN, VENDOR_LOCAL_MAX, &affine);
        VendorMachine {
            id: format!("SynthVendor_{kind:?}"),
            point: format!("TheWorld.PersistentLevel.SynthVendor_{kind:?}"),
            kind,
            display_name: vendor_display_name(kind).to_string(),
            location: loc,
            rotation,
            world_min,
            world_max,
            stock: roll_stock_for_kind(kind, level, 0, &weapon_pool),
            restock_count: 0,
        }
    }

    #[test]
    fn vendor_banner_titles_match_all_four_real_bl2_machine_banners() {
        assert_eq!(vendor_banner_title(ShopKind::Weapons), "MARCUS MUNITIONS");
        assert_eq!(vendor_banner_title(ShopKind::Items), "AMMO DUMP");
        assert_eq!(vendor_banner_title(ShopKind::Health), "ZED'S MEDS");
        assert_eq!(vendor_banner_title(ShopKind::BlackMarket), "BLACK MARKET");

        for (kind, expected) in [
            (ShopKind::Weapons, "MARCUS MUNITIONS"),
            (ShopKind::Items, "AMMO DUMP"),
            (ShopKind::Health, "ZED'S MEDS"),
            (ShopKind::BlackMarket, "BLACK MARKET"),
        ] {
            let m = synthetic_machine_with_stock(kind, 8);
            assert_eq!(m.banner_title(), expected);
        }
    }

    #[test]
    fn sanctuary_buy_sell_ratios_level_scaling_and_fallback_gear_parity() {
        // Confirmed BL2 Sanctuary economy constants & level scaling (`VENDORS.md` §3 & §6).
        assert!((BL2_ECONOMY_LEVEL_SCALER - 1.12).abs() < 1e-12);
        assert!((BL2_VENDOR_MARKUP_BASE - 4.1).abs() < 1e-6);
        assert!((BL2_VENDOR_MARKUP_PER_LEVEL - 0.14).abs() < 1e-6);
        assert_eq!(MAX_VENDOR_CREDITS_CAP, 99_999_999);
        assert_eq!(MAX_VENDOR_ERIDIUM_CAP, 500);

        assert!((bl2_buy_to_sell_ratio(1) - 4.24).abs() < 1e-5);
        assert!((bl2_buy_to_sell_ratio(8) - 5.22).abs() < 1e-5);
        assert!((bl2_buy_to_sell_ratio(50) - 11.10).abs() < 1e-4);
        assert!((bl2_buy_to_sell_ratio(80) - 15.30).abs() < 1e-4);

        // Live Sanctuary Level 8 price checks (`04` AR ammo mv=2 -> $10; `05` sniper mv=161 -> $840).
        assert_eq!(shop_price(2, Markup::SANCTUARY_LIVE.at(8)).unwrap(), 10);
        assert_eq!(shop_price(161, Markup::SANCTUARY_LIVE.at(8)).unwrap(), 840);
        assert_eq!(bl2_sanctuary_buy_price(2, 8), 10);
        assert_eq!(bl2_sanctuary_buy_price(161, 8), 840);
        assert_eq!(bl2_sell_price_for_value(2), 2);
        assert_eq!(bl2_sell_price_for_value(161), 161);
        assert_eq!(sell_price(161, 8).unwrap(), 161);
        assert_eq!(bl2_sell_price_for_value(0), 1);

        // Non-weapon economy formula (`VENDORS.md` §6: `trunc(part_total * 1.12^level * base_cost)`)
        // across rarity tiers & Grenade Mod 0.96x two-part modifier, plus lv 8 Ammo Dump pricing.
        assert_eq!(bl2_non_weapon_monetary_value(8, 0.9, 1.0), 2);
        let mv_shield_common = bl2_non_weapon_monetary_value(8, 28.0, 0.96);
        let mv_shield_uncommon = bl2_non_weapon_monetary_value(8, 28.0, 1.6);
        let mv_shield_rare = bl2_non_weapon_monetary_value(8, 28.0, 2.6);
        let mv_gmod_common = bl2_non_weapon_monetary_value(8, 25.0, 0.96 * 0.96);
        assert!(mv_shield_common < mv_shield_uncommon && mv_shield_uncommon < mv_shield_rare);
        assert!(mv_gmod_common < mv_shield_common);
        assert!(bl2_sanctuary_buy_price(mv_shield_common, 8) < bl2_sanctuary_buy_price(mv_shield_uncommon, 8));
        // Confirm exponential 1.13^8 combat scaling constant matches Sanctuary live lv 8 baseline (`265.84442` -> 266).
        let expected_gmod_dmg = card_round_ceil((100.0_f64 * ow_core::num::pow_f64(1.13, 8.0)) as f32);
        assert_eq!(expected_gmod_dmg as i32, 266);
    }

    #[test]
    fn ammo_dump_common_white_rarity_descriptions_and_full_refill_availability() {
        let ammo_machine = synthetic_machine_with_stock(ShopKind::Items, 8);
        let white = rarity_color_for_band("Common");
        let ammo_rows: Vec<&VendorStockItem> = ammo_machine
            .stock
            .iter()
            .filter(|item| matches!(item.kind, VendorItemKind::Ammo { .. }))
            .collect();
        assert_eq!(ammo_rows.len(), 6, "fallback Ammo Dump stocks all 6 bullet families");
        let grenade_item = stock_item_from_ammo_spec(GRENADE_AMMO_SPEC, 8, false);
        for row in ammo_rows.iter().copied().chain(std::iter::once(&grenade_item)) {
            assert_eq!(row.rarity_name, "Common");
            assert_eq!(
                row.rarity_color, white,
                "ammo row '{}' must use white Common rarity color, not green",
                row.title
            );
            assert!(
                row.subtitle.starts_with("Contains "),
                "ammo row '{}' subtitle should match BL2 wording, got '{}'",
                row.title,
                row.subtitle
            );
        }

        // Exact Sanctuary Level 8 ammo pools (`family_index`: 0=Pistol, 1=SMG, 2=AR, 3=Shotgun,
        // 4=Sniper, 5=Launcher; Pistol 178/200, SMG 360/360, AR 280/280, Shotgun 80/80,
        // Sniper 48/48, Rocket 0/12, Grenade 3/3).
        let caps = [200, 360, 280, 80, 48, 12];
        let reserves = [178, 360, 280, 80, 48, 0];
        let pistol_item = (*ammo_rows
            .iter()
            .find(|r| r.title.starts_with("Pistol Ammo"))
            .expect("Pistol Ammo row"))
        .clone();
        let ar_item = (*ammo_rows
            .iter()
            .find(|r| r.title.starts_with("Assault Rifle Ammo"))
            .expect("AR Ammo row"))
        .clone();
        assert_eq!(ar_item.subtitle, "Contains 54 Assault Rifle bullets.");
        assert_eq!(grenade_item.subtitle, "Contains 3 Grenades.");
        assert_eq!(ar_item.price, 10);

        let ar_avail =
            VendorsState::ammo_refill_availability(&ar_item, 2715, &reserves, &caps, Some((3, 3)))
                .expect("AR availability");
        assert!(ar_avail.is_full);
        assert_eq!(ar_avail.missing, 0);
        assert_eq!(ar_avail.packs_needed, 0);
        assert!(!ar_avail.can_buy_one_pack);
        assert!(!ar_avail.can_afford_full_refill);

        let pistol_avail = VendorsState::ammo_refill_availability(
            &pistol_item,
            2715,
            &reserves,
            &caps,
            Some((3, 3)),
        )
        .expect("Pistol availability");
        assert!(!pistol_avail.is_full);
        assert_eq!(pistol_avail.missing, 22);
        assert_eq!(pistol_avail.packs_needed, 1);
        assert!(pistol_avail.can_buy_one_pack);
        assert!(pistol_avail.can_afford_full_refill);

        let gren_avail = VendorsState::ammo_refill_availability(
            &grenade_item,
            2715,
            &reserves,
            &caps,
            Some((3, 3)),
        )
        .expect("Grenade availability");
        assert!(gren_avail.is_full);
        assert!(!gren_avail.can_buy_one_pack);

        // Multi-pack full refill helper: Pistol `0/200` with pack size 54 -> 4 packs needed!
        let pistol_price = pistol_item.price as u32;
        let pistol_idx = ammo_machine
            .stock
            .iter()
            .position(|r| r.title.starts_with("Pistol Ammo"))
            .unwrap();
        drop(ammo_rows);
        let mut state = VendorsState::from_machines(vec![ammo_machine], 20.0, 8, Vec::new());
        assert_eq!(state.open_index(0), Some(WorldAudioCue::VendorOpen));
        state.selected_index = pistol_idx;
        let mut money = 2715u32;
        let mut eridium = 0u32;
        let mut health = 210.0f32;
        let mut live_reserves = [0, 360, 280, 80, 48, 0];
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 210.0,
            ammo_reserves: &mut live_reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: None,
        };
        let out = state
            .confirm_buy_full_ammo_refill(&mut ctx)
            .expect("full refill outcome");
        assert!(out.succeeded);
        assert_eq!(live_reserves[0], 200);
        assert_eq!(money, 2715 - 4 * pistol_price);

        // Second full-refill attempt when already capped is denied cleanly with "AMMO FULL".
        let mut ctx2 = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 210.0,
            ammo_reserves: &mut live_reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: None,
        };
        let denied = state
            .confirm_buy_full_ammo_refill(&mut ctx2)
            .expect("denied refill outcome");
        assert!(!denied.succeeded);
        assert_eq!(denied.toast, "AMMO FULL");
    }

    #[test]
    fn item_purchase_status_precedence_and_overlay_view_with_player_state() {
        let wpn_machine = synthetic_machine_with_stock(ShopKind::Weapons, 8);
        let ammo_machine = synthetic_machine_with_stock(ShopKind::Items, 8);
        let zed_machine = synthetic_machine_with_stock(ShopKind::Health, 8);
        let mut state = VendorsState::from_machines(
            vec![wpn_machine, ammo_machine, zed_machine],
            20.0,
            8,
            Vec::new(),
        );

        let mk_slot = |name: &str| {
            LoadoutSlot::new(
                name,
                "Dahl",
                WeaponFamily::Pistol,
                "Common",
                8,
                WeaponStats::new(35.0, 0.25, Some(1.0), Some(4000.0)),
                crate::loadout::GestaltParts::default(),
            )
        };
        let mut loadout = PlayLoadout::new(vec![
            mk_slot("Slot 1"),
            mk_slot("Slot 2"),
            mk_slot("Slot 3"),
            mk_slot("Slot 4"),
        ]);
        let mut inv = InventoryState::new();
        inv.capacity = 2;
        assert!(inv.add_weapon_to_backpack(mk_slot("Pack 1")).is_ok());
        assert!(inv.add_weapon_to_backpack(mk_slot("Pack 2")).is_ok());
        assert!(inv.is_full());

        let caps = [200, 360, 280, 80, 48, 12];
        let reserves = [178, 360, 280, 80, 48, 0];

        // 1. Precedence: `SoldOut` > `BackpackFull` > `InsufficientFunds` > `AmmoFull`/`HealthFull`.
        let mut wpn_item = state.machines[0].stock[0].clone();
        wpn_item.price = 500;
        assert_eq!(
            state.item_purchase_status(
                &wpn_item,
                false,
                0,
                0,
                Some(&reserves),
                Some(&caps),
                Some((3, 3)),
                Some((210.0, 210.0)),
                Some(&loadout),
                Some(&inv),
            ),
            VendorItemStatus::BackpackFull,
            "BackpackFull must take precedence over InsufficientFunds (matching BL2 GetItemStatus)"
        );
        wpn_item.sold_out = true;
        assert_eq!(
            state.item_purchase_status(
                &wpn_item,
                false,
                0,
                0,
                Some(&reserves),
                Some(&caps),
                Some((3, 3)),
                Some((210.0, 210.0)),
                Some(&loadout),
                Some(&inv),
            ),
            VendorItemStatus::SoldOut
        );

        let ar_item = state.machines[1]
            .stock
            .iter()
            .find(|r| r.title.starts_with("Assault Rifle Ammo"))
            .unwrap()
            .clone();
        assert_eq!(
            state.item_purchase_status(
                &ar_item,
                false,
                0,
                0,
                Some(&reserves),
                Some(&caps),
                Some((3, 3)),
                Some((210.0, 210.0)),
                Some(&loadout),
                Some(&inv),
            ),
            VendorItemStatus::InsufficientFunds,
            "InsufficientFunds must take precedence over AmmoFull"
        );
        assert_eq!(
            state.item_purchase_status(
                &ar_item,
                false,
                2715,
                0,
                Some(&reserves),
                Some(&caps),
                Some((3, 3)),
                Some((210.0, 210.0)),
                Some(&loadout),
                Some(&inv),
            ),
            VendorItemStatus::AmmoFull
        );

        let health_item = state.machines[2]
            .stock
            .iter()
            .find(|r| matches!(r.kind, VendorItemKind::Health { .. }))
            .unwrap()
            .clone();
        assert_eq!(
            state.item_purchase_status(
                &health_item,
                false,
                2715,
                0,
                Some(&reserves),
                Some(&caps),
                Some((3, 3)),
                Some((210.0, 210.0)),
                Some(&loadout),
                Some(&inv),
            ),
            VendorItemStatus::HealthFull
        );
        assert_eq!(
            state.item_purchase_status(
                &health_item,
                false,
                2715,
                0,
                Some(&reserves),
                Some(&caps),
                Some((3, 3)),
                Some((145.0, 210.0)),
                Some(&loadout),
                Some(&inv),
            ),
            VendorItemStatus::Purchasable
        );

        // 2. `overlay_view_with_player_state` projects exact availability onto `VendorRowView::affordable`.
        assert_eq!(state.open_index(1), Some(WorldAudioCue::VendorOpen));
        let ammo_view = state
            .overlay_view_with_player_state(
                2715,
                0,
                &reserves,
                &caps,
                Some((3, 3)),
                (210.0, 210.0),
                Some(&loadout),
                Some(&inv),
            )
            .expect("ammo overlay view");
        let ar_row = ammo_view
            .rows
            .iter()
            .find(|r| r.title.starts_with("Assault Rifle Ammo"))
            .unwrap();
        let pistol_row = ammo_view
            .rows
            .iter()
            .find(|r| r.title.starts_with("Pistol Ammo"))
            .unwrap();
        assert!(!ar_row.affordable, "full AR ammo must be marked unavailable");
        assert!(pistol_row.affordable, "partial Pistol ammo must stay purchasable");

        // 3. `confirm_buy` on Weapons with full loadout + full backpack + $0 reports "BACKPACK FULL".
        assert_eq!(state.open_index(0), Some(WorldAudioCue::VendorOpen));
        let mut money = 0u32;
        let mut eridium = 0u32;
        let mut hp = 210.0f32;
        let mut live_res = reserves;
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 210.0,
            ammo_reserves: &mut live_res,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        };
        let buy_out = state.confirm(&mut ctx).expect("weapon confirm outcome");
        assert!(!buy_out.succeeded);
        assert_eq!(buy_out.toast, "BACKPACK FULL");
    }

    #[test]
    fn weapon_compare_arrows_elemental_rows_sell_all_trash_and_countdown_clamp() {
        // 1. 5-stat weapon comparison arrows (high-damage fast-firing shotgun vs fire sniper).
        let mut eq_stats = WeaponStats::new(42.0, 0.02808, Some(7.0), Some(4000.0));
        eq_stats.spread_degrees = 5.69231;
        eq_stats.reload_time = Some(1.11119);
        eq_stats.clip_size = Some(2);
        let equipped = LoadoutSlot::new(
            "Synth Shotgun",
            "Jakobs",
            WeaponFamily::Shotgun,
            "Uncommon",
            8,
            eq_stats,
            crate::loadout::GestaltParts::default(),
        );

        let mut cand_stats = WeaponStats::new(88.0, 1.0 / 5.2, Some(1.0), Some(9000.0));
        cand_stats.spread_degrees = 0.5;
        cand_stats.reload_time = Some(4.2);
        cand_stats.clip_size = Some(6);
        let mut candidate = LoadoutSlot::new(
            "Synth Fire Sniper",
            "Dahl",
            WeaponFamily::SniperRifle,
            "Uncommon",
            8,
            cand_stats,
            crate::loadout::GestaltParts::default(),
        );
        candidate.card_element = Some("Fire".to_string());
        candidate.card_status_dps = Some(21.3);
        candidate.card_status_chance = Some(30.0);

        let deltas = compare_weapon_slots(&candidate, &equipped);
        let kind_for = |k: &str| {
            deltas
                .iter()
                .find(|d| d.key == k)
                .map(|d| d.delta_kind)
                .unwrap_or(VendorStatDeltaKind::None)
        };
        assert_eq!(kind_for("damage"), VendorStatDeltaKind::Worse);
        assert_eq!(kind_for("accuracy"), VendorStatDeltaKind::Better);
        assert_eq!(kind_for("fire_rate"), VendorStatDeltaKind::Worse);
        assert_eq!(kind_for("reload_speed"), VendorStatDeltaKind::Worse);
        assert_eq!(kind_for("magazine_size"), VendorStatDeltaKind::Better);

        let rows = build_weapon_compare_card_rows(&candidate);
        assert!(rows.iter().any(|r| {
            r.label == "Burn Damage / sec." && r.display == "21.3" && r.icon == "elementFire"
        }));
        assert!(rows.iter().any(|r| {
            r.label == "Ignite Chance" && r.display == "30.0%" && r.icon == "elementFire"
        }));

        // 2. `trash_summary` + `sell_all_trash` clears stale Sell-tab Compare/Inspect state.
        let mut junk_wpn = candidate.clone();
        junk_wpn.monetary_value = 120;
        let mut fav_wpn = equipped.clone();
        fav_wpn.monetary_value = 250;
        let mut inv = InventoryState::new();
        inv.capacity = 12;
        assert!(inv.add_weapon_to_backpack(junk_wpn).is_ok());
        assert!(inv.add_weapon_to_backpack(fav_wpn).is_ok());
        inv.backpack[0].set_mark(ItemMark::Junk);
        inv.backpack[1].set_mark(ItemMark::Favorite);

        let (trash_count, trash_payout) = VendorsState::trash_summary(&inv);
        assert_eq!(trash_count, 1);
        assert_eq!(trash_payout, 120);

        let loadout = PlayLoadout::new(vec![equipped]);
        let mut state = VendorsState::from_machines(
            vec![synthetic_machine_with_stock(ShopKind::Weapons, 8)],
            20.0,
            8,
            Vec::new(),
        );
        assert_eq!(state.open_index(0), Some(WorldAudioCue::VendorOpen));
        state.set_page(VendorPage::Sell);
        assert!(state.toggle_compare(Some(&loadout), Some(&inv)));
        assert!(state.is_compare_active());

        let mut money = 500u32;
        let (sold, gained) = state.sell_all_trash(&mut money, &mut inv);
        assert_eq!((sold, gained), (1, 120));
        assert_eq!(money, 620);
        assert_eq!(inv.backpack.len(), 1);
        assert_eq!(inv.backpack[0].mark(), ItemMark::Favorite);
        assert!(
            !state.is_compare_active(),
            "Sell-tab Compare mode must reset when Sell All Trash removes items"
        );
        assert_eq!(state.buy_back_entries().len(), 1);

        // 3. Countdown clamping (`00:00`..=`99:59`).
        assert_eq!(format_countdown_mm_ss(-5.0), "00:00");
        assert_eq!(format_countdown_mm_ss(1184.0), "19:44");
        assert_eq!(format_countdown_mm_ss(1180.0), "19:40");
        assert_eq!(format_countdown_mm_ss(12_000.0), "99:59");
    }
}
