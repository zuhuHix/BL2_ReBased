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

use ow_core::fmt::fmt_f;
use ow_core::num::f32r;

use crate::loadout::{LoadoutSlot, MAX_LOADOUT_SLOTS, PlayLoadout, WeaponFamily, rarity_color_for_band};
use crate::sim::WorldAudioCue;
use crate::vendors::bl2_non_weapon_monetary_value;
use crate::weapon::DEFAULT_RELOAD_TIME;

#[cfg(test)]
mod tests;

/// BL2 starter backpack slot capacity (`12` slots at start; host stand-in, **UNVERIFIED**).
pub const DEFAULT_BACKPACK_CAPACITY: usize = 12;

/// BL2 maximum expandable backpack capacity (`12` base + `9 * 3` Black Market SDUs = `39`; **UNVERIFIED**).
pub const MAX_BACKPACK_CAPACITY: usize = 39;

/// Default starter Eridium balance so the player can test Crazy Earl's Backpack SDU immediately (**UNVERIFIED**).
pub const DEFAULT_STARTING_ERIDIUM: u32 = 8;

/// Number of equipped equipment cells (`0..4` weapons, `4..8` Shield / Grenade Mod / Class Mod / Relic).
pub const EQUIPPED_SLOT_COUNT: usize = 8;

/// Visible backpack rows in the stock StatusMenu list window (`tools/hud_overlay/inventory.js` `VISIBLE_ROWS`).
pub const BACKPACK_VISIBLE_ROWS: usize = 7;

/// Default toast display lifetime in seconds (**UNVERIFIED** host stand-in).
pub const DEFAULT_TOAST_SECONDS: f32 = 3.0;

/// Default starting grenades count and cap for the inventory ammo footer (**UNVERIFIED** host stand-in).
pub const DEFAULT_GRENADE_COUNT: i32 = 3;
pub const DEFAULT_GRENADE_CAP: i32 = 3;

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
}

impl GearItem {
    /// Builds a [`GearItem`] with automatic rarity display color lookup.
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
        let rarity_name = rarity_name.into();
        let rarity_color = rarity_color_for_band(&rarity_name);
        Self {
            id,
            slot,
            title: title.into(),
            manufacturer: manufacturer.into(),
            rarity_name,
            rarity_color,
            level: level.clamp(1, 80),
            monetary_value: monetary_value.max(1),
            stats,
            flavor,
            mark: ItemMark::None,
        }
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
}

impl InventoryOverlayView {
    /// Looks up the rolled [`LoadoutSlot`] for an equipped or backpack weapon card by `item_id`.
    pub fn weapon_slot(&self, item_id: u64) -> Option<&LoadoutSlot> {
        self.weapon_slots.get(&item_id)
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
    pub capacity: usize,
    pub backpack: Vec<BackpackItem>,
    pub equipped_gear: [Option<GearItem>; 4],
    pub equipped_weapon_marks: [ItemMark; 4],
    pub toast: Option<(String, f32, bool)>,
    pub next_item_id: u64,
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
            capacity: DEFAULT_BACKPACK_CAPACITY,
            backpack: Vec::new(),
            equipped_gear: [None, None, None, None],
            equipped_weapon_marks: [ItemMark::None; 4],
            toast: None,
            next_item_id: 100,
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

    /// Allocates a strictly monotonic deterministic item ID.
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_item_id;
        self.next_item_id = self.next_item_id.saturating_add(1);
        id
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

    /// Expands backpack capacity by `delta`, clamped to [`MAX_BACKPACK_CAPACITY`] (`39`).
    /// Returns the actual number of slots gained (`0` if already at max).
    pub fn upgrade_capacity(&mut self, delta: usize) -> usize {
        let before = self.capacity;
        self.capacity = self.capacity.saturating_add(delta).min(MAX_BACKPACK_CAPACITY);
        self.capacity.saturating_sub(before)
    }

    /// Sets an ephemeral toast banner `(message, is_error)` for [`DEFAULT_TOAST_SECONDS`].
    pub fn set_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast = Some((message.into(), DEFAULT_TOAST_SECONDS, is_error));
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
            }
        }
    }

    /// Opens the inventory overlay, preserving the player's sort preference (matching BL2 `BackpackSortPreferenceIndex`).
    pub fn open(&mut self, active_weapon_slot: Option<usize>) -> Option<WorldAudioCue> {
        if self.open {
            return None;
        }
        self.open = true;
        self.focus = InventoryPanelFocus::Equipped;
        self.equipped_cursor = active_weapon_slot.unwrap_or(0).min(3);
        self.pending_equip_source_id = None;
        self.pending_equip_target_slot = None;
        self.compare_active = false;
        self.clamp_backpack_cursor();
        Some(WorldAudioCue::InventoryOpen)
    }

    /// Closes the inventory overlay and cancels any pending swap transfer.
    pub fn close(&mut self) -> Option<WorldAudioCue> {
        if !self.open {
            return None;
        }
        self.open = false;
        self.pending_equip_source_id = None;
        self.pending_equip_target_slot = None;
        self.compare_active = false;
        self.toast = None;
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

    /// Cancels an active two-step weapon swap if one is in progress (`true`), otherwise closes the menu (`false`).
    pub fn cancel_or_close(&mut self) -> Option<WorldAudioCue> {
        if !self.open {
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
            self.equipped_cursor = slot.min(3);
            self.compare_active = false;
            self.set_toast("SWAP CANCELLED", false);
            return None;
        }
        self.close()
    }

    /// Moves the selection cursor vertically by `delta` (`-1` up, `+1` down) within the active panel.
    pub fn move_selection(&mut self, delta: i32, _loadout_len: usize) {
        if !self.open || delta == 0 {
            return;
        }
        match self.focus {
            InventoryPanelFocus::Equipped => {
                // While choosing a destination weapon slot for a backpack weapon, restrict cursor to weapon slots 0..4.
                let count = if self.pending_equip_source_id.is_some() {
                    MAX_LOADOUT_SLOTS
                } else {
                    EQUIPPED_SLOT_COUNT
                };
                let cur = self.equipped_cursor.min(count - 1) as i64;
                let next = (cur + i64::from(delta)).rem_euclid(count as i64) as usize;
                self.equipped_cursor = next;
            }
            InventoryPanelFocus::Backpack => {
                let visible_len = self.visible_backpack_indices().len();
                if visible_len == 0 {
                    self.backpack_cursor = 0;
                    self.backpack_scroll = 0;
                    return;
                }
                let cur = self.backpack_cursor.min(visible_len - 1) as i64;
                let next = (cur + i64::from(delta)).rem_euclid(visible_len as i64) as usize;
                self.backpack_cursor = next;
                self.sync_backpack_scroll(visible_len);
            }
        }
    }

    /// Switches keyboard focus between `Equipped` and `Backpack`, cancelling any pending swap transfer cleanly.
    pub fn switch_panel(&mut self) {
        if !self.open {
            return;
        }
        self.pending_equip_source_id = None;
        self.pending_equip_target_slot = None;
        self.focus = match self.focus {
            InventoryPanelFocus::Equipped => {
                self.clamp_backpack_cursor();
                InventoryPanelFocus::Backpack
            }
            InventoryPanelFocus::Backpack => InventoryPanelFocus::Equipped,
        };
    }

    /// Cycles the backpack sort mode (`+1` `PageDown`/`Q`, `-1` `PageUp`), resetting backpack cursor & scroll to 0.
    pub fn cycle_sort(&mut self, delta: i32) {
        if !self.open || delta == 0 {
            return;
        }
        self.sort_mode = self.sort_mode.step(delta);
        self.backpack_cursor = 0;
        self.backpack_scroll = 0;
        self.set_toast(format!("SORT: {}", self.sort_mode.label()), false);
    }

    /// Toggles side-by-side comparison mode (`C`).
    pub fn toggle_compare(&mut self) {
        if !self.open {
            return;
        }
        self.compare_active = !self.compare_active;
    }

    /// Toggles `Favorite` (`mark_favorite == true`) or `Junk` (`mark_favorite == false`) on the selected item.
    pub fn cycle_mark(&mut self, mark_favorite: bool, loadout_len: usize) -> bool {
        if !self.open {
            return false;
        }
        match self.focus {
            InventoryPanelFocus::Equipped => {
                if self.equipped_cursor < MAX_LOADOUT_SLOTS {
                    if self.equipped_cursor < loadout_len {
                        let next = self.equipped_weapon_marks[self.equipped_cursor].toggled(mark_favorite);
                        self.equipped_weapon_marks[self.equipped_cursor] = next;
                        return true;
                    }
                    false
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
        }
    }

    /// Confirms the primary action (`Enter` / `E`) on the currently selected slot or backpack item:
    /// - Pending backpack->equipped swap (`pending_equip_source_id` set, `Equipped` focus on `0..4`): swaps the
    ///   staged backpack weapon into `loadout.slots[slot]` and moves the displaced weapon into the backpack.
    /// - Pending equipped->backpack swap (`pending_equip_target_slot` set, `Backpack` focus on a weapon): swaps the
    ///   selected backpack weapon into that equipped weapon slot.
    /// - `Backpack` focus on a weapon: equips immediately if `loadout` has `< 4` slots; otherwise enters target-slot
    ///   pick on `Equipped 0..4` (cursor set to the active weapon slot) with toast `"SELECT WEAPON SLOT 1-4 TO SWAP"`.
    /// - `Backpack` focus on a gear item: immediately equips/swaps into its matching gear slot (`Shield`/`GrenadeMod`/
    ///   `ClassMod`/`Relic`), moving any previously equipped gear into the backpack.
    /// - `Equipped` focus on a weapon slot `0..4`: selects that slot as Maya's active weapon if not already active; if
    ///   already active and the backpack holds at least one weapon, jumps focus to `Backpack` in target-slot swap mode
    ///   so the player can choose a replacement weapon directly.
    /// - `Equipped` focus on a gear slot `4..8`: unequips the gear into the backpack if space is available.
    pub fn confirm_action(&mut self, loadout: &mut Option<PlayLoadout>) -> InventoryActionOutcome {
        if !self.open {
            return InventoryActionOutcome::default();
        }

        // Case 1: Completing a two-step Backpack -> Equipped weapon swap.
        if let Some(source_id) = self.pending_equip_source_id
            && self.focus == InventoryPanelFocus::Equipped
            && self.equipped_cursor < MAX_LOADOUT_SLOTS
        {
            let target_slot = self.equipped_cursor;
            self.pending_equip_source_id = None;
            self.compare_active = false;
            return self.execute_weapon_swap(source_id, target_slot, loadout);
        }

        // Case 2: Completing a two-step Equipped -> Backpack weapon swap.
        if let Some(target_slot) = self.pending_equip_target_slot
            && self.focus == InventoryPanelFocus::Backpack
        {
            let Some(bp_idx) = self.selected_backpack_raw_index() else {
                self.pending_equip_target_slot = None;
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
            self.equipped_cursor = target_slot.min(MAX_LOADOUT_SLOTS - 1);
            return outcome;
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
                        if current_len < MAX_LOADOUT_SLOTS {
                            // Equip directly into the next open weapon slot!
                            let BackpackItem::Weapon { slot, mark, .. } = self.backpack.remove(bp_idx) else {
                                unreachable!();
                            };
                            let title = slot.formatted_title();
                            let lo = loadout.get_or_insert_with(PlayLoadout::empty);
                            let new_idx = lo.slots.len();
                            lo.slots.push(*slot);
                            if new_idx < MAX_LOADOUT_SLOTS {
                                self.equipped_weapon_marks[new_idx] = mark;
                            }
                            lo.select_slot(new_idx);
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
                            // All 4 weapon slots occupied -> stage two-step target slot pick on Equipped 0..4!
                            let active = loadout.as_ref().map_or(0, PlayLoadout::active_index).min(3);
                            self.pending_equip_source_id = Some(source_id);
                            self.focus = InventoryPanelFocus::Equipped;
                            self.equipped_cursor = active;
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
                            unreachable!();
                        };
                        let slot_idx = new_gear.slot.index();
                        let title = new_gear.title.clone();
                        let displaced = self.equipped_gear[slot_idx].replace(new_gear);
                        if let Some(old_gear) = displaced {
                            self.backpack.insert(bp_idx.min(self.backpack.len()), BackpackItem::Gear(old_gear));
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
                    let Some(lo) = loadout.as_mut() else {
                        return InventoryActionOutcome::default();
                    };
                    if slot_idx >= lo.slots.len() {
                        // Empty weapon slot: jump to backpack if there is a weapon to equip into it.
                        if self.backpack.iter().any(BackpackItem::is_weapon) {
                            self.focus = InventoryPanelFocus::Backpack;
                            self.clamp_backpack_cursor();
                        }
                        return InventoryActionOutcome::default();
                    }
                    if lo.active_index() != slot_idx {
                        let switched = lo.select_slot(slot_idx);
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
                        let removed = lo.slots.remove(slot_idx);
                        let mark = self.remove_equipped_weapon_mark(slot_idx);
                        if lo.active >= lo.slots.len() {
                            lo.active = lo.slots.len().saturating_sub(1);
                        }
                        let title = removed.formatted_title();
                        let id = self.alloc_id();
                        self.backpack.push(BackpackItem::Weapon {
                            id,
                            slot: Box::new(removed),
                            mark,
                        });
                        let msg = format!("UNEQUIPPED {title}");
                        self.set_toast(&msg, false);
                        return InventoryActionOutcome {
                            loadout_changed: true,
                            active_slot_changed: true,
                            gear_changed: false,
                            audio_cue: Some(WorldAudioCue::InventoryEquip),
                            toast: Some(msg),
                            is_error: false,
                        };
                    }
                    InventoryActionOutcome::default()
                } else if let Some(slot_kind) = GearSlotKind::from_index(self.equipped_cursor - MAX_LOADOUT_SLOTS) {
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
                    let removed = self.equipped_gear[slot_kind.index()].take().unwrap();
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
                } else {
                    InventoryActionOutcome::default()
                }
            }
        }
    }

    fn execute_weapon_swap(
        &mut self,
        source_id: u64,
        target_slot: usize,
        loadout: &mut Option<PlayLoadout>,
    ) -> InventoryActionOutcome {
        let Some(bp_idx) = self.backpack.iter().position(|item| item.id() == source_id) else {
            return InventoryActionOutcome::default();
        };
        if !self.backpack[bp_idx].is_weapon() {
            return InventoryActionOutcome::default();
        }
        let BackpackItem::Weapon { slot: incoming, mark: incoming_mark, .. } = self.backpack.remove(bp_idx) else {
            unreachable!();
        };
        let title = incoming.formatted_title();
        let lo = loadout.get_or_insert_with(PlayLoadout::empty);
        let slot_idx = target_slot.min(MAX_LOADOUT_SLOTS - 1);
        let active_changed;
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
        } else {
            let new_idx = lo.slots.len();
            lo.slots.push(*incoming);
            if new_idx < MAX_LOADOUT_SLOTS {
                self.equipped_weapon_marks[new_idx] = incoming_mark;
            }
            lo.select_slot(new_idx);
            active_changed = true;
        }
        self.clamp_backpack_cursor();
        let msg = format!("EQUIPPED {title} -> SLOT {}", slot_idx + 1);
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

    /// Drops the currently selected Backpack item (or equipped weapon if `loadout.len() > 1`, or equipped gear)
    /// and returns it so `PlayWorld` can spawn it in 3D space in front of Maya.
    pub fn drop_selected(&mut self, loadout: &mut Option<PlayLoadout>) -> Option<(DroppedInventoryItem, bool)> {
        if !self.open {
            return None;
        }
        self.pending_equip_source_id = None;
        self.pending_equip_target_slot = None;
        match self.focus {
            InventoryPanelFocus::Backpack => {
                let bp_idx = self.selected_backpack_raw_index()?;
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
                    let lo = loadout.as_mut()?;
                    if self.equipped_cursor >= lo.slots.len() {
                        return None;
                    }
                    if lo.slots.len() <= 1 {
                        self.set_toast("CANNOT DROP LAST WEAPON", true);
                        return None;
                    }
                    let idx = self.equipped_cursor;
                    let removed = lo.slots.remove(idx);
                    self.remove_equipped_weapon_mark(idx);
                    if idx < lo.active {
                        lo.active = lo.active.saturating_sub(1);
                    } else if lo.active >= lo.slots.len() {
                        lo.active = lo.slots.len().saturating_sub(1);
                    }
                    let dropped = DroppedInventoryItem::Weapon(Box::new(removed));
                    self.set_toast(format!("DROPPED {}", dropped.title()), false);
                    Some((dropped, true))
                } else if let Some(slot_kind) = GearSlotKind::from_index(self.equipped_cursor - MAX_LOADOUT_SLOTS) {
                    let removed = self.equipped_gear[slot_kind.index()].take()?;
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
    /// - If `loadout` has `< 4` equipped weapon slots, appends and selects it (`Ok(InventoryAddResult::Equipped)`).
    /// - Else if `backpack.len() < capacity`, stores it in the backpack (`Ok(InventoryAddResult::Backpack)`).
    /// - Else returns `Err(slot)` with toast `"BACKPACK FULL"`.
    pub fn add_weapon(
        &mut self,
        slot: LoadoutSlot,
        loadout: &mut Option<PlayLoadout>,
    ) -> Result<InventoryAddResult, LoadoutSlot> {
        let current_len = loadout.as_ref().map_or(0, PlayLoadout::len);
        if current_len < MAX_LOADOUT_SLOTS {
            let lo = loadout.get_or_insert_with(PlayLoadout::empty);
            let slot_index = lo.slots.len();
            lo.slots.push(slot);
            if slot_index < MAX_LOADOUT_SLOTS {
                self.equipped_weapon_marks[slot_index] = ItemMark::None;
            }
            lo.select_slot(slot_index);
            Ok(InventoryAddResult::Equipped { slot_index })
        } else if self.backpack.len() < self.capacity {
            let id = self.alloc_id();
            self.backpack.push(BackpackItem::Weapon {
                id,
                slot: Box::new(slot),
                mark: ItemMark::None,
            });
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
        self.clamp_backpack_cursor();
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
        removed
    }

    /// Returns indices into `self.backpack` filtered and sorted deterministically according to the active
    /// [`InventorySortMode`] (or compatible-weapons filter during an Equipped -> Backpack transfer).
    pub fn visible_backpack_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .backpack
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                if self.pending_equip_target_slot.is_some() {
                    return item.is_weapon().then_some(idx);
                }
                match self.sort_mode {
                    InventorySortMode::Types => item.is_weapon().then_some(idx),
                    InventorySortMode::Items => (!item.is_weapon()).then_some(idx),
                    InventorySortMode::All | InventorySortMode::Brands | InventorySortMode::Value => Some(idx),
                }
            })
            .collect();

        let effective_mode = if self.pending_equip_target_slot.is_some() {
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
        if visible.is_empty() {
            return None;
        }
        let cur = self.backpack_cursor.min(visible.len() - 1);
        visible.get(cur).copied()
    }

    fn clamp_backpack_cursor(&mut self) {
        let len = self.visible_backpack_indices().len();
        if len == 0 {
            self.backpack_cursor = 0;
            self.backpack_scroll = 0;
        } else {
            self.backpack_cursor = self.backpack_cursor.min(len - 1);
            self.sync_backpack_scroll(len);
        }
    }

    fn sync_backpack_scroll(&mut self, visible_len: usize) {
        if visible_len <= BACKPACK_VISIBLE_ROWS {
            self.backpack_scroll = 0;
            return;
        }
        if self.backpack_cursor < self.backpack_scroll {
            self.backpack_scroll = self.backpack_cursor;
        } else if self.backpack_cursor >= self.backpack_scroll + BACKPACK_VISIBLE_ROWS {
            self.backpack_scroll = self.backpack_cursor + 1 - BACKPACK_VISIBLE_ROWS;
        }
        let max_scroll = visible_len.saturating_sub(BACKPACK_VISIBLE_ROWS);
        self.backpack_scroll = self.backpack_scroll.min(max_scroll);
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
        for (i, gear_opt) in self.equipped_gear.iter().enumerate() {
            if let Some(gear) = gear_opt {
                equipped_gear[i] = Some(gear_card_view(gear, true, None));
            }
        }

        let effective_mode = if self.pending_equip_target_slot.is_some() {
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

        let backpack_cursor = if backpack_rows.is_empty() {
            0
        } else {
            self.backpack_cursor.min(backpack_rows.len() - 1)
        };
        let backpack_scroll = if backpack_rows.len() <= BACKPACK_VISIBLE_ROWS {
            0
        } else {
            self.backpack_scroll
                .min(backpack_rows.len().saturating_sub(BACKPACK_VISIBLE_ROWS))
        };

        // Determine selected card and optional compare partner (with per-stat CompareArrow deltas).
        let (mut selected_card, compare_card, pending_swap_label) = if let Some(source_id) =
            self.pending_equip_source_id
        {
            let source_card = self.backpack.iter().find(|i| i.id() == source_id).map(|item| match item {
                BackpackItem::Weapon { id, slot, mark } => weapon_card_view(*id, slot, *mark, false, false, None),
                BackpackItem::Gear(gear) => gear_card_view(gear, false, None),
            });
            let target_idx = self.equipped_cursor.min(3);
            let target_card = equipped_weapons[target_idx].clone();
            let label = source_card.as_ref().map(|c| {
                format!("SWAP {} -> WEAPON SLOT {}", c.title, target_idx + 1)
            });
            (source_card, target_card, label)
        } else if let Some(target_idx) = self.pending_equip_target_slot {
            let candidate = backpack_rows.get(backpack_cursor).cloned();
            let equipped = equipped_weapons.get(target_idx).and_then(Option::clone);
            let label = Some(format!("SELECT WEAPON FOR SLOT {}", target_idx + 1));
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
                    (sel, None, None)
                }
                InventoryPanelFocus::Backpack => {
                    let sel = backpack_rows.get(backpack_cursor).cloned();
                    let cmp = if self.compare_active {
                        sel.as_ref().and_then(|card| {
                            if let Some(gear_slot) = card.gear_slot {
                                equipped_gear[gear_slot.index()].clone()
                            } else {
                                equipped_weapons
                                    .get(active_slot_idx)
                                    .and_then(Option::clone)
                                    .or_else(|| equipped_weapons.iter().find_map(Option::clone))
                            }
                        })
                    } else {
                        None
                    };
                    (sel, cmp, None)
                }
            }
        };

        if let (Some(sel), Some(cmp)) = (selected_card.as_mut(), compare_card.as_ref()) {
            apply_stat_comparisons(sel, cmp);
        }

        // Highlight the ammo pool matching the selected weapon (or active weapon).
        let highlighted_family = selected_card
            .as_ref()
            .and_then(|c| c.weapon_family)
            .or_else(|| loadout.and_then(PlayLoadout::active_slot).map(|s| s.weapon_type));

        let ammo_pools = build_ammo_pool_views(ammo_reserves, ammo_caps, highlighted_family);

        Some(InventoryOverlayView {
            focus: self.focus,
            equipped_cursor: self.equipped_cursor.min(EQUIPPED_SLOT_COUNT - 1),
            backpack_cursor,
            backpack_scroll,
            sort_mode: self.sort_mode,
            compare_active: self.compare_active || self.pending_equip_source_id.is_some() || self.pending_equip_target_slot.is_some(),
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
        })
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
    );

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
    );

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
    );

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
    );

    [shield, grenade, class_mod, relic]
}

fn make_starter_backup_shield(level: u32, id: u64) -> GearItem {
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
}

fn make_starter_backup_grenade(level: u32, id: u64) -> GearItem {
    let lvl = level.clamp(1, 80);
    let dmg = 110.0 + f32::from(lvl as u16) * 29.0;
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
                rarity_rank(b.rarity_name())
                    .cmp(&rarity_rank(a.rarity_name()))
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
            cmp_ascii_ci(a.category_key(), b.category_key()).then_with(|| rarity_then_level(a, b))
        }
        InventorySortMode::Brands => {
            let left = a.manufacturer().trim();
            let right = b.manufacturer().trim();
            let left_present = !left.is_empty() && !left.eq_ignore_ascii_case("Unknown");
            let right_present = !right.is_empty() && !right.eq_ignore_ascii_case("Unknown");
            match (left_present, right_present) {
                (false, false) => rarity_then_level(a, b),
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (true, true) => cmp_ascii_ci(left, right).then_with(|| rarity_then_level(a, b)),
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
                Some("WEAPONS".to_string())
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
    stored.ceil() as f32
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
    stored.floor() as f32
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
    (floored / scale) as f32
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
    let dmg_rounded = card_round_ceil(ws.damage as f32);
    let pellets_u32 = ws
        .projectiles
        .filter(|p| p.is_finite() && *p > 1.5)
        .map(|p| p.round() as u32);
    let dmg_display = match pellets_u32 {
        Some(n) => format!("{}x{n}", fmt_f(f64::from(dmg_rounded), 0)),
        None => fmt_f(f64::from(dmg_rounded), 0),
    };

    let acc_rounded = card_round_half_up(accuracy_from_spread(ws.spread_degrees), 1);
    let fire_rate_raw = if ws.fire_interval.is_finite() && ws.fire_interval > 1e-4 {
        (1.0 / ws.fire_interval) as f32
    } else {
        0.0
    };
    let fire_rate_rounded = card_round_half_up(fire_rate_raw, 1);
    let reload_raw = ws.reload_time.unwrap_or(DEFAULT_RELOAD_TIME) as f32;
    let reload_rounded = card_round_half_up(reload_raw, 1);
    let mag_raw = ws.clip_size.unwrap_or(0).max(0) as f32;
    let mag_rounded = card_round_floor(mag_raw);

    let stats = vec![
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
        monetary_value: slot.monetary_value,
        mark,
        equipped,
        active_weapon,
        stats,
        flavor: None,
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
            let icon = match norm_key.as_str() {
                "capacity" => "shieldCapacity",
                "rechargerate" => "shieldRechargeRate",
                "rechargedelay" => "shieldRechargeDelay",
                "damage" | "ampdamage" => "weaponDamage",
                _ => "none",
            };
            InventoryStatRowView {
                key: norm_key,
                label: s.label.clone(),
                display: s.display.clone(),
                value: s.value,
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
        monetary_value: gear.monetary_value,
        mark: gear.mark,
        equipped,
        active_weapon: false,
        stats,
        flavor: gear.flavor.clone(),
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
) -> Vec<InventoryAmmoView> {
    let entries: [(&str, &str, Option<WeaponFamily>, i32, i32); 7] = [
        ("pistol", "Pistol", Some(WeaponFamily::Pistol), reserves[0], caps[0]),
        ("smg", "SMG", Some(WeaponFamily::Smg), reserves[1], caps[1]),
        ("ar", "Assault Rifle", Some(WeaponFamily::AssaultRifle), reserves[2], caps[2]),
        ("shotgun", "Shotgun", Some(WeaponFamily::Shotgun), reserves[3], caps[3]),
        ("sniper", "Sniper", Some(WeaponFamily::SniperRifle), reserves[4], caps[4]),
        ("launcher", "Launcher", Some(WeaponFamily::Launcher), reserves[5], caps[5]),
        ("grenade", "Grenades", None, DEFAULT_GRENADE_COUNT, DEFAULT_GRENADE_CAP),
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
