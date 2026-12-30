//! Wave 32 4-map audit & hardening suite covering:
//! 1. Cooked loot containers, lid/socket attachment poses, Golden Chest (`Sanctuary_P`),
//!    ItemPool/boss drop rolls, and zero-panic/NaN ballistic drop physics across
//!    `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P`.
//! 2. Marcus Munitions, Dr. Zed Meds, Ammo Dump, and Crazy Earl Black Market vendors,
//!    Item of the Day rarity/level scaling, buyback stack bounds, Eridium SDU upgrades,
//!    and zero-panic currency/inventory edge cases across `SouthernShelf_P`, `Ice_P`, and
//!    `Sanctuary_P`.
//! 3. 3D ground pickup & gear visual mesh resolution (starter weapons across all 6 families,
//!    Shield, Grenade, COM including rolled Siren Cat Class Mod, Relic, Cash, Eridium, Ammo
//!    boxes, Health vials, and boss uniques) plus rarity beam color/height bounds.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Synthetic tests use invented fixtures only (`AGENTS.md` Rule 9). Host tunings remain
//! labelled `UNVERIFIED` (`AGENTS.md` Rule 7).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ow_assets::scene::{Scene, SceneAssets};
use ow_assets::skeletal_lods::NativeSkeletalMesh;
use ow_core::{DetMap, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::frame::Mat4;
use ow_host::gear_visuals::{
    GearVisualSpec, SIREN_CLASSMOD_MESH, assemble_gear_visual_with_cache,
    roll_starter_gear_loadout,
};
use ow_host::interact::LootContainerMeshHint;
use ow_host::inventory::{GearSlotKind, InventoryState, MAX_BACKPACK_CAPACITY};
use ow_host::loadout::{
    GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily, WeaponRegistryScope,
    list_weapon_balances, roll_weapon_balance,
};
use ow_host::loot::{
    BossLootPoolKind, ContainerKind, DEFAULT_LOOT_SEED, FirstHourBossId,
    LOOT_BEAM_PARTICLE_BASE_HEIGHT_UU, LootPickupKind, LootWorldState, PickupBallisticFlight,
    PickupBounceArc, SanctuaryChestKind,
    build_scoped_interactive_map_census, map_has_interactive_loot_or_vendors,
    roll_first_hour_boss_dedicated_drop, roll_first_hour_boss_drops, roll_sanctuary_chest_drops,
    validate_rolled_weapon_slot,
};
use ow_host::loot_meshes::{
    classify_pickup_beam_fx_profile, load_container_socket_poses_for_cooked_dir,
    load_static_pickup_catalog_from_packages, static_pickup_catalog_specs,
    transformed_aabb_world, world_pickup_matrix,
};
use ow_host::material::MaterialLibrary;
use ow_host::vendors::{
    BuyBackEntry, DEFAULT_VENDOR_LEVEL, MAX_BUY_BACK_ENTRIES, MAX_BUYBACK_ITEMS,
    MAX_VENDOR_CREDITS_CAP, VendorBuybackError, VendorBuybackStack, VendorCurrency,
    VendorItemKind, VendorItemStatus, VendorMachine, VendorTransactionContext, VendorsState,
    bl2_sanctuary_buy_price, ensure_iotd_min_rarity_name, roll_stock_for_kind,
    vendor_countdown_remaining_secs, vendor_level_scaled_price_u32,
};
use ow_host::viewmodel::assemble_weapon_slot_visual;
use ow_host::weapon::WeaponStats;
use ow_mission::vendors::{MachineRead, MapView, ShopKind};
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;
use ow_package::store::PackageStore;

// ------------------------------------------------------------------------------------------------
// Real-install BL2 path discovery (unified Linux/Windows env lookup)
// ------------------------------------------------------------------------------------------------

fn discover_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for key in ["BL2_ROOT", "OW_BL2_ROOT", "BL2_GAME_DIR", "OPENWILLOW_BL2"] {
        if let Some(val) = std::env::var_os(key) {
            if !val.is_empty() {
                candidates.push(PathBuf::from(val));
            }
        }
    }
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    for root in candidates {
        if let Ok(cooked) = ow_core::install::cooked_or_join(&root) {
            if cooked.join("Startup.upk").is_file() {
                return Some(cooked);
            }
        }
    }
    None
}

fn install_root_for_cooked(cooked: &Path) -> PathBuf {
    // `<root>/WillowGame/CookedPCConsole` -> `<root>`
    cooked
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| cooked.to_path_buf())
}

fn synth_weapon(name: &str, family: WeaponFamily, rarity: &str, level: u32, dmg: f64, mv: i32) -> LoadoutSlot {
    let mut stats = WeaponStats::new(dmg, 0.2, Some(1.0), Some(5000.0));
    stats.clip_size = Some(16);
    stats.initial_clip = Some(16);
    let mut slot = LoadoutSlot::new(
        name,
        "Dahl",
        family,
        rarity,
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = mv;
    slot
}

fn synth_buyback_entry(title: &str, level: i32, mv: i32) -> BuyBackEntry {
    BuyBackEntry::from_weapon(
        synth_weapon(
            title,
            WeaponFamily::Pistol,
            "Uncommon",
            level.clamp(1, 80) as u32,
            32.0,
            mv,
        ),
        mv,
    )
}

// ------------------------------------------------------------------------------------------------
// Synthetic CI tests (fast, no BL2 install required)
// ------------------------------------------------------------------------------------------------

#[test]
fn wave32_pickup_bounce_arc_and_current_yaw_sanitize_non_finite_fields() {
    let mut arc_bad = PickupBounceArc::new([0.0, 10.0, 20.0], [30.0, 40.0, 50.0], 0.5, 24.0)
        .expect("valid initial arc");
    arc_bad.spawn_pos = [f32::NAN, 10.0, 20.0];
    arc_bad.duration = 0.0;
    arc_bad.apex_uu = f32::INFINITY;
    arc_bad.elapsed = f32::NAN;
    assert_eq!(arc_bad.progress(), 1.0);
    assert!(arc_bad.is_settled());
    assert_eq!(arc_bad.position_at(), [30.0, 40.0, 50.0]);

    let mut world = LootWorldState::empty();
    let pid = world.spawn_pickup(
        [0.0, 0.0, 10.0],
        LootPickupKind::Cash { amount: 25 },
        None,
    );
    let _ = pid;
    let mut pickup = world.pickups()[0].clone();
    pickup.yaw_deg = f32::NAN;
    pickup.bounce_arc = Some(arc_bad);
    let yaw = pickup.current_yaw_deg();
    assert!(yaw.is_finite() && (0.0..360.0).contains(&yaw));

    pickup.bounce_arc = None;
    let mut bad_flight = PickupBallisticFlight::new([f32::NAN, 50.0, 100.0], f32::NEG_INFINITY);
    bad_flight.elapsed = f32::NAN;
    pickup.ballistic = Some(bad_flight);
    let yaw_flight = pickup.current_yaw_deg();
    assert!(yaw_flight.is_finite() && (0.0..360.0).contains(&yaw_flight));
}

#[test]
fn wave32_ballistic_step_and_fountains_sanitize_nan_inf_negative_dt() {
    let mut world = LootWorldState::empty();
    let ids = world.spawn_first_hour_boss_loot(
        BossLootPoolKind::CaptainFlynt,
        [100.0, -50.0, 12.0],
        0.0,
        5,
        true,
    );
    assert!(!ids.is_empty());

    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 0.0] {
        let updates = world.step_with_collision(dt, None);
        assert!(updates.is_empty());
    }

    for _ in 0..120 {
        let _ = world.step_with_collision(0.05, None);
    }

    for p in world.pickups() {
        assert!(
            p.position.iter().all(|c| c.is_finite()),
            "non-finite pickup position: {:?}",
            p.position
        );
        let yaw = p.current_yaw_deg();
        assert!(yaw.is_finite() && (0.0..360.0).contains(&yaw));
        let beam = p.beam_visual();
        assert!(beam.is_valid(), "invalid beam after settle: {beam:?}");
        assert!(beam.height > 0.0 && beam.height <= LOOT_BEAM_PARTICLE_BASE_HEIGHT_UU * 2.5);
    }
}

#[test]
fn wave32_boss_uniques_and_sanctuary_chests_roll_valid_finite_drops() {
    for boss in FirstHourBossId::ALL {
        let ded = roll_first_hour_boss_dedicated_drop(boss, 8, 0x3210);
        match &ded.drop {
            LootPickupKind::Weapon { slot } => {
                validate_rolled_weapon_slot(slot)
                    .unwrap_or_else(|e| panic!("boss {boss:?} weapon invalid: {e}"));
            }
            LootPickupKind::Gear { item } => {
                assert!(item.rarity_color.iter().all(|c| c.is_finite()));
            }
            _ => {}
        }
    }

    for pool in [
        BossLootPoolKind::KnuckleDragger,
        BossLootPoolKind::BoomBewm,
        BossLootPoolKind::CaptainFlynt,
        BossLootPoolKind::BadassEnemy,
        BossLootPoolKind::StandardEnemy,
        BossLootPoolKind::WeaponChest,
    ] {
        let drops = roll_first_hour_boss_drops(pool, 6, true, 0xBEEF);
        assert!(!drops.is_empty(), "{pool:?} emitted no drops");
        for d in &drops {
            assert!(d.scatter_velocity.iter().all(|v| v.is_finite()));
            if let LootPickupKind::Weapon { slot } = &d.kind {
                validate_rolled_weapon_slot(slot).expect("valid boss pool weapon");
            }
        }
    }

    for chest in [
        SanctuaryChestKind::WhiteChest,
        SanctuaryChestKind::RedChest,
        SanctuaryChestKind::MoxxiTipJar,
        SanctuaryChestKind::CrimsonRaidersHq,
    ] {
        let drops = roll_sanctuary_chest_drops(chest, 8, 0xCAFE);
        assert!(!drops.is_empty(), "{chest:?} emitted no drops");
        for d in &drops {
            assert!(d.scatter_velocity.iter().all(|v| v.is_finite()));
        }
    }
}

#[test]
fn wave32_vendor_buyback_stack_bounds_sdu_progression_and_iotd_scaling() {
    // 1. LIFO buyback stack bounds (`MAX_BUYBACK_ITEMS = 12`).
    let mut stack = VendorBuybackStack::new();
    let mut evicted_count = 0usize;
    for i in 0..(MAX_BUYBACK_ITEMS + 5) {
        if stack
            .push_sold(synth_buyback_entry(&format!("Gun_{i}"), 8, 100 + i as i32))
            .is_some()
        {
            evicted_count += 1;
        }
    }
    assert_eq!(stack.len(), MAX_BUYBACK_ITEMS);
    assert_eq!(evicted_count, 5);
    let mut money = 10u32;
    assert_eq!(
        stack.try_repurchase_latest(&mut money),
        Err(VendorBuybackError::InsufficientFunds {
            required: 116,
            available: 10
        })
    );
    assert_eq!(stack.len(), MAX_BUYBACK_ITEMS);
    money = 500;
    let rep = stack.try_repurchase_latest(&mut money).expect("repurchase latest");
    assert_eq!(rep.title, format!("Dahl Gun_{}", MAX_BUYBACK_ITEMS + 4));
    assert_eq!(money, 500 - 116);
    assert_eq!(stack.on_map_travel(), MAX_BUYBACK_ITEMS - 1);
    assert!(stack.is_empty());

    // 2. IOTD minimum rarity floor, countdown sanitization & monotonic level-scaled prices.
    assert_eq!(ensure_iotd_min_rarity_name("Common"), "Rare");
    assert_eq!(ensure_iotd_min_rarity_name("Uncommon"), "Rare");
    assert_eq!(ensure_iotd_min_rarity_name("Epic"), "Epic");
    assert_eq!(ensure_iotd_min_rarity_name("Legendary"), "Legendary");
    assert_eq!(vendor_countdown_remaining_secs(f32::NAN, f32::INFINITY), 0.0);
    assert_eq!(vendor_countdown_remaining_secs(120.0, -10.0), 120.0);
    let p1 = vendor_level_scaled_price_u32(100, 1);
    let p8 = vendor_level_scaled_price_u32(100, 8);
    let p80 = vendor_level_scaled_price_u32(100, 80);
    assert!(p1 < p8 && p8 < p80);
    assert!(bl2_sanctuary_buy_price(50, 1) < bl2_sanctuary_buy_price(50, 50));

    // 3. `roll_stock_for_kind` sanitizes NaN/negative weapon damage without panicking.
    let nan_weapon = synth_weapon("NaN Repeater", WeaponFamily::Pistol, "Common", 4, f64::NAN, 40);
    let stock = roll_stock_for_kind(ShopKind::Weapons, 4, 7, &[nan_weapon]);
    assert_eq!(stock.len(), 1);
    assert!(stock[0].subtitle.contains("DMG 0"));
    assert!(stock[0].price > 0 && stock[0].price <= MAX_VENDOR_CREDITS_CAP as i32);

    // 4. Crazy Earl Black Market SDU progression & preview-only row denial.
    let bm_stock = roll_stock_for_kind(ShopKind::BlackMarket, DEFAULT_VENDOR_LEVEL, 1, &[]);
    let bm = VendorMachine::synthetic("Synth_BM", ShopKind::BlackMarket, [0.0; 3], bm_stock);
    let mut vendors = VendorsState::from_machines(vec![bm], 20.0, DEFAULT_VENDOR_LEVEL, Vec::new());
    let mut inv = InventoryState::new();
    let mut money = 1000u32;
    let mut eridium = 2u32;
    let mut hp = 100.0f32;
    let mut reserves = [0i32; 6];
    let caps = [200, 360, 280, 80, 48, 12];
    assert!(vendors.open_index(0).is_some());

    // Insufficient Eridium rejected without spending.
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        };
        let denied = vendors.confirm(&mut ctx).expect("sdu denied");
        assert!(!denied.succeeded);
        assert_eq!(*ctx.player_eridium, 2);
    }

    // Grant Eridium and upgrade Backpack SDU all the way to MAX_BACKPACK_CAPACITY.
    eridium = 100;
    while inv.capacity() < MAX_BACKPACK_CAPACITY {
        let before_cap = inv.capacity();
        let before_e = eridium;
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        };
        let out = vendors.confirm(&mut ctx).expect("sdu upgrade");
        assert!(out.succeeded);
        assert!(inv.capacity() > before_cap);
        assert!(eridium < before_e);
    }
    assert_eq!(inv.capacity(), MAX_BACKPACK_CAPACITY);
    let m0 = &vendors.machines()[0];
    assert!(m0.stock[0].sold_out);
    assert_eq!(
        vendors.item_purchase_status(
            &m0.stock[0],
            false,
            money,
            eridium,
            Some(&reserves),
            Some(&caps),
            None,
            Some((hp, 100.0)),
            None,
            Some(&inv),
        ),
        VendorItemStatus::SoldOut
    );
    let mut fresh_sdu = m0.stock[0].clone();
    fresh_sdu.sold_out = false;
    assert_eq!(
        vendors.item_purchase_status(
            &fresh_sdu,
            false,
            money,
            eridium,
            Some(&reserves),
            Some(&caps),
            None,
            Some((hp, 100.0)),
            None,
            Some(&inv),
        ),
        VendorItemStatus::SduMaxed
    );

    // Move to a preview-only Ammo SDU row and confirm purchase is cleanly denied.
    vendors.move_selection(1, 0);
    let mut ctx = VendorTransactionContext {
        player_money: &mut money,
        player_eridium: &mut eridium,
        player_health: &mut hp,
        player_max_health: 100.0,
        ammo_reserves: &mut reserves,
        ammo_caps: &caps,
        loadout: None,
        inventory: Some(&mut inv),
    };
    let preview_out = vendors.confirm(&mut ctx).expect("preview denied");
    assert!(!preview_out.succeeded);
    assert!(MAX_BUY_BACK_ENTRIES >= MAX_BUYBACK_ITEMS);
}

#[test]
fn wave32_gear_visual_catalog_and_beam_fx_profiles_are_finite_and_bounded() {
    let specs = static_pickup_catalog_specs();
    assert_eq!(specs.len(), 11);
    for spec in &specs {
        assert!(spec.has_3d_asset());
    }

    let wep = synth_weapon("Beam Test Rifle", WeaponFamily::AssaultRifle, "Legendary", 10, 80.0, 200);
    let mut world = LootWorldState::empty();
    let _ = world.spawn_pickup(
        [10.0, 20.0, 30.0],
        LootPickupKind::Weapon { slot: Box::new(wep) },
        None,
    );
    let pickup = &world.pickups()[0];
    let vis = pickup.visual_3d().expect("weapon visual_3d");
    let beam = vis.beam.expect("weapon beam");
    let fx = classify_pickup_beam_fx_profile(&vis.kind, &beam);
    assert!(fx.base_pool_radius_uu.is_finite() && fx.base_pool_radius_uu > 0.0);
    assert!(fx.spire_half_width_uu.is_finite() && fx.spire_half_width_uu > 0.0);
    assert!(fx.height_scale.is_finite() && fx.height_scale >= 1.0);
    assert!(world_pickup_matrix(vis.position, vis.yaw_deg, vis.pitch_deg, vis.scale).is_some());
    assert!(world_pickup_matrix([f32::NAN, 0.0, 0.0], 0.0, 0.0, 1.0).is_none());
    assert!(transformed_aabb_world(
        &ow_host::loot_meshes::LootLocalAabb {
            min: [-1.0; 3],
            max: [1.0; 3],
        },
        &Mat4::IDENTITY,
    )
    .is_some());
    // Silence unused-import warning when checking `PlayLoadout` / `GearSlotKind` / `VendorCurrency`
    let _ = (
        GearSlotKind::ClassMod,
        VendorCurrency::Eridium,
        PlayLoadout::empty().slots.len(),
        VendorItemKind::Health { heal_fraction: 0.25 },
    );
}

// ------------------------------------------------------------------------------------------------
// Real-install 4-map audit tests (`#[ignore = "requires local BL2 install"]`)
// ------------------------------------------------------------------------------------------------

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_wave32_4map_containers_sockets_golden_chest_and_ballistics() {
    let Some(cooked) = discover_bl2_cooked_dir() else {
        eprintln!("Skipping: local BL2 CookedPCConsole not found.");
        return;
    };
    let install_root = install_root_for_cooked(&cooked);
    let maps = [
        ("Glacial_P", 70usize, false),
        ("SouthernShelf_P", 255usize, false),
        ("Ice_P", 210usize, false),
        ("Sanctuary_P", 95usize, true),
    ];

    for (stem, min_containers, expect_golden_chest) in maps {
        let upk_path = ow_core::install::resolve_or_join(&cooked, &format!("{stem}.upk"))
            .expect("resolve map upk");
        let store = PackageStore::open(cooked.clone()).expect("open PackageStore");
        let mut defs = DefStore::new(store, IdentityPolicy::default(), ParityMode::Off);
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(&cooked);
        let pkg_name = PackageName::parse(stem).expect("valid package name");
        let scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, Some(&upk_path))
            .unwrap_or_else(|e| panic!("{stem}: Scene::load_at failed: {e}"));
        let level_names: Vec<&str> = scene.levels.iter().map(|l| l.name.as_str()).collect();
        assert!(map_has_interactive_loot_or_vendors(&cooked, &level_names));

        let opt_census = build_scoped_interactive_map_census(&cooked, &level_names);
        let mv = MapView::open_for_mode(&opt_census, &install_root, stem, ParityMode::Off)
            .unwrap_or_else(|e| panic!("{stem}: MapView failed: {e}"));
        let mut loot = LootWorldState::from_scene_and_map(&scene, None, &mv);
        assert!(
            loot.container_count() >= min_containers,
            "{stem}: expected >= {min_containers} containers, got {}",
            loot.container_count()
        );

        let mut seen_ids: BTreeSet<String> = BTreeSet::new();
        let mut by_kind: BTreeMap<ContainerKind, usize> = BTreeMap::new();
        let mut golden_indices = Vec::new();
        for (idx, c) in loot.containers().iter().enumerate() {
            assert!(seen_ids.insert(c.id.clone()), "{stem}: dup id {}", c.id);
            assert!(
                c.world_min.iter().all(|v| v.is_finite())
                    && c.world_max.iter().all(|v| v.is_finite())
                    && c.forward.iter().all(|v| v.is_finite()),
                "{stem}: non-finite bounds on {}",
                c.id
            );
            for t in [0.0f32, 0.5, 1.0] {
                let aff = c.open_affine_at(t);
                assert!(
                    aff.translation.iter().all(|v| v.is_finite())
                        && aff.rows.iter().all(|r| r.iter().all(|v| v.is_finite())),
                    "{stem}: non-finite lid affine on {} at t={t}",
                    c.id
                );
            }
            if c.kind == ContainerKind::GoldenChest {
                golden_indices.push(idx);
            }
            *by_kind.entry(c.kind).or_insert(0) += 1;
        }

        if expect_golden_chest {
            assert_eq!(
                golden_indices.len(),
                1,
                "{stem}: expected 1 Golden Chest, found {}",
                golden_indices.len()
            );
            let gc_idx = golden_indices[0];
            let gc_rep = loot.open_container(gc_idx).expect("open Sanctuary Golden Chest");
            assert!(gc_rep.spawned_pickup_ids.len() >= 2);
            assert!(loot.open_container(gc_idx).is_none(), "Golden Chest double-open denied");
        } else {
            assert!(golden_indices.is_empty(), "{stem}: unexpected Golden Chest");
        }

        // Audit cooked container socket pose table on this map's UPK.
        let sock_table = load_container_socket_poses_for_cooked_dir(&cooked, &[upk_path]);
        let mut sock_checked = 0usize;
        for hint in [
            LootContainerMeshHint::StorageLocker,
            LootContainerMeshHint::DahlAmmo,
            LootContainerMeshHint::HyperionChest,
            LootContainerMeshHint::StrongBox,
        ] {
            for sock in sock_table.sockets(hint) {
                for frac in [0.0f32, 0.5, 1.0] {
                    if let Some((pos, yaw, pitch)) = sock_table.evaluate_socket_world_pose(
                        hint,
                        [0.0, 0.0, 0.0],
                        0.0,
                        &sock.socket_name,
                        frac,
                    ) {
                        assert!(
                            pos.iter().all(|v| v.is_finite()) && yaw.is_finite() && pitch.is_finite(),
                            "{stem}: non-finite socket pose for {hint:?}.{} at {frac}",
                            sock.socket_name
                        );
                        sock_checked += 1;
                    }
                }
            }
        }

        // Spawn ballistic boss burst at first container origin and test finite + NaN/Inf/neg dt.
        let origin = loot.containers()[0].world_center();
        let _ = loot.spawn_first_hour_boss_loot(
            BossLootPoolKind::CaptainFlynt,
            origin,
            0.0,
            6,
            true,
        );
        for dt in [f32::NAN, f32::INFINITY, -1.0, 0.05, 0.05, 0.05] {
            let _ = loot.step_with_collision(dt, None);
        }
        for beam in loot.loot_beams() {
            assert!(beam.is_valid(), "{stem}: invalid beam {beam:?}");
        }
        println!(
            "W32 LOOT OK: {stem} containers={} golden={} sockets_checked={} kinds={by_kind:?}",
            loot.container_count(),
            golden_indices.len(),
            sock_checked
        );
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_wave32_vendors_black_market_sdu_and_iotd_3maps() {
    let Some(cooked) = discover_bl2_cooked_dir() else {
        eprintln!("Skipping: local BL2 CookedPCConsole not found.");
        return;
    };
    let install_root = install_root_for_cooked(&cooked);
    let specs = [
        ("SouthernShelf_P", 4, 6usize, 1, 2, 3, 0),
        ("Ice_P", 6, 5usize, 1, 2, 2, 0),
        ("Sanctuary_P", DEFAULT_VENDOR_LEVEL, 9usize, 2, 3, 3, 1),
    ];

    for (stem, item_level, exp_total, exp_w, exp_i, exp_h, exp_bm) in specs {
        let upk_path = ow_core::install::resolve_or_join(&cooked, &format!("{stem}.upk"))
            .expect("resolve map upk");
        let store = PackageStore::open(cooked.clone()).expect("open PackageStore");
        let mut defs = DefStore::new(store, IdentityPolicy::default(), ParityMode::Off);
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(&cooked);
        let pkg_name = PackageName::parse(stem).expect("valid package name");
        let scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, Some(&upk_path))
            .unwrap_or_else(|e| panic!("{stem}: Scene::load_at failed: {e}"));
        let level_names: Vec<&str> = scene.levels.iter().map(|l| l.name.as_str()).collect();
        let opt_census = build_scoped_interactive_map_census(&cooked, &level_names);
        let mv = MapView::open_for_mode(&opt_census, &install_root, stem, ParityMode::Off)
            .unwrap_or_else(|e| panic!("{stem}: MapView failed: {e}"));

        let mut vendors = VendorsState::from_map_view_with_pools(
            &mv,
            &cooked,
            item_level,
            DEFAULT_LOOT_SEED as u32,
            Vec::new(),
        );
        assert_eq!(vendors.len(), exp_total, "{stem}: vendor count mismatch");

        let (mut w_n, mut i_n, mut h_n, mut bm_n) = (0, 0, 0, 0);
        let mut bm_idx = None;
        for (idx, m) in vendors.machines().iter().enumerate() {
            assert!(!m.stock.is_empty(), "{stem}: empty stock on {}", m.id);
            assert!(
                m.location.iter().all(|v| v.is_finite())
                    && m.world_min.iter().all(|v| v.is_finite())
                    && m.world_max.iter().all(|v| v.is_finite()),
                "{stem}: non-finite vendor bounds on {}",
                m.id
            );
            for row in &m.stock {
                assert!(row.price >= 0 && row.price <= MAX_VENDOR_CREDITS_CAP as i32);
                assert!(row.monetary_value >= 0);
            }
            match m.kind {
                ShopKind::Weapons => w_n += 1,
                ShopKind::Items => i_n += 1,
                ShopKind::Health => h_n += 1,
                ShopKind::BlackMarket => {
                    bm_n += 1;
                    bm_idx = Some(idx);
                }
                _ => {}
            }
        }
        assert_eq!((w_n, i_n, h_n, bm_n), (exp_w, exp_i, exp_h, exp_bm));

        if let Some(idx) = bm_idx {
            assert!(vendors.open_index(idx).is_some());
            let mut inv = InventoryState::new();
            let start_cap = inv.capacity();
            let mut money = 10_000u32;
            let mut eridium = 20u32;
            let mut hp = 100.0f32;
            let mut reserves = [0i32; 6];
            let caps = [200, 360, 280, 80, 48, 12];
            let mut ctx = VendorTransactionContext {
                player_money: &mut money,
                player_eridium: &mut eridium,
                player_health: &mut hp,
                player_max_health: 100.0,
                ammo_reserves: &mut reserves,
                ammo_caps: &caps,
                loadout: None,
                inventory: Some(&mut inv),
            };
            let out = vendors.confirm(&mut ctx).expect("Sanctuary Black Market Backpack SDU");
            assert!(out.succeeded, "expected Backpack SDU purchase to succeed: {out:?}");
            assert!(inv.capacity() > start_cap);
            assert!(eridium < 20);
            vendors.close();
        }

        // Exercise zero-skipped check via `collect_map_view_machines`.
        for (_, mr) in ow_host::vendors::collect_map_view_machines(&mv) {
            assert!(!matches!(mr, MachineRead::Skipped(_)));
        }

        println!(
            "W32 VENDORS OK: {stem} total={} (Weapons={w_n} Items={i_n} Health={h_n} BlackMarket={bm_n})",
            vendors.len()
        );
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_wave32_first_hour_pickups_boss_uniques_and_classmod_meshes() {
    let Some(cooked) = discover_bl2_cooked_dir() else {
        eprintln!("Skipping: local BL2 CookedPCConsole not found.");
        return;
    };
    let startup_path = cooked.join("Startup.upk");
    let startup_pkg = Package::load(&startup_path).expect("load Startup.upk");

    // 1. All 11 static ground pickups (Cash, 6 Ammo boxes, Grenade pickup, Health vial,
    //    Eridium bar, Eridium container).
    let catalog = load_static_pickup_catalog_from_packages(&[&startup_pkg], Some(&cooked));
    assert_eq!(
        catalog.len(),
        11,
        "expected 11/11 static pickup meshes from Startup.upk, got {}",
        catalog.len()
    );

    // 2. All 6 starter weapon archetypes assemble cleanly from Startup.upk.
    let mut defs = DefStore::open(
        cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore::open");
    let mut space = ObjectSpace::new();
    let scene = Scene::empty("W32PickupMeshes", SceneAssets::new(cooked.clone()));
    let mut library = MaterialLibrary::default();
    let mut base_cache: DetMap<String, NativeSkeletalMesh> = DetMap::new();

    let weapon_catalog =
        list_weapon_balances(&cooked, WeaponRegistryScope::BaseStartupOnly).expect("weapon catalog");
    let mut by_family: BTreeMap<WeaponFamily, Vec<String>> = BTreeMap::new();
    for entry in &weapon_catalog {
        by_family
            .entry(entry.family)
            .or_default()
            .push(entry.balance_path.clone());
    }
    let mut assembled_families = 0usize;
    for (fam_idx, family) in WeaponFamily::ALL.iter().copied().enumerate() {
        let candidates = by_family.get(&family).expect("family balances present");
        let mut ok = false;
        for (attempt, bal) in candidates.iter().take(12).enumerate() {
            let Ok(slot) = roll_weapon_balance(
                &cooked,
                WeaponRegistryScope::BaseStartupOnly,
                bal,
                4,
                0x3200 + (fam_idx as u64) * 31 + attempt as u64,
            ) else {
                continue;
            };
            if let Ok((vis, _)) = assemble_weapon_slot_visual(
                fam_idx,
                &slot,
                &mut defs,
                &mut space,
                &scene,
                &mut library,
                &mut base_cache,
            ) {
                assert!(vis.assembled.triangle_count > 0 && vis.assembled.vertex_count > 0);
                ok = true;
                assembled_families += 1;
                break;
            }
        }
        assert!(ok, "failed to assemble any weapon for {family:?}");
    }
    assert_eq!(assembled_families, 6);

    // 3. Rolled starter non-weapon gear (Shield, GrenadeMod, Siren Cat Class Mod, Relic).
    let (rolled_gear, _notes) = roll_starter_gear_loadout(&cooked, 0x5A1C_7001, 4);
    for item in rolled_gear.equipped.iter().chain(rolled_gear.backpack.iter()) {
        if item.slot == GearSlotKind::ClassMod {
            assert_eq!(
                item.visual.skeletal_mesh_path.as_deref(),
                Some(SIREN_CLASSMOD_MESH),
                "Siren ClassMod ({}) must resolve to base SirenClassmod01 mesh, got {:?}",
                item.title,
                item.visual.skeletal_mesh_path
            );
        }
        let vis = assemble_gear_visual_with_cache(
            &cooked,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &item.visual,
            item.rarity_color,
            Some(128),
            Some(&startup_pkg),
            &mut base_cache,
        )
        .unwrap_or_else(|e| panic!("failed assembling {:?} ({}): {e}", item.slot, item.title));
        assert!(vis.assembled.triangle_count > 0 && vis.assembled.vertex_count > 0);
        println!(
            "W32 GEAR OK: {:?} | {} | mesh={:?} | tris={}",
            item.slot, item.title, item.visual.skeletal_mesh_path, vis.assembled.triangle_count
        );
    }

    // 4. Missing/DLC non-Siren ClassMod mesh cleanly falls back to SirenClassmod01.
    let dlc_com_spec = GearVisualSpec {
        gestalt_def_path: None,
        gestalt_mesh_path: None,
        gestalt_fragments: Vec::new(),
        skeletal_mesh_path: Some("Item_ClassMods.Meshes.MechromancerClassmod01".to_string()),
        material_path: None,
    };
    let fb_vis = assemble_gear_visual_with_cache(
        &cooked,
        &mut defs,
        &mut space,
        &scene,
        &mut library,
        &dlc_com_spec,
        [1.0, 0.5, 0.0],
        Some(128),
        Some(&startup_pkg),
        &mut base_cache,
    )
    .expect("missing DLC ClassMod mesh must fall back to SirenClassmod01");
    assert!(fb_vis.assembled.triangle_count > 0);

    // 5. Boss unique / dedicated drop recipes & rarity beams across Hornet, Bonus Package,
    //    Tinderbox, KerBlaster archetypes.
    for boss in [
        FirstHourBossId::KnuckleDragger,
        FirstHourBossId::BoomBewm,
        FirstHourBossId::CaptainFlynt,
        FirstHourBossId::Midgemong,
    ] {
        let ded = roll_first_hour_boss_dedicated_drop(boss, 6, 0x7777);
        let mut world = LootWorldState::empty();
        let pid = world.spawn_pickup([0.0, 0.0, 10.0], ded.drop, None);
        let p = world.pickups().iter().find(|x| x.id == pid).expect("spawned boss drop");
        let vis = p.visual_3d().expect("boss unique visual_3d");
        let beam = vis.beam.expect("boss unique beam");
        assert!(beam.is_valid(), "boss {boss:?} beam invalid: {beam:?}");
        let fx = classify_pickup_beam_fx_profile(&vis.kind, &beam);
        assert!(fx.base_pool_radius_uu.is_finite() && fx.spire_half_width_uu.is_finite());
        println!(
            "W32 BOSS UNIQUE OK: {boss:?} ({}) | tier={:?} | beam_h={}",
            ded.archetype_tag, fx.rarity_tier, beam.height
        );
    }
}
