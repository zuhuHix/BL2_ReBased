//! Owner: lane INV2 (`lane/inv2-inventory-backpack-state`). Maya's authoritative playable inventory, equipped gear,
//! and expandable backpack backend for `ow-host --play`, publishing a clean plain-data [`InventoryOverlayView`]
//! across [`crate::sim::Snapshot::inventory_ui`] for native Scaleform `UI_StatusMenu` and ECHO UI rendering.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-15-playable-inventory-backpack-and-equip.md`.
//!
//! ## Verification status
//! - **BL2 backpack sort modes & card presentation rounding**: the 5 sort modes in `PageDown` order (`ALL`, `TYPES`,
//!   `BRANDS`, `ITEMS`, `VALUE`), filters (`IFT_NoFilter`, `IFT_FilterNonWeapons`, `IFT_FilterWeapons`), sub-headers,
//!   and card stat rounding (`Damage` `ceil`, `Magazine Size` `floor`, `Accuracy` / `Fire Rate` / `Reload Speed`
//!   single-precision `half_up` to 1 decimal, multi-pellet `NxM` comparison on `damage * pellets`) follow
//!   `docs/verification/NATIVE_INVENTORY_SORT.md`, `tools/hud_overlay/inventory.js`, and
//!   `tools/hud_overlay/item_card.js` (read from native code and static captures; **UNVERIFIED** against a live
//!   `bl-sdk` session on this lane).
//! - **Host gameplay stand-ins (`UNVERIFIED` in the running game; `AGENTS.md` rule 7)**:
//!   - Starter Level 8 Siren gear (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`), starter backpack capacity (`12`,
//!     expandable via SDU up to `39`), starter Eridium (`8`), keyboard controls, two-step swap state machine,
//!     accuracy presentation remap from `WeaponStats::spread_degrees`, and `InventoryOverlayView` payload layout.

use std::collections::BTreeMap;
use std::sync::Arc;

use ow_core::fmt::fmt_f;
use ow_core::num::f32r;

use crate::gear_visuals::GearVisualSpec;
pub use crate::gear_visuals::{
    GearCatalogEntry, GearRegistryScope, list_gear_balances, roll_gear_balance,
    roll_starter_gear_loadout,
};
use crate::loadout::{
    CampaignStartProfile, LoadoutSlot, MAX_LOADOUT_SLOTS, PlayLoadout, WeaponFamily, normalize_card_element,
    rarity_color_for_band,
};
use crate::sim::WorldAudioCue;
use crate::vendors::bl2_non_weapon_monetary_value;
use crate::weapon::DEFAULT_RELOAD_TIME;

#[cfg(test)]
mod tests;

/// BL2 starter backpack slot capacity (`12` slots at start; host stand-in, **UNVERIFIED**).
pub const DEFAULT_BACKPACK_CAPACITY: usize = 12;

/// BL2 maximum expandable backpack capacity (`12` base + `9 * 3` Black Market SDUs = `39`; **UNVERIFIED**).
pub const MAX_BACKPACK_CAPACITY: usize = 39;

/// Sanctuary Bank Vault base capacity before any Black Market Bank SDU upgrades (`6` slots; **UNVERIFIED**).
pub const BANK_BASE_CAPACITY: usize = 6;

/// Sanctuary Bank Vault slot gain per Bank SDU tier (`+3` slots/tier across tiers `0..=6` -> `6..=24`; **UNVERIFIED**).
pub const BANK_SLOTS_PER_SDU: usize = 3;

/// Maximum Sanctuary Bank Vault SDU upgrade tier (`0..=6`, reaching `24` slots; **UNVERIFIED**).
pub const BANK_MAX_SDU_TIER: u8 = 6;

/// Maximum Sanctuary Bank Vault capacity (`6` base + `6 * 3` SDU slots = `24`; **UNVERIFIED**).
pub const BANK_MAX_CAPACITY: usize = 24;

/// Claptrap's Secret Stash fixed cross-character transfer capacity (`4` slots; **UNVERIFIED**).
pub const SECRET_STASH_CAPACITY: usize = 4;

/// Default starter Eridium balance so the player can test Crazy Earl's Backpack SDU immediately (**UNVERIFIED**).
pub const DEFAULT_STARTING_ERIDIUM: u32 = 8;

/// Computes a Class Mod (`COM`) boosted effective skill rank in `0..=11` (`base 0..=5` + `com_bonus 0..=6`,
/// only active when `base_rank >= 1`; **UNVERIFIED** host cap delegating to
/// [`crate::skill_effects::effective_skill_rank_with_com`]).
pub const fn effective_com_skill_rank(base_rank: u8, com_bonus: u8) -> u8 {
    crate::skill_effects::effective_skill_rank_with_com(base_rank, com_bonus)
}

/// Default starter Credits balance for the Sanctuary sandbox loadout (**UNVERIFIED**).
pub const DEFAULT_STARTING_MONEY: u32 = 1250;

/// Number of equipped equipment cells (`0..4` weapons, `4..8` Shield / Grenade Mod / Class Mod / Relic).
pub const EQUIPPED_SLOT_COUNT: usize = 8;

/// Visible backpack rows in the stock StatusMenu list window (`tools/hud_overlay/inventory.js` `VISIBLE_ROWS`).
pub const BACKPACK_VISIBLE_ROWS: usize = 7;

/// Default toast display lifetime in seconds (**UNVERIFIED** host stand-in).
pub const DEFAULT_TOAST_SECONDS: f32 = 3.0;

/// Default starting grenades count and cap for the inventory ammo footer (**UNVERIFIED** host stand-in).
pub const DEFAULT_GRENADE_COUNT: i32 = 3;
pub const DEFAULT_GRENADE_CAP: i32 = 3;

/// Minimum Inspect camera zoom multiplier (`tools/hud_overlay/inventory.js:1173`).
pub const INSPECT_ZOOM_MIN: f32 = 0.6;

/// Maximum Inspect camera zoom multiplier (`tools/hud_overlay/inventory.js:1173`).
pub const INSPECT_ZOOM_MAX: f32 = 2.0;

/// Default Inspect camera zoom multiplier.
pub const INSPECT_ZOOM_DEFAULT: f32 = 1.0;

/// Minimum Inspect turntable pitch angle in degrees.
pub const INSPECT_PITCH_MIN_DEG: f32 = -70.0;

/// Maximum Inspect turntable pitch angle in degrees.
pub const INSPECT_PITCH_MAX_DEG: f32 = 70.0;

// ---------------------------------------------------------------------------------------------------------------
// Gear & Backpack Item Model
// ---------------------------------------------------------------------------------------------------------------

/// The four non-weapon equipment slots on Maya's character sheet (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GearSlotKind {
    Shield,
    GrenadeMod,
    ClassMod,
    Relic,
}

impl GearSlotKind {
    /// All four gear slots in Borderlands 2 `UI_StatusMenu` order (cells `4..8` after the four weapon slots).
    pub const ALL: [GearSlotKind; 4] = [
        GearSlotKind::Shield,
        GearSlotKind::GrenadeMod,
        GearSlotKind::ClassMod,
        GearSlotKind::Relic,
    ];

    /// Fixed index `0..4` into [`InventoryState::equipped_gear`].
    pub const fn index(self) -> usize {
        match self {
            GearSlotKind::Shield => 0,
            GearSlotKind::GrenadeMod => 1,
            GearSlotKind::ClassMod => 2,
            GearSlotKind::Relic => 3,
        }
    }

    /// Maps an index `0..4` back to its [`GearSlotKind`].
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(GearSlotKind::Shield),
            1 => Some(GearSlotKind::GrenadeMod),
            2 => Some(GearSlotKind::ClassMod),
            3 => Some(GearSlotKind::Relic),
            _ => None,
        }
    }

    /// Human-readable slot label.
    pub const fn label(self) -> &'static str {
        match self {
            GearSlotKind::Shield => "Shield",
            GearSlotKind::GrenadeMod => "Grenade Mod",
            GearSlotKind::ClassMod => "Class Mod",
            GearSlotKind::Relic => "Relic",
        }
    }

    /// Stock BL2 category key used by `NATIVE_INVENTORY_SORT.md` (`artifact < comm < mod < shield`).
    pub const fn category_key(self) -> &'static str {
        match self {
            GearSlotKind::Shield => "shield",
            GearSlotKind::GrenadeMod => "mod",
            GearSlotKind::ClassMod => "comm",
            GearSlotKind::Relic => "artifact",
        }
    }

    /// Stock BL2 uppercase backpack sub-header label (`WillowGame.int [CategoryLabels]`).
    pub const fn category_label(self) -> &'static str {
        match self {
            GearSlotKind::Shield => "SHIELDS",
            GearSlotKind::GrenadeMod => "GRENADE MODS",
            GearSlotKind::ClassMod => "CLASS MODS",
            GearSlotKind::Relic => "RELICS",
        }
    }

    /// Scaleform `ItemCard` type-icon frame name (`tools/hud_overlay/item_card.js` `movieTypeIcon`).
    pub const fn movie_type_icon(self) -> &'static str {
        match self {
            GearSlotKind::Shield => "Shield",
            GearSlotKind::GrenadeMod => "Grenade",
            GearSlotKind::ClassMod => "Class Mod",
            GearSlotKind::Relic => "Artifact",
        }
    }

    /// Infers a [`GearSlotKind`] from a vendor gear category label (e.g. `"Shield"`, `"Grenade Mod"`).
    pub fn from_category_hint(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.contains("shield") {
            Some(GearSlotKind::Shield)
        } else if lower.contains("grenade") {
            Some(GearSlotKind::GrenadeMod)
        } else if lower.contains("class") || lower.contains("comm") {
            Some(GearSlotKind::ClassMod)
        } else if lower.contains("relic") || lower.contains("artifact") {
            Some(GearSlotKind::Relic)
        } else {
            None
        }
    }
}

/// One stat row on a [`GearItem`] card (e.g. Capacity, Recharge Rate, Recharge Delay, Blast Radius).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct GearStatRow {
    pub key: String,
    pub label: String,
    pub value: f32,
    pub display: String,
    pub decimals: u8,
    pub higher_is_better: Option<bool>,
}

impl GearStatRow {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        value: f32,
        display: impl Into<String>,
        decimals: u8,
        higher_is_better: Option<bool>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            value,
            display: display.into(),
            decimals,
            higher_is_better,
        }
    }
}

/// Favorite / Trash (Junk) mark on an equipped weapon or backpack item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemMark {
    #[default]
    None,
    Favorite,
    Junk,
}

impl ItemMark {
    /// Toggles `Favorite` (`mark_favorite == true`) or `Junk` (`mark_favorite == false`), clearing if already set.
    pub const fn toggled(self, mark_favorite: bool) -> Self {
        let target = if mark_favorite {
            ItemMark::Favorite
        } else {
            ItemMark::Junk
        };
        match (self, target) {
            (ItemMark::Favorite, ItemMark::Favorite) | (ItemMark::Junk, ItemMark::Junk) => ItemMark::None,
            (_, t) => t,
        }
    }
}

/// One equippable non-weapon gear item (Shield, Grenade Mod, Class Mod, or Relic).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct GearItem {
    pub id: u64,
    pub slot: GearSlotKind,
    pub title: String,
    pub manufacturer: String,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub level: u32,
    pub monetary_value: i32,
    pub stats: Vec<GearStatRow>,
    pub flavor: Option<String>,
    pub mark: ItemMark,
    /// Manufacturer grade index used by BL2's `BRANDS` sort comparator (`NATIVE_INVENTORY_SORT.md` §4.3).
    pub grade_index: i32,
    /// Installed BL2 3D Gestalt / `SkeletalMesh` visual recipe for 3D thumbnails and `[F]` Inspect.
    pub visual: GearVisualSpec,
    /// Optional BL2 Scaleform SWF elemental frame name (`"fire"`, `"shock"`, `"corrosive"`, `"explosive"`, `"slag"`).
    pub element: Option<String>,
    /// Optional Scaleform Flash `<font color>` HTML markup for `ItemCard.SetFunStats` (never browser HTML).
    pub fun_stats_markup: Option<String>,
    /// Optional source UE3 balance path when rolled from installed `.upk` packages.
    pub balance_path: Option<String>,
    /// Optional source UE3 inventory definition path when rolled from installed `.upk` packages.
    pub definition_path: Option<String>,
}

/// Alias matching the non-weapon gear rolling contract (`GearCardData` == [`GearItem`]).
pub type GearCardData = GearItem;

/// Package-rolled non-weapon gear set for Maya: 4 equipped slots (`[Shield, GrenadeMod, ClassMod, Relic]`)
/// plus optional spare backup backpack gear items, falling back gracefully to starter presets when a category
/// cannot roll or packages are absent (host stand-in, **UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct RolledStarterGear {
    /// Equipped gear in [`GearSlotKind::ALL`] order (`[Shield, GrenadeMod, ClassMod, Relic]`).
    pub equipped: [GearItem; 4],
    /// Optional spare backup gear items placed into Maya's backpack.
    pub backpack: Vec<GearItem>,
}

impl RolledStarterGear {
    /// Creates a [`RolledStarterGear`] bundle from 4 equipped slots and optional backup backpack gear.
    pub fn new(equipped: [GearItem; 4], backpack: Vec<GearItem>) -> Self {
        Self { equipped, backpack }
    }

    /// Returns the equipped gear item for `kind`.
    pub fn equipped_slot(&self, kind: GearSlotKind) -> &GearItem {
        &self.equipped[kind.index()]
    }

    /// Builds the fallback starter gear set matching [`InventoryState::with_starter_items`]
    /// (4 equipped starter Siren items + 2 backup gear items with `id = 0` so
    /// [`InventoryState::apply_rolled_gear`] assigns fresh monotonic IDs).
    pub fn fallback_starter(level: u32) -> Self {
        let mut dummy_id = 0u64;
        let mut equipped = starter_siren_gear(level, &mut dummy_id);
        for item in &mut equipped {
            item.id = 0;
        }
        let backpack = vec![
            make_starter_backup_shield(level, 0),
            make_starter_backup_grenade(level, 0),
        ];
        Self { equipped, backpack }
    }
}

impl GearItem {
    /// Builds a [`GearItem`] with automatic rarity display color lookup and default real-3D [`GearVisualSpec`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: u64,
        slot: GearSlotKind,
        title: impl Into<String>,
        manufacturer: impl Into<String>,
        rarity_name: impl Into<String>,
        level: u32,
        monetary_value: i32,
        stats: Vec<GearStatRow>,
        flavor: Option<String>,
    ) -> Self {
        let manufacturer = manufacturer.into();
        let rarity_name = rarity_name.into();
        let rarity_color = rarity_color_for_band(&rarity_name);
        let visual = GearVisualSpec::default_for_gear(slot, &manufacturer, &rarity_name);
        Self {
            id,
            slot,
            title: title.into(),
            manufacturer,
            rarity_name,
            rarity_color,
            level: level.clamp(1, 80),
            monetary_value: monetary_value.max(1),
            stats,
            flavor,
            mark: ItemMark::None,
            grade_index: 0,
            visual,
            element: None,
            fun_stats_markup: None,
            balance_path: None,
            definition_path: None,
        }
    }

    /// Overrides this gear item's 3D visual recipe (`GearVisualSpec`).
    pub fn with_visual(mut self, visual: GearVisualSpec) -> Self {
        self.visual = visual;
        self
    }

    /// Attaches an optional BL2 Scaleform SWF elemental frame name (`"fire"`, `"shock"`, `"corrosive"`,
    /// `"explosive"`, `"slag"`).
    pub fn with_element(mut self, element: Option<String>) -> Self {
        self.element = element;
        self
    }

    /// Attaches optional Scaleform Flash `<font color>` HTML markup for `ItemCard.SetFunStats`.
    pub fn with_fun_stats_markup(mut self, markup: Option<String>) -> Self {
        self.fun_stats_markup = markup;
        self
    }

    /// Attaches the source UE3 balance path this item was rolled from.
    pub fn with_balance_path(mut self, path: Option<String>) -> Self {
        self.balance_path = path;
        self
    }

    /// Attaches the source UE3 inventory definition path this item was rolled from.
    pub fn with_definition_path(mut self, path: Option<String>) -> Self {
        self.definition_path = path;
        self
    }

    /// Overrides the manufacturer grade index (`BRANDS` sort comparator).
    pub fn with_grade_index(mut self, grade_index: i32) -> Self {
        self.grade_index = grade_index;
        self
    }
}

/// One item stored in Maya's backpack: either a rolled [`LoadoutSlot`] weapon or a [`GearItem`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum BackpackItem {
    Weapon {
        id: u64,
        slot: Box<LoadoutSlot>,
        mark: ItemMark,
    },
    Gear(GearItem),
}

impl BackpackItem {
    pub fn id(&self) -> u64 {
        match self {
            BackpackItem::Weapon { id, .. } => *id,
            BackpackItem::Gear(g) => g.id,
        }
    }

    pub fn title(&self) -> String {
        match self {
            BackpackItem::Weapon { slot, .. } => slot.formatted_title(),
            BackpackItem::Gear(g) => g.title.clone(),
        }
    }

    pub fn manufacturer(&self) -> &str {
        match self {
            BackpackItem::Weapon { slot, .. } => slot.manufacturer.as_str(),
            BackpackItem::Gear(g) => g.manufacturer.as_str(),
        }
    }

    pub fn rarity_name(&self) -> &str {
        match self {
            BackpackItem::Weapon { slot, .. } => slot.rarity_name.as_str(),
            BackpackItem::Gear(g) => g.rarity_name.as_str(),
        }
    }

    pub fn rarity_color(&self) -> [f32; 3] {
        match self {
            BackpackItem::Weapon { slot, .. } => slot.rarity_color,
            BackpackItem::Gear(g) => g.rarity_color,
        }
    }

    pub fn level(&self) -> u32 {
        match self {
            BackpackItem::Weapon { slot, .. } => slot.level,
            BackpackItem::Gear(g) => g.level,
        }
    }

    pub fn monetary_value(&self) -> i32 {
        match self {
            BackpackItem::Weapon { slot, .. } => slot.monetary_value,
            BackpackItem::Gear(g) => g.monetary_value,
        }
    }

    pub fn is_weapon(&self) -> bool {
        matches!(self, BackpackItem::Weapon { .. })
    }

    pub fn is_mission_weapon(&self) -> bool {
        matches!(self, BackpackItem::Weapon { slot, .. } if slot.mission_weapon)
    }

    pub fn grade_index(&self) -> i32 {
        match self {
            BackpackItem::Weapon { slot, .. } => slot.grade_index,
            BackpackItem::Gear(g) => g.grade_index,
        }
    }

    pub fn gear_slot(&self) -> Option<GearSlotKind> {
        match self {
            BackpackItem::Weapon { .. } => None,
            BackpackItem::Gear(g) => Some(g.slot),
        }
    }

    pub fn category_key(&self) -> &'static str {
        match self {
            BackpackItem::Weapon { slot, .. } => weapon_category_key(slot.weapon_type),
            BackpackItem::Gear(g) => g.slot.category_key(),
        }
    }

    pub fn category_label(&self) -> &'static str {
        match self {
            BackpackItem::Weapon { slot, .. } => weapon_category_label(slot.weapon_type),
            BackpackItem::Gear(g) => g.slot.category_label(),
        }
    }

    pub fn mark(&self) -> ItemMark {
        match self {
            BackpackItem::Weapon { mark, .. } => *mark,
            BackpackItem::Gear(g) => g.mark,
        }
    }

    pub fn set_mark(&mut self, next: ItemMark) {
        match self {
            BackpackItem::Weapon { mark, .. } => *mark = next,
            BackpackItem::Gear(g) => g.mark = next,
        }
    }

    pub(crate) fn set_id(&mut self, next_id: u64) {
        match self {
            BackpackItem::Weapon { id, .. } => *id = next_id,
            BackpackItem::Gear(g) => g.id = next_id,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Sort Modes & Panel Focus
// ---------------------------------------------------------------------------------------------------------------

/// The exact five stock Borderlands 2 backpack sort modes in `PageDown` order
/// (`docs/verification/NATIVE_INVENTORY_SORT.md`, `tools/hud_overlay/inventory.js`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InventorySortMode {
    #[default]
    All,
    Types,
    Brands,
    Items,
    Value,
}

impl InventorySortMode {
    pub const ALL: [InventorySortMode; 5] = [
        InventorySortMode::All,
        InventorySortMode::Types,
        InventorySortMode::Brands,
        InventorySortMode::Items,
        InventorySortMode::Value,
    ];

    pub const fn index(self) -> usize {
        match self {
            InventorySortMode::All => 0,
            InventorySortMode::Types => 1,
            InventorySortMode::Brands => 2,
            InventorySortMode::Items => 3,
            InventorySortMode::Value => 4,
        }
    }

    pub const fn from_index(idx: usize) -> Self {
        match idx % 5 {
            0 => InventorySortMode::All,
            1 => InventorySortMode::Types,
            2 => InventorySortMode::Brands,
            3 => InventorySortMode::Items,
            _ => InventorySortMode::Value,
        }
    }

    pub const fn next(self) -> Self {
        Self::from_index((self.index() + 1) % 5)
    }

    pub const fn prev(self) -> Self {
        Self::from_index((self.index() + 4) % 5)
    }

    pub fn step(self, delta: i32) -> Self {
        let idx = (self.index() as i64 + i64::from(delta)).rem_euclid(5) as usize;
        Self::from_index(idx)
    }

    pub const fn label(self) -> &'static str {
        match self {
            InventorySortMode::All => "ALL",
            InventorySortMode::Types => "TYPES",
            InventorySortMode::Brands => "BRANDS",
            InventorySortMode::Items => "ITEMS",
            InventorySortMode::Value => "VALUE",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            InventorySortMode::All => "all",
            InventorySortMode::Types => "types",
            InventorySortMode::Brands => "brands",
            InventorySortMode::Items => "items",
            InventorySortMode::Value => "value",
        }
    }
}

/// Which column of the inventory menu currently holds keyboard selection focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InventoryPanelFocus {
    #[default]
    Equipped,
    Backpack,
}

/// Cardinal keyboard navigation direction in BL2's `UI_StatusMenu` inventory screen (`tools/hud_overlay/inventory.js`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryNavDir {
    Up,
    Down,
    Left,
    Right,
}

/// Source or destination target for mouse drag-and-drop transfers (`tools/hud_overlay/inventory.js:440-461`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryDragTarget {
    /// Equipped weapon slot (`0..4`).
    EquippedWeapon(usize),
    /// Equipped gear slot (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`).
    EquippedGear(GearSlotKind),
    /// Specific backpack item identified by its stable `item_id`.
    BackpackItem(u64),
    /// Backpack drop zone (unequips an equipped weapon or gear item into the backpack).
    BackpackZone,
}

// ---------------------------------------------------------------------------------------------------------------
// Plain-data Snapshot View Types (`Send`, consumed by Lane INV3 Scaleform / ECHO UI)
// ---------------------------------------------------------------------------------------------------------------

/// Comparison indicator for one stat row against the equipped analogue (`tools/hud_overlay/item_card.js`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompareArrow {
    /// No comparison active or no matching stat on the compared item.
    #[default]
    None,
    /// Rounded comparison values are equal (or row has no better/worse polarity).
    Equal,
    /// Selected item is better on this stat (green up arrow).
    Better,
    /// Selected item is worse on this stat (red down arrow).
    Worse,
}

/// One formatted stat row on an [`InventoryItemCardView`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryStatRowView {
    pub key: String,
    pub label: String,
    pub display: String,
    pub value: f32,
    pub pellets: Option<u32>,
    pub decimals: u8,
    pub higher_is_better: Option<bool>,
    pub icon: String,
    pub compare: CompareArrow,
}

/// Plain-data card view for an equipped weapon, equipped gear item, or backpack row (`Snapshot::inventory_ui`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryItemCardView {
    /// Stable item ID (equipped weapon slots `0..4` use deterministic synthetic IDs `1..=4` if no backpack ID,
    /// while backpack & gear items carry their monotonic [`InventoryState`] item ID).
    pub id: u64,
    pub is_weapon: bool,
    pub gear_slot: Option<GearSlotKind>,
    pub weapon_family: Option<WeaponFamily>,
    pub title: String,
    pub manufacturer: String,
    pub item_type_label: String,
    pub movie_type_icon: String,
    pub category_header: Option<String>,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub level: u32,
    pub monetary_value: i32,
    pub mark: ItemMark,
    pub equipped: bool,
    pub active_weapon: bool,
    pub stats: Vec<InventoryStatRowView>,
    pub flavor: Option<String>,
    /// BL2 Scaleform SWF elemental frame name (`"fire"`, `"shock"`, `"corrosive"`, `"explosive"`, `"slag"`).
    pub element: Option<String>,
    /// Scaleform Flash `<font color>` HTML markup for `ItemCard.SetFunStats` (`item_card.js:218`; never browser HTML).
    pub fun_stats_markup: Option<String>,
}

/// One ammo pool entry in the inventory footer (`Pistol`, `SMG`, `AR`, `Shotgun`, `Sniper`, `Launcher`, `Grenades`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryAmmoView {
    pub key: String,
    pub label: String,
    pub current: i32,
    pub max: i32,
    pub active: bool,
}

/// Plain-data view of the open inventory & backpack screen sent across [`crate::sim::Snapshot::inventory_ui`].
///
/// Strictly `Send + Clone + Debug + PartialEq` so Lane INV3's Scaleform `UI_StatusMenu` / ECHO renderer reads it
/// without touching simulation internals.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryOverlayView {
    pub focus: InventoryPanelFocus,
    pub equipped_cursor: usize,
    pub backpack_cursor: usize,
    pub backpack_scroll: usize,
    pub sort_mode: InventorySortMode,
    pub compare_active: bool,
    pub pending_swap_label: Option<String>,
    pub backpack_used: usize,
    pub backpack_capacity: usize,
    pub money: u32,
    pub eridium: u32,
    pub player_level: u32,
    pub ammo_pools: Vec<InventoryAmmoView>,
    pub equipped_weapons: [Option<InventoryItemCardView>; 4],
    pub equipped_gear: [Option<InventoryItemCardView>; 4],
    pub backpack_rows: Vec<InventoryItemCardView>,
    pub selected_card: Option<InventoryItemCardView>,
    pub compare_card: Option<InventoryItemCardView>,
    pub toast: Option<(String, bool)>,
    /// Deterministic map from [`InventoryItemCardView::id`] to the weapon's [`LoadoutSlot`] (carrying
    /// `GestaltParts`, skin material, and rarity color) for every equipped and backpack weapon.
    /// Populated only while inventory is open (`0.0 ms` overhead while closed; lane VP-INV3).
    pub weapon_slots: BTreeMap<u64, LoadoutSlot>,
    /// Deterministic map from [`InventoryItemCardView::id`] to the gear item's [`GearVisualSpec`] (carrying
    /// `Startup.upk` Gestalt parts / `SkeletalMesh` and material path) for every equipped and backpack gear item.
    /// Populated only while inventory is open (`0.0 ms` overhead while closed; lane T1-GEAR-INSPECT).
    pub gear_visuals: BTreeMap<u64, GearVisualSpec>,
    /// Strictly monotonic revision counter (starts at `1`, incremented on every [`InventoryState`] mutation).
    pub revision: u64,
    /// True during an Equipped-origin transfer/compare (`tools/hud_overlay/inventory.js:110` `transferFromEquipped`).
    pub transfer_from_equipped: bool,
    /// Number of unlocked weapon slots (`1..=4`, default `4`; `tools/hud_overlay/inventory.js:232` `slotsUnlocked`).
    pub slots_unlocked: usize,
    /// True when full-screen 3D Inspect mode (`[F]`) is active.
    pub inspect_open: bool,
    /// Inspect turntable yaw angle in degrees (`0.0..360.0`).
    pub inspect_yaw_deg: f32,
    /// Inspect turntable pitch angle in degrees (clamped `-70.0..=70.0`).
    pub inspect_pitch_deg: f32,
    /// Inspect camera zoom multiplier (clamped `0.6..=2.0`, default `1.0`).
    pub inspect_zoom: f32,
    /// True when the Backpack cursor is resting on a trailing `(EMPTY)` backpack slot (`selected_card == None`).
    pub selected_empty_backpack_slot: bool,
}

impl InventoryOverlayView {
    /// Looks up the rolled [`LoadoutSlot`] for an equipped or backpack weapon card by `item_id`.
    pub fn weapon_slot(&self, item_id: u64) -> Option<&LoadoutSlot> {
        self.weapon_slots.get(&item_id)
    }

    /// Looks up the 3D [`GearVisualSpec`] for an equipped or backpack non-weapon gear card by `item_id`.
    pub fn gear_visual(&self, item_id: u64) -> Option<&GearVisualSpec> {
        self.gear_visuals.get(&item_id)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Action Outcomes & Drop / Add Results
// ---------------------------------------------------------------------------------------------------------------

/// Result of calling [`InventoryState::add_weapon`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryAddResult {
    /// Placed directly into an open equipped weapon slot (`0..4`).
    Equipped { slot_index: usize },
    /// Stored in Maya's backpack with stable item `id`.
    Backpack { id: u64 },
}

/// Item ejected from inventory by [`InventoryState::drop_selected`] so `PlayWorld` can spawn it in 3D space.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum DroppedInventoryItem {
    Weapon(Box<LoadoutSlot>),
    Gear(GearItem),
}

impl DroppedInventoryItem {
    pub fn title(&self) -> String {
        match self {
            DroppedInventoryItem::Weapon(slot) => slot.formatted_title(),
            DroppedInventoryItem::Gear(g) => g.title.clone(),
        }
    }
}

/// Outcome returned by [`InventoryState::confirm_action`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InventoryActionOutcome {
    pub loadout_changed: bool,
    pub active_slot_changed: bool,
    pub gear_changed: bool,
    pub audio_cue: Option<WorldAudioCue>,
    pub toast: Option<String>,
    pub is_error: bool,
}

// ---------------------------------------------------------------------------------------------------------------
// InventoryState (Authoritative State Machine)
// ---------------------------------------------------------------------------------------------------------------

/// Cache key guarding [`InventoryState::build_overlay_view_arc`] for `O(1)` idle-frame view reuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CachedViewKey {
    revision: u64,
    money: u32,
    eridium: u32,
    player_level: u32,
    active_slot: usize,
    ammo_hash: u64,
    loadout_revision: u64,
}

fn hash_ammo_and_loadout_len(reserves: &[i32; 6], caps: &[i32; 6], loadout_len: usize) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(&mut h, loadout_len as u64);
    for &r in reserves {
        mix(&mut h, r as u32 as u64);
    }
    for &c in caps {
        mix(&mut h, c as u32 as u64);
    }
    h
}

/// Authoritative inventory, equipped gear, and expandable backpack controller owned by [`crate::play::PlayWorld`].
///
/// Host gameplay stand-in (**UNVERIFIED** in the running game).
#[derive(Debug, Clone)]
pub struct InventoryState {
    pub open: bool,
    pub focus: InventoryPanelFocus,
    /// `0..8`: `0..4` = weapon slots 1–4, `4..8` = Shield / Grenade Mod / Class Mod / Relic.
    pub equipped_cursor: usize,
    pub backpack_cursor: usize,
    pub backpack_scroll: usize,
    pub sort_mode: InventorySortMode,
    pub compare_active: bool,
    /// Backpack item ID waiting to be placed into a chosen Equipped weapon slot (`0..4`).
    pub pending_equip_source_id: Option<u64>,
    /// Equipped weapon slot (`0..4`) waiting for a replacement weapon chosen from the Backpack.
    pub pending_equip_target_slot: Option<usize>,
    /// Equipped gear slot (`Shield`/`GrenadeMod`/`ClassMod`/`Relic`) waiting for a replacement gear item from Backpack.
    pub pending_equip_gear_slot: Option<GearSlotKind>,
    /// Number of unlocked weapon slots (`1..=4`, default `4`).
    pub slots_unlocked: usize,
    /// Starting Credits balance recorded from the active [`CampaignStartProfile`] (`1250` default; **UNVERIFIED**).
    pub starting_money: u32,
    /// Starting Eridium balance recorded from the active [`CampaignStartProfile`] (`8` default; **UNVERIFIED**).
    pub starting_eridium: u32,
    /// Current grenade count shown in the inventory ammo footer (`3` default, `0` on `Glacial_P`; **UNVERIFIED**).
    pub grenade_count: i32,
    /// Maximum grenade capacity shown in the inventory ammo footer (`3` default, `0` without grenade mod; **UNVERIFIED**).
    pub grenade_cap: i32,
    /// Strictly monotonic revision counter (starts at `1`, incremented on every state mutation).
    pub revision: u64,
    /// True while full-screen 3D Inspect mode (`[F]`) is active.
    pub inspect_open: bool,
    /// Inspect turntable yaw angle in degrees (`0.0..360.0`).
    pub inspect_yaw_deg: f32,
    /// Inspect turntable pitch angle in degrees (clamped `-70.0..=70.0`).
    pub inspect_pitch_deg: f32,
    /// Inspect camera zoom multiplier (clamped `0.6..=2.0`, default `1.0`).
    pub inspect_zoom: f32,
    pub capacity: usize,
    pub backpack: Vec<BackpackItem>,
    pub equipped_gear: [Option<GearItem>; 4],
    pub equipped_weapon_marks: [ItemMark; 4],
    pub toast: Option<(String, f32, bool)>,
    pub next_item_id: u64,
    last_active_weapon_slot: usize,
    last_equipped_index: usize,
    cached_view: Option<(CachedViewKey, Arc<InventoryOverlayView>)>,
}

impl Default for InventoryState {
    fn default() -> Self {
        Self::new()
    }
}

impl InventoryState {
    /// Creates an empty, closed inventory with default starter capacity (`12`) and no gear.
    pub fn new() -> Self {
        Self {
            open: false,
            focus: InventoryPanelFocus::Equipped,
            equipped_cursor: 0,
            backpack_cursor: 0,
            backpack_scroll: 0,
            sort_mode: InventorySortMode::All,
            compare_active: false,
            pending_equip_source_id: None,
            pending_equip_target_slot: None,
            pending_equip_gear_slot: None,
            slots_unlocked: MAX_LOADOUT_SLOTS,
            starting_money: DEFAULT_STARTING_MONEY,
            starting_eridium: DEFAULT_STARTING_ERIDIUM,
            grenade_count: DEFAULT_GRENADE_COUNT,
            grenade_cap: DEFAULT_GRENADE_CAP,
            revision: 1,
            inspect_open: false,
            inspect_yaw_deg: 0.0,
            inspect_pitch_deg: 0.0,
            inspect_zoom: INSPECT_ZOOM_DEFAULT,
            capacity: DEFAULT_BACKPACK_CAPACITY,
            backpack: Vec::new(),
            equipped_gear: [None, None, None, None],
            equipped_weapon_marks: [ItemMark::None; 4],
            toast: None,
            next_item_id: 100,
            last_active_weapon_slot: 0,
            last_equipped_index: 0,
            cached_view: None,
        }
    }

    /// Creates a starter Maya inventory seeded with authentic Level `level` Siren gear (Shield, Grenade Mod,
    /// Class Mod, Relic), an extra starter backup Shield in the backpack, and any rolled `extra_weapons`.
    pub fn with_starter_items(level: u32, extra_weapons: Vec<LoadoutSlot>) -> Self {
        let mut state = Self::new();
        let lvl = level.clamp(1, 80);
        let starter_gear = starter_siren_gear(lvl, &mut state.next_item_id);
        for item in starter_gear {
            let idx = item.slot.index();
            state.equipped_gear[idx] = Some(item);
        }
        // Seed one spare backup shield & grenade mod so ITEMS / BRANDS / VALUE sorts and gear swaps work immediately!
        let spare_shield = make_starter_backup_shield(lvl, state.alloc_id());
        let spare_grenade = make_starter_backup_grenade(lvl, state.alloc_id());
        let _ = state.add_gear_to_backpack(spare_shield);
        let _ = state.add_gear_to_backpack(spare_grenade);
        for slot in extra_weapons {
            if state.backpack.len() >= state.capacity {
                break;
            }
            let id = state.alloc_id();
            state.backpack.push(BackpackItem::Weapon {
                id,
                slot: Box::new(slot),
                mark: ItemMark::None,
            });
        }
        state
    }

    /// Alias for [`Self::with_starter_items`] matching the task brief's `with_starter_backpack` name.
    pub fn with_starter_backpack(level: u32, extra_weapons: Vec<LoadoutSlot>) -> Self {
        Self::with_starter_items(level, extra_weapons)
    }

    /// Creates an empty, closed inventory for the `Menumap` front-end title screen with zero starter
    /// sandbox items, zero currencies, zero grenades, and 2 weapon slots unlocked so `Menumap` never
    /// leaks Sanctuary sandbox gear into a `NEW GAME` or `slot_1.owsv` save.
    pub fn empty_front_end() -> Self {
        let mut state = Self::new();
        state.slots_unlocked = 2;
        state.starting_money = 0;
        state.starting_eridium = 0;
        state.grenade_count = 0;
        state.grenade_cap = 0;
        state
    }

    /// Creates a campaign-accurate inventory for `map_name` and `profile`, returning an empty
    /// front-end inventory on `Menumap` (`is_front_end_menu_map`) so `Menumap` never equips
    /// Sanctuary sandbox gear.
    pub fn for_map_and_profile(
        map_name: &str,
        profile: &CampaignStartProfile,
        backpack_weapons: Vec<LoadoutSlot>,
    ) -> Self {
        if crate::pause_movie::is_front_end_menu_map(map_name) {
            return Self::empty_front_end();
        }
        Self::with_campaign_profile(profile, backpack_weapons)
    }

    /// Resets the inventory cleanly for `StartNewGame` using `profile`, discarding any prior equipped
    /// gear, backpack items, pending transfers, and marks before bumping `revision`.
    pub fn clear_for_new_game(&mut self, profile: &CampaignStartProfile) {
        let next_rev = self.revision.saturating_add(1).max(1);
        let mut fresh = Self::with_campaign_profile(profile, Vec::new());
        fresh.revision = next_rev;
        *self = fresh;
    }

    /// Creates a campaign-accurate inventory for `profile`, honoring `unlocked_weapon_slots`, `starting_money`,
    /// `starting_eridium`, `starting_grenades`, `include_starter_backpack_weapons`, and equipping only the
    /// non-weapon gear slots enabled by `profile` (**UNVERIFIED** host progression stand-in).
    ///
    /// - When `profile.is_sanctuary_sandbox` is `true` (`Sanctuary_P` and unrecognized maps), delegates cleanly
    ///   to [`Self::with_starter_items`] so Sanctuary behaviour is unchanged.
    /// - For `Glacial_P`, leaves all 4 gear slots empty (`None`), `starting_money = 0`, `starting_eridium = 0`,
    ///   `grenade_count = 0`, `grenade_cap = 0`, `slots_unlocked = 2`, and backpack empty.
    pub fn with_campaign_profile(profile: &CampaignStartProfile, backpack_weapons: Vec<LoadoutSlot>) -> Self {
        let unlocked = profile.unlocked_weapon_slots.clamp(1, MAX_LOADOUT_SLOTS);
        let grenades = i32::try_from(profile.starting_grenades).unwrap_or(0).max(0);
        let grenade_cap = if profile.equip_starter_grenade_mod || profile.starting_grenades > 0 {
            DEFAULT_GRENADE_CAP.max(grenades)
        } else {
            0
        };

        if profile.is_sanctuary_sandbox {
            let weapons = if profile.include_starter_backpack_weapons {
                backpack_weapons
            } else {
                Vec::new()
            };
            let mut state = Self::with_starter_items(profile.level, weapons);
            state.slots_unlocked = unlocked;
            state.starting_money = profile.starting_money;
            state.starting_eridium = profile.starting_eridium;
            state.grenade_count = grenades;
            state.grenade_cap = grenade_cap;
            return state;
        }

        let mut state = Self::new();
        state.slots_unlocked = unlocked;
        state.starting_money = profile.starting_money;
        state.starting_eridium = profile.starting_eridium;
        state.grenade_count = grenades;
        state.grenade_cap = grenade_cap;

        let lvl = profile.level.clamp(1, 80);
        let mut temp_id = state.next_item_id;
        let starter_gear = starter_siren_gear(lvl, &mut temp_id);
        for mut item in starter_gear {
            if !profile.equips_gear_slot(item.slot) {
                continue;
            }
            item.id = state.alloc_id();
            if profile.prefer_common_rarity && lvl <= 4 {
                item.rarity_name = "Common".to_string();
                item.rarity_color = rarity_color_for_band("Common");
            }
            let idx = item.slot.index();
            state.equipped_gear[idx] = Some(item);
        }

        if profile.include_starter_backpack_weapons {
            for slot in backpack_weapons {
                if state.backpack.len() >= state.capacity {
                    break;
                }
                let id = state.alloc_id();
                state.backpack.push(BackpackItem::Weapon {
                    id,
                    slot: Box::new(slot),
                    mark: ItemMark::None,
                });
            }
        }
        state
    }

    /// Updates the grenade count and capacity displayed in the inventory ammo footer, bumping revision if changed.
    pub fn set_grenades(&mut self, count: i32, cap: i32) {
        let next_cap = cap.max(0);
        let next_count = count.clamp(0, next_cap.max(count.max(0)));
        if self.grenade_count != next_count || self.grenade_cap != next_cap {
            self.grenade_count = next_count;
            self.grenade_cap = next_cap;
            self.bump_revision();
        }
    }

    /// Applies a package-rolled [`RolledStarterGear`] set onto Maya's equipped gear slots (and replaces any
    /// existing non-weapon gear in the backpack when `rolled.backpack` is non-empty, preserving all weapons
    /// already in the backpack). Assigns fresh monotonic IDs to any item with `id == 0` or a colliding ID,
    /// clamps backpack cursors, and bumps `revision` so the overlay view and 3D thumbnails refresh cleanly.
    pub fn apply_rolled_gear(&mut self, rolled: RolledStarterGear) {
        self.clear_pending_transfers();
        self.compare_active = false;
        self.inspect_open = false;
        self.inspect_yaw_deg = 0.0;
        self.inspect_pitch_deg = 0.0;
        self.inspect_zoom = INSPECT_ZOOM_DEFAULT;
        self.equipped_gear = [None, None, None, None];
        if !rolled.backpack.is_empty() {
            self.backpack.retain(BackpackItem::is_weapon);
        }
        let id_occupied = |state: &InventoryState, id: u64| -> bool {
            id <= MAX_LOADOUT_SLOTS as u64
                || state.equipped_gear.iter().flatten().any(|g| g.id == id)
                || state.backpack.iter().any(|b| b.id() == id)
        };
        let assign_id = |item: &mut GearItem, state: &mut InventoryState| {
            if id_occupied(state, item.id) {
                loop {
                    let fresh = state.alloc_id();
                    if !id_occupied(state, fresh) {
                        item.id = fresh;
                        break;
                    }
                }
            } else if item.id >= state.next_item_id {
                state.next_item_id = item.id.saturating_add(1);
            }
        };
        for mut item in rolled.equipped {
            assign_id(&mut item, self);
            let idx = item.slot.index();
            self.equipped_gear[idx] = Some(item);
        }
        for mut item in rolled.backpack {
            if self.backpack.len() >= self.capacity {
                break;
            }
            assign_id(&mut item, self);
            self.backpack.push(BackpackItem::Gear(item));
        }
        self.clamp_backpack_cursor();
        self.bump_revision();
    }

    /// Applies a package-rolled [`RolledStarterGear`] set filtered through `profile` (**UNVERIFIED** host stand-in):
    ///
    /// - When `profile.is_sanctuary_sandbox` is `true`, delegates identically to [`Self::apply_rolled_gear`].
    /// - On early-campaign maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`), equips ONLY gear slots enabled by
    ///   `profile` (leaving disabled slots `None`), removes non-weapon backup gear from the backpack, and
    ///   synchronizes `slots_unlocked`, `starting_money`, `starting_eridium`, `grenade_count`, and `grenade_cap`.
    pub fn apply_rolled_gear_for_profile(
        &mut self,
        rolled: RolledStarterGear,
        profile: &CampaignStartProfile,
    ) {
        let unlocked = profile.unlocked_weapon_slots.clamp(1, MAX_LOADOUT_SLOTS);
        let grenades = i32::try_from(profile.starting_grenades).unwrap_or(0).max(0);
        let grenade_cap = if profile.equip_starter_grenade_mod || profile.starting_grenades > 0 {
            DEFAULT_GRENADE_CAP.max(grenades)
        } else {
            0
        };

        self.slots_unlocked = unlocked;
        self.starting_money = profile.starting_money;
        self.starting_eridium = profile.starting_eridium;
        self.grenade_count = grenades;
        self.grenade_cap = grenade_cap;
        if self.equipped_cursor < MAX_LOADOUT_SLOTS && self.equipped_cursor >= unlocked {
            self.equipped_cursor = unlocked - 1;
        }
        if self.last_equipped_index < MAX_LOADOUT_SLOTS && self.last_equipped_index >= unlocked {
            self.last_equipped_index = unlocked - 1;
        }

        if profile.is_sanctuary_sandbox {
            self.apply_rolled_gear(rolled);
            return;
        }

        self.clear_pending_transfers();
        self.compare_active = false;
        self.inspect_open = false;
        self.inspect_yaw_deg = 0.0;
        self.inspect_pitch_deg = 0.0;
        self.inspect_zoom = INSPECT_ZOOM_DEFAULT;
        self.equipped_gear = [None, None, None, None];
        self.backpack.retain(BackpackItem::is_weapon);

        let id_occupied = |state: &InventoryState, id: u64| -> bool {
            id <= MAX_LOADOUT_SLOTS as u64
                || state.equipped_gear.iter().flatten().any(|g| g.id == id)
                || state.backpack.iter().any(|b| b.id() == id)
        };
        let assign_id = |item: &mut GearItem, state: &mut InventoryState| {
            if id_occupied(state, item.id) {
                loop {
                    let fresh = state.alloc_id();
                    if !id_occupied(state, fresh) {
                        item.id = fresh;
                        break;
                    }
                }
            } else if item.id >= state.next_item_id {
                state.next_item_id = item.id.saturating_add(1);
            }
        };

        for mut item in rolled.equipped {
            if !profile.equips_gear_slot(item.slot) {
                continue;
            }
            assign_id(&mut item, self);
            let idx = item.slot.index();
            self.equipped_gear[idx] = Some(item);
        }

        self.clamp_backpack_cursor();
        self.bump_revision();
    }

    /// Allocates a strictly monotonic deterministic item ID.
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_item_id;
        self.next_item_id = self.next_item_id.saturating_add(1);
        id
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1).max(1);
        self.cached_view = None;
    }

    fn clear_pending_transfers(&mut self) {
        self.pending_equip_source_id = None;
        self.pending_equip_target_slot = None;
        self.pending_equip_gear_slot = None;
    }

    /// Clears pending transfer state and `compare_active`, bumping `revision` (invalidating `cached_view`)
    /// whenever any of those visible fields actually changed.
    fn clear_pending_and_compare(&mut self) -> bool {
        let changed = self.is_transfer_active() || self.compare_active;
        self.clear_pending_transfers();
        self.compare_active = false;
        if changed {
            self.bump_revision();
        }
        changed
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn used(&self) -> usize {
        self.backpack.len()
    }

    pub fn is_full(&self) -> bool {
        self.backpack.len() >= self.capacity
    }

    /// Returns the number of unlocked weapon slots (`1..=4`).
    pub fn unlocked_weapon_slots(&self) -> usize {
        self.slots_unlocked.clamp(1, MAX_LOADOUT_SLOTS)
    }

    /// Sets the number of unlocked weapon slots (`1..=4`, default `4`), bumping revision if changed.
    pub fn set_slots_unlocked(&mut self, slots: usize) {
        let clamped = slots.clamp(1, MAX_LOADOUT_SLOTS);
        if self.slots_unlocked != clamped {
            self.slots_unlocked = clamped;
            if self.equipped_cursor < MAX_LOADOUT_SLOTS && self.equipped_cursor >= clamped {
                self.equipped_cursor = clamped - 1;
            }
            if self.last_equipped_index < MAX_LOADOUT_SLOTS && self.last_equipped_index >= clamped {
                self.last_equipped_index = clamped - 1;
            }
            self.bump_revision();
        }
    }

    /// True if equipment cell `index` (`0..8`) is a locked weapon slot (`slots_unlocked..4`).
    pub fn slot_locked(&self, index: usize) -> bool {
        index >= self.unlocked_weapon_slots() && index < MAX_LOADOUT_SLOTS
    }

    fn last_unlocked_weapon_slot(&self) -> usize {
        self.unlocked_weapon_slots().saturating_sub(1)
    }

    /// True while any two-step equip/swap transfer is active (either Backpack-origin or Equipped-origin).
    pub fn is_transfer_active(&self) -> bool {
        self.pending_equip_source_id.is_some()
            || self.pending_equip_target_slot.is_some()
            || self.pending_equip_gear_slot.is_some()
    }

    /// True during an Equipped-origin transfer/compare (`tools/hud_overlay/inventory.js:110` `transferFromEquipped`).
    pub fn is_transfer_from_equipped(&self) -> bool {
        self.pending_equip_target_slot.is_some() || self.pending_equip_gear_slot.is_some()
    }

    /// True when the trailing `(EMPTY)` backpack slot is selectable (`inventory.js:407-420`: outside a transfer and
    /// when the backpack still has free capacity).
    fn has_selectable_empty_slot(&self) -> bool {
        !self.is_transfer_active() && self.backpack.len() < self.capacity
    }

    fn selectable_backpack_len(&self, visible_len: usize) -> usize {
        if self.has_selectable_empty_slot() {
            visible_len + 1
        } else {
            visible_len
        }
    }

    /// Returns the Equipped panel cell index (`0..8`) corresponding to `item`'s equipped analogue
    /// (`tools/hud_overlay/inventory.js:221-228, 1404` `equippedAnalogueIndexFor`).
    pub fn equipped_analogue_index_for(
        &self,
        item: Option<&BackpackItem>,
        active_weapon_slot: Option<usize>,
    ) -> usize {
        if let Some(BackpackItem::Gear(gear)) = item {
            return MAX_LOADOUT_SLOTS + gear.slot.index();
        }
        let active = active_weapon_slot.unwrap_or(self.last_active_weapon_slot);
        if active < MAX_LOADOUT_SLOTS && !self.slot_locked(active) {
            return active;
        }
        if self.last_equipped_index < EQUIPPED_SLOT_COUNT && !self.slot_locked(self.last_equipped_index) {
            return self.last_equipped_index;
        }
        0
    }

    /// Expands backpack capacity by `delta`, clamped to [`MAX_BACKPACK_CAPACITY`] (`39`).
    /// Returns the actual number of slots gained (`0` if already at max).
    pub fn upgrade_capacity(&mut self, delta: usize) -> usize {
        let before = self.capacity;
        self.capacity = self.capacity.saturating_add(delta).min(MAX_BACKPACK_CAPACITY);
        let gained = self.capacity.saturating_sub(before);
        if gained > 0 {
            self.bump_revision();
        }
        gained
    }

    /// Sets an ephemeral toast banner `(message, is_error)` for [`DEFAULT_TOAST_SECONDS`].
    pub fn set_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast = Some((message.into(), DEFAULT_TOAST_SECONDS, is_error));
        self.bump_revision();
    }

    /// Advances toast lifetime by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        if let Some((_, rem, _)) = self.toast.as_mut() {
            *rem -= dt;
            if *rem <= 0.0 {
                self.toast = None;
                self.bump_revision();
            }
        }
    }

    /// Opens the inventory overlay, preserving the player's sort preference (matching BL2 `BackpackSortPreferenceIndex`).
    pub fn open(&mut self, active_weapon_slot: Option<usize>) -> Option<WorldAudioCue> {
        if self.open {
            return None;
        }
        let slot = active_weapon_slot
            .unwrap_or(0)
            .min(self.last_unlocked_weapon_slot());
        self.open = true;
        self.focus = InventoryPanelFocus::Equipped;
        self.equipped_cursor = slot;
        self.last_active_weapon_slot = slot;
        self.last_equipped_index = slot;
        self.clear_pending_transfers();
        self.compare_active = false;
        self.inspect_open = false;
        self.inspect_yaw_deg = 0.0;
        self.inspect_pitch_deg = 0.0;
        self.inspect_zoom = INSPECT_ZOOM_DEFAULT;
        self.clamp_backpack_cursor();
        self.bump_revision();
        Some(WorldAudioCue::InventoryOpen)
    }

    /// Closes the inventory overlay and cancels any pending swap transfer or Inspect view.
    pub fn close(&mut self) -> Option<WorldAudioCue> {
        if !self.open {
            return None;
        }
        self.open = false;
        self.clear_pending_transfers();
        self.compare_active = false;
        self.inspect_open = false;
        self.toast = None;
        self.bump_revision();
        Some(WorldAudioCue::InventoryClose)
    }

    /// Toggles the inventory open/closed, returning the matching audio cue.
    pub fn toggle(&mut self, active_weapon_slot: Option<usize>) -> Option<WorldAudioCue> {
        if self.open {
            self.close()
        } else {
            self.open(active_weapon_slot)
        }
    }

    /// Closes Inspect mode if open, else cancels an active two-step swap or standalone Compare mode if active,
    /// otherwise closes the menu.
    pub fn cancel_or_close(&mut self) -> Option<WorldAudioCue> {
        if !self.open {
            return None;
        }
        if self.inspect_open {
            self.inspect_open = false;
            self.bump_revision();
            return None;
        }
        if self.pending_equip_source_id.take().is_some() {
            self.focus = InventoryPanelFocus::Backpack;
            self.compare_active = false;
            self.set_toast("SWAP CANCELLED", false);
            return None;
        }
        if let Some(slot) = self.pending_equip_target_slot.take() {
            self.focus = InventoryPanelFocus::Equipped;
            self.equipped_cursor = slot.min(self.last_unlocked_weapon_slot());
            self.last_equipped_index = self.equipped_cursor;
            self.compare_active = false;
            self.set_toast("SWAP CANCELLED", false);
            return None;
        }
        if let Some(slot_kind) = self.pending_equip_gear_slot.take() {
            self.focus = InventoryPanelFocus::Equipped;
            self.equipped_cursor = MAX_LOADOUT_SLOTS + slot_kind.index();
            self.last_equipped_index = self.equipped_cursor;
            self.compare_active = false;
            self.set_toast("SWAP CANCELLED", false);
            return None;
        }
        if self.compare_active {
            self.compare_active = false;
            self.bump_revision();
            return None;
        }
        self.close()
    }

    /// Computes one step in BL2's 2×2 equipped equipment layout without wrap (`tools/hud_overlay/inventory.js:1350-1371`):
    /// - `0..4`: weapon slots (respecting `slots_unlocked`)
    /// - `4`: Shield (top-left), `5`: Grenade Mod (bottom-left), `6`: Class Mod (top-right), `7`: Relic (bottom-right).
    fn equipped_vertical_step(&self, current: usize, up: bool) -> usize {
        let last_weapon = self.last_unlocked_weapon_slot();
        if self.pending_equip_source_id.is_some() {
            let cur = current.min(last_weapon);
            return if up {
                cur.saturating_sub(1)
            } else {
                (cur + 1).min(last_weapon)
            };
        }
        match (current, up) {
            (0..=3, true) => current.saturating_sub(1),
            (0..=3, false) => {
                if current < last_weapon {
                    current + 1
                } else {
                    4 // Last unlocked weapon -> Shield (top-left of 2x2 gear grid)
                }
            }
            (4, true) => last_weapon,  // Shield -> last unlocked weapon
            (4, false) => 5,           // Shield -> Grenade Mod
            (5, true) => 4,            // Grenade Mod -> Shield
            (5, false) => 5,           // Bottom-left clamps without wrap
            (6, true) => last_weapon,  // Class Mod -> last unlocked weapon
            (6, false) => 7,           // Class Mod -> Relic
            (7, true) => 6,            // Relic -> Class Mod
            (7, false) => 7,           // Bottom-right clamps without wrap
            _ => last_weapon,
        }
    }

    /// Moves the selection cursor vertically by `delta` (`-1` up, `+1` down) within the active panel without wrapping,
    /// using BL2's exact 2×2 gear grid (`4`/`5` left column, `6`/`7` right column) and selectable trailing `(EMPTY)`
    /// backpack slot (`tools/hud_overlay/inventory.js:1343-1371, 407-420`).
    pub fn move_selection(&mut self, delta: i32, _loadout_len: usize) {
        if !self.open || self.inspect_open || delta == 0 {
            return;
        }
        let steps = delta.unsigned_abs() as usize;
        let up = delta < 0;
        let mut changed = false;
        match self.focus {
            InventoryPanelFocus::Equipped => {
                for _ in 0..steps {
                    let next = self.equipped_vertical_step(self.equipped_cursor, up);
                    if next != self.equipped_cursor {
                        self.equipped_cursor = next;
                        self.last_equipped_index = next;
                        changed = true;
                    } else {
                        break;
                    }
                }
            }
            InventoryPanelFocus::Backpack => {
                let visible_len = self.visible_backpack_indices().len();
                let total_selectable = self.selectable_backpack_len(visible_len);
                if total_selectable == 0 {
                    if self.backpack_cursor != 0 || self.backpack_scroll != 0 {
                        self.backpack_cursor = 0;
                        self.backpack_scroll = 0;
                        changed = true;
                    }
                } else {
                    let cur = self.backpack_cursor.min(total_selectable - 1);
                    let next = if up {
                        cur.saturating_sub(steps)
                    } else {
                        cur.saturating_add(steps).min(total_selectable - 1)
                    };
                    let prev_scroll = self.backpack_scroll;
                    if next != self.backpack_cursor {
                        self.backpack_cursor = next;
                        changed = true;
                    }
                    self.sync_backpack_scroll(total_selectable);
                    if self.backpack_scroll != prev_scroll {
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.bump_revision();
        }
    }

    /// Moves left in BL2's 2×2 spatial navigation (`tools/hud_overlay/inventory.js:1350-1409`):
    /// - In Equipped: `6 (ClassMod) -> 4 (Shield)`, `7 (Relic) -> 5 (GrenadeMod)`; left column (`0..=5`) is a no-op.
    /// - In Backpack: returns to Equipped focusing the selected item's equipped analogue (`equipped_analogue_index_for`).
    /// - Ignored during Inspect mode or an active transfer.
    pub fn move_left(&mut self, active_weapon_slot: Option<usize>) -> bool {
        if !self.open || self.inspect_open || self.is_transfer_active() {
            return false;
        }
        match self.focus {
            InventoryPanelFocus::Equipped => {
                let next = match self.equipped_cursor {
                    6 => 4,
                    7 => 5,
                    _ => return false,
                };
                self.equipped_cursor = next;
                self.last_equipped_index = next;
                self.bump_revision();
                true
            }
            InventoryPanelFocus::Backpack => {
                let selected_item = self
                    .selected_backpack_raw_index()
                    .and_then(|idx| self.backpack.get(idx));
                let target = self.equipped_analogue_index_for(selected_item, active_weapon_slot);
                self.focus = InventoryPanelFocus::Equipped;
                self.equipped_cursor = target;
                self.last_equipped_index = target;
                self.compare_active = false;
                self.bump_revision();
                true
            }
        }
    }

    /// Moves right in BL2's 2×2 spatial navigation (`tools/hud_overlay/inventory.js:1350-1409`):
    /// - In Equipped: `4 (Shield) -> 6 (ClassMod)`, `5 (GrenadeMod) -> 7 (Relic)`; `0..=3`, `6`, `7` enter Backpack.
    /// - In Backpack: no-op.
    /// - Ignored during Inspect mode or an active transfer.
    pub fn move_right(&mut self) -> bool {
        if !self.open || self.inspect_open || self.is_transfer_active() {
            return false;
        }
        match self.focus {
            InventoryPanelFocus::Equipped => match self.equipped_cursor {
                4 => {
                    self.equipped_cursor = 6;
                    self.last_equipped_index = 6;
                    self.bump_revision();
                    true
                }
                5 => {
                    self.equipped_cursor = 7;
                    self.last_equipped_index = 7;
                    self.bump_revision();
                    true
                }
                0..=3 | 6 | 7 => {
                    self.focus = InventoryPanelFocus::Backpack;
                    self.clamp_backpack_cursor();
                    self.bump_revision();
                    true
                }
                _ => false,
            },
            InventoryPanelFocus::Backpack => false,
        }
    }

    /// Dispatches a cardinal navigation input (`Up`, `Down`, `Left`, `Right`) using BL2's 2×2 spatial rules.
    pub fn navigate(&mut self, dir: InventoryNavDir, active_weapon_slot: Option<usize>) -> bool {
        let rev_before = self.revision;
        match dir {
            InventoryNavDir::Up => self.move_selection(-1, MAX_LOADOUT_SLOTS),
            InventoryNavDir::Down => self.move_selection(1, MAX_LOADOUT_SLOTS),
            InventoryNavDir::Left => {
                return self.move_left(active_weapon_slot);
            }
            InventoryNavDir::Right => {
                return self.move_right();
            }
        }
        self.revision != rev_before
    }

    /// Switches keyboard focus between `Equipped` and `Backpack`, cancelling any pending swap transfer cleanly.
    /// When returning from `Backpack` to `Equipped`, focuses the selected backpack item's equipped analogue
    /// (`equipped_analogue_index_for`, `tools/hud_overlay/inventory.js:1404`).
    pub fn switch_panel(&mut self) {
        if !self.open || self.inspect_open {
            return;
        }
        let selected_bp_item = if self.focus == InventoryPanelFocus::Backpack {
            self.selected_backpack_raw_index()
                .and_then(|idx| self.backpack.get(idx))
                .cloned()
        } else {
            None
        };
        self.clear_pending_transfers();
        self.compare_active = false;
        self.focus = match self.focus {
            InventoryPanelFocus::Equipped => {
                self.clamp_backpack_cursor();
                InventoryPanelFocus::Backpack
            }
            InventoryPanelFocus::Backpack => {
                let target =
                    self.equipped_analogue_index_for(selected_bp_item.as_ref(), Some(self.last_active_weapon_slot));
                self.equipped_cursor = target;
                self.last_equipped_index = target;
                InventoryPanelFocus::Equipped
            }
        };
        self.bump_revision();
    }

    /// Cycles the backpack sort mode (`+1` `PageDown`/`Q`, `-1` `PageUp`), resetting backpack cursor & scroll to 0.
    pub fn cycle_sort(&mut self, delta: i32) {
        if !self.open || self.inspect_open || self.is_transfer_active() || delta == 0 {
            return;
        }
        self.sort_mode = self.sort_mode.step(delta);
        self.backpack_cursor = 0;
        self.backpack_scroll = 0;
        self.set_toast(format!("SORT: {}", self.sort_mode.label()), false);
    }

    /// Toggles side-by-side comparison mode (`C`).
    pub fn toggle_compare(&mut self) {
        if !self.open || self.inspect_open {
            return;
        }
        self.compare_active = !self.compare_active;
        self.bump_revision();
    }

    /// Toggles `Favorite` (`mark_favorite == true`) or `Junk` (`mark_favorite == false`) on the selected item.
    pub fn cycle_mark(&mut self, mark_favorite: bool, loadout_len: usize) -> bool {
        if !self.open || self.inspect_open {
            return false;
        }
        let changed = match self.focus {
            InventoryPanelFocus::Equipped => {
                if self.equipped_cursor < MAX_LOADOUT_SLOTS {
                    if self.equipped_cursor < loadout_len {
                        let next = self.equipped_weapon_marks[self.equipped_cursor].toggled(mark_favorite);
                        self.equipped_weapon_marks[self.equipped_cursor] = next;
                        true
                    } else {
                        false
                    }
                } else if let Some(slot_kind) = GearSlotKind::from_index(self.equipped_cursor - MAX_LOADOUT_SLOTS)
                    && let Some(gear) = self.equipped_gear[slot_kind.index()].as_mut()
                {
                    gear.mark = gear.mark.toggled(mark_favorite);
                    true
                } else {
                    false
                }
            }
            InventoryPanelFocus::Backpack => {
                let Some(bp_idx) = self.selected_backpack_raw_index() else {
                    return false;
                };
                if let Some(item) = self.backpack.get_mut(bp_idx) {
                    let next = item.mark().toggled(mark_favorite);
                    item.set_mark(next);
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            self.bump_revision();
        }
        changed
    }

    /// Toggles `Favorite` (`favorite == true`) or `Junk` (`favorite == false`) directly by `item_id`
    /// (`1..=4` for equipped weapons, monotonic ID for equipped gear or backpack items).
    pub fn toggle_mark_by_id(&mut self, item_id: u64, favorite: bool, loadout: Option<&PlayLoadout>) -> bool {
        if !self.open || self.inspect_open {
            return false;
        }
        if (1..=MAX_LOADOUT_SLOTS as u64).contains(&item_id) {
            let slot_idx = (item_id - 1) as usize;
            let lo_len = loadout.map_or(0, PlayLoadout::len);
            if slot_idx < lo_len {
                self.equipped_weapon_marks[slot_idx] = self.equipped_weapon_marks[slot_idx].toggled(favorite);
                self.bump_revision();
                return true;
            }
            return false;
        }
        for gear in self.equipped_gear.iter_mut().flatten() {
            if gear.id == item_id {
                gear.mark = gear.mark.toggled(favorite);
                self.bump_revision();
                return true;
            }
        }
        for item in &mut self.backpack {
            if item.id() == item_id {
                let next = item.mark().toggled(favorite);
                item.set_mark(next);
                self.bump_revision();
                return true;
            }
        }
        false
    }

    /// Confirms the primary action (`Enter` / `E`) on the currently selected slot or backpack item:
    /// - Pending backpack->equipped swap (`pending_equip_source_id` set, `Equipped` focus on unlocked `0..4`): swaps
    ///   the staged backpack weapon into `loadout.slots[slot]` and moves the displaced weapon into the backpack.
    /// - Pending equipped->backpack weapon swap (`pending_equip_target_slot` set, `Backpack` focus on a weapon):
    ///   swaps the selected backpack weapon into that equipped weapon slot.
    /// - Pending equipped->backpack gear swap (`pending_equip_gear_slot` set, `Backpack` focus on compatible gear):
    ///   swaps the selected backpack gear into that equipped gear slot (`tools/hud_overlay/inventory.js:563-582`).
    /// - `Backpack` focus on a weapon: equips immediately if `loadout` has `< slots_unlocked` slots; otherwise enters
    ///   target-slot pick on `Equipped 0..slots_unlocked` with toast `"SELECT WEAPON SLOT 1-4 TO SWAP"`.
    /// - `Backpack` focus on a gear item: equips/swaps into its matching gear slot (`Shield`/`GrenadeMod`/`ClassMod`/
    ///   `Relic`), moving any previously equipped gear into the backpack.
    /// - `Equipped` focus on a weapon slot `0..4`: selects that slot as Maya's active weapon if not already active; if
    ///   already active and the backpack holds at least one weapon, jumps focus to `Backpack` in target-slot swap mode.
    /// - `Equipped` focus on a gear slot `4..8`: enters Equipped-origin transfer/compare targeting compatible backpack
    ///   gear (`inventory.js:563-582`) if any compatible gear exists in the backpack, else announces
    ///   `"NO COMPATIBLE BACKPACK ITEMS"` (use [`Self::unequip_selected`] for explicit unequip).
    pub fn confirm_action(&mut self, loadout: &mut Option<PlayLoadout>) -> InventoryActionOutcome {
        if !self.open || self.inspect_open {
            return InventoryActionOutcome::default();
        }
        let unlocked = self.unlocked_weapon_slots();

        // Case 1: Completing a two-step Backpack -> Equipped weapon swap.
        if let Some(source_id) = self.pending_equip_source_id
            && self.focus == InventoryPanelFocus::Equipped
            && self.equipped_cursor < unlocked
        {
            let target_slot = self.equipped_cursor;
            self.clear_pending_and_compare();
            return self.execute_weapon_swap(source_id, target_slot, loadout);
        }

        // Case 2: Completing a two-step Equipped -> Backpack weapon swap.
        if let Some(target_slot) = self.pending_equip_target_slot
            && self.focus == InventoryPanelFocus::Backpack
        {
            let Some(bp_idx) = self.selected_backpack_raw_index() else {
                self.pending_equip_target_slot = None;
                self.compare_active = false;
                self.bump_revision();
                return InventoryActionOutcome::default();
            };
            let source_id = match self.backpack.get(bp_idx) {
                Some(BackpackItem::Weapon { id, .. }) => *id,
                _ => {
                    let msg = "SELECT A WEAPON TO SWAP".to_string();
                    self.set_toast(&msg, true);
                    return InventoryActionOutcome {
                        audio_cue: Some(WorldAudioCue::VendorDenied),
                        toast: Some(msg),
                        is_error: true,
                        ..InventoryActionOutcome::default()
                    };
                }
            };
            self.pending_equip_target_slot = None;
            self.compare_active = false;
            let outcome = self.execute_weapon_swap(source_id, target_slot, loadout);
            self.focus = InventoryPanelFocus::Equipped;
            self.equipped_cursor = target_slot.min(unlocked - 1);
            self.last_equipped_index = self.equipped_cursor;
            self.bump_revision();
            return outcome;
        }

        // Case 3: Completing a two-step Equipped -> Backpack gear swap (`inventory.js:563-582`).
        if let Some(target_kind) = self.pending_equip_gear_slot
            && self.focus == InventoryPanelFocus::Backpack
        {
            let Some(bp_idx) = self.selected_backpack_raw_index() else {
                self.pending_equip_gear_slot = None;
                self.compare_active = false;
                self.bump_revision();
                return InventoryActionOutcome::default();
            };
            if self.backpack.get(bp_idx).and_then(BackpackItem::gear_slot) != Some(target_kind) {
                let msg = format!("SELECT A {} TO SWAP", target_kind.label().to_ascii_uppercase());
                self.set_toast(&msg, true);
                return InventoryActionOutcome {
                    audio_cue: Some(WorldAudioCue::VendorDenied),
                    toast: Some(msg),
                    is_error: true,
                    ..InventoryActionOutcome::default()
                };
            }
            if !matches!(self.backpack.get(bp_idx), Some(BackpackItem::Gear(_))) {
                return InventoryActionOutcome::default();
            }
            let BackpackItem::Gear(new_gear) = self.backpack.remove(bp_idx) else {
                return InventoryActionOutcome::default();
            };
            let title = new_gear.title.clone();
            let displaced = self.equipped_gear[target_kind.index()].replace(new_gear);
            if let Some(old_gear) = displaced {
                self.backpack
                    .insert(bp_idx.min(self.backpack.len()), BackpackItem::Gear(old_gear));
            }
            self.pending_equip_gear_slot = None;
            self.compare_active = false;
            self.focus = InventoryPanelFocus::Equipped;
            self.equipped_cursor = MAX_LOADOUT_SLOTS + target_kind.index();
            self.last_equipped_index = self.equipped_cursor;
            self.clamp_backpack_cursor();
            let msg = format!("EQUIPPED {title}");
            self.set_toast(&msg, false);
            return InventoryActionOutcome {
                loadout_changed: false,
                active_slot_changed: false,
                gear_changed: true,
                audio_cue: Some(WorldAudioCue::InventoryEquip),
                toast: Some(msg),
                is_error: false,
            };
        }

        match self.focus {
            InventoryPanelFocus::Backpack => {
                let Some(bp_idx) = self.selected_backpack_raw_index() else {
                    return InventoryActionOutcome::default();
                };
                match &self.backpack[bp_idx] {
                    BackpackItem::Weapon { id, .. } => {
                        let source_id = *id;
                        let current_len = loadout.as_ref().map_or(0, PlayLoadout::len);
                        if current_len < unlocked {
                            // Equip directly into the next open unlocked weapon slot!
                            let BackpackItem::Weapon { slot, mark, .. } = self.backpack.remove(bp_idx) else {
                                return InventoryActionOutcome::default();
                            };
                            let title = slot.formatted_title();
                            let lo = loadout.get_or_insert_with(PlayLoadout::empty);
                            let new_idx = lo.slots.len();
                            lo.slots.push(*slot);
                            if new_idx < MAX_LOADOUT_SLOTS {
                                self.equipped_weapon_marks[new_idx] = mark;
                            }
                            lo.select_slot(new_idx);
                            self.last_active_weapon_slot = new_idx;
                            self.clamp_backpack_cursor();
                            let msg = format!("EQUIPPED {title}");
                            self.set_toast(&msg, false);
                            InventoryActionOutcome {
                                loadout_changed: true,
                                active_slot_changed: true,
                                gear_changed: false,
                                audio_cue: Some(WorldAudioCue::InventoryEquip),
                                toast: Some(msg),
                                is_error: false,
                            }
                        } else {
                            // All unlocked weapon slots occupied -> stage two-step target slot pick on Equipped!
                            let active = loadout
                                .as_ref()
                                .map_or(0, PlayLoadout::active_index)
                                .min(unlocked - 1);
                            self.pending_equip_source_id = Some(source_id);
                            self.focus = InventoryPanelFocus::Equipped;
                            self.equipped_cursor = active;
                            self.last_equipped_index = active;
                            self.compare_active = true;
                            let msg = "SELECT WEAPON SLOT 1-4 TO SWAP".to_string();
                            self.set_toast(&msg, false);
                            InventoryActionOutcome {
                                toast: Some(msg),
                                ..InventoryActionOutcome::default()
                            }
                        }
                    }
                    BackpackItem::Gear(_) => {
                        let BackpackItem::Gear(new_gear) = self.backpack.remove(bp_idx) else {
                            return InventoryActionOutcome::default();
                        };
                        let slot_idx = new_gear.slot.index();
                        let title = new_gear.title.clone();
                        let displaced = self.equipped_gear[slot_idx].replace(new_gear);
                        if let Some(old_gear) = displaced {
                            self.backpack
                                .insert(bp_idx.min(self.backpack.len()), BackpackItem::Gear(old_gear));
                        }
                        self.clamp_backpack_cursor();
                        let msg = format!("EQUIPPED {title}");
                        self.set_toast(&msg, false);
                        InventoryActionOutcome {
                            loadout_changed: false,
                            active_slot_changed: false,
                            gear_changed: true,
                            audio_cue: Some(WorldAudioCue::InventoryEquip),
                            toast: Some(msg),
                            is_error: false,
                        }
                    }
                }
            }
            InventoryPanelFocus::Equipped => {
                if self.equipped_cursor < MAX_LOADOUT_SLOTS {
                    let slot_idx = self.equipped_cursor;
                    if self.slot_locked(slot_idx) {
                        return InventoryActionOutcome::default();
                    }
                    let Some(lo) = loadout.as_mut() else {
                        return InventoryActionOutcome::default();
                    };
                    if slot_idx >= lo.slots.len() {
                        // Empty weapon slot: jump to backpack if there is a weapon to equip into it.
                        if self.backpack.iter().any(BackpackItem::is_weapon) {
                            self.focus = InventoryPanelFocus::Backpack;
                            self.clamp_backpack_cursor();
                            self.bump_revision();
                        }
                        return InventoryActionOutcome::default();
                    }
                    if lo.active_index() != slot_idx {
                        let switched = lo.select_slot(slot_idx);
                        self.last_active_weapon_slot = slot_idx;
                        let title = lo.slots[slot_idx].formatted_title();
                        let msg = format!("ACTIVE WEAPON [{}]: {title}", slot_idx + 1);
                        self.set_toast(&msg, false);
                        return InventoryActionOutcome {
                            loadout_changed: false,
                            active_slot_changed: switched,
                            gear_changed: false,
                            audio_cue: Some(WorldAudioCue::InventoryEquip),
                            toast: Some(msg),
                            is_error: false,
                        };
                    }
                    // Already active weapon: if backpack holds weapons, jump to Backpack to pick a swap partner.
                    if self.backpack.iter().any(BackpackItem::is_weapon) {
                        self.pending_equip_target_slot = Some(slot_idx);
                        self.focus = InventoryPanelFocus::Backpack;
                        self.backpack_cursor = 0;
                        self.backpack_scroll = 0;
                        self.compare_active = true;
                        let msg = format!("SELECT BACKPACK WEAPON FOR SLOT {}", slot_idx + 1);
                        self.set_toast(&msg, false);
                        return InventoryActionOutcome {
                            toast: Some(msg),
                            ..InventoryActionOutcome::default()
                        };
                    }
                    // Otherwise if >1 weapon equipped and backpack has space, unequip it into the backpack.
                    if lo.slots.len() > 1 && !self.is_full() {
                        return self.unequip_weapon_slot(slot_idx, loadout);
                    }
                    InventoryActionOutcome::default()
                } else if let Some(slot_kind) = GearSlotKind::from_index(self.equipped_cursor - MAX_LOADOUT_SLOTS) {
                    let has_compatible = self
                        .backpack
                        .iter()
                        .any(|item| item.gear_slot() == Some(slot_kind));
                    if has_compatible {
                        self.pending_equip_gear_slot = Some(slot_kind);
                        self.focus = InventoryPanelFocus::Backpack;
                        self.backpack_cursor = 0;
                        self.backpack_scroll = 0;
                        self.compare_active = self.equipped_gear[slot_kind.index()].is_some();
                        let msg = format!("SELECT BACKPACK {} TO SWAP", slot_kind.label().to_ascii_uppercase());
                        self.set_toast(&msg, false);
                        InventoryActionOutcome {
                            toast: Some(msg),
                            ..InventoryActionOutcome::default()
                        }
                    } else {
                        let msg = "NO COMPATIBLE BACKPACK ITEMS".to_string();
                        self.set_toast(&msg, false);
                        InventoryActionOutcome {
                            toast: Some(msg),
                            ..InventoryActionOutcome::default()
                        }
                    }
                } else {
                    InventoryActionOutcome::default()
                }
            }
        }
    }

    /// Dedicated BL2 unequip action (`[U]` / `[Delete]` / `[Backspace]`; `tools/hud_overlay/inventory.js:514-525`).
    /// Unequips the currently selected equipped weapon (if `loadout.len() > 1`) or equipped gear item into the
    /// backpack when space permits. No-op when focused on the Backpack or an empty slot.
    pub fn unequip_selected(&mut self, loadout: &mut Option<PlayLoadout>) -> InventoryActionOutcome {
        if !self.open || self.inspect_open || self.focus != InventoryPanelFocus::Equipped {
            return InventoryActionOutcome::default();
        }
        self.clear_pending_and_compare();
        if self.equipped_cursor < MAX_LOADOUT_SLOTS {
            self.unequip_weapon_slot(self.equipped_cursor, loadout)
        } else if let Some(slot_kind) = GearSlotKind::from_index(self.equipped_cursor - MAX_LOADOUT_SLOTS) {
            self.unequip_gear_slot(slot_kind)
        } else {
            InventoryActionOutcome::default()
        }
    }

    fn unequip_weapon_slot(
        &mut self,
        slot_idx: usize,
        loadout: &mut Option<PlayLoadout>,
    ) -> InventoryActionOutcome {
        let Some(lo) = loadout.as_mut() else {
            return InventoryActionOutcome::default();
        };
        if slot_idx >= lo.slots.len() {
            return InventoryActionOutcome::default();
        }
        if lo.slots.len() <= 1 {
            let msg = "CANNOT UNEQUIP LAST WEAPON".to_string();
            self.set_toast(&msg, true);
            return InventoryActionOutcome {
                audio_cue: Some(WorldAudioCue::VendorDenied),
                toast: Some(msg),
                is_error: true,
                ..InventoryActionOutcome::default()
            };
        }
        if self.is_full() {
            let msg = "BACKPACK FULL".to_string();
            self.set_toast(&msg, true);
            return InventoryActionOutcome {
                audio_cue: Some(WorldAudioCue::VendorDenied),
                toast: Some(msg),
                is_error: true,
                ..InventoryActionOutcome::default()
            };
        }
        let removed = lo.slots.remove(slot_idx);
        let mark = self.remove_equipped_weapon_mark(slot_idx);
        if slot_idx < lo.active {
            lo.active = lo.active.saturating_sub(1);
        } else if lo.active >= lo.slots.len() {
            lo.active = lo.slots.len().saturating_sub(1);
        }
        self.last_active_weapon_slot = lo.active;
        let title = removed.formatted_title();
        let id = self.alloc_id();
        self.backpack.push(BackpackItem::Weapon {
            id,
            slot: Box::new(removed),
            mark,
        });
        let msg = format!("UNEQUIPPED {title}");
        self.set_toast(&msg, false);
        InventoryActionOutcome {
            loadout_changed: true,
            active_slot_changed: true,
            gear_changed: false,
            audio_cue: Some(WorldAudioCue::InventoryEquip),
            toast: Some(msg),
            is_error: false,
        }
    }

    fn unequip_gear_slot(&mut self, slot_kind: GearSlotKind) -> InventoryActionOutcome {
        if self.equipped_gear[slot_kind.index()].is_none() {
            return InventoryActionOutcome::default();
        }
        if self.is_full() {
            let msg = "BACKPACK FULL".to_string();
            self.set_toast(&msg, true);
            return InventoryActionOutcome {
                audio_cue: Some(WorldAudioCue::VendorDenied),
                toast: Some(msg),
                is_error: true,
                ..InventoryActionOutcome::default()
            };
        }
        let Some(removed) = self.equipped_gear[slot_kind.index()].take() else {
            return InventoryActionOutcome::default();
        };
        let title = removed.title.clone();
        self.backpack.push(BackpackItem::Gear(removed));
        let msg = format!("UNEQUIPPED {title}");
        self.set_toast(&msg, false);
        InventoryActionOutcome {
            loadout_changed: false,
            active_slot_changed: false,
            gear_changed: true,
            audio_cue: Some(WorldAudioCue::InventoryEquip),
            toast: Some(msg),
            is_error: false,
        }
    }

    fn execute_weapon_swap(
        &mut self,
        source_id: u64,
        target_slot: usize,
        loadout: &mut Option<PlayLoadout>,
    ) -> InventoryActionOutcome {
        if self.slot_locked(target_slot) || target_slot >= MAX_LOADOUT_SLOTS {
            let msg = "WEAPON SLOT LOCKED".to_string();
            self.set_toast(&msg, true);
            return InventoryActionOutcome {
                audio_cue: Some(WorldAudioCue::VendorDenied),
                toast: Some(msg),
                is_error: true,
                ..InventoryActionOutcome::default()
            };
        }
        let Some(bp_idx) = self.backpack.iter().position(|item| item.id() == source_id) else {
            return InventoryActionOutcome::default();
        };
        if !self.backpack[bp_idx].is_weapon() {
            return InventoryActionOutcome::default();
        }
        let BackpackItem::Weapon { slot: incoming, mark: incoming_mark, .. } = self.backpack.remove(bp_idx) else {
            return InventoryActionOutcome::default();
        };
        let title = incoming.formatted_title();
        let lo = loadout.get_or_insert_with(PlayLoadout::empty);
        let slot_idx = target_slot.min(self.unlocked_weapon_slots() - 1);
        let active_changed;
        let reported_slot;
        if slot_idx < lo.slots.len() {
            let old_slot = std::mem::replace(&mut lo.slots[slot_idx], *incoming);
            let old_mark = std::mem::replace(&mut self.equipped_weapon_marks[slot_idx], incoming_mark);
            let new_id = self.alloc_id();
            self.backpack.insert(
                bp_idx.min(self.backpack.len()),
                BackpackItem::Weapon {
                    id: new_id,
                    slot: Box::new(old_slot),
                    mark: old_mark,
                },
            );
            active_changed = lo.select_slot(slot_idx) || lo.active_index() == slot_idx;
            self.last_active_weapon_slot = lo.active_index();
            reported_slot = slot_idx;
        } else {
            let new_idx = lo.slots.len();
            lo.slots.push(*incoming);
            if new_idx < MAX_LOADOUT_SLOTS {
                self.equipped_weapon_marks[new_idx] = incoming_mark;
            }
            lo.select_slot(new_idx);
            self.last_active_weapon_slot = new_idx;
            active_changed = true;
            reported_slot = new_idx;
        }
        self.clamp_backpack_cursor();
        let msg = format!("EQUIPPED {title} -> SLOT {}", reported_slot + 1);
        self.set_toast(&msg, false);
        InventoryActionOutcome {
            loadout_changed: true,
            active_slot_changed: active_changed,
            gear_changed: false,
            audio_cue: Some(WorldAudioCue::InventoryEquip),
            toast: Some(msg),
            is_error: false,
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Inspect Mode State (`[F]`, `tools/hud_overlay/inventory.js:1097-1177`)
    // -----------------------------------------------------------------------------------------------------------

    /// Opens full-screen 3D Inspect mode for the currently selected item (`false` if inventory is closed, inspect is
    /// already open, or cursor sits on an empty/locked slot).
    pub fn open_inspect(&mut self, loadout: Option<&PlayLoadout>) -> bool {
        if !self.open || self.inspect_open {
            return false;
        }
        let empty_selection = match self.focus {
            InventoryPanelFocus::Backpack => self.selected_backpack_raw_index().is_none(),
            InventoryPanelFocus::Equipped => {
                if self.equipped_cursor < MAX_LOADOUT_SLOTS {
                    self.slot_locked(self.equipped_cursor)
                        || loadout.is_none_or(|lo| self.equipped_cursor >= lo.slots.len())
                } else if let Some(kind) =
                    GearSlotKind::from_index(self.equipped_cursor - MAX_LOADOUT_SLOTS)
                {
                    self.equipped_gear[kind.index()].is_none()
                } else {
                    true
                }
            }
        };
        if empty_selection {
            return false;
        }
        self.inspect_open = true;
        self.inspect_yaw_deg = 0.0;
        self.inspect_pitch_deg = 0.0;
        self.inspect_zoom = INSPECT_ZOOM_DEFAULT;
        self.bump_revision();
        true
    }

    /// Closes Inspect mode if open (`true` if closed, `false` if already closed).
    pub fn close_inspect(&mut self) -> bool {
        if !self.inspect_open {
            return false;
        }
        self.inspect_open = false;
        self.bump_revision();
        true
    }

    /// Toggles Inspect mode on/off, returning whether Inspect mode is now open.
    pub fn toggle_inspect(&mut self, loadout: Option<&PlayLoadout>) -> bool {
        if self.inspect_open {
            self.close_inspect();
            false
        } else {
            self.open_inspect(loadout)
        }
    }

    /// Rotates the Inspect turntable by `(delta_yaw_deg, delta_pitch_deg)`, wrapping yaw to `0.0..360.0` and clamping
    /// pitch to `-70.0..=70.0`.
    pub fn orbit_inspect(&mut self, delta_yaw_deg: f32, delta_pitch_deg: f32) -> bool {
        if !self.open || !self.inspect_open {
            return false;
        }
        let dyaw = if delta_yaw_deg.is_finite() { delta_yaw_deg } else { 0.0 };
        let dpitch = if delta_pitch_deg.is_finite() { delta_pitch_deg } else { 0.0 };
        let next_yaw = (self.inspect_yaw_deg + dyaw).rem_euclid(360.0);
        let next_pitch = (self.inspect_pitch_deg + dpitch).clamp(INSPECT_PITCH_MIN_DEG, INSPECT_PITCH_MAX_DEG);
        if (next_yaw - self.inspect_yaw_deg).abs() < 1e-6 && (next_pitch - self.inspect_pitch_deg).abs() < 1e-6 {
            return false;
        }
        self.inspect_yaw_deg = next_yaw;
        self.inspect_pitch_deg = next_pitch;
        self.bump_revision();
        true
    }

    /// Adjusts Inspect camera zoom by `delta_zoom`, clamping to `0.6..=2.0`.
    pub fn zoom_inspect(&mut self, delta_zoom: f32) -> bool {
        if !self.open || !self.inspect_open || !delta_zoom.is_finite() {
            return false;
        }
        let next_zoom = (self.inspect_zoom + delta_zoom).clamp(INSPECT_ZOOM_MIN, INSPECT_ZOOM_MAX);
        if (next_zoom - self.inspect_zoom).abs() < 1e-6 {
            return false;
        }
        self.inspect_zoom = next_zoom;
        self.bump_revision();
        true
    }

    // -----------------------------------------------------------------------------------------------------------
    // Mouse Hover, Click, Scroll & Drag-and-Drop State Methods
    // -----------------------------------------------------------------------------------------------------------

    /// Moves hover selection onto Equipped cell `slot` (`0..8`) without triggering confirm. Returns `true` if changed.
    pub fn hover_equipped(&mut self, slot: usize) -> bool {
        if !self.open || self.inspect_open || slot >= EQUIPPED_SLOT_COUNT || self.slot_locked(slot) {
            return false;
        }
        if self.is_transfer_from_equipped() {
            return false;
        }
        if self.pending_equip_source_id.is_some() && slot >= self.unlocked_weapon_slots() {
            return false;
        }
        if self.focus == InventoryPanelFocus::Equipped && self.equipped_cursor == slot {
            return false;
        }
        self.focus = InventoryPanelFocus::Equipped;
        self.equipped_cursor = slot;
        self.last_equipped_index = slot;
        self.bump_revision();
        true
    }

    /// Moves hover selection onto Backpack row `row_idx` (including trailing `(EMPTY)` slot when selectable) without
    /// triggering confirm. Returns `true` if changed.
    pub fn hover_backpack_row(&mut self, row_idx: usize) -> bool {
        if !self.open || self.inspect_open || self.pending_equip_source_id.is_some() {
            return false;
        }
        let visible_len = self.visible_backpack_indices().len();
        let total_selectable = self.selectable_backpack_len(visible_len);
        if row_idx >= total_selectable {
            return false;
        }
        if self.focus == InventoryPanelFocus::Backpack && self.backpack_cursor == row_idx {
            return false;
        }
        self.focus = InventoryPanelFocus::Backpack;
        self.backpack_cursor = row_idx;
        self.sync_backpack_scroll(total_selectable);
        self.bump_revision();
        true
    }

    /// Handles a mouse click (or double-click) on Equipped cell `slot` (`0..8`).
    pub fn click_equipped(
        &mut self,
        slot: usize,
        double_click: bool,
        loadout: &mut Option<PlayLoadout>,
    ) -> InventoryActionOutcome {
        if !self.open || self.inspect_open || slot >= EQUIPPED_SLOT_COUNT || self.slot_locked(slot) {
            return InventoryActionOutcome::default();
        }
        if self.pending_equip_source_id.is_some() {
            if slot >= self.unlocked_weapon_slots() {
                return InventoryActionOutcome::default();
            }
            self.focus = InventoryPanelFocus::Equipped;
            self.equipped_cursor = slot;
            self.last_equipped_index = slot;
            return self.confirm_action(loadout);
        }
        if self.is_transfer_from_equipped() {
            self.clear_pending_transfers();
            self.compare_active = false;
            self.focus = InventoryPanelFocus::Equipped;
            self.equipped_cursor = slot;
            self.last_equipped_index = slot;
            self.bump_revision();
            if double_click {
                return self.confirm_action(loadout);
            }
            return InventoryActionOutcome::default();
        }
        let changed = self.focus != InventoryPanelFocus::Equipped || self.equipped_cursor != slot;
        self.focus = InventoryPanelFocus::Equipped;
        self.equipped_cursor = slot;
        self.last_equipped_index = slot;
        if changed {
            self.bump_revision();
        }
        if double_click {
            self.confirm_action(loadout)
        } else {
            InventoryActionOutcome::default()
        }
    }

    /// Handles a mouse click (or double-click) on Backpack row `row_idx`.
    pub fn click_backpack_row(
        &mut self,
        row_idx: usize,
        double_click: bool,
        loadout: &mut Option<PlayLoadout>,
    ) -> InventoryActionOutcome {
        if !self.open || self.inspect_open {
            return InventoryActionOutcome::default();
        }
        if self.pending_equip_source_id.is_some() {
            self.pending_equip_source_id = None;
            self.compare_active = false;
            let visible_len = self.visible_backpack_indices().len();
            let total_selectable = self.selectable_backpack_len(visible_len);
            if row_idx >= total_selectable {
                self.bump_revision();
                return InventoryActionOutcome::default();
            }
            self.focus = InventoryPanelFocus::Backpack;
            self.backpack_cursor = row_idx;
            self.sync_backpack_scroll(total_selectable);
            self.bump_revision();
            if double_click {
                return self.confirm_action(loadout);
            }
            return InventoryActionOutcome::default();
        }
        let visible_len = self.visible_backpack_indices().len();
        let total_selectable = self.selectable_backpack_len(visible_len);
        if row_idx >= total_selectable {
            return InventoryActionOutcome::default();
        }
        if self.is_transfer_from_equipped() {
            self.focus = InventoryPanelFocus::Backpack;
            self.backpack_cursor = row_idx;
            self.sync_backpack_scroll(total_selectable);
            return self.confirm_action(loadout);
        }
        let changed = self.focus != InventoryPanelFocus::Backpack || self.backpack_cursor != row_idx;
        self.focus = InventoryPanelFocus::Backpack;
        self.backpack_cursor = row_idx;
        self.sync_backpack_scroll(total_selectable);
        if changed {
            self.bump_revision();
        }
        if double_click {
            self.confirm_action(loadout)
        } else {
            InventoryActionOutcome::default()
        }
    }

    /// Scrolls the Backpack viewport by `delta_rows` without moving selection (`tools/hud_overlay/inventory.js:964`).
    pub fn scroll_backpack(&mut self, delta_rows: i32) -> bool {
        if !self.open || self.inspect_open || delta_rows == 0 {
            return false;
        }
        let visible_len = self.visible_backpack_indices().len();
        let total_selectable = self.selectable_backpack_len(visible_len);
        let max_scroll = total_selectable.saturating_sub(BACKPACK_VISIBLE_ROWS);
        let next = (self.backpack_scroll as i64 + i64::from(delta_rows)).clamp(0, max_scroll as i64) as usize;
        if next == self.backpack_scroll {
            return false;
        }
        self.backpack_scroll = next;
        self.bump_revision();
        true
    }

    /// Executes a validated drag-and-drop transfer between Equipped slots and Backpack (`inventory.js:440-461`).
    pub fn drag_drop_transfer(
        &mut self,
        source: InventoryDragTarget,
        dest: InventoryDragTarget,
        loadout: &mut Option<PlayLoadout>,
    ) -> InventoryActionOutcome {
        if !self.open || self.inspect_open || source == dest {
            return InventoryActionOutcome::default();
        }
        self.clear_pending_and_compare();
        let unlocked = self.unlocked_weapon_slots();

        match (source, dest) {
            (InventoryDragTarget::EquippedWeapon(src), InventoryDragTarget::EquippedWeapon(dst)) => {
                if src >= unlocked || dst >= unlocked {
                    let msg = "WEAPON SLOT LOCKED".to_string();
                    self.set_toast(&msg, true);
                    return InventoryActionOutcome {
                        audio_cue: Some(WorldAudioCue::VendorDenied),
                        toast: Some(msg),
                        is_error: true,
                        ..InventoryActionOutcome::default()
                    };
                }
                let Some(lo) = loadout.as_mut() else {
                    return InventoryActionOutcome::default();
                };
                if src >= lo.slots.len() || dst >= lo.slots.len() {
                    return InventoryActionOutcome::default();
                }
                lo.slots.swap(src, dst);
                self.equipped_weapon_marks.swap(src, dst);
                let active_changed = if lo.active == src {
                    lo.active = dst;
                    true
                } else if lo.active == dst {
                    lo.active = src;
                    true
                } else {
                    false
                };
                self.last_active_weapon_slot = lo.active;
                self.equipped_cursor = dst;
                self.last_equipped_index = dst;
                let msg = format!("SWAPPED WEAPON SLOTS {} <-> {}", src + 1, dst + 1);
                self.set_toast(&msg, false);
                InventoryActionOutcome {
                    loadout_changed: true,
                    active_slot_changed: active_changed,
                    gear_changed: false,
                    audio_cue: Some(WorldAudioCue::InventoryEquip),
                    toast: Some(msg),
                    is_error: false,
                }
            }
            (InventoryDragTarget::BackpackItem(item_id), InventoryDragTarget::EquippedWeapon(dst)) => {
                if dst >= unlocked {
                    let msg = "WEAPON SLOT LOCKED".to_string();
                    self.set_toast(&msg, true);
                    return InventoryActionOutcome {
                        audio_cue: Some(WorldAudioCue::VendorDenied),
                        toast: Some(msg),
                        is_error: true,
                        ..InventoryActionOutcome::default()
                    };
                }
                self.execute_weapon_swap(item_id, dst, loadout)
            }
            (InventoryDragTarget::EquippedWeapon(src), InventoryDragTarget::BackpackItem(bp_id)) => {
                let bp_is_weapon = self
                    .backpack
                    .iter()
                    .find(|i| i.id() == bp_id)
                    .is_some_and(BackpackItem::is_weapon);
                if bp_is_weapon {
                    self.execute_weapon_swap(bp_id, src, loadout)
                } else {
                    self.unequip_weapon_slot(src, loadout)
                }
            }
            (InventoryDragTarget::EquippedWeapon(src), InventoryDragTarget::BackpackZone) => {
                self.unequip_weapon_slot(src, loadout)
            }
            (InventoryDragTarget::BackpackItem(item_id), InventoryDragTarget::EquippedGear(dst_kind)) => {
                let Some(bp_idx) = self.backpack.iter().position(|item| item.id() == item_id) else {
                    return InventoryActionOutcome::default();
                };
                if self.backpack[bp_idx].gear_slot() != Some(dst_kind) {
                    return InventoryActionOutcome::default();
                }
                let BackpackItem::Gear(new_gear) = self.backpack.remove(bp_idx) else {
                    return InventoryActionOutcome::default();
                };
                let title = new_gear.title.clone();
                let displaced = self.equipped_gear[dst_kind.index()].replace(new_gear);
                if let Some(old_gear) = displaced {
                    self.backpack
                        .insert(bp_idx.min(self.backpack.len()), BackpackItem::Gear(old_gear));
                }
                self.clamp_backpack_cursor();
                let msg = format!("EQUIPPED {title}");
                self.set_toast(&msg, false);
                InventoryActionOutcome {
                    loadout_changed: false,
                    active_slot_changed: false,
                    gear_changed: true,
                    audio_cue: Some(WorldAudioCue::InventoryEquip),
                    toast: Some(msg),
                    is_error: false,
                }
            }
            (InventoryDragTarget::EquippedGear(src_kind), InventoryDragTarget::BackpackItem(bp_id)) => {
                let compat_idx = self
                    .backpack
                    .iter()
                    .position(|i| i.id() == bp_id && i.gear_slot() == Some(src_kind));
                if let Some(bp_idx) = compat_idx {
                    let BackpackItem::Gear(new_gear) = self.backpack.remove(bp_idx) else {
                        return InventoryActionOutcome::default();
                    };
                    let title = new_gear.title.clone();
                    let displaced = self.equipped_gear[src_kind.index()].replace(new_gear);
                    if let Some(old_gear) = displaced {
                        self.backpack
                            .insert(bp_idx.min(self.backpack.len()), BackpackItem::Gear(old_gear));
                    }
                    self.clamp_backpack_cursor();
                    let msg = format!("EQUIPPED {title}");
                    self.set_toast(&msg, false);
                    InventoryActionOutcome {
                        loadout_changed: false,
                        active_slot_changed: false,
                        gear_changed: true,
                        audio_cue: Some(WorldAudioCue::InventoryEquip),
                        toast: Some(msg),
                        is_error: false,
                    }
                } else {
                    self.unequip_gear_slot(src_kind)
                }
            }
            (InventoryDragTarget::EquippedGear(src_kind), InventoryDragTarget::BackpackZone) => {
                self.unequip_gear_slot(src_kind)
            }
            _ => InventoryActionOutcome::default(),
        }
    }

    /// Drops the currently selected Backpack item (or equipped weapon if `loadout.len() > 1`, or equipped gear)
    /// and returns it so `PlayWorld` can spawn it in 3D space in front of Maya.
    pub fn drop_selected(&mut self, loadout: &mut Option<PlayLoadout>) -> Option<(DroppedInventoryItem, bool)> {
        if !self.open || self.inspect_open {
            return None;
        }
        self.clear_pending_and_compare();
        match self.focus {
            InventoryPanelFocus::Backpack => {
                let Some(bp_idx) = self.selected_backpack_raw_index() else {
                    return None;
                };
                if self.backpack[bp_idx].mark() == ItemMark::Favorite {
                    self.set_toast("UNMARK FAVORITE BEFORE DROPPING", true);
                    return None;
                }
                let removed = self.backpack.remove(bp_idx);
                self.clamp_backpack_cursor();
                let dropped = match removed {
                    BackpackItem::Weapon { slot, .. } => DroppedInventoryItem::Weapon(slot),
                    BackpackItem::Gear(gear) => DroppedInventoryItem::Gear(gear),
                };
                self.set_toast(format!("DROPPED {}", dropped.title()), false);
                Some((dropped, false))
            }
            InventoryPanelFocus::Equipped => {
                if self.equipped_cursor < MAX_LOADOUT_SLOTS {
                    let Some(lo) = loadout.as_mut() else {
                        return None;
                    };
                    if self.equipped_cursor >= lo.slots.len() {
                        return None;
                    }
                    if lo.slots.len() <= 1 {
                        self.set_toast("CANNOT DROP LAST WEAPON", true);
                        return None;
                    }
                    let idx = self.equipped_cursor;
                    if idx < MAX_LOADOUT_SLOTS && self.equipped_weapon_marks[idx] == ItemMark::Favorite {
                        self.set_toast("UNMARK FAVORITE BEFORE DROPPING", true);
                        return None;
                    }
                    let removed = lo.slots.remove(idx);
                    self.remove_equipped_weapon_mark(idx);
                    if idx < lo.active {
                        lo.active = lo.active.saturating_sub(1);
                    } else if lo.active >= lo.slots.len() {
                        lo.active = lo.slots.len().saturating_sub(1);
                    }
                    self.last_active_weapon_slot = lo.active;
                    let dropped = DroppedInventoryItem::Weapon(Box::new(removed));
                    self.set_toast(format!("DROPPED {}", dropped.title()), false);
                    Some((dropped, true))
                } else if let Some(slot_kind) = GearSlotKind::from_index(self.equipped_cursor - MAX_LOADOUT_SLOTS) {
                    if self.equipped_gear[slot_kind.index()]
                        .as_ref()
                        .is_some_and(|g| g.mark == ItemMark::Favorite)
                    {
                        self.set_toast("UNMARK FAVORITE BEFORE DROPPING", true);
                        return None;
                    }
                    let Some(removed) = self.equipped_gear[slot_kind.index()].take() else {
                        return None;
                    };
                    let dropped = DroppedInventoryItem::Gear(removed);
                    self.set_toast(format!("DROPPED {}", dropped.title()), false);
                    Some((dropped, false))
                } else {
                    None
                }
            }
        }
    }

    /// Adds a looted or purchased weapon into Maya's inventory:
    /// - If `loadout` has `< slots_unlocked` equipped weapon slots, appends and selects it (`Ok(InventoryAddResult::Equipped)`).
    /// - Else if `backpack.len() < capacity`, stores it in the backpack (`Ok(InventoryAddResult::Backpack)`).
    /// - Else returns `Err(slot)` with toast `"BACKPACK FULL"`.
    pub fn add_weapon(
        &mut self,
        slot: LoadoutSlot,
        loadout: &mut Option<PlayLoadout>,
    ) -> Result<InventoryAddResult, LoadoutSlot> {
        let current_len = loadout.as_ref().map_or(0, PlayLoadout::len);
        let unlocked = self.unlocked_weapon_slots();
        if current_len < unlocked {
            let lo = loadout.get_or_insert_with(PlayLoadout::empty);
            let slot_index = lo.slots.len();
            lo.slots.push(slot);
            if slot_index < MAX_LOADOUT_SLOTS {
                self.equipped_weapon_marks[slot_index] = ItemMark::None;
            }
            lo.select_slot(slot_index);
            self.last_active_weapon_slot = slot_index;
            self.bump_revision();
            Ok(InventoryAddResult::Equipped { slot_index })
        } else if self.backpack.len() < self.capacity {
            let id = self.alloc_id();
            self.backpack.push(BackpackItem::Weapon {
                id,
                slot: Box::new(slot),
                mark: ItemMark::None,
            });
            self.bump_revision();
            Ok(InventoryAddResult::Backpack { id })
        } else {
            self.set_toast("BACKPACK FULL", true);
            Err(slot)
        }
    }

    /// Stores a weapon directly in Maya's backpack without touching equipped weapon slots.
    pub fn add_weapon_to_backpack(&mut self, slot: LoadoutSlot) -> Result<u64, LoadoutSlot> {
        if self.backpack.len() >= self.capacity {
            self.set_toast("BACKPACK FULL", true);
            return Err(slot);
        }
        let id = self.alloc_id();
        self.backpack.push(BackpackItem::Weapon {
            id,
            slot: Box::new(slot),
            mark: ItemMark::None,
        });
        self.bump_revision();
        Ok(id)
    }

    /// Stores a [`GearItem`] in the backpack if space permits (assigning a fresh monotonic ID if `item.id == 0`).
    pub fn add_gear_to_backpack(&mut self, mut item: GearItem) -> Result<u64, GearItem> {
        if self.backpack.len() >= self.capacity {
            self.set_toast("BACKPACK FULL", true);
            return Err(item);
        }
        if item.id == 0 {
            item.id = self.alloc_id();
        }
        let id = item.id;
        self.backpack.push(BackpackItem::Gear(item));
        self.bump_revision();
        Ok(id)
    }

    /// Removes a backpack item by raw index (used by Vendor SELL integration), keeping cursor/scroll valid.
    pub fn remove_backpack_at(&mut self, index: usize) -> Option<BackpackItem> {
        if index >= self.backpack.len() {
            return None;
        }
        let removed = self.backpack.remove(index);
        if self.pending_equip_source_id == Some(removed.id()) {
            self.pending_equip_source_id = None;
        }
        if self.pending_equip_target_slot.is_some()
            && !self.backpack.iter().any(BackpackItem::is_weapon)
        {
            self.pending_equip_target_slot = None;
        }
        if let Some(kind) = self.pending_equip_gear_slot
            && !self.backpack.iter().any(|i| i.gear_slot() == Some(kind))
        {
            self.pending_equip_gear_slot = None;
        }
        self.clamp_backpack_cursor();
        self.bump_revision();
        Some(removed)
    }

    /// Shifts equipped weapon marks left when slot `idx` is removed from `PlayLoadout`.
    pub fn remove_equipped_weapon_mark(&mut self, idx: usize) -> ItemMark {
        if idx >= MAX_LOADOUT_SLOTS {
            return ItemMark::None;
        }
        let removed = self.equipped_weapon_marks[idx];
        for i in idx..(MAX_LOADOUT_SLOTS - 1) {
            self.equipped_weapon_marks[i] = self.equipped_weapon_marks[i + 1];
        }
        self.equipped_weapon_marks[MAX_LOADOUT_SLOTS - 1] = ItemMark::None;
        self.bump_revision();
        removed
    }

    /// Returns indices into `self.backpack` filtered and sorted deterministically according to the active
    /// [`InventorySortMode`] (or compatible-items filter during an Equipped -> Backpack transfer).
    pub fn visible_backpack_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .backpack
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                if self.pending_equip_target_slot.is_some() {
                    return item.is_weapon().then_some(idx);
                }
                if let Some(gear_kind) = self.pending_equip_gear_slot {
                    return (item.gear_slot() == Some(gear_kind)).then_some(idx);
                }
                match self.sort_mode {
                    InventorySortMode::Types => item.is_weapon().then_some(idx),
                    InventorySortMode::Items => (!item.is_weapon()).then_some(idx),
                    InventorySortMode::All | InventorySortMode::Brands | InventorySortMode::Value => Some(idx),
                }
            })
            .collect();

        let effective_mode = if self.is_transfer_from_equipped() {
            InventorySortMode::All
        } else {
            self.sort_mode
        };

        // Stable sort preserving pickup order (`idx`) on equal comparator ties (`NATIVE_INVENTORY_SORT.md` §7).
        indices.sort_by(|&a_idx, &b_idx| {
            let a = &self.backpack[a_idx];
            let b = &self.backpack[b_idx];
            compare_backpack_items(a, b, effective_mode).then_with(|| a_idx.cmp(&b_idx))
        });
        indices
    }

    fn selected_backpack_raw_index(&self) -> Option<usize> {
        let visible = self.visible_backpack_indices();
        visible.get(self.backpack_cursor).copied()
    }

    fn clamp_backpack_cursor(&mut self) {
        let visible_len = self.visible_backpack_indices().len();
        if visible_len == 0 {
            self.backpack_cursor = 0;
            self.backpack_scroll = 0;
        } else {
            self.backpack_cursor = self.backpack_cursor.min(visible_len - 1);
            let total_selectable = self.selectable_backpack_len(visible_len);
            self.sync_backpack_scroll(total_selectable);
        }
    }

    fn sync_backpack_scroll(&mut self, selectable_len: usize) {
        if selectable_len <= BACKPACK_VISIBLE_ROWS {
            self.backpack_scroll = 0;
            return;
        }
        if self.backpack_cursor < self.backpack_scroll {
            self.backpack_scroll = self.backpack_cursor;
        } else if self.backpack_cursor >= self.backpack_scroll + BACKPACK_VISIBLE_ROWS {
            self.backpack_scroll = self.backpack_cursor + 1 - BACKPACK_VISIBLE_ROWS;
        }
        let max_scroll = selectable_len.saturating_sub(BACKPACK_VISIBLE_ROWS);
        self.backpack_scroll = self.backpack_scroll.min(max_scroll);
    }

    /// Returns a zero-clone cached `Arc<InventoryOverlayView>` (`O(1)` on idle frames when `revision`, currencies,
    /// `player_level`, `active_slot`, `ammo`, and `loadout_revision` are unchanged).
    #[allow(clippy::too_many_arguments)]
    pub fn build_overlay_view_arc(
        &mut self,
        loadout: Option<&PlayLoadout>,
        money: u32,
        eridium: u32,
        player_level: u32,
        ammo_reserves: &[i32; 6],
        ammo_caps: &[i32; 6],
        loadout_revision: u64,
    ) -> Option<Arc<InventoryOverlayView>> {
        if !self.open {
            self.cached_view = None;
            return None;
        }
        let active_slot = loadout.map(PlayLoadout::active_index).unwrap_or(0);
        let loadout_len = loadout.map_or(0, PlayLoadout::len);
        let key = CachedViewKey {
            revision: self.revision,
            money,
            eridium,
            player_level,
            active_slot,
            ammo_hash: hash_ammo_and_loadout_len(ammo_reserves, ammo_caps, loadout_len),
            loadout_revision,
        };
        if let Some((cached_key, cached_arc)) = &self.cached_view
            && *cached_key == key
        {
            return Some(Arc::clone(cached_arc));
        }
        let view = self.build_overlay_view(loadout, money, eridium, player_level, ammo_reserves, ammo_caps)?;
        let arc = Arc::new(view);
        self.cached_view = Some((key, Arc::clone(&arc)));
        Some(arc)
    }

    /// Alias for [`Self::build_overlay_view_arc`] for callers looking up the cached `Arc` view builder.
    #[allow(clippy::too_many_arguments)]
    pub fn build_view_arc(
        &mut self,
        loadout: Option<&PlayLoadout>,
        money: u32,
        eridium: u32,
        player_level: u32,
        ammo_reserves: &[i32; 6],
        ammo_caps: &[i32; 6],
        loadout_revision: u64,
    ) -> Option<Arc<InventoryOverlayView>> {
        self.build_overlay_view_arc(
            loadout,
            money,
            eridium,
            player_level,
            ammo_reserves,
            ammo_caps,
            loadout_revision,
        )
    }

    /// Builds a complete plain-data [`InventoryOverlayView`] (`None` when closed so zero overhead during normal play).
    #[allow(clippy::too_many_arguments)]
    pub fn build_overlay_view(
        &self,
        loadout: Option<&PlayLoadout>,
        money: u32,
        eridium: u32,
        player_level: u32,
        ammo_reserves: &[i32; 6],
        ammo_caps: &[i32; 6],
    ) -> Option<InventoryOverlayView> {
        if !self.open {
            return None;
        }

        let active_slot_idx = loadout.map(PlayLoadout::active_index).unwrap_or(0);
        let unlocked = self.unlocked_weapon_slots();
        let mut equipped_weapons: [Option<InventoryItemCardView>; 4] = [None, None, None, None];
        let mut weapon_slots: BTreeMap<u64, LoadoutSlot> = BTreeMap::new();
        if let Some(lo) = loadout {
            for (i, slot) in lo.slots.iter().take(MAX_LOADOUT_SLOTS).enumerate() {
                let id = (i + 1) as u64;
                weapon_slots.insert(id, slot.clone());
                equipped_weapons[i] = Some(weapon_card_view(
                    id,
                    slot,
                    self.equipped_weapon_marks[i],
                    true,
                    i == active_slot_idx,
                    None,
                ));
            }
        }
        for item in &self.backpack {
            if let BackpackItem::Weapon { id, slot, .. } = item {
                weapon_slots.insert(*id, (**slot).clone());
            }
        }

        let mut equipped_gear: [Option<InventoryItemCardView>; 4] = [None, None, None, None];
        let mut gear_visuals: BTreeMap<u64, GearVisualSpec> = BTreeMap::new();
        for (i, gear_opt) in self.equipped_gear.iter().enumerate() {
            if let Some(gear) = gear_opt {
                gear_visuals.insert(gear.id, gear.visual.clone());
                equipped_gear[i] = Some(gear_card_view(gear, true, None));
            }
        }
        for item in &self.backpack {
            if let BackpackItem::Gear(gear) = item {
                gear_visuals.insert(gear.id, gear.visual.clone());
            }
        }

        let effective_mode = if self.is_transfer_from_equipped() {
            InventorySortMode::All
        } else {
            self.sort_mode
        };
        let visible_indices = self.visible_backpack_indices();
        let backpack_rows: Vec<InventoryItemCardView> = visible_indices
            .iter()
            .map(|&raw_idx| {
                let item = &self.backpack[raw_idx];
                let header = backpack_header_for(item, effective_mode);
                match item {
                    BackpackItem::Weapon { id, slot, mark } => {
                        weapon_card_view(*id, slot, *mark, false, false, header)
                    }
                    BackpackItem::Gear(gear) => gear_card_view(gear, false, header),
                }
            })
            .collect();

        let total_selectable = self.selectable_backpack_len(backpack_rows.len());
        let backpack_cursor = if total_selectable == 0 {
            0
        } else {
            self.backpack_cursor.min(total_selectable - 1)
        };
        let backpack_scroll = if total_selectable <= BACKPACK_VISIBLE_ROWS {
            0
        } else {
            self.backpack_scroll
                .min(total_selectable.saturating_sub(BACKPACK_VISIBLE_ROWS))
        };
        let selected_empty_backpack_slot = self.focus == InventoryPanelFocus::Backpack
            && self.has_selectable_empty_slot()
            && backpack_cursor >= backpack_rows.len();

        let equipped_analogue_for_card = |card: &InventoryItemCardView| -> Option<&InventoryItemCardView> {
            if let Some(gear_slot) = card.gear_slot {
                equipped_gear[gear_slot.index()].as_ref()
            } else {
                equipped_weapons
                    .get(active_slot_idx)
                    .and_then(Option::as_ref)
                    .or_else(|| equipped_weapons.iter().find_map(Option::as_ref))
            }
        };

        // Determine selected card and optional compare partner (with per-stat CompareArrow deltas).
        let (mut selected_card, compare_card, pending_swap_label) = if let Some(source_id) =
            self.pending_equip_source_id
        {
            let source_card = self.backpack.iter().find(|i| i.id() == source_id).map(|item| match item {
                BackpackItem::Weapon { id, slot, mark } => weapon_card_view(*id, slot, *mark, false, false, None),
                BackpackItem::Gear(gear) => gear_card_view(gear, false, None),
            });
            let target_idx = self.equipped_cursor.min(unlocked - 1);
            let target_card = equipped_weapons[target_idx].clone();
            let label = source_card
                .as_ref()
                .map(|c| format!("SWAP {} -> WEAPON SLOT {}", c.title, target_idx + 1));
            (source_card, target_card, label)
        } else if let Some(target_idx) = self.pending_equip_target_slot {
            let candidate = backpack_rows.get(backpack_cursor).cloned();
            let equipped = equipped_weapons.get(target_idx).and_then(Option::clone);
            let label = Some(format!("SELECT WEAPON FOR SLOT {}", target_idx + 1));
            (candidate, equipped, label)
        } else if let Some(gear_kind) = self.pending_equip_gear_slot {
            let candidate = backpack_rows.get(backpack_cursor).cloned();
            let equipped = equipped_gear[gear_kind.index()].clone();
            let label = Some(format!("SELECT {} TO SWAP", gear_kind.label().to_ascii_uppercase()));
            (candidate, equipped, label)
        } else {
            match self.focus {
                InventoryPanelFocus::Equipped => {
                    let sel = if self.equipped_cursor < MAX_LOADOUT_SLOTS {
                        equipped_weapons[self.equipped_cursor].clone()
                    } else {
                        equipped_gear
                            .get(self.equipped_cursor - MAX_LOADOUT_SLOTS)
                            .and_then(Option::clone)
                    };
                    let cmp = if self.compare_active {
                        sel.as_ref().and_then(|s| {
                            let matches_kind = |row: &InventoryItemCardView| match s.gear_slot {
                                Some(gs) => row.gear_slot == Some(gs),
                                None => row.gear_slot.is_none(),
                            };
                            backpack_rows
                                .get(backpack_cursor)
                                .filter(|row| matches_kind(row))
                                .or_else(|| backpack_rows.iter().find(|row| matches_kind(row)))
                                .or_else(|| backpack_rows.get(backpack_cursor))
                                .cloned()
                        })
                    } else {
                        None
                    };
                    (sel, cmp, None)
                }
                InventoryPanelFocus::Backpack => {
                    if selected_empty_backpack_slot {
                        (None, None, None)
                    } else {
                        let sel = backpack_rows.get(backpack_cursor).cloned();
                        let cmp = if self.compare_active {
                            sel.as_ref().and_then(equipped_analogue_for_card).cloned()
                        } else {
                            None
                        };
                        (sel, cmp, None)
                    }
                }
            }
        };

        // Single-card Backpack compare arrows (`tools/hud_overlay/inventory.js:874`): whenever focused on a backpack
        // item, ALWAYS compute stat CompareArrow against its equipped analogue even when compare_active == false!
        if let Some(sel) = selected_card.as_mut() {
            if let Some(cmp) = compare_card.as_ref() {
                apply_stat_comparisons(sel, cmp);
            } else if self.focus == InventoryPanelFocus::Backpack
                && !sel.equipped
                && let Some(analogue) = equipped_analogue_for_card(sel)
            {
                apply_stat_comparisons(sel, analogue);
            }
        }

        // Highlight the ammo pool matching the selected weapon (or active weapon).
        let highlighted_family = selected_card
            .as_ref()
            .and_then(|c| c.weapon_family)
            .or_else(|| loadout.and_then(PlayLoadout::active_slot).map(|s| s.weapon_type));

        let ammo_pools = build_ammo_pool_views(
            ammo_reserves,
            ammo_caps,
            highlighted_family,
            self.grenade_count,
            self.grenade_cap,
        );

        Some(InventoryOverlayView {
            focus: self.focus,
            equipped_cursor: self.equipped_cursor.min(EQUIPPED_SLOT_COUNT - 1),
            backpack_cursor,
            backpack_scroll,
            sort_mode: self.sort_mode,
            compare_active: self.compare_active || self.is_transfer_active(),
            pending_swap_label,
            backpack_used: self.backpack.len(),
            backpack_capacity: self.capacity,
            money,
            eridium,
            player_level,
            ammo_pools,
            equipped_weapons,
            equipped_gear,
            backpack_rows,
            selected_card,
            compare_card,
            toast: self.toast.as_ref().map(|(msg, _, is_err)| (msg.clone(), *is_err)),
            weapon_slots,
            gear_visuals,
            revision: self.revision,
            transfer_from_equipped: self.is_transfer_from_equipped(),
            slots_unlocked: unlocked,
            inspect_open: self.inspect_open,
            inspect_yaw_deg: self.inspect_yaw_deg,
            inspect_pitch_deg: self.inspect_pitch_deg,
            inspect_zoom: self.inspect_zoom,
            selected_empty_backpack_slot,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Sanctuary Bank Vault & Claptrap's Secret Stash (UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Failure reason returned by [`BankVault`] and [`SecretStash`] deposit/withdraw operations
/// (**UNVERIFIED** host transfer error taxonomy).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageTransferError {
    /// Destination storage container (`BankVault` or `SecretStash`) is already at capacity.
    StorageFull { capacity: usize },
    /// Destination player backpack is already at capacity.
    BackpackFull { capacity: usize },
    /// Requested item index or item ID does not exist in the source container.
    ItemNotFound,
}

impl std::fmt::Display for StorageTransferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageTransferError::StorageFull { capacity } => {
                write!(f, "storage is full ({capacity}/{capacity})")
            }
            StorageTransferError::BackpackFull { capacity } => {
                write!(f, "backpack is full ({capacity}/{capacity})")
            }
            StorageTransferError::ItemNotFound => write!(f, "item not found"),
        }
    }
}

impl std::error::Error for StorageTransferError {}

fn storage_id_occupied(items: &[BackpackItem], id: u64) -> bool {
    id == 0 || id <= MAX_LOADOUT_SLOTS as u64 || items.iter().any(|item| item.id() == id)
}

fn next_unique_storage_id(items: &[BackpackItem], preferred: u64) -> u64 {
    if !storage_id_occupied(items, preferred) {
        return preferred;
    }
    let max_existing = items
        .iter()
        .map(BackpackItem::id)
        .max()
        .unwrap_or(MAX_LOADOUT_SLOTS as u64)
        .max(99);
    max_existing.saturating_add(1)
}

fn inventory_id_occupied(inventory: &InventoryState, id: u64) -> bool {
    id == 0
        || id <= MAX_LOADOUT_SLOTS as u64
        || inventory.equipped_gear.iter().flatten().any(|g| g.id == id)
        || inventory.backpack.iter().any(|b| b.id() == id)
}

fn deposit_item_from_backpack(
    storage: &mut Vec<BackpackItem>,
    capacity: usize,
    full_toast: &str,
    inventory: &mut InventoryState,
    backpack_index: usize,
) -> Result<u64, StorageTransferError> {
    if backpack_index >= inventory.backpack.len() {
        return Err(StorageTransferError::ItemNotFound);
    }
    if storage.len() >= capacity {
        inventory.set_toast(full_toast, true);
        return Err(StorageTransferError::StorageFull { capacity });
    }
    let Some(mut item) = inventory.remove_backpack_at(backpack_index) else {
        return Err(StorageTransferError::ItemNotFound);
    };
    let final_id = next_unique_storage_id(storage, item.id());
    item.set_id(final_id);
    storage.push(item);
    Ok(final_id)
}

fn withdraw_item_to_backpack(
    storage: &mut Vec<BackpackItem>,
    inventory: &mut InventoryState,
    slot_index: usize,
) -> Result<u64, StorageTransferError> {
    if slot_index >= storage.len() {
        return Err(StorageTransferError::ItemNotFound);
    }
    if inventory.is_full() {
        inventory.set_toast("BACKPACK FULL", true);
        return Err(StorageTransferError::BackpackFull {
            capacity: inventory.capacity(),
        });
    }
    let mut item = storage.remove(slot_index);
    let final_id = if inventory_id_occupied(inventory, item.id()) {
        loop {
            let fresh = inventory.alloc_id();
            if !inventory_id_occupied(inventory, fresh) {
                break fresh;
            }
        }
    } else {
        let kept = item.id();
        if kept >= inventory.next_item_id {
            inventory.next_item_id = kept.saturating_add(1);
        }
        kept
    };
    item.set_id(final_id);
    inventory.backpack.push(item);
    inventory.clamp_backpack_cursor();
    inventory.bump_revision();
    Ok(final_id)
}

fn build_storage_item_cards(items: &[BackpackItem]) -> Vec<InventoryItemCardView> {
    items
        .iter()
        .map(|item| match item {
            BackpackItem::Weapon { id, slot, mark } => {
                weapon_card_view(*id, slot, *mark, false, false, None)
            }
            BackpackItem::Gear(gear) => gear_card_view(gear, false, None),
        })
        .collect()
}

/// Sanctuary Bank Vault storage (`6` base slots scaling up to `24` slots across Bank SDU tiers
/// `0..=6`; **UNVERIFIED** host storage model).
///
/// Preserves complete [`LoadoutSlot`] / [`GearItem`] payloads and [`ItemMark`] (`Favorite`/`Junk`)
/// state across transfers with strict capacity guards and zero item duplication or loss on error.
#[derive(Debug, Clone, PartialEq)]
pub struct BankVault {
    sdu_tier: u8,
    capacity: usize,
    items: Vec<BackpackItem>,
    selected_index: usize,
    revision: u64,
}

impl Default for BankVault {
    fn default() -> Self {
        Self::new()
    }
}

impl BankVault {
    /// Computes Bank Vault slot capacity for Black Market Bank SDU `tier` (`0..=6` -> `6..=24`;
    /// **UNVERIFIED**).
    pub const fn capacity_for_sdu_tier(tier: u8) -> usize {
        let clamped = if tier > BANK_MAX_SDU_TIER {
            BANK_MAX_SDU_TIER
        } else {
            tier
        };
        let cap = BANK_BASE_CAPACITY + (clamped as usize) * BANK_SLOTS_PER_SDU;
        if cap > BANK_MAX_CAPACITY {
            BANK_MAX_CAPACITY
        } else {
            cap
        }
    }

    /// Creates an empty Sanctuary Bank Vault at SDU tier `0` (`6` slots).
    pub fn new() -> Self {
        Self::with_sdu_tier(0)
    }

    /// Creates an empty Sanctuary Bank Vault initialized at Bank SDU `tier` (`0..=6`).
    pub fn with_sdu_tier(tier: u8) -> Self {
        let clamped = tier.min(BANK_MAX_SDU_TIER);
        Self {
            sdu_tier: clamped,
            capacity: Self::capacity_for_sdu_tier(clamped),
            items: Vec::new(),
            selected_index: 0,
            revision: 1,
        }
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1).max(1);
    }

    fn clamp_selection(&mut self) {
        if self.items.is_empty() {
            self.selected_index = 0;
        } else if self.selected_index >= self.items.len() {
            self.selected_index = self.items.len() - 1;
        }
    }

    /// Current Black Market Bank SDU tier (`0..=6`).
    pub const fn sdu_tier(&self) -> u8 {
        self.sdu_tier
    }

    /// Maximum Black Market Bank SDU tier (`6`).
    pub const fn max_sdu_tier(&self) -> u8 {
        BANK_MAX_SDU_TIER
    }

    /// Current total vault slot capacity (`6..=24`).
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of items currently stored in the Bank Vault.
    pub fn used(&self) -> usize {
        self.items.len()
    }

    /// Remaining empty slots in the Bank Vault.
    pub fn free_slots(&self) -> usize {
        self.capacity.saturating_sub(self.items.len())
    }

    /// True when the Bank Vault contains no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// True when the Bank Vault has reached its current slot capacity.
    pub fn is_full(&self) -> bool {
        self.items.len() >= self.capacity
    }

    /// Read-only slice of all items currently stored in the Bank Vault.
    pub fn items(&self) -> &[BackpackItem] {
        &self.items
    }

    /// Currently highlighted slot index inside the Bank Vault (`0` when empty).
    pub const fn selected_index(&self) -> usize {
        self.selected_index
    }

    /// Currently highlighted stored item, if any.
    pub fn selected_item(&self) -> Option<&BackpackItem> {
        self.items.get(self.selected_index)
    }

    /// Strictly monotonic revision counter bumped on every vault state mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Moves the Bank Vault selection cursor by `delta` (`-1` up, `+1` down), clamping at ends.
    pub fn move_selection(&mut self, delta: isize) -> bool {
        if self.items.is_empty() || delta == 0 {
            return false;
        }
        let max_idx = self.items.len() - 1;
        let next = (self.selected_index as isize)
            .saturating_add(delta)
            .clamp(0, max_idx as isize) as usize;
        self.select_index(next)
    }

    /// Selects stored vault slot `idx`. Returns `true` only when selection changed.
    pub fn select_index(&mut self, idx: usize) -> bool {
        if idx >= self.items.len() || self.selected_index == idx {
            return false;
        }
        self.selected_index = idx;
        self.bump_revision();
        true
    }

    /// Purchases/applies one Black Market Bank SDU upgrade tier (`0..=6`), expanding capacity by
    /// `+3` slots up to [`BANK_MAX_CAPACITY`] (`24`). Returns slots gained (`0` if already maxed).
    pub fn upgrade_sdu(&mut self) -> usize {
        if self.sdu_tier >= BANK_MAX_SDU_TIER {
            return 0;
        }
        let before = self.capacity;
        self.sdu_tier = self.sdu_tier.saturating_add(1).min(BANK_MAX_SDU_TIER);
        self.capacity = Self::capacity_for_sdu_tier(self.sdu_tier).max(before);
        let gained = self.capacity.saturating_sub(before);
        if gained > 0 {
            self.bump_revision();
        }
        gained
    }

    /// Explicitly sets the Bank SDU tier (`0..=6`), updating capacity to `6 + tier * 3` without
    /// discarding any already stored items. Returns the resulting capacity.
    pub fn set_sdu_tier(&mut self, tier: u8) -> usize {
        let clamped = tier.min(BANK_MAX_SDU_TIER);
        let next_cap = Self::capacity_for_sdu_tier(clamped);
        if self.sdu_tier != clamped || self.capacity != next_cap {
            self.sdu_tier = clamped;
            self.capacity = next_cap;
            self.bump_revision();
        }
        self.capacity
    }

    /// Expands Bank Vault capacity directly by `delta` slots, clamped at [`BANK_MAX_CAPACITY`]
    /// (`24`), and synchronizes `sdu_tier`. Returns slots gained (`0` if already at max).
    pub fn upgrade_capacity(&mut self, delta: usize) -> usize {
        let before = self.capacity;
        self.capacity = self.capacity.saturating_add(delta).min(BANK_MAX_CAPACITY);
        let gained = self.capacity.saturating_sub(before);
        if gained > 0 {
            let derived_tier = self
                .capacity
                .saturating_sub(BANK_BASE_CAPACITY)
                / BANK_SLOTS_PER_SDU;
            self.sdu_tier = derived_tier.min(usize::from(BANK_MAX_SDU_TIER)) as u8;
            self.bump_revision();
        }
        gained
    }

    /// Atomically moves `inventory.backpack[backpack_index]` into the Bank Vault, preserving its
    /// full weapon/gear struct and `Favorite`/`Junk` mark. Fails cleanly with zero duplication or
    /// loss if the Bank Vault is full or `backpack_index` is invalid (`UNVERIFIED`).
    pub fn deposit_from_backpack(
        &mut self,
        inventory: &mut InventoryState,
        backpack_index: usize,
    ) -> Result<u64, StorageTransferError> {
        let id = deposit_item_from_backpack(
            &mut self.items,
            self.capacity,
            "BANK FULL",
            inventory,
            backpack_index,
        )?;
        self.clamp_selection();
        self.bump_revision();
        Ok(id)
    }

    /// Atomically moves the backpack item matching `item_id` into the Bank Vault (`UNVERIFIED`).
    pub fn deposit_from_backpack_by_id(
        &mut self,
        inventory: &mut InventoryState,
        item_id: u64,
    ) -> Result<u64, StorageTransferError> {
        let bp_idx = inventory
            .backpack
            .iter()
            .position(|item| item.id() == item_id)
            .ok_or(StorageTransferError::ItemNotFound)?;
        self.deposit_from_backpack(inventory, bp_idx)
    }

    /// Atomically moves `self.items[slot_index]` from the Bank Vault back into `inventory.backpack`,
    /// preserving its full weapon/gear struct and `Favorite`/`Junk` mark. Fails cleanly with zero
    /// duplication or loss if `inventory` is full or `slot_index` is invalid (`UNVERIFIED`).
    pub fn withdraw_to_backpack(
        &mut self,
        inventory: &mut InventoryState,
        slot_index: usize,
    ) -> Result<u64, StorageTransferError> {
        let id = withdraw_item_to_backpack(&mut self.items, inventory, slot_index)?;
        self.clamp_selection();
        self.bump_revision();
        Ok(id)
    }

    /// Atomically withdraws the stored Bank Vault item matching `item_id` into `inventory.backpack`
    /// (`UNVERIFIED`).
    pub fn withdraw_to_backpack_by_id(
        &mut self,
        inventory: &mut InventoryState,
        item_id: u64,
    ) -> Result<u64, StorageTransferError> {
        let slot_index = self
            .items
            .iter()
            .position(|item| item.id() == item_id)
            .ok_or(StorageTransferError::ItemNotFound)?;
        self.withdraw_to_backpack(inventory, slot_index)
    }

    /// Projects stored Bank Vault items into plain-data [`InventoryItemCardView`] cards for UI
    /// rendering (`UNVERIFIED`).
    pub fn build_item_cards(&self) -> Vec<InventoryItemCardView> {
        build_storage_item_cards(&self.items)
    }
}

/// Claptrap's Secret Stash (`4` fixed cross-character transfer slots; **UNVERIFIED** host storage
/// model).
///
/// Transfers full [`BackpackItem`] weapons and gear (including [`ItemMark`] `Favorite`/`Junk` flags)
/// between different Vault Hunter [`InventoryState`]s while guaranteeing unique monotonic IDs and
/// zero item duplication or loss on failed transfers.
#[derive(Debug, Clone, PartialEq)]
pub struct SecretStash {
    items: Vec<BackpackItem>,
    selected_index: usize,
    revision: u64,
}

impl Default for SecretStash {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStash {
    /// Creates an empty 4-slot Claptrap's Secret Stash.
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            selected_index: 0,
            revision: 1,
        }
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1).max(1);
    }

    fn clamp_selection(&mut self) {
        if self.items.is_empty() {
            self.selected_index = 0;
        } else if self.selected_index >= self.items.len() {
            self.selected_index = self.items.len() - 1;
        }
    }

    /// Fixed slot capacity of Claptrap's Secret Stash (`4`).
    pub const fn capacity(&self) -> usize {
        SECRET_STASH_CAPACITY
    }

    /// Number of items currently stored in the Secret Stash (`0..=4`).
    pub fn used(&self) -> usize {
        self.items.len()
    }

    /// Remaining free slots in the Secret Stash (`0..=4`).
    pub fn free_slots(&self) -> usize {
        SECRET_STASH_CAPACITY.saturating_sub(self.items.len())
    }

    /// True when the Secret Stash contains no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// True when all `4` cross-character slots are occupied.
    pub fn is_full(&self) -> bool {
        self.items.len() >= SECRET_STASH_CAPACITY
    }

    /// Read-only slice of all items stored in the Secret Stash.
    pub fn items(&self) -> &[BackpackItem] {
        &self.items
    }

    /// Currently highlighted slot index inside the Secret Stash (`0` when empty).
    pub const fn selected_index(&self) -> usize {
        self.selected_index
    }

    /// Currently highlighted stored item, if any.
    pub fn selected_item(&self) -> Option<&BackpackItem> {
        self.items.get(self.selected_index)
    }

    /// Strictly monotonic revision counter bumped on every Secret Stash mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Moves the Secret Stash selection cursor by `delta` (`-1` up, `+1` down), clamping at ends.
    pub fn move_selection(&mut self, delta: isize) -> bool {
        if self.items.is_empty() || delta == 0 {
            return false;
        }
        let max_idx = self.items.len() - 1;
        let next = (self.selected_index as isize)
            .saturating_add(delta)
            .clamp(0, max_idx as isize) as usize;
        self.select_index(next)
    }

    /// Selects Secret Stash slot `idx`. Returns `true` only when selection changed.
    pub fn select_index(&mut self, idx: usize) -> bool {
        if idx >= self.items.len() || self.selected_index == idx {
            return false;
        }
        self.selected_index = idx;
        self.bump_revision();
        true
    }

    /// Atomically moves `inventory.backpack[backpack_index]` into Claptrap's Secret Stash,
    /// preserving its weapon/gear struct and `Favorite`/`Junk` mark. Fails cleanly with zero
    /// duplication or loss if all `4` slots are full or `backpack_index` is invalid (`UNVERIFIED`).
    pub fn deposit_from_backpack(
        &mut self,
        inventory: &mut InventoryState,
        backpack_index: usize,
    ) -> Result<u64, StorageTransferError> {
        let id = deposit_item_from_backpack(
            &mut self.items,
            SECRET_STASH_CAPACITY,
            "SECRET STASH FULL",
            inventory,
            backpack_index,
        )?;
        self.clamp_selection();
        self.bump_revision();
        Ok(id)
    }

    /// Atomically moves the backpack item matching `item_id` into Claptrap's Secret Stash
    /// (`UNVERIFIED`).
    pub fn deposit_from_backpack_by_id(
        &mut self,
        inventory: &mut InventoryState,
        item_id: u64,
    ) -> Result<u64, StorageTransferError> {
        let bp_idx = inventory
            .backpack
            .iter()
            .position(|item| item.id() == item_id)
            .ok_or(StorageTransferError::ItemNotFound)?;
        self.deposit_from_backpack(inventory, bp_idx)
    }

    /// Atomically moves `self.items[slot_index]` from Claptrap's Secret Stash into `inventory.backpack`
    /// (safe across different Vault Hunter inventories, preventing ID collisions while preserving
    /// weapon/gear payloads and `Favorite`/`Junk` marks; `UNVERIFIED`).
    pub fn withdraw_to_backpack(
        &mut self,
        inventory: &mut InventoryState,
        slot_index: usize,
    ) -> Result<u64, StorageTransferError> {
        let id = withdraw_item_to_backpack(&mut self.items, inventory, slot_index)?;
        self.clamp_selection();
        self.bump_revision();
        Ok(id)
    }

    /// Atomically withdraws the Secret Stash item matching `item_id` into `inventory.backpack`
    /// (`UNVERIFIED`).
    pub fn withdraw_to_backpack_by_id(
        &mut self,
        inventory: &mut InventoryState,
        item_id: u64,
    ) -> Result<u64, StorageTransferError> {
        let slot_index = self
            .items
            .iter()
            .position(|item| item.id() == item_id)
            .ok_or(StorageTransferError::ItemNotFound)?;
        self.withdraw_to_backpack(inventory, slot_index)
    }

    /// Projects stored Secret Stash items into plain-data [`InventoryItemCardView`] cards for UI
    /// rendering (`UNVERIFIED`).
    pub fn build_item_cards(&self) -> Vec<InventoryItemCardView> {
        build_storage_item_cards(&self.items)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Starter Siren Gear Builders (Level 8 Host Stand-ins, UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Builds Maya's Level `level` starter Siren gear set (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`)
/// with BL2 non-weapon monetary values (`VENDORS.md` §6; host stand-in items, **UNVERIFIED**).
pub fn starter_siren_gear(level: u32, next_id: &mut u64) -> [GearItem; 4] {
    let lvl = level.clamp(1, 80);
    let lvl_i32 = lvl as i32;
    let mut alloc = || {
        let id = *next_id;
        *next_id = next_id.saturating_add(1);
        id
    };

    let shield_cap = 148.0 + f32::from(lvl as u16) * 24.0;
    let shield_rate = 24.0 + f32::from(lvl as u16) * 4.2;
    let shield = GearItem::new(
        alloc(),
        GearSlotKind::Shield,
        "Anshin Adaptive Shield",
        "Anshin",
        "Uncommon",
        lvl,
        bl2_non_weapon_monetary_value(lvl_i32, 28.0, 1.6),
        vec![
            GearStatRow::new(
                "capacity",
                "Capacity",
                shield_cap,
                fmt_f(f64::from(card_round_ceil(shield_cap)), 0),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "rechargerate",
                "Recharge Rate",
                shield_rate,
                fmt_f(f64::from(card_round_ceil(shield_rate)), 0),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "rechargedelay",
                "Recharge Delay",
                2.8,
                fmt_f(2.8, 1),
                1,
                Some(false),
            ),
            GearStatRow::new(
                "maxhealth",
                "Max Health",
                45.0,
                "+45".to_string(),
                0,
                Some(true),
            ),
        ],
        Some("Grants elemental resistance to the last damage type taken.".to_string()),
    )
    .with_visual(GearVisualSpec::starter_anshin_shield());

    let gren_dmg = 92.0 + f32::from(lvl as u16) * 26.0;
    let grenade = GearItem::new(
        alloc(),
        GearSlotKind::GrenadeMod,
        "Lobbed Shock Burst",
        "Maliwan",
        "Uncommon",
        lvl,
        bl2_non_weapon_monetary_value(lvl_i32, 25.0, 1.536),
        vec![
            GearStatRow::new(
                "damage",
                "Grenade Damage",
                gren_dmg,
                fmt_f(f64::from(card_round_ceil(gren_dmg)), 0),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "blastradius",
                "Blast Radius",
                432.0,
                "432".to_string(),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "fusetime",
                "Fuse Time",
                1.4,
                fmt_f(1.4, 1),
                1,
                Some(false),
            ),
        ],
        Some("Releases a shock burst that strips shields.".to_string()),
    )
    .with_visual(GearVisualSpec::starter_maliwan_grenade());

    let class_mod = GearItem::new(
        alloc(),
        GearSlotKind::ClassMod,
        "Chrono Binder Class Mod",
        "Maliwan",
        "Rare",
        lvl,
        bl2_non_weapon_monetary_value(lvl_i32, 30.0, 2.2),
        vec![
            GearStatRow::new(
                "cooldownrate",
                "Team Cooldown Rate",
                18.0,
                "+18%".to_string(),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "suspension",
                "Suspension Skill",
                2.0,
                "+2".to_string(),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "helios",
                "Helios Skill",
                1.0,
                "+1".to_string(),
                0,
                Some(true),
            ),
        ],
        Some("Siren Class Mod — boosts Phaselock uptime.".to_string()),
    )
    .with_visual(GearVisualSpec::starter_siren_class_mod());

    let relic = GearItem::new(
        alloc(),
        GearSlotKind::Relic,
        "Proficiency Relic",
        "Eridian",
        "Uncommon",
        lvl,
        bl2_non_weapon_monetary_value(lvl_i32, 32.0, 1.6),
        vec![GearStatRow::new(
            "cooldownrate",
            "Action Skill Cooldown",
            14.5,
            "+14.5%".to_string(),
            1,
            Some(true),
        )],
        Some("Accelerates Siren Phaselock cooldown recovery.".to_string()),
    )
    .with_visual(GearVisualSpec::starter_proficiency_relic());

    [shield, grenade, class_mod, relic]
}

pub(crate) fn make_starter_backup_shield(level: u32, id: u64) -> GearItem {
    let lvl = level.clamp(1, 80);
    let cap = 195.0 + f32::from(lvl as u16) * 28.0;
    let rate = 19.0 + f32::from(lvl as u16) * 3.0;
    GearItem::new(
        id,
        GearSlotKind::Shield,
        "Pangolin Turtle Shield",
        "Pangolin",
        "Rare",
        lvl,
        bl2_non_weapon_monetary_value(lvl as i32, 28.0, 2.6),
        vec![
            GearStatRow::new(
                "capacity",
                "Capacity",
                cap,
                fmt_f(f64::from(card_round_ceil(cap)), 0),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "rechargerate",
                "Recharge Rate",
                rate,
                fmt_f(f64::from(card_round_ceil(rate)), 0),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "rechargedelay",
                "Recharge Delay",
                4.2,
                fmt_f(4.2, 1),
                1,
                Some(false),
            ),
        ],
        Some("High shield capacity at the cost of reduced Max Health.".to_string()),
    )
    .with_visual(GearVisualSpec::starter_pangolin_shield())
}

pub(crate) fn make_starter_backup_grenade(level: u32, id: u64) -> GearItem {
    let lvl = level.clamp(1, 80);
    // MIRV child-grenade per-detonation damage is lower than single-burst grenades, trading per-hit damage
    // for 6 child splits, wider blast radius, and shorter fuse time (host stand-in, UNVERIFIED).
    let dmg = 76.0 + f32::from(lvl as u16) * 21.0;
    GearItem::new(
        id,
        GearSlotKind::GrenadeMod,
        "Longbow MIRV",
        "Torgue",
        "Rare",
        lvl,
        bl2_non_weapon_monetary_value(lvl as i32, 25.0, 2.4),
        vec![
            GearStatRow::new(
                "damage",
                "Grenade Damage",
                dmg,
                fmt_f(f64::from(card_round_ceil(dmg)), 0),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "blastradius",
                "Blast Radius",
                512.0,
                "512".to_string(),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "fusetime",
                "Fuse Time",
                0.8,
                fmt_f(0.8, 1),
                1,
                Some(false),
            ),
        ],
        Some("Teleports directly to target and splits into 6 child grenades.".to_string()),
    )
    .with_visual(GearVisualSpec::starter_torgue_grenade())
}

/// Converts a purchased vendor gear item into a playable [`GearItem`] for Maya's backpack (**UNVERIFIED** stand-in).
pub fn gear_item_from_vendor(
    id: u64,
    slot: GearSlotKind,
    title: &str,
    rarity_name: &str,
    level: u32,
    monetary_value: i32,
    description: &str,
) -> GearItem {
    let lvl = level.clamp(1, 80);
    let maker = infer_manufacturer_from_title(title);
    let rarity_mult = match rarity_rank(rarity_name) {
        5 => 1.55,
        4 => 1.35,
        3 => 1.20,
        2 => 1.10,
        _ => 1.0,
    };
    let stats = match slot {
        GearSlotKind::Shield => {
            let cap = (135.0 + f32::from(lvl as u16) * 24.0) * rarity_mult;
            let rate = (22.0 + f32::from(lvl as u16) * 3.8) * rarity_mult;
            let delay = (3.6 - (rarity_mult - 1.0) * 1.4).max(1.4);
            vec![
                GearStatRow::new(
                    "capacity",
                    "Capacity",
                    cap,
                    fmt_f(f64::from(card_round_ceil(cap)), 0),
                    0,
                    Some(true),
                ),
                GearStatRow::new(
                    "rechargerate",
                    "Recharge Rate",
                    rate,
                    fmt_f(f64::from(card_round_ceil(rate)), 0),
                    0,
                    Some(true),
                ),
                GearStatRow::new(
                    "rechargedelay",
                    "Recharge Delay",
                    card_round_half_up(delay, 1),
                    fmt_f(f64::from(card_round_half_up(delay, 1)), 1),
                    1,
                    Some(false),
                ),
            ]
        }
        GearSlotKind::GrenadeMod => {
            let dmg = (85.0 + f32::from(lvl as u16) * 24.0) * rarity_mult;
            vec![
                GearStatRow::new(
                    "damage",
                    "Grenade Damage",
                    dmg,
                    fmt_f(f64::from(card_round_ceil(dmg)), 0),
                    0,
                    Some(true),
                ),
                GearStatRow::new("blastradius", "Blast Radius", 420.0, "420".to_string(), 0, Some(true)),
                GearStatRow::new("fusetime", "Fuse Time", 1.5, fmt_f(1.5, 1), 1, Some(false)),
            ]
        }
        GearSlotKind::ClassMod | GearSlotKind::Relic => vec![GearStatRow::new(
            "bonus",
            "Bonus",
            10.0 * rarity_mult,
            format!("+{}%", fmt_f(f64::from(card_round_half_up(10.0 * rarity_mult, 1)), 1)),
            1,
            Some(true),
        )],
    };
    GearItem::new(
        id,
        slot,
        title,
        maker,
        rarity_name,
        lvl,
        monetary_value,
        stats,
        (!description.is_empty()).then(|| description.to_string()),
    )
}

fn infer_manufacturer_from_title(title: &str) -> String {
    for maker in [
        "Pangolin", "Anshin", "Tediore", "Dahl", "Maliwan", "Bandit", "Vladof", "Torgue", "Hyperion", "Jakobs",
        "Eridian",
    ] {
        if title.to_ascii_lowercase().contains(&maker.to_ascii_lowercase()) {
            return maker.to_string();
        }
    }
    "Unknown".to_string()
}

// ---------------------------------------------------------------------------------------------------------------
// Sorting Comparators, Headers, Card Rounding, & Comparison Deltas
// ---------------------------------------------------------------------------------------------------------------

/// Exact BL2 weapon category key (`NATIVE_INVENTORY_SORT.md` §3, `tools/hud_overlay/inventory.js`).
pub const fn weapon_category_key(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::AssaultRifle => "ar",
        WeaponFamily::Pistol => "pistol",
        WeaponFamily::Launcher => "rocket",
        WeaponFamily::Shotgun => "shotgun",
        WeaponFamily::Smg => "smg",
        WeaponFamily::SniperRifle => "sniper",
    }
}

/// Exact BL2 uppercase weapon category sub-header (`WillowGame.int [CategoryLabels]`).
pub const fn weapon_category_label(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::AssaultRifle => "ASSAULT RIFLES",
        WeaponFamily::Pistol => "PISTOLS",
        WeaponFamily::Launcher => "ROCKET LAUNCHERS",
        WeaponFamily::Shotgun => "SHOTGUNS",
        WeaponFamily::Smg => "SUB-MACHINE GUNS",
        WeaponFamily::SniperRifle => "SNIPER RIFLES",
    }
}

/// Exact Scaleform `ItemCard` type-icon frame name (`tools/hud_overlay/item_card.js` `weaponTypeIcons`).
pub const fn weapon_movie_type_icon(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::Pistol => "Pistol",
        WeaponFamily::Smg => "SMG",
        WeaponFamily::Shotgun => "Shotgun",
        WeaponFamily::AssaultRifle => "ar",
        WeaponFamily::SniperRifle => "Sniper",
        WeaponFamily::Launcher => "Rocket",
    }
}

/// Numeric rarity rank (`1` Common .. `6` Pearlescent/Seraph) for deterministic sorting.
pub fn rarity_rank(name: &str) -> u8 {
    let norm = name.trim().strip_prefix("RARITY_").unwrap_or(name.trim());
    match norm.to_ascii_lowercase().as_str() {
        "pearlescent" | "pearl" | "cyan" | "seraph" | "pink" => 6,
        "legendary" | "orange" | "legendaryplus" => 5,
        "e-tech" | "etech" | "e_tech" | "magenta" | "epic" | "veryrare" | "very_rare" | "purple" => 4,
        "rare" | "blue" => 3,
        "uncommon" | "green" => 2,
        _ => 1,
    }
}

/// BL2 level tie-break "L": only decides when either item is level 51 or higher (`NATIVE_INVENTORY_SORT.md` §4).
fn level_tie(a_level: u32, b_level: u32) -> std::cmp::Ordering {
    if a_level >= 51 || b_level >= 51 {
        b_level.cmp(&a_level)
    } else {
        std::cmp::Ordering::Equal
    }
}

fn rarity_then_level(a: &BackpackItem, b: &BackpackItem) -> std::cmp::Ordering {
    rarity_rank(b.rarity_name())
        .cmp(&rarity_rank(a.rarity_name()))
        .then_with(|| level_tie(a.level(), b.level()))
}

fn cmp_ascii_ci(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase())
}

/// Deterministic comparator chains matching `NATIVE_INVENTORY_SORT.md` §§4.1–4.4 and `tools/hud_overlay/inventory.js`.
pub fn compare_backpack_items(a: &BackpackItem, b: &BackpackItem, mode: InventorySortMode) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match mode {
        InventorySortMode::All | InventorySortMode::Items => {
            if a.is_weapon() != b.is_weapon() {
                return if a.is_weapon() { Ordering::Less } else { Ordering::Greater };
            }
            if a.is_weapon() {
                b.is_mission_weapon()
                    .cmp(&a.is_mission_weapon())
                    .then_with(|| rarity_rank(b.rarity_name()).cmp(&rarity_rank(a.rarity_name())))
                    .then_with(|| {
                        if a.category_key() == b.category_key() {
                            level_tie(a.level(), b.level())
                        } else {
                            // UNVERIFIED empirical tie-break matching tools/hud_overlay/inventory.js (descending key).
                            cmp_ascii_ci(b.category_key(), a.category_key())
                        }
                    })
            } else {
                cmp_ascii_ci(a.category_key(), b.category_key()).then_with(|| rarity_then_level(a, b))
            }
        }
        InventorySortMode::Types => {
            if a.is_weapon() != b.is_weapon() {
                return if a.is_weapon() { Ordering::Less } else { Ordering::Greater };
            }
            b.is_mission_weapon()
                .cmp(&a.is_mission_weapon())
                .then_with(|| cmp_ascii_ci(a.category_key(), b.category_key()))
                .then_with(|| rarity_then_level(a, b))
        }
        InventorySortMode::Brands => {
            let left = a.manufacturer().trim();
            let right = b.manufacturer().trim();
            let left_present = !left.is_empty() && !left.eq_ignore_ascii_case("Unknown");
            let right_present = !right.is_empty() && !right.eq_ignore_ascii_case("Unknown");
            match (left_present, right_present) {
                (false, false) => rarity_then_level(a, b)
                    .then_with(|| b.level().cmp(&a.level()))
                    .then_with(|| cmp_ascii_ci(&a.title(), &b.title())),
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (true, true) => cmp_ascii_ci(left, right)
                    .then_with(|| a.grade_index().cmp(&b.grade_index()))
                    .then_with(|| rarity_then_level(a, b))
                    .then_with(|| b.level().cmp(&a.level()))
                    .then_with(|| cmp_ascii_ci(&a.title(), &b.title())),
            }
        }
        InventorySortMode::Value => b.monetary_value().cmp(&a.monetary_value()),
    }
}

/// Sub-header label for a backpack item in `mode` (`None` for `VALUE` or unknown brand).
pub fn backpack_header_for(item: &BackpackItem, mode: InventorySortMode) -> Option<String> {
    match mode {
        InventorySortMode::Value => None,
        InventorySortMode::Brands => {
            let m = item.manufacturer().trim();
            if m.is_empty() || m.eq_ignore_ascii_case("Unknown") {
                None
            } else if m.eq_ignore_ascii_case("Bandit") {
                Some("BANDIT MADE".to_string())
            } else {
                Some(m.to_ascii_uppercase())
            }
        }
        InventorySortMode::Types => Some(item.category_label().to_string()),
        InventorySortMode::All | InventorySortMode::Items => {
            if item.is_weapon() {
                if item.is_mission_weapon() {
                    Some("MISSION WEAPONS".to_string())
                } else {
                    Some("WEAPONS".to_string())
                }
            } else {
                Some(item.category_label().to_string())
            }
        }
    }
}

/// BL2 card presentation rounding (`ATTRROUNDING_IntCeil`; `tools/hud_overlay/item_card.js` `cardRound`).
pub fn card_round_ceil(value: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let stored = f32r(f64::from(value));
    if stored.abs() < 1e-8 {
        return 0.0;
    }
    let out = stored.ceil() as f32;
    if out.is_finite() { out } else { 0.0 }
}

/// BL2 card presentation rounding (`ATTRROUNDING_IntFloor`; `tools/hud_overlay/item_card.js` `cardRound`).
pub fn card_round_floor(value: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let stored = f32r(f64::from(value));
    if stored.abs() < 1e-8 {
        return 0.0;
    }
    let out = stored.floor() as f32;
    if out.is_finite() { out } else { 0.0 }
}

/// BL2 card presentation rounding (`ATTRROUNDING_Float` half-up in single precision; `item_card.js` `cardRound`).
pub fn card_round_half_up(value: f32, decimals: u8) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let mut stored = f32r(f64::from(value));
    if stored.abs() < 1e-8 {
        stored = 0.0;
    }
    let mut ten = 1.0f64;
    for _ in 0..decimals.min(6) {
        ten *= 10.0;
    }
    let scale = f32r(ten);
    let floored = f32r(f32r(stored * scale) + 0.5).floor();
    let out = (floored / scale) as f32;
    if out.is_finite() { out } else { 0.0 }
}

/// Host stand-in accuracy presentation remap from `WeaponStats::spread_degrees` (**UNVERIFIED** in game).
fn accuracy_from_spread(spread_degrees: f64) -> f32 {
    if !spread_degrees.is_finite() || spread_degrees <= 0.0 {
        return 100.0;
    }
    (100.0 - spread_degrees * 10.0).clamp(0.0, 100.0) as f32
}

fn weapon_card_view(
    id: u64,
    slot: &LoadoutSlot,
    mark: ItemMark,
    equipped: bool,
    active_weapon: bool,
    category_header: Option<String>,
) -> InventoryItemCardView {
    let ws = &slot.stats;
    let scrub_nonneg = |x: f32| if x.is_finite() { x.max(0.0) } else { 0.0 };
    let dmg_rounded = scrub_nonneg(card_round_ceil(ws.damage as f32));
    let pellets_u32 = ws
        .projectiles
        .filter(|p| p.is_finite() && *p > 1.5)
        .map(|p| p.round() as u32);
    let dmg_display = match pellets_u32 {
        Some(n) => format!("{}x{n}", fmt_f(f64::from(dmg_rounded), 0)),
        None => fmt_f(f64::from(dmg_rounded), 0),
    };

    let acc_raw = slot
        .card_accuracy
        .filter(|v| v.is_finite())
        .unwrap_or_else(|| accuracy_from_spread(ws.spread_degrees));
    let acc_rounded = scrub_nonneg(card_round_half_up(acc_raw, 1)).clamp(0.0, 100.0);
    let fire_rate_raw = if ws.fire_interval.is_finite() && ws.fire_interval > 1e-4 {
        (1.0 / ws.fire_interval) as f32
    } else {
        0.0
    };
    let fire_rate_rounded = scrub_nonneg(card_round_half_up(fire_rate_raw, 1));
    let reload_raw = scrub_nonneg(ws.reload_time.unwrap_or(DEFAULT_RELOAD_TIME) as f32);
    let reload_rounded = scrub_nonneg(card_round_half_up(reload_raw, 1));
    let mag_raw = ws.clip_size.unwrap_or(0).max(0) as f32;
    let mag_rounded = scrub_nonneg(card_round_floor(mag_raw));

    let mut stats = vec![
        InventoryStatRowView {
            key: "damage".to_string(),
            label: "Damage".to_string(),
            display: dmg_display,
            value: dmg_rounded,
            pellets: pellets_u32,
            decimals: 0,
            higher_is_better: Some(true),
            icon: "weaponDamage".to_string(),
            compare: CompareArrow::None,
        },
        InventoryStatRowView {
            key: "accuracy".to_string(),
            label: "Accuracy".to_string(),
            display: fmt_f(f64::from(acc_rounded), 1),
            value: acc_rounded,
            pellets: None,
            decimals: 1,
            higher_is_better: Some(true),
            icon: "weaponAccuracy".to_string(),
            compare: CompareArrow::None,
        },
        InventoryStatRowView {
            key: "firerate".to_string(),
            label: "Fire Rate".to_string(),
            display: fmt_f(f64::from(fire_rate_rounded), 1),
            value: fire_rate_rounded,
            pellets: None,
            decimals: 1,
            higher_is_better: Some(true),
            icon: "weaponFireRate".to_string(),
            compare: CompareArrow::None,
        },
        InventoryStatRowView {
            key: "reloadtime".to_string(),
            label: "Reload Speed".to_string(),
            display: fmt_f(f64::from(reload_rounded), 1),
            value: reload_rounded,
            pellets: None,
            decimals: 1,
            higher_is_better: Some(false),
            icon: "weaponsReloadSpeed".to_string(),
            compare: CompareArrow::None,
        },
        InventoryStatRowView {
            key: "magazine".to_string(),
            label: "Magazine Size".to_string(),
            display: fmt_f(f64::from(mag_rounded), 0),
            value: mag_rounded,
            pellets: None,
            decimals: 0,
            higher_is_better: Some(true),
            icon: "weaponClipSize".to_string(),
            compare: CompareArrow::None,
        },
    ];

    let element = slot.card_element.as_deref().and_then(normalize_card_element);
    let status_meta: Option<(Option<&'static str>, &'static str, &'static str)> = match element.as_deref() {
        Some("fire") => Some((Some("Burn Damage / sec."), "Ignite Chance", "elementFire")),
        Some("shock") => Some((Some("Shock Damage / sec."), "Electrocute Chance", "elementShock")),
        Some("corrosive") => Some((Some("Corrode Damage / sec."), "Corrode Chance", "elementCorrosive")),
        // Host label for Slag chance (UNVERIFIED in live game; `item_card.js` had no Slag capture).
        Some("slag") => Some((None, "Chance to Slag", "elementSlag")),
        _ => None,
    };
    if let Some((dps_label, chance_label, icon)) = status_meta {
        if let (Some(label), Some(raw_dps)) = (dps_label, slot.card_status_dps.filter(|v| v.is_finite() && *v > 0.0)) {
            let rounded = card_round_half_up(raw_dps, 1);
            stats.push(InventoryStatRowView {
                key: "statusdps".to_string(),
                label: label.to_string(),
                display: fmt_f(f64::from(rounded), 1),
                value: rounded,
                pellets: None,
                decimals: 1,
                higher_is_better: Some(true),
                icon: icon.to_string(),
                compare: CompareArrow::None,
            });
        }
        if let Some(raw_chance) = slot.card_status_chance.filter(|v| v.is_finite() && *v > 0.0) {
            let rounded = card_round_half_up(raw_chance, 1);
            stats.push(InventoryStatRowView {
                key: "statuschance".to_string(),
                label: chance_label.to_string(),
                display: format!("{}%", fmt_f(f64::from(rounded), 1)),
                value: rounded,
                pellets: None,
                decimals: 1,
                higher_is_better: Some(true),
                icon: icon.to_string(),
                compare: CompareArrow::None,
            });
        }
    }

    let flavor = (!slot.card_text_lines.is_empty()).then(|| slot.card_text_lines.join("; "));

    InventoryItemCardView {
        id,
        is_weapon: true,
        gear_slot: None,
        weapon_family: Some(slot.weapon_type),
        title: slot.formatted_title(),
        manufacturer: slot.manufacturer.clone(),
        item_type_label: slot.weapon_type.label().to_string(),
        movie_type_icon: weapon_movie_type_icon(slot.weapon_type).to_string(),
        category_header,
        rarity_name: slot.rarity_name.clone(),
        rarity_color: slot.rarity_color,
        level: slot.level,
        monetary_value: slot.monetary_value.max(0),
        mark,
        equipped,
        active_weapon,
        stats,
        flavor,
        element,
        fun_stats_markup: slot.card_fun_stats_markup.clone(),
    }
}

/// Maps a normalized gear stat key to its BL2 Scaleform `ItemCard` icon frame name (`tools/hud_overlay/item_card.js:43-47`).
pub fn gear_stat_icon(norm_key: &str) -> &'static str {
    match norm_key {
        "capacity" => "shieldCapacity",
        "rechargerate" => "shieldRechargeRate",
        "rechargedelay" => "shieldRechargeDelay",
        "damage" | "ampdamage" => "weaponDamage",
        "ampshotdrain" => "impactshield",
        _ => "none",
    }
}

fn gear_card_view(
    gear: &GearItem,
    equipped: bool,
    category_header: Option<String>,
) -> InventoryItemCardView {
    let stats = gear
        .stats
        .iter()
        .take(5)
        .map(|s| {
            let norm_key = normalize_stat_key(&s.key);
            let icon = gear_stat_icon(&norm_key);
            let safe_value = if s.value.is_finite() { s.value.max(0.0) } else { 0.0 };
            InventoryStatRowView {
                key: norm_key,
                label: s.label.clone(),
                display: s.display.clone(),
                value: safe_value,
                pellets: None,
                decimals: s.decimals,
                higher_is_better: s.higher_is_better,
                icon: icon.to_string(),
                compare: CompareArrow::None,
            }
        })
        .collect();

    InventoryItemCardView {
        id: gear.id,
        is_weapon: false,
        gear_slot: Some(gear.slot),
        weapon_family: None,
        title: gear.title.clone(),
        manufacturer: gear.manufacturer.clone(),
        item_type_label: gear.slot.label().to_string(),
        movie_type_icon: gear.slot.movie_type_icon().to_string(),
        category_header,
        rarity_name: gear.rarity_name.clone(),
        rarity_color: gear.rarity_color,
        level: gear.level,
        monetary_value: gear.monetary_value.max(0),
        mark: gear.mark,
        equipped,
        active_weapon: false,
        stats,
        flavor: gear.flavor.clone(),
        element: gear.element.clone(),
        fun_stats_markup: gear.fun_stats_markup.clone(),
    }
}

fn normalize_stat_key(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Computes per-stat [`CompareArrow`] indicators on `selected` relative to `other` using rounded card values and
/// `damage * pellets` (`tools/hud_overlay/item_card.js` `statComparison`).
pub fn apply_stat_comparisons(selected: &mut InventoryItemCardView, other: &InventoryItemCardView) {
    for stat in &mut selected.stats {
        let Some(other_stat) = other.stats.iter().find(|c| c.key == stat.key) else {
            stat.compare = CompareArrow::None;
            continue;
        };
        let a_val = f64::from(stat.value) * f64::from(stat.pellets.unwrap_or(1));
        let b_val = f64::from(other_stat.value) * f64::from(other_stat.pellets.unwrap_or(1));
        if !a_val.is_finite() || !b_val.is_finite() {
            stat.compare = CompareArrow::None;
            continue;
        }
        let delta = a_val - b_val;
        let Some(higher_is_better) = stat.higher_is_better else {
            stat.compare = CompareArrow::Equal;
            continue;
        };
        if delta.abs() < 1e-6 {
            stat.compare = CompareArrow::Equal;
        } else {
            let better = if higher_is_better { delta > 0.0 } else { delta < 0.0 };
            stat.compare = if better {
                CompareArrow::Better
            } else {
                CompareArrow::Worse
            };
        }
    }
}

fn build_ammo_pool_views(
    reserves: &[i32; 6],
    caps: &[i32; 6],
    highlighted_family: Option<WeaponFamily>,
    grenade_count: i32,
    grenade_cap: i32,
) -> Vec<InventoryAmmoView> {
    let entries: [(&str, &str, Option<WeaponFamily>, i32, i32); 7] = [
        ("pistol", "Pistol", Some(WeaponFamily::Pistol), reserves[0], caps[0]),
        ("smg", "SMG", Some(WeaponFamily::Smg), reserves[1], caps[1]),
        ("ar", "Assault Rifle", Some(WeaponFamily::AssaultRifle), reserves[2], caps[2]),
        ("shotgun", "Shotgun", Some(WeaponFamily::Shotgun), reserves[3], caps[3]),
        ("sniper", "Sniper", Some(WeaponFamily::SniperRifle), reserves[4], caps[4]),
        ("launcher", "Launcher", Some(WeaponFamily::Launcher), reserves[5], caps[5]),
        ("grenade", "Grenades", None, grenade_count, grenade_cap),
    ];
    entries
        .into_iter()
        .map(|(key, label, fam, current, max)| InventoryAmmoView {
            key: key.to_string(),
            label: label.to_string(),
            current: current.max(0),
            max: max.max(0),
            active: fam.is_some() && fam == highlighted_family,
        })
        .collect()
}

// =================================================================================================
// Wave 25B #1: Backpack Quick-Filter Categories, Saturating Sell-Value Totals & Level-Lock Badge
// AI-assisted (Antigravity / Gemini Helium).
//
// Status: UNVERIFIED host gameplay/UI helpers (`AGENTS.md` rules 4 & 7).
// =================================================================================================

/// Quick-filter category tabs for Maya's backpack (`UNVERIFIED` host UI preset).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BackpackFilterCategory {
    #[default]
    All,
    Weapons,
    Shields,
    Grenades,
    ClassMods,
    Relics,
}

impl BackpackFilterCategory {
    /// All six quick-filter categories in deterministic tab order.
    pub const ALL: [BackpackFilterCategory; 6] = [
        BackpackFilterCategory::All,
        BackpackFilterCategory::Weapons,
        BackpackFilterCategory::Shields,
        BackpackFilterCategory::Grenades,
        BackpackFilterCategory::ClassMods,
        BackpackFilterCategory::Relics,
    ];

    /// Zero-based index into [`Self::ALL`].
    pub const fn index(self) -> usize {
        match self {
            BackpackFilterCategory::All => 0,
            BackpackFilterCategory::Weapons => 1,
            BackpackFilterCategory::Shields => 2,
            BackpackFilterCategory::Grenades => 3,
            BackpackFilterCategory::ClassMods => 4,
            BackpackFilterCategory::Relics => 5,
        }
    }

    /// Maps an arbitrary index modulo `6` back to a [`BackpackFilterCategory`].
    pub const fn from_index(idx: usize) -> Self {
        match idx % 6 {
            0 => BackpackFilterCategory::All,
            1 => BackpackFilterCategory::Weapons,
            2 => BackpackFilterCategory::Shields,
            3 => BackpackFilterCategory::Grenades,
            4 => BackpackFilterCategory::ClassMods,
            _ => BackpackFilterCategory::Relics,
        }
    }

    /// Cycles forward to the next quick-filter category.
    pub const fn next(self) -> Self {
        Self::from_index((self.index() + 1) % 6)
    }

    /// Cycles backward to the previous quick-filter category.
    pub const fn prev(self) -> Self {
        Self::from_index((self.index() + 5) % 6)
    }

    /// Uppercase display label for quick-filter headers (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            BackpackFilterCategory::All => "ALL",
            BackpackFilterCategory::Weapons => "WEAPONS",
            BackpackFilterCategory::Shields => "SHIELDS",
            BackpackFilterCategory::Grenades => "GRENADES",
            BackpackFilterCategory::ClassMods => "CLASS MODS",
            BackpackFilterCategory::Relics => "RELICS",
        }
    }

    /// Returns `true` when `item` belongs to this quick-filter category.
    pub const fn matches_item(self, item: &BackpackItem) -> bool {
        match self {
            BackpackFilterCategory::All => true,
            BackpackFilterCategory::Weapons => matches!(item, BackpackItem::Weapon { .. }),
            BackpackFilterCategory::Shields => {
                matches!(item, BackpackItem::Gear(g) if matches!(g.slot, GearSlotKind::Shield))
            }
            BackpackFilterCategory::Grenades => {
                matches!(item, BackpackItem::Gear(g) if matches!(g.slot, GearSlotKind::GrenadeMod))
            }
            BackpackFilterCategory::ClassMods => {
                matches!(item, BackpackItem::Gear(g) if matches!(g.slot, GearSlotKind::ClassMod))
            }
            BackpackFilterCategory::Relics => {
                matches!(item, BackpackItem::Gear(g) if matches!(g.slot, GearSlotKind::Relic))
            }
        }
    }

    /// Returns `true` when plain-data `card` belongs to this quick-filter category.
    pub const fn matches_card(self, card: &InventoryItemCardView) -> bool {
        match self {
            BackpackFilterCategory::All => true,
            BackpackFilterCategory::Weapons => card.is_weapon,
            BackpackFilterCategory::Shields => {
                !card.is_weapon && matches!(card.gear_slot, Some(GearSlotKind::Shield))
            }
            BackpackFilterCategory::Grenades => {
                !card.is_weapon && matches!(card.gear_slot, Some(GearSlotKind::GrenadeMod))
            }
            BackpackFilterCategory::ClassMods => {
                !card.is_weapon && matches!(card.gear_slot, Some(GearSlotKind::ClassMod))
            }
            BackpackFilterCategory::Relics => {
                !card.is_weapon && matches!(card.gear_slot, Some(GearSlotKind::Relic))
            }
        }
    }
}

/// Returns indices of `items` matching `category`, preserving slice order (`UNVERIFIED`).
pub fn filter_backpack_indices(
    items: &[BackpackItem],
    category: BackpackFilterCategory,
) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| category.matches_item(item).then_some(idx))
        .collect()
}

/// Returns indices of `cards` matching `category`, preserving slice order (`UNVERIFIED`).
pub fn filter_backpack_cards(
    cards: &[InventoryItemCardView],
    category: BackpackFilterCategory,
) -> Vec<usize> {
    cards
        .iter()
        .enumerate()
        .filter_map(|(idx, card)| category.matches_card(card).then_some(idx))
        .collect()
}

/// Saturating sum of monetary sell value for all [`ItemMark::Junk`] items in `items`
/// (`UNVERIFIED` host helper; ignores negative values and never wraps).
pub fn total_trash_sell_value(items: &[BackpackItem]) -> u64 {
    let mut sum = 0u64;
    for item in items {
        if item.mark() == ItemMark::Junk {
            let val = u64::try_from(item.monetary_value().max(0)).unwrap_or(0);
            sum = sum.saturating_add(val);
        }
    }
    sum
}

/// Saturating sum of monetary value for every item in `items` (`UNVERIFIED` host helper).
pub fn total_backpack_value(items: &[BackpackItem]) -> u64 {
    let mut sum = 0u64;
    for item in items {
        let val = u64::try_from(item.monetary_value().max(0)).unwrap_or(0);
        sum = sum.saturating_add(val);
    }
    sum
}

/// Saturating sum of monetary sell value for unequipped [`ItemMark::Junk`] cards (`UNVERIFIED`).
pub fn total_trash_sell_value_from_cards(cards: &[InventoryItemCardView]) -> u64 {
    let mut sum = 0u64;
    for card in cards {
        if !card.equipped && card.mark == ItemMark::Junk {
            let val = u64::try_from(card.monetary_value.max(0)).unwrap_or(0);
            sum = sum.saturating_add(val);
        }
    }
    sum
}

/// Saturating sum of monetary value across all cards in `cards` (`UNVERIFIED`).
pub fn total_backpack_value_from_cards(cards: &[InventoryItemCardView]) -> u64 {
    let mut sum = 0u64;
    for card in cards {
        let val = u64::try_from(card.monetary_value.max(0)).unwrap_or(0);
        sum = sum.saturating_add(val);
    }
    sum
}

/// Level-requirement lock badge computed from an item's required level and the player's current
/// level (`UNVERIFIED` host UI/gating helper; never clamps high item levels down to bypass locks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipLevelLockBadge {
    pub locked: bool,
    pub required_level: u32,
    pub player_level: u32,
    pub levels_missing: u32,
    /// Human-readable lock badge text (`Some("requires Lv X")` when locked, `None` when equippable).
    pub label: Option<String>,
}

/// Returns `true` strictly when `item_level <= player_level` (zero equip bypass).
pub const fn can_equip_at_level(item_level: u32, player_level: u32) -> bool {
    item_level <= player_level
}

/// Computes an [`EquipLevelLockBadge`] cleanly flagging over-leveled drops (`requires Lv X`)
/// without ever permitting equip bypass (`UNVERIFIED`).
pub fn equip_level_lock_badge(item_level: u32, player_level: u32) -> EquipLevelLockBadge {
    let locked = !can_equip_at_level(item_level, player_level);
    let levels_missing = item_level.saturating_sub(player_level);
    let label = locked.then(|| format!("requires Lv {item_level}"));
    EquipLevelLockBadge {
        locked,
        required_level: item_level,
        player_level,
        levels_missing,
        label,
    }
}

impl InventoryState {
    /// Saturating total sell value of all [`ItemMark::Junk`] items currently in the backpack
    /// (`UNVERIFIED`).
    pub fn total_trash_sell_value(&self) -> u64 {
        total_trash_sell_value(&self.backpack)
    }

    /// Saturating total monetary value of all items currently in the backpack (`UNVERIFIED`).
    pub fn total_backpack_value(&self) -> u64 {
        total_backpack_value(&self.backpack)
    }

    /// Returns backpack raw indices matching `category` in storage order (`UNVERIFIED`).
    pub fn filtered_backpack_indices(&self, category: BackpackFilterCategory) -> Vec<usize> {
        filter_backpack_indices(&self.backpack, category)
    }

    /// Looks up the [`EquipLevelLockBadge`] for backpack item `item_id` against `player_level`.
    pub fn equip_level_lock_for_backpack_item(
        &self,
        item_id: u64,
        player_level: u32,
    ) -> Option<EquipLevelLockBadge> {
        self.backpack
            .iter()
            .find(|item| item.id() == item_id)
            .map(|item| equip_level_lock_badge(item.level(), player_level))
    }

    /// Level-gated wrapper around [`Self::confirm_action`]: blocks equipping any over-leveled
    /// backpack item (`item.level() > player_level`) with a `requires Lv X` error toast and
    /// `VendorDenied` audio cue so callers can never bypass level requirements (`UNVERIFIED`).
    pub fn confirm_action_for_level(
        &mut self,
        loadout: &mut Option<PlayLoadout>,
        player_level: u32,
    ) -> InventoryActionOutcome {
        if !self.open || self.inspect_open {
            return InventoryActionOutcome::default();
        }
        let locked_item_level = if let Some(source_id) = self.pending_equip_source_id {
            self.backpack
                .iter()
                .find(|i| i.id() == source_id)
                .map(BackpackItem::level)
        } else if self.pending_equip_target_slot.is_some()
            || self.pending_equip_gear_slot.is_some()
            || self.focus == InventoryPanelFocus::Backpack
        {
            self.selected_backpack_raw_index()
                .map(|idx| self.backpack[idx].level())
        } else {
            None
        };
        if let Some(req_level) = locked_item_level {
            let badge = equip_level_lock_badge(req_level, player_level);
            if badge.locked {
                let msg = badge
                    .label
                    .unwrap_or_else(|| format!("requires Lv {req_level}"));
                self.set_toast(&msg, true);
                return InventoryActionOutcome {
                    audio_cue: Some(WorldAudioCue::VendorDenied),
                    toast: Some(msg),
                    is_error: true,
                    ..InventoryActionOutcome::default()
                };
            }
        }
        self.confirm_action(loadout)
    }
}
