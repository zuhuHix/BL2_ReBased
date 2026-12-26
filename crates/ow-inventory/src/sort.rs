//! Owner: lane W6 (backpack sort, filter and category sub-headers).
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Clean-room port of `docs/verification/NATIVE_INVENTORY_SORT.md` (own-words notes written from local analysis of
//! the executable, installed script, and installed class defaults).
//!
//! **Every rule here is `UNVERIFIED` in the running game.** The only in-game reference recorded in
//! `NATIVE_INVENTORY_SORT.md` is the 2026-09-30 observation of the five PageDown modes (`ALL` -> `TYPES` -> `BRANDS`
//! -> `ITEMS` -> `VALUE` -> `ALL`), their headers, and weapon/brand ordering.
//!
//! **Scope (`ParityMode::Off`):** `ParityMode::Reference` carries no backpack-sort oracle (`src/` has no sort port).
//! Callers should invoke these helpers for `ParityMode::Off` backpack presentation; ties are resolved with a stable
//! sort preserving input (pickup) order as a documented host choice.
//!
//! **Total-order safety (`IST_Manufacturer`):** the native comparator returns `Equal` whenever either entry has no
//! manufacturer, which is non-transitive and can panic Rust's `slice::sort_by`. To guarantee zero panics and a strict
//! weak ordering, entries with a manufacturer sort before entries without one (documented host choice, `UNVERIFIED`).

use std::cmp::Ordering;

/// The record these rules follow.
pub const RECORD: &str = "docs/verification/NATIVE_INVENTORY_SORT.md";

/// The `ExpLevel` threshold below which the level tie-break `L` reports two items equal (`NATIVE_INVENTORY_SORT.md`
/// section 4; `UNVERIFIED` in game).
pub const LEVEL_TIE_BREAK_THRESHOLD: i32 = 51;

/// Sort comparator enum in `WillowGame.upk` order (`NATIVE_INVENTORY_SORT.md` section 2; `UNVERIFIED` in game).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SortType {
    EquippedThenMajorTypeThenRarityThenSubtype = 0,
    MajorTypeThenSubtypeThenRarity = 1,
    MajorTypeThenRarityThenSubtype = 2,
    Manufacturer = 3,
    ClassRequirementThenRarity = 4,
    Value = 5,
}

/// Filter enum in `WillowGame.upk` order (`NATIVE_INVENTORY_SORT.md` sections 2 & 5; `UNVERIFIED` in game).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FilterType {
    NoFilter = 0,
    FilterUncomparable = 1,
    FilterWeapons = 2,
    FilterNonWeapons = 3,
    FilterNonShields = 4,
    FilterNonGrenadeMods = 5,
    FilterNonClassMods = 6,
    FilterNonUpgrades = 7,
    FilterNonHealth = 8,
    FilterNonGenerics = 9,
}

/// Category (sub-header) enum in `WillowGame.upk` order (`NATIVE_INVENTORY_SORT.md` sections 2 & 6; `UNVERIFIED` in
/// game).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CategoryType {
    None = 0,
    InventoryType = 1,
    Manufacturers = 2,
    WeaponType = 3,
    ClassRequirement = 4,
    PersonalOrShop = 5,
    Equipped = 6,
}

/// One `SortFilterConfiguration` entry (`NATIVE_INVENTORY_SORT.md` section 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortFilterConfiguration {
    pub sort_type: SortType,
    pub filter_type: FilterType,
    pub category_type: CategoryType,
    pub title_key: &'static str,
}

/// The five stock backpack configurations read from `StatusMenuInventoryPanelGFxObject.BackpackSortConfigurations`
/// (`NATIVE_INVENTORY_SORT.md` section 2; cycle order observed 2026-09-30, details `UNVERIFIED`).
pub const STOCK_BACKPACK_SORTS: [SortFilterConfiguration; 5] = [
    SortFilterConfiguration {
        sort_type: SortType::MajorTypeThenRarityThenSubtype,
        filter_type: FilterType::NoFilter,
        category_type: CategoryType::InventoryType,
        title_key: "all",
    },
    SortFilterConfiguration {
        sort_type: SortType::MajorTypeThenSubtypeThenRarity,
        filter_type: FilterType::FilterNonWeapons,
        category_type: CategoryType::WeaponType,
        title_key: "types",
    },
    SortFilterConfiguration {
        sort_type: SortType::Manufacturer,
        filter_type: FilterType::NoFilter,
        category_type: CategoryType::Manufacturers,
        title_key: "manufacturers",
    },
    SortFilterConfiguration {
        sort_type: SortType::MajorTypeThenRarityThenSubtype,
        filter_type: FilterType::FilterWeapons,
        category_type: CategoryType::InventoryType,
        title_key: "items",
    },
    SortFilterConfiguration {
        sort_type: SortType::Value,
        filter_type: FilterType::NoFilter,
        category_type: CategoryType::None,
        title_key: "value",
    },
];

/// `WillowInventoryGFxMovie.GetNextSortConfiguration` wrap-around over a configuration list of length `len`
/// (`UNVERIFIED` in game for extreme deltas; safe for `len == 0`, `i32::MIN`, and `i32::MAX`).
pub fn next_sort_configuration(current: usize, delta: i32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let len_i = len as i128;
    let cur_i = (current % len) as i128;
    let next = (cur_i + i128::from(delta)).rem_euclid(len_i);
    next as usize
}

/// Plain-data inventory entry snapshot read by the sort comparators, filters, and category headers
/// (`NATIVE_INVENTORY_SORT.md` section 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortItem {
    /// Stable caller-assigned identifier (e.g., object handle id or slot id).
    pub id: u64,
    /// True for an empty placeholder slot (always sorts after real items and has no header).
    pub is_empty: bool,
    /// `Inventory.bReadied`.
    pub is_readied: bool,
    /// True iff the object is a `WillowWeapon`.
    pub is_weapon: bool,
    /// True iff the weapon passes the `IMissionInventory` mission-weapon test.
    pub is_mission_weapon: bool,
    /// Integer `RarityLevel` (not the colour tier).
    pub rarity_level: i32,
    /// `IBalancedActor.GetExpLevel()`.
    pub exp_level: i32,
    /// `GetCategoryKey()` (e.g., `"pistol"`, `"ar"`, `"smg"`, `"artifact"`, `"comm"`, `"mod"`, `"shield"`).
    pub category_key: String,
    /// `GetZippyFrame()` (name `"None"` sorts first when category keys tie on non-weapons).
    pub zippy_frame: String,
    /// Localised manufacturer display name, or `None` when the item has no manufacturer.
    pub manufacturer_name: Option<String>,
    /// `GetManufacturerGradeIndex()`.
    pub manufacturer_grade: i32,
    /// Stored `MonetaryValue` (no quantity factor).
    pub monetary_value: i64,
    /// Index of the item's class requirement in the global list, if any.
    pub class_requirement_index: Option<usize>,
    /// Optional comparable slot key used by `FilterType::FilterUncomparable`.
    pub comparable_slot: Option<String>,
    /// True when the entry belongs to a vendor shop list (`CategoryType::PersonalOrShop`).
    pub is_shop_item: bool,
}

impl Default for SortItem {
    fn default() -> Self {
        SortItem {
            id: 0,
            is_empty: false,
            is_readied: false,
            is_weapon: false,
            is_mission_weapon: false,
            rarity_level: 0,
            exp_level: 1,
            category_key: String::new(),
            zippy_frame: "None".to_string(),
            manufacturer_name: None,
            manufacturer_grade: 0,
            monetary_value: 0,
            class_requirement_index: None,
            comparable_slot: None,
            is_shop_item: false,
        }
    }
}

/// One row emitted by [`apply_sort_configuration`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SortedRow {
    Header { key: String, label: String },
    Item { index: usize, id: u64 },
}

/// Case-insensitive ASCII comparison (`NATIVE_INVENTORY_SORT.md` sections 4.1–4.3).
fn cmp_ascii_ci(a: &str, b: &str) -> Ordering {
    let mut ia = a.bytes().map(|c| c.to_ascii_lowercase());
    let mut ib = b.bytes().map(|c| c.to_ascii_lowercase());
    loop {
        match (ia.next(), ib.next()) {
            (Some(x), Some(y)) => match x.cmp(&y) {
                Ordering::Equal => continue,
                ord => return ord,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

/// Level tie-break `L` (`NATIVE_INVENTORY_SORT.md` section 4; `UNVERIFIED` in game):
/// if both items are below 51 they compare equal; otherwise higher `exp_level` sorts first.
pub fn level_tie_break(a: &SortItem, b: &SortItem) -> Ordering {
    if a.exp_level < LEVEL_TIE_BREAK_THRESHOLD && b.exp_level < LEVEL_TIE_BREAK_THRESHOLD {
        Ordering::Equal
    } else {
        b.exp_level.cmp(&a.exp_level)
    }
}

/// Rarity-then-level `R` (`NATIVE_INVENTORY_SORT.md` section 4; `UNVERIFIED` in game):
/// higher `rarity_level` first, then [`level_tie_break`].
pub fn rarity_then_level(a: &SortItem, b: &SortItem) -> Ordering {
    b.rarity_level
        .cmp(&a.rarity_level)
        .then_with(|| level_tie_break(a, b))
}

fn cmp_zippy_frame(a: &str, b: &str) -> Ordering {
    let a_none = a.eq_ignore_ascii_case("None");
    let b_none = b.eq_ignore_ascii_case("None");
    match (a_none, b_none) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => Ordering::Equal,
        (false, false) => cmp_ascii_ci(a, b),
    }
}

/// `IST_MajorTypeThenRarityThenSubtype` body after the equipped clause (`NATIVE_INVENTORY_SORT.md` section 4.1;
/// `UNVERIFIED` in game).
///
/// **Total-order safety (`UNVERIFIED` host choice):** the native code gates `level_tie_break` behind equal category
/// keys, which is non-transitive for weapons with `exp_level >= 51` at equal rarity (`pistol@60 == smg@55`,
/// `smg@55 == pistol@52`, yet `pistol@60 < pistol@52`) and violates Rust's `slice::sort_by` contract. Calling
/// `level_tie_break` unconditionally preserves the "do not sort by weapon type name" property while defining a true
/// total preorder `(-rarity_level, -max(exp_level, 50))` matching the native for all level 1–50 gear.
fn cmp_major_rarity_subtype_body(a: &SortItem, b: &SortItem) -> Ordering {
    match (a.is_weapon, b.is_weapon) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => b
            .is_mission_weapon
            .cmp(&a.is_mission_weapon)
            .then_with(|| rarity_then_level(a, b)),
        (false, false) => cmp_ascii_ci(&a.category_key, &b.category_key)
            .then_with(|| cmp_zippy_frame(&a.zippy_frame, &b.zippy_frame))
            .then_with(|| rarity_then_level(a, b)),
    }
}

/// Compares two entries for `sort_type` (`NATIVE_INVENTORY_SORT.md` section 4; `UNVERIFIED` in game).
/// Guaranteed to define a strict weak ordering so callers may pass it directly to `slice::sort_by` without panicking.
pub fn compare_items(a: &SortItem, b: &SortItem, sort_type: SortType) -> Ordering {
    match (a.is_empty, b.is_empty) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }

    match sort_type {
        SortType::Value => b.monetary_value.cmp(&a.monetary_value),
        SortType::EquippedThenMajorTypeThenRarityThenSubtype => b
            .is_readied
            .cmp(&a.is_readied)
            .then_with(|| cmp_major_rarity_subtype_body(a, b)),
        SortType::MajorTypeThenRarityThenSubtype => a
            .is_readied
            .cmp(&b.is_readied)
            .then_with(|| cmp_major_rarity_subtype_body(a, b)),
        SortType::MajorTypeThenSubtypeThenRarity => a
            .is_readied
            .cmp(&b.is_readied)
            .then_with(|| match (a.is_weapon, b.is_weapon) {
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (true, true) => b
                    .is_mission_weapon
                    .cmp(&a.is_mission_weapon)
                    .then_with(|| cmp_ascii_ci(&a.category_key, &b.category_key))
                    .then_with(|| rarity_then_level(a, b)),
                (false, false) => cmp_ascii_ci(&a.category_key, &b.category_key)
                    .then_with(|| rarity_then_level(a, b)),
            }),
        SortType::Manufacturer => a.is_readied.cmp(&b.is_readied).then_with(|| {
            // Host total-order safety (UNVERIFIED): native returns Equal when either item lacks a manufacturer,
            // which is non-transitive. Ordering present manufacturers before missing ones preserves strict weak
            // ordering and keeps slice::sort_by panic-free.
            match (a.manufacturer_name.as_deref(), b.manufacturer_name.as_deref()) {
                (Some(ma), Some(mb)) => cmp_ascii_ci(ma, mb)
                    .then_with(|| a.manufacturer_grade.cmp(&b.manufacturer_grade))
                    .then_with(|| rarity_then_level(a, b)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => rarity_then_level(a, b),
            }
        }),
        SortType::ClassRequirementThenRarity => a.is_readied.cmp(&b.is_readied).then_with(|| {
            match (a.class_requirement_index, b.class_requirement_index) {
                (Some(ia), Some(ib)) => ia.cmp(&ib).then_with(|| rarity_then_level(a, b)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => rarity_then_level(a, b),
            }
        }),
    }
}

/// Returns `true` when `filter` hides `item` (`NATIVE_INVENTORY_SORT.md` section 5; `UNVERIFIED` in game).
/// For `FilterUncomparable`, only items matching `compared_slot` (case-insensitively) stay visible when a slot is
/// supplied.
pub fn is_filtered_out(
    item: &SortItem,
    filter: FilterType,
    compared_slot: Option<&str>,
) -> bool {
    if item.is_empty {
        return true;
    }
    match filter {
        FilterType::NoFilter => false,
        FilterType::FilterWeapons => item.is_weapon,
        FilterType::FilterNonWeapons => !item.is_weapon,
        FilterType::FilterUncomparable => match compared_slot {
            Some(slot) if !slot.is_empty() => item
                .comparable_slot
                .as_deref()
                .is_none_or(|s| !s.eq_ignore_ascii_case(slot)),
            _ => false,
        },
        FilterType::FilterNonShields => !item.category_key.eq_ignore_ascii_case("shield"),
        FilterType::FilterNonGrenadeMods => !item.category_key.eq_ignore_ascii_case("mod"),
        FilterType::FilterNonClassMods => !item.category_key.eq_ignore_ascii_case("comm"),
        FilterType::FilterNonUpgrades => !item.category_key.eq_ignore_ascii_case("sdu"),
        FilterType::FilterNonHealth => !item.category_key.eq_ignore_ascii_case("health"),
        // UNVERIFIED: exact generic predicate not read from native code.
        FilterType::FilterNonGenerics => item.is_weapon,
    }
}

/// Fallback uppercase label for a `[CategoryLabels]` key (`NATIVE_INVENTORY_SORT.md` sections 3 & 6; `UNVERIFIED`
/// where not observed in game).
pub fn category_label(key: &str) -> String {
    match key.to_ascii_lowercase().as_str() {
        "equipped" => "EQUIPPED".to_string(),
        "weapon" => "WEAPONS".to_string(),
        "missionweapon" => "MISSION WEAPONS".to_string(),
        "ar" => "ASSAULT RIFLES".to_string(),
        "pistol" | "repeater" | "revolver" => "PISTOLS".to_string(),
        "rocket" => "ROCKET LAUNCHERS".to_string(),
        "shotgun" => "SHOTGUNS".to_string(),
        "smg" => "SUB-MACHINE GUNS".to_string(),
        "sniper" => "SNIPER RIFLES".to_string(),
        "artifact" => "RELICS".to_string(),
        "comm" => "CLASS MODS".to_string(),
        "mod" => "GRENADE MODS".to_string(),
        "shield" => "SHIELDS".to_string(),
        "health" => "MED KITS".to_string(),
        "sdu" => "UPGRADES".to_string(),
        "ammo" => "AMMO".to_string(),
        "grenade" => "GRENADES".to_string(),
        "elemental" => "ELEMENTAL ARTIFACTS".to_string(),
        "shop" => "SHOP".to_string(),
        "personal" => "PERSONAL".to_string(),
        "backpack" => "BACKPACK".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

/// Returns `(category_key, display_label)` for `item`'s sub-header under `category`, or `None` when the entry has no
/// header (`NATIVE_INVENTORY_SORT.md` section 6; `UNVERIFIED` in game).
pub fn category_header(item: &SortItem, category: CategoryType) -> Option<(String, String)> {
    if item.is_empty {
        return None;
    }
    match category {
        CategoryType::None => None,
        CategoryType::InventoryType => {
            let key = if item.is_readied {
                "equipped".to_string()
            } else if item.is_weapon {
                if item.is_mission_weapon {
                    "missionweapon".to_string()
                } else {
                    "weapon".to_string()
                }
            } else {
                item.category_key.to_ascii_lowercase()
            };
            let label = category_label(&key);
            Some((key, label))
        }
        CategoryType::WeaponType => {
            let key = if item.is_readied {
                "equipped".to_string()
            } else {
                item.category_key.to_ascii_lowercase()
            };
            let label = category_label(&key);
            Some((key, label))
        }
        CategoryType::Manufacturers => {
            if item.is_readied {
                Some(("equipped".to_string(), "EQUIPPED".to_string()))
            } else {
                let name = item.manufacturer_name.as_deref()?;
                if name.is_empty() {
                    None
                } else {
                    Some((name.to_ascii_lowercase(), name.to_string()))
                }
            }
        }
        CategoryType::ClassRequirement => item
            .class_requirement_index
            .map(|idx| (format!("class_{idx}"), format!("CLASS {idx}"))),
        CategoryType::PersonalOrShop => {
            let key = if item.is_shop_item {
                "shop"
            } else {
                "personal"
            };
            let label = category_label(key);
            Some((key.to_string(), label))
        }
        CategoryType::Equipped => {
            let key = if item.is_readied {
                "equipped"
            } else {
                "backpack"
            };
            let label = category_label(key);
            Some((key.to_string(), label))
        }
    }
}

/// Applies `config` in the native order (`NATIVE_INVENTORY_SORT.md` section 1): sort (stably, preserving pickup order
/// for ties), hide filtered entries, and emit a [`SortedRow::Header`] before the first visible entry (when it has one)
/// and whenever the header key changes from the previous visible entry.
pub fn apply_sort_configuration(
    items: &[SortItem],
    config: &SortFilterConfiguration,
    compared_slot: Option<&str>,
) -> Vec<SortedRow> {
    let mut indices: Vec<usize> = (0..items.len()).collect();
    indices.sort_by(|&ia, &ib| compare_items(&items[ia], &items[ib], config.sort_type));

    let mut rows = Vec::with_capacity(indices.len());
    let mut last_header_key: Option<String> = None;

    for idx in indices {
        let item = &items[idx];
        if is_filtered_out(item, config.filter_type, compared_slot) {
            continue;
        }
        if let Some((key, label)) = category_header(item, config.category_type)
            && last_header_key.as_deref() != Some(key.as_str())
        {
            last_header_key = Some(key.clone());
            rows.push(SortedRow::Header { key, label });
        }
        rows.push(SortedRow::Item {
            index: idx,
            id: item.id,
        });
    }

    rows
}
