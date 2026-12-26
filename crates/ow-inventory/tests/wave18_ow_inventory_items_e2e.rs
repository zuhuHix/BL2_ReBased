//! Wave 18 #2 synthetic end-to-end tests for `ow-inventory` (sort, navigation, backpack capacity, equip/swap, ammo)
//! and `ow-items` (part selection, grade/manufacturer weight finite guards, pick, value, rarity, Reference parity).
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! All values are synthetic invented fixtures (AGENTS.md rule 9). Rules marked `UNVERIFIED` stay unverified in the
//! running game; passing tests confirm host behavior only.

use std::cmp::Ordering;
use std::path::PathBuf;

use ow_core::ParityMode;
use ow_core::rand::CrtRand;
use ow_inventory::manager::{
    EQUIPMENT_SLOTS, MIN_INVENTORY_SIZE, SwapOutcome, can_add_unreadied, consume_ammo,
    equip_or_swap_gear_slot, equip_or_swap_weapon_slot, free_backpack_slots, plan_backpack_pickup,
    stored_inventory_size, unequip_weapon_slot,
};
use ow_inventory::navigation::{
    EntryKind, MoveOutcome, clamp_to_source, first_source_index, last_source_index, move_delta,
    move_from_rows, page_delta, wrap_sort_index,
};
use ow_inventory::sort::{
    CategoryType, FilterType, STOCK_BACKPACK_SORTS, SortItem, SortType, SortedRow,
    apply_sort_configuration, category_header, compare_items, is_filtered_out, level_tie_break,
    next_sort_configuration,
};
use ow_items::candidates::{expand, manufacturer_options, part_candidates, pick_candidate};
use ow_items::merge::RollData;
use ow_items::pick::{MIN_WEIGHT, candidates as pick_candidates, pick};
use ow_items::rarity::{NAME_PARTS_IN_RARITY, rarity};
use ow_items::registry::{CensusInput, Pv};
use ow_items::stats::reads_tag_streams;
use ow_items::value::{part_value_total, sale_value_cap};

fn pv_map(entries: Vec<(&str, Pv)>) -> Pv {
    Pv::Map(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn pv_str(s: &str) -> Pv {
    Pv::Str(s.to_string())
}

fn weapon(
    id: u64,
    category_key: &str,
    rarity_level: i32,
    exp_level: i32,
    mission: bool,
    maker: Option<&str>,
    grade: i32,
    value: i64,
) -> SortItem {
    SortItem {
        id,
        is_empty: false,
        is_readied: false,
        is_weapon: true,
        is_mission_weapon: mission,
        rarity_level,
        exp_level,
        category_key: category_key.to_string(),
        zippy_frame: category_key.to_string(),
        manufacturer_name: maker.map(str::to_string),
        manufacturer_grade: grade,
        monetary_value: value,
        class_requirement_index: None,
        comparable_slot: Some("weapon".to_string()),
        is_shop_item: false,
    }
}

fn gear(
    id: u64,
    category_key: &str,
    zippy_frame: &str,
    rarity_level: i32,
    exp_level: i32,
    maker: Option<&str>,
    grade: i32,
    value: i64,
) -> SortItem {
    SortItem {
        id,
        is_empty: false,
        is_readied: false,
        is_weapon: false,
        is_mission_weapon: false,
        rarity_level,
        exp_level,
        category_key: category_key.to_string(),
        zippy_frame: zippy_frame.to_string(),
        manufacturer_name: maker.map(str::to_string),
        manufacturer_grade: grade,
        monetary_value: value,
        class_requirement_index: None,
        comparable_slot: Some(category_key.to_string()),
        is_shop_item: false,
    }
}

fn empty_slot(id: u64) -> SortItem {
    SortItem {
        id,
        is_empty: true,
        ..SortItem::default()
    }
}

fn sample_backpack() -> Vec<SortItem> {
    vec![
        gear(1, "comm", "None", 3, 12, Some("Tediore"), 1, 250),
        weapon(2, "smg", 4, 15, false, Some("Dahl"), 2, 420),
        weapon(3, "ar", 2, 10, false, Some("Jakobs"), 0, 180),
        gear(4, "artifact", "elem", 3, 12, Some("Anshin"), 1, 300),
        weapon(5, "pistol", 1, 5, true, Some("Hyperion"), 0, 95),
        gear(6, "shield", "None", 5, 20, None, 0, 610),
        empty_slot(99),
    ]
}

fn header_labels(rows: &[SortedRow]) -> Vec<&str> {
    rows.iter()
        .filter_map(|r| match r {
            SortedRow::Header { label, .. } => Some(label.as_str()),
            SortedRow::Item { .. } => None,
        })
        .collect()
}

fn item_ids(rows: &[SortedRow]) -> Vec<u64> {
    rows.iter()
        .filter_map(|r| match r {
            SortedRow::Item { id, .. } => Some(*id),
            SortedRow::Header { .. } => None,
        })
        .collect()
}

#[test]
fn stock_backpack_sort_modes_and_headers_round_trip() {
    let items = sample_backpack();

    // 0: ALL — mission weapon first, then weapons by rarity desc, then non-weapons by category key asc; empty dropped.
    let all = apply_sort_configuration(&items, &STOCK_BACKPACK_SORTS[0], None);
    assert_eq!(
        header_labels(&all),
        vec!["MISSION WEAPONS", "WEAPONS", "RELICS", "CLASS MODS", "SHIELDS"]
    );
    assert_eq!(item_ids(&all), vec![5, 2, 3, 4, 1, 6]);

    // 1: TYPES — weapons only, mission first, then ar before smg.
    let types = apply_sort_configuration(&items, &STOCK_BACKPACK_SORTS[1], None);
    assert_eq!(
        header_labels(&types),
        vec!["PISTOLS", "ASSAULT RIFLES", "SUB-MACHINE GUNS"]
    );
    assert_eq!(item_ids(&types), vec![5, 3, 2]);

    // 2: BRANDS — alphabetical manufacturers, missing-manufacturer entry sorted last with NO header (never panics).
    let brands = apply_sort_configuration(&items, &STOCK_BACKPACK_SORTS[2], None);
    assert_eq!(
        header_labels(&brands),
        vec!["Anshin", "Dahl", "Hyperion", "Jakobs", "Tediore"]
    );
    assert_eq!(item_ids(&brands), vec![4, 2, 5, 3, 1, 6]);

    // 3: ITEMS — non-weapons only.
    let non_weapons = apply_sort_configuration(&items, &STOCK_BACKPACK_SORTS[3], None);
    assert_eq!(
        header_labels(&non_weapons),
        vec!["RELICS", "CLASS MODS", "SHIELDS"]
    );
    assert_eq!(item_ids(&non_weapons), vec![4, 1, 6]);

    // 4: VALUE — headerless, highest MonetaryValue first.
    let by_value = apply_sort_configuration(&items, &STOCK_BACKPACK_SORTS[4], None);
    assert!(header_labels(&by_value).is_empty());
    assert_eq!(item_ids(&by_value), vec![6, 2, 4, 1, 3, 5]);
}

#[test]
fn sort_comparators_enforce_level_threshold_strict_weak_order_and_filters() {
    // Level tie-break L: both below 51 => Equal; once one reaches >= 51, higher level first.
    let a = weapon(1, "pistol", 3, 20, false, None, 0, 100);
    let b = weapon(2, "pistol", 3, 50, false, None, 0, 100);
    let c = weapon(3, "pistol", 3, 51, false, None, 0, 100);
    assert_eq!(level_tie_break(&a, &b), Ordering::Equal);
    assert_eq!(level_tie_break(&c, &b), Ordering::Less);
    assert_eq!(level_tie_break(&b, &c), Ordering::Greater);

    // ALL equal-rarity weapons: level 1-50 weapons of different types stay Equal (do not sort by type name).
    let w_smg_low = weapon(10, "smg", 3, 40, false, None, 0, 100);
    let w_ar_low = weapon(11, "ar", 3, 10, false, None, 0, 100);
    assert_eq!(
        compare_items(&w_smg_low, &w_ar_low, SortType::MajorTypeThenRarityThenSubtype),
        Ordering::Equal
    );

    // Regression (#620): strict weak ordering for weapons with exp_level >= 51 at equal rarity.
    let wa = weapon(21, "pistol", 2, 60, false, None, 0, 100);
    let wb = weapon(22, "smg", 2, 55, false, None, 0, 100);
    let wc = weapon(23, "pistol", 2, 52, false, None, 0, 100);
    assert_eq!(compare_items(&wa, &wb, SortType::MajorTypeThenRarityThenSubtype), Ordering::Less);
    assert_eq!(compare_items(&wb, &wc, SortType::MajorTypeThenRarityThenSubtype), Ordering::Less);
    assert_eq!(compare_items(&wa, &wc, SortType::MajorTypeThenRarityThenSubtype), Ordering::Less);
    // Antisymmetry and transitivity across all 3 items, and panic-free slice::sort_by over all 6 permutations.
    let triple = [wa, wb, wc];
    for x in &triple {
        assert_eq!(compare_items(x, x, SortType::MajorTypeThenRarityThenSubtype), Ordering::Equal);
        for y in &triple {
            let xy = compare_items(x, y, SortType::MajorTypeThenRarityThenSubtype);
            let yx = compare_items(y, x, SortType::MajorTypeThenRarityThenSubtype);
            assert_eq!(xy, yx.reverse());
            for z in &triple {
                let yz = compare_items(y, z, SortType::MajorTypeThenRarityThenSubtype);
                let xz = compare_items(x, z, SortType::MajorTypeThenRarityThenSubtype);
                if xy == Ordering::Less && yz == Ordering::Less {
                    assert_eq!(xz, Ordering::Less);
                }
                if xy == Ordering::Equal && yz == Ordering::Equal {
                    assert_eq!(xz, Ordering::Equal);
                }
            }
        }
    }
    for perm in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let mut v = vec![triple[perm[0]].clone(), triple[perm[1]].clone(), triple[perm[2]].clone()];
        v.sort_by(|x, y| compare_items(x, y, SortType::MajorTypeThenRarityThenSubtype));
        let ids: Vec<u64> = v.iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![21, 22, 23]);
    }

    // Empty entries always sort after real entries.
    let empty = empty_slot(99);
    assert_eq!(
        compare_items(&a, &empty, SortType::Value),
        Ordering::Less
    );
    assert_eq!(
        compare_items(&empty, &empty, SortType::Manufacturer),
        Ordering::Equal
    );

    // Non-transitive native Manufacturer edge case is made strictly transitive so sorting never panics.
    let mut mixed = vec![
        gear(1, "shield", "None", 1, 1, None, 0, 10),
        gear(2, "shield", "None", 1, 1, Some("Zed"), 0, 10),
        gear(3, "shield", "None", 1, 1, None, 0, 20),
        gear(4, "shield", "None", 1, 1, Some("Alpha"), 2, 10),
        gear(5, "shield", "None", 1, 1, Some("Alpha"), 1, 10),
    ];
    mixed.sort_by(|x, y| compare_items(x, y, SortType::Manufacturer));
    let ids: Vec<u64> = mixed.iter().map(|i| i.id).collect();
    assert_eq!(ids, vec![5, 4, 2, 1, 3]);

    // Filters: uncomparable & shield-only.
    let shield = gear(7, "shield", "None", 2, 5, Some("Pangolin"), 0, 50);
    assert!(!is_filtered_out(&shield, FilterType::FilterNonShields, None));
    assert!(is_filtered_out(&a, FilterType::FilterNonShields, None));
    assert!(!is_filtered_out(&shield, FilterType::FilterUncomparable, Some("shield")));
    assert!(is_filtered_out(&a, FilterType::FilterUncomparable, Some("shield")));

    // Extra category header modes: Equipped, PersonalOrShop, ClassRequirement.
    let mut readied = shield.clone();
    readied.is_readied = true;
    readied.is_shop_item = true;
    readied.class_requirement_index = Some(2);
    assert_eq!(
        category_header(&readied, CategoryType::Equipped),
        Some(("equipped".to_string(), "EQUIPPED".to_string()))
    );
    assert_eq!(
        category_header(&readied, CategoryType::PersonalOrShop),
        Some(("shop".to_string(), "SHOP".to_string()))
    );
    assert_eq!(
        category_header(&readied, CategoryType::ClassRequirement),
        Some(("class_2".to_string(), "CLASS 2".to_string()))
    );
    assert_eq!(category_header(&empty, CategoryType::InventoryType), None);

    // Sort configuration wrap-around handles extreme deltas and len == 0.
    assert_eq!(next_sort_configuration(0, -1, 5), 4);
    assert_eq!(next_sort_configuration(4, 1, 5), 0);
    assert_eq!(next_sort_configuration(0, 0, 0), 0);
    assert!(next_sort_configuration(2, i32::MIN, 5) < 5);
    assert!(next_sort_configuration(2, i32::MAX, 5) < 5);
    assert_eq!(wrap_sort_index(0, -1, 5), 4);
}

#[test]
fn navigation_skips_headers_wraps_clamps_and_handles_extremes() {
    let items = sample_backpack();
    let rows = apply_sort_configuration(&items, &STOCK_BACKPACK_SORTS[0], None);

    // Row 0 is header "MISSION WEAPONS", row 1 is item 5.
    assert_eq!(move_from_rows(&rows, 0, 0, true), MoveOutcome::Unchanged { index: 1, steps: 0 });
    // Moving forward from row 1 lands on row 3 (skipping header "WEAPONS" at row 2).
    assert_eq!(move_from_rows(&rows, 1, 1, true), MoveOutcome::Moved { index: 3, steps: 1 });
    // Wrapping backward from first item lands on last item (shield at row 10).
    let last_idx = rows.len() - 1;
    assert_eq!(
        move_from_rows(&rows, -1, 1, true),
        MoveOutcome::Moved {
            index: last_idx,
            steps: 1
        }
    );
    // Clamping backward from first item stays at row 1.
    assert_eq!(
        move_from_rows(&rows, -5, 1, false),
        MoveOutcome::Unchanged { index: 1, steps: 0 }
    );

    // Empty and all-header lists report NoSelectable / None.
    assert_eq!(first_source_index(&[]), None);
    assert_eq!(last_source_index(&[]), None);
    let headers_only = [EntryKind::Header, EntryKind::Empty];
    assert_eq!(clamp_to_source(&headers_only, 0), None);
    assert_eq!(move_delta(&headers_only, 1, 0, true), MoveOutcome::NoSelectable);

    // Mixed list with page_delta and extreme i32 deltas (zero panics).
    let mixed = [
        EntryKind::Header,
        EntryKind::Source,
        EntryKind::Source,
        EntryKind::Header,
        EntryKind::Source,
        EntryKind::Empty,
    ];
    assert_eq!(first_source_index(&mixed), Some(1));
    assert_eq!(last_source_index(&mixed), Some(4));
    assert_eq!(clamp_to_source(&mixed, 5), Some(4));
    assert_eq!(page_delta(&mixed, 1, 2, 1, false), MoveOutcome::Moved { index: 4, steps: 2 });
    assert!(move_delta(&mixed, i32::MIN, 2, true).index().is_some());
    assert!(move_delta(&mixed, i32::MAX, 2, true).index().is_some());
    assert_eq!(move_delta(&mixed, i32::MAX, 1, false), MoveOutcome::Moved { index: 4, steps: 2 });
    assert_eq!(move_delta(&mixed, i32::MIN, 4, false), MoveOutcome::Moved { index: 1, steps: 2 });
}

#[test]
fn backpack_capacity_equip_swap_and_ammo_consumption() {
    assert_eq!(stored_inventory_size(4, false), MIN_INVENTORY_SIZE);
    assert_eq!(stored_inventory_size(4, true), 4);
    assert_eq!(free_backpack_slots(10, 12), 2);
    assert_eq!(free_backpack_slots(15, 12), 0);
    assert_eq!(free_backpack_slots(-5, 12), 12);
    assert_eq!(free_backpack_slots(0, -10), 0);
    assert!(can_add_unreadied(11, 12));
    assert!(!can_add_unreadied(12, 12));

    assert_eq!(plan_backpack_pickup(10, 12, 5), (2, 3));
    assert_eq!(plan_backpack_pickup(12, 12, 1), (0, 1));
    assert_eq!(plan_backpack_pickup(10, 12, -3), (0, 0));
    assert_eq!(plan_backpack_pickup(i32::MIN, i32::MAX, i32::MAX), (i32::MAX, 0));

    // Ammo consumption: exact, all-or-nothing, partial, negative, and reserve zero.
    assert_eq!(consume_ammo(10, 4, false), (6, 4));
    assert_eq!(consume_ammo(3, 4, false), (3, 0));
    assert_eq!(consume_ammo(3, 4, true), (0, 3));
    assert_eq!(consume_ammo(-2, 4, true), (0, 0));
    assert_eq!(consume_ammo(10, -5, true), (10, 0));

    // Weapon slots: only first 2 unlocked initially; swapping works even when backpack is full.
    let mut weapons: [Option<&str>; 4] = [Some("StarterPistol"), None, None, None];
    let mut backpack_count = 12;
    let backpack_max = 12;
    assert_eq!(
        equip_or_swap_weapon_slot(&mut weapons, 2, 2, "LockedSMG"),
        SwapOutcome::RejectedSlot
    );
    assert_eq!(
        equip_or_swap_weapon_slot(&mut weapons, 0, 0, "ZeroReady"),
        SwapOutcome::RejectedSlot
    );
    assert_eq!(
        equip_or_swap_weapon_slot(&mut weapons, 0, 2, "NewPistol"),
        SwapOutcome::Equipped {
            replaced: Some("StarterPistol")
        }
    );
    assert_eq!(
        equip_or_swap_weapon_slot(&mut weapons, 1, 2, "Shotgun"),
        SwapOutcome::Equipped { replaced: None }
    );
    // Unequip rejected when backpack is full.
    assert_eq!(
        unequip_weapon_slot(&mut weapons, 1, &mut backpack_count, backpack_max),
        SwapOutcome::RejectedFull
    );
    // Unequip succeeds once capacity opens.
    backpack_count = 11;
    assert_eq!(
        unequip_weapon_slot(&mut weapons, 1, &mut backpack_count, backpack_max),
        SwapOutcome::Equipped {
            replaced: Some("Shotgun")
        }
    );
    assert_eq!(backpack_count, 12);
    assert_eq!(
        unequip_weapon_slot(&mut weapons, 9, &mut backpack_count, backpack_max),
        SwapOutcome::RejectedSlot
    );

    // Gear slots: 0..EQUIPMENT_SLOTS valid, 4 rejected.
    let mut gear_slots: [Option<&str>; EQUIPMENT_SLOTS as usize] = [None; EQUIPMENT_SLOTS as usize];
    assert_eq!(
        equip_or_swap_gear_slot(&mut gear_slots, 0, "ShieldA"),
        SwapOutcome::Equipped { replaced: None }
    );
    assert_eq!(
        equip_or_swap_gear_slot(&mut gear_slots, 0, "ShieldB"),
        SwapOutcome::Equipped {
            replaced: Some("ShieldA")
        }
    );
    assert_eq!(
        equip_or_swap_gear_slot(&mut gear_slots, EQUIPMENT_SLOTS, "Invalid"),
        SwapOutcome::RejectedSlot
    );
}

#[test]
fn ow_items_finite_guards_pick_value_rarity_and_reference_parity() {
    // Reference mode still reads tag streams; Off mode does not.
    assert!(reads_tag_streams(ParityMode::Reference));
    assert!(!reads_tag_streams(ParityMode::Off));

    // Non-finite weights (NaN, +Inf, -Inf) are excluded by pick::candidates and draw nothing when none remain.
    let kept = pick_candidates([
        ("nan", Some(f64::NAN)),
        ("pinf", Some(f64::INFINITY)),
        ("ninf", Some(f64::NEG_INFINITY)),
        ("tiny", Some(MIN_WEIGHT)),
        ("good", Some(2.5)),
    ]);
    assert_eq!(kept, vec![("good", 2.5)]);

    let mut rng = CrtRand::new(42);
    let before = rng.clone();
    let empty_pick = pick(
        [
            ("nan", Some(f64::NAN)),
            ("pinf", Some(f64::INFINITY)),
            ("zero", Some(0.0)),
        ],
        &mut rng,
    );
    assert_eq!(empty_pick.choice, None);
    assert_eq!(rng, before, "RNG must not advance when all weights are non-finite or zero");

    // Off-mode expand with poisoned spawn_probability never panics or leaks non-finite weights.
    let data = RollData::new(&CensusInput::new(PathBuf::from("."))).expect("empty roll data");
    let grade = pv_map(vec![
        ("min_stage", Pv::Int(1)),
        ("max_stage", Pv::Int(20)),
        ("exp_level", Pv::Int(5)),
        ("definition", pv_str("Test.Def")),
        (
            "spawn_probability",
            pv_map(vec![
                ("min", Pv::Float(f64::NAN)),
                ("max", Pv::Float(f64::INFINITY)),
            ]),
        ),
    ]);
    let record = pv_map(vec![
        ("class", pv_str("InventoryBalanceDefinition")),
        ("chain", Pv::List(vec![pv_str("Test.Bal")])),
        ("manufacturers_from", pv_str("Test.Bal")),
        ("inventory_definition", pv_str("Test.Def")),
        (
            "manufacturers",
            Pv::List(vec![pv_map(vec![
                ("manufacturer", pv_str("Test.Maker")),
                ("grades", Pv::List(vec![grade])),
            ])]),
        ),
    ]);
    let mut reader = |v: &Pv| Ok(v.number().filter(|_| !matches!(v, Pv::Null)));
    let expanded = expand(&data, &record, 10, 50, &mut reader).expect("expand ok");
    for c in &expanded {
        assert!(c.weight.is_finite());
    }
    let mut rng2 = CrtRand::new(7);
    let chosen = pick_candidate(&expanded, &mut rng2);
    assert!(chosen.candidates.iter().all(|(_, w)| w.is_finite()));

    // Reference manufacturer_options remains strictly intact for finite grades.
    let finite_grade = pv_map(vec![
        ("min_stage", Pv::Int(1)),
        ("max_stage", Pv::Int(11)),
        ("exp_level", Pv::Int(1)),
        ("definition", Pv::Null),
        (
            "spawn_probability",
            pv_map(vec![("min", Pv::Float(0.25)), ("max", Pv::Float(1.0))]),
        ),
    ]);
    let ref_record = pv_map(vec![(
        "manufacturers",
        Pv::List(vec![pv_map(vec![
            ("manufacturer", pv_str("Test.RefMaker")),
            ("grades", Pv::List(vec![finite_grade])),
        ])]),
    )]);
    let opts = manufacturer_options(&ref_record, 5);
    assert_eq!(opts.len(), 1);
    assert_eq!(opts[0].manufacturer, "Test.RefMaker");
    assert!((opts[0].weight - 0.55).abs() < 1e-6);

    // Part candidate selection: stage window + manufacturer weight + repeat overwrite.
    let slots = pv_map(vec![(
        "Body",
        Pv::List(vec![
            pv_map(vec![
                ("part", pv_str("Test.BodyA")),
                ("min_stage", Pv::Float(1.0)),
                ("max_stage", Pv::Float(10.0)),
                (
                    "weight",
                    pv_map(vec![
                        ("source", pv_str("manufacturer")),
                        ("by_manufacturer", pv_map(vec![("Test.M1", Pv::Float(3.0))])),
                        ("default", Pv::Float(1.0)),
                    ]),
                ),
            ]),
            pv_map(vec![
                ("part", pv_str("Test.BodyB")),
                ("min_stage", Pv::Float(12.0)),
                ("max_stage", Pv::Float(20.0)),
                ("weight", pv_map(vec![("source", pv_str("flat"))])),
            ]),
        ]),
    )]);
    let parts = part_candidates(&slots, true, 5, Some("Test.M1"), &mut reader).expect("parts ok");
    assert_eq!(
        parts.get("Body").and_then(|s| s.parts.get("Test.BodyA")),
        Some(&Some(3.0))
    );
    assert!(!parts.get("Body").is_some_and(|s| s.parts.contains_key("Test.BodyB")));

    // Value & rarity smoke checks.
    assert_eq!(part_value_total(&data, "Test.Def", &["Test.Part"]), Some(0.0));
    assert_eq!(
        sale_value_cap(Some("CURRENCY_Eridium"), &["CURRENCY_Credits", "CURRENCY_Eridium"]),
        500
    );
    let rar = rarity(&data, "Test.Def", &["Test.Part"], &[None, None], &mut reader)
        .expect("rarity ok");
    assert_eq!(rar.level, 0);
    assert_eq!(rar.name_parts_counted, NAME_PARTS_IN_RARITY);
}
