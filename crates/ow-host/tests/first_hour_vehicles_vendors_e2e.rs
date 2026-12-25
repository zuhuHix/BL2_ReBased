//! End-to-end tests for First-Hour Vehicles (`Ice_P`), Vending Machines (`SouthernShelf_P`,
//! `Ice_P`, `Sanctuary_P`), Dynamic Doors / Elevators / Levers, and Interact Prompt Arbitration.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! All synthetic tests use invented coordinates and fixtures only (`AGENTS.md` Rule 9).
//! Unverified host vehicle, vendor, and door tunings remain explicitly labelled `UNVERIFIED`.

use std::path::PathBuf;

use ow_assets::movement::collide::{Brush, CollisionWorld, Shape};
use ow_assets::scene::ExportKey;
use ow_core::ParityMode;
use ow_host::doors::{
    Door, DoorInteractivityClass, DoorLockState, DoorsState, apply_events_to_doors,
    seed_early_game_story_interactables,
};
use ow_host::interact::{
    InteractCandidate, InteractCandidateKind, InteractPromptArbiter,
};
use ow_host::inventory::InventoryState;
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::vehicles::{
    CatchARideAction, CatchARideStation, CatchARideStationLock,
    DEFAULT_STATION_INTERACT_RADIUS_UU, SpawnPadValidationError, VehicleChassisKind,
    VehicleControlInput, VehicleExitSide, VehicleInstance, VehicleRamTarget, VehicleSeatRole,
    VehicleSeatTransition, VehicleTurretKind, VehicleWorldManager,
};
use ow_host::vendors::{
    VendorCurrency, VendorItemKind, VendorMachine, VendorPage, VendorStockItem,
    VendorTransactionContext, VendorsState, bl2_sanctuary_buy_price, roll_stock_for_kind,
    vendor_banner_title,
};
use ow_host::weapon::WeaponStats;
use ow_mission::vendors::{MapView, ShopKind};

fn make_box_brush(source: u32, lo: [f64; 3], hi: [f64; 3]) -> Brush {
    let pts = [
        [lo[0], lo[1], lo[2]],
        [hi[0], lo[1], lo[2]],
        [hi[0], hi[1], lo[2]],
        [lo[0], hi[1], lo[2]],
        [lo[0], lo[1], hi[2]],
        [hi[0], lo[1], hi[2]],
        [hi[0], hi[1], hi[2]],
        [lo[0], hi[1], hi[2]],
    ];
    let tris = [
        [0, 2, 1], [0, 3, 2],
        [4, 5, 6], [4, 6, 7],
        [0, 1, 5], [0, 5, 4],
        [2, 3, 7], [2, 7, 6],
        [0, 4, 7], [0, 7, 3],
        [1, 2, 6], [1, 6, 5],
    ];
    Brush::from_hull(&pts, &tris, source).expect("valid synthetic AABB brush")
}

fn synth_weapon(name: &str, family: WeaponFamily, level: u32, dmg: f64) -> LoadoutSlot {
    LoadoutSlot::new(
        name,
        "Dahl",
        family,
        "Common",
        level,
        WeaponStats::new(dmg, 0.2, Some(1.0), Some(5000.0)),
        GestaltParts::default(),
    )
}

fn synth_vendor_machine(kind: ShopKind, level: i32, location: [f32; 3]) -> VendorMachine {
    let lv = u32::try_from(level.max(1)).unwrap_or(1);
    let pool = vec![
        synth_weapon("Repeater", WeaponFamily::Pistol, lv, 18.0),
        synth_weapon("Carbine", WeaponFamily::AssaultRifle, lv, 26.0),
        synth_weapon("Sniper", WeaponFamily::SniperRifle, lv, 62.0),
        synth_weapon("Shotgun", WeaponFamily::Shotgun, lv, 55.0),
    ];
    VendorMachine::synthetic(
        format!("Synth_{kind:?}_{lv}"),
        kind,
        location,
        roll_stock_for_kind(kind, level, 0, &pool),
    )
}

fn synth_loadout(count: usize, level: u32) -> PlayLoadout {
    let mut lo = PlayLoadout::empty();
    for i in 0..count {
        lo.slots.push(synth_weapon(
            &format!("Starter_{i}"),
            WeaponFamily::Pistol,
            level,
            15.0 + i as f64,
        ));
    }
    if !lo.slots.is_empty() {
        lo.select_slot(0);
    }
    lo
}

fn discover_bl2_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("BL2_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let direct = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if direct.join("SouthernShelf_P.upk").is_file() && direct.join("Ice_P.upk").is_file() {
            return Some(direct);
        }
    }
    None
}

// -------------------------------------------------------------------------------------------------
// 1. Outrunner Driving, Boost FOV Kick, Coax/Rocket Turret, Ramming, Safe Exit & Power Core Lock
// -------------------------------------------------------------------------------------------------

#[test]
fn outrunner_drive_boost_fov_kick_drift_and_recharge() {
    let mut v = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::RocketLauncher,
        0,
        8,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(v.enter_driver());
    assert!((v.boost_fov_kick_deg(70.0) - 0.0).abs() < 1e-4);

    // Accelerate straight forward with full throttle.
    for _ in 0..45 {
        let _ = v.step(
            VehicleControlInput {
                throttle: 1.0,
                ..Default::default()
            },
            Some(0.0),
            Some([0.0, 0.0, 1.0]),
            1.0 / 60.0,
        );
    }
    let cruise_speed = v.forward_speed_uu();
    assert!(cruise_speed > 500.0, "expected brisk cruise, got {cruise_speed}");

    // Engage Shift turbo boost: fuel drains, speed rises, dynamic FOV kick opens smoothly.
    let fuel_before = v.boost_fraction();
    for _ in 0..30 {
        let rep = v.step(
            VehicleControlInput {
                throttle: 1.0,
                boost: true,
                ..Default::default()
            },
            Some(0.0),
            Some([0.0, 0.0, 1.0]),
            1.0 / 60.0,
        );
        assert!(rep.boost_active);
    }
    assert!(v.boost_fraction() < fuel_before, "boost must drain fuel");
    assert!(v.forward_speed_uu() > cruise_speed, "boost must exceed cruise speed");
    let boost_fov = v.chase_fov_deg(70.0);
    assert!(
        boost_fov > 75.0 && boost_fov <= 100.5,
        "expected boost FOV kick toward 100 deg, got {boost_fov}"
    );

    // Handbrake powerslide drift turns sharply.
    let yaw_before = v.yaw_rad;
    for _ in 0..20 {
        let _ = v.step(
            VehicleControlInput {
                throttle: 0.4,
                steer: 1.0,
                handbrake: true,
                ..Default::default()
            },
            Some(0.0),
            Some([0.0, 0.0, 1.0]),
            1.0 / 60.0,
        );
    }
    assert!(
        (v.yaw_rad - yaw_before).abs() > 0.25,
        "expected handbrake drift yaw turn"
    );

    // Release boost and allow delay + recharge to replenish the boost bar.
    let low_fuel = v.boost_fraction();
    for _ in 0..(60 * 8) {
        let _ = v.step(
            VehicleControlInput::default(),
            Some(0.0),
            Some([0.0, 0.0, 1.0]),
            1.0 / 60.0,
        );
    }
    assert!(
        v.boost_fraction() > low_fuel && (v.boost_fraction() - 1.0).abs() < 1e-4,
        "boost bar must recharge back to full after idle delay (low={low_fuel}, now={})",
        v.boost_fraction()
    );
    assert!(
        v.boost_fov_kick_deg(70.0) < 0.5,
        "boost FOV kick must decay back to 0 when boost stops"
    );
}

#[test]
fn outrunner_driver_coax_mg_vs_gunner_rocket_turret_and_ramming() {
    let mut v = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::RocketLauncher,
        1,
        9,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(v.enter_driver());

    // Seat 0 (Driver) fires coax MG with ±45° clamp.
    let rep_driver = v.step(
        VehicleControlInput {
            turret_yaw_rad: std::f32::consts::PI, // clamped to ±45°
            turret_pitch_rad: 0.9,               // clamped to +45°
            fire_turret: true,
            ..Default::default()
        },
        Some(0.0),
        Some([0.0, 0.0, 1.0]),
        1.0 / 60.0,
    );
    assert_eq!(rep_driver.shots_fired.len(), 1);
    assert_eq!(rep_driver.shots_fired[0].turret, VehicleTurretKind::MachineGun);
    assert!(v.turret_yaw_rad.abs() <= std::f64::consts::FRAC_PI_4 + 1e-4);

    // Swap to Seat 1 (Gunner): full 360° yaw and Rocket Launcher projectile.
    assert_eq!(v.swap_seat(), Some(VehicleSeatRole::Gunner));
    // Wait for fire cooldown to elapse.
    for _ in 0..15 {
        let _ = v.step(
            VehicleControlInput::default(),
            Some(0.0),
            Some([0.0, 0.0, 1.0]),
            1.0 / 60.0,
        );
    }
    let rep_gunner = v.step(
        VehicleControlInput {
            turret_yaw_rad: 2.5,
            turret_pitch_rad: 0.2,
            fire_turret: true,
            ..Default::default()
        },
        Some(0.0),
        Some([0.0, 0.0, 1.0]),
        1.0 / 60.0,
    );
    assert_eq!(rep_gunner.shots_fired.len(), 1);
    assert_eq!(
        rep_gunner.shots_fired[0].turret,
        VehicleTurretKind::RocketLauncher
    );
    assert!(rep_gunner.shots_fired[0].explosive_radius_uu > 100.0);

    // High-speed ramming deals scaled damage + upward knockback impulse.
    assert_eq!(v.swap_seat(), Some(VehicleSeatRole::Driver));
    v.velocity = [1100.0, 0.0, 0.0];
    v.speed_uu = 1100.0;
    let hits = v.evaluate_ramming_impacts(&[VehicleRamTarget {
        target_id: 42,
        position: [130.0, 0.0, 0.0],
        radius_uu: 38.0,
    }]);
    assert_eq!(hits.len(), 1);
    assert!(hits[0].damage > 0.0);
    assert!(hits[0].knockback_impulse_uu[0] > 0.0);
    assert!(hits[0].knockback_impulse_uu[2] > 0.0);
}

#[test]
fn outrunner_safe_exit_avoids_walls_and_grounds_on_floor() {
    // Wall blocks driver's Left side (-Y), floor sits at Z = 0.
    let world = CollisionWorld::new(vec![
        make_box_brush(1, [-600.0, -600.0, -40.0], [600.0, 600.0, 0.0]),
        make_box_brush(2, [-300.0, -240.0, 0.0], [300.0, -85.0, 260.0]),
    ]);

    let mut v = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        8,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(v.enter_driver());
    let exit = v.exit_driver_with_collision(Some(&world));
    assert_ne!(exit.side, VehicleExitSide::Left, "left side is blocked by wall");
    assert!(!v.driver_seated);
    assert!(exit.position[2] >= 0.0 && exit.position[2] <= 32.0, "expected grounded exit, got {:?}", exit.position);
}

#[test]
fn catch_a_ride_power_core_lock_unlock_spawn_and_enter() {
    let mut mgr = VehicleWorldManager::for_map("Ice_P", true);
    mgr.lock_stations_for_power_core("Power Core Required");
    assert!(mgr.is_station_locked(0));
    assert_eq!(
        mgr.station_prompt(0).as_deref(),
        Some("[LOCKED] Power Core Required")
    );

    // Locked station refuses deploy & validation.
    assert_eq!(
        mgr.deploy_vehicle(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            8
        ),
        None
    );
    assert_eq!(
        mgr.try_deploy_vehicle_validated(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            8,
            &[]
        ),
        Err(SpawnPadValidationError::StationLocked(0))
    );
    assert!(mgr.vehicles.is_empty());

    // Socket the Reiss Power Core -> unlocks Catch-A-Ride station.
    assert_eq!(mgr.socket_power_core(), 1);
    assert!(!mgr.is_station_locked(0));
    assert_eq!(mgr.station_prompt(0).as_deref(), Some("[E] Catch-A-Ride"));

    // Digistruct spawn & teleport straight into driver seat via menu action.
    mgr.menu.open_at(0);
    let transition = mgr.apply_menu_action(CatchARideAction::DeploySelected, 8);
    assert_eq!(transition, Some(VehicleSeatTransition::Entered(0)));
    assert!(mgr.is_driving());
    assert_eq!(mgr.vehicles.len(), 1);

    // Adding a second station explicitly locked works cleanly too.
    mgr.stations.push(
        CatchARideStation::new(
            [2000.0, 0.0, 0.0],
            [2400.0, 0.0, 0.0],
            0.0,
            "Ice_P",
            DEFAULT_STATION_INTERACT_RADIUS_UU,
        )
        .with_lock_state(CatchARideStationLock::LockedRequiresPowerCore {
            reason: "Reiss Power Core".to_string(),
        }),
    );
    assert_eq!(mgr.socket_power_core(), 1);
    assert!(!mgr.is_station_locked(1));
}

// -------------------------------------------------------------------------------------------------
// 2. First-Hour Vending Machines: Lv 1-10 Stock, Countdown, Refill All Ammo, Buy/Sell/Buyback
// -------------------------------------------------------------------------------------------------

#[test]
fn first_hour_vendors_stock_scaling_countdown_and_refill_all_ammo() {
    for lv in [1, 4, 8, 10] {
        let zed = synth_vendor_machine(ShopKind::Health, lv, [0.0, 0.0, 0.0]);
        let marcus = synth_vendor_machine(ShopKind::Weapons, lv, [200.0, 0.0, 0.0]);
        let ammo = synth_vendor_machine(ShopKind::Items, lv, [400.0, 0.0, 0.0]);
        assert!(!zed.stock.is_empty());
        assert!(!marcus.stock.is_empty());
        assert!(!ammo.stock.is_empty());
        assert_eq!(vendor_banner_title(ShopKind::Health), "ZED'S MEDS");
        assert_eq!(vendor_banner_title(ShopKind::Weapons), "MARCUS MUNITIONS");
        assert_eq!(vendor_banner_title(ShopKind::Items), "AMMO DUMP");
        assert!(marcus.stock.iter().any(|it| it.featured));
    }

    let ammo = synth_vendor_machine(ShopKind::Items, 5, [0.0, 0.0, 0.0]);
    let mut state = VendorsState::from_machines(vec![ammo], 20.0, 5, Vec::new());
    let start_timer = state.seconds_until_reset();
    assert!(!state.step(60.0));
    assert!(state.seconds_until_reset() < start_timer);

    // Open Ammo Dump and test Refill All Ammo across multiple depleted pools.
    assert!(state.open_index(0).is_some());
    let mut money = 5000u32;
    let mut eridium = 0u32;
    let mut hp = 100.0f32;
    let mut reserves = [0i32, 10, 0, 0, 0, 0];
    let caps = [200i32, 360, 120, 80, 60, 12];
    let quote = state
        .refill_all_ammo_quote(money, &reserves, &caps)
        .expect("ammo quote");
    assert!(!quote.all_full);
    assert!(quote.can_afford_all);
    assert!(quote.total_cost > 0);

    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: None,
        };
        let outcome = state.confirm_refill_all_ammo(&mut ctx).expect("refill outcome");
        assert!(outcome.succeeded);
    }
    assert_eq!(reserves, caps, "every ammo pool must hit its exact cap");
    assert_eq!(money, 5000 - quote.total_cost);

    // Re-running Refill All Ammo when already full refuses cleanly with zero charge.
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: None,
        };
        let denied = state.confirm_refill_all_ammo(&mut ctx).expect("full denial");
        assert!(!denied.succeeded);
        assert_eq!(denied.toast, "AMMO FULL");
    }
    assert_eq!(money, 5000 - quote.total_cost);

    // Advance countdown past 20 minutes once closed -> shop restocks!
    state.close();
    assert!(state.step(20.0 * 60.0 + 1.0));
    assert_eq!(state.machines()[0].restock_count, 1);
}

#[test]
fn vendor_buy_sell_buyback_prevents_dupes_overwrites_and_currency_mismatch() {
    let mut marcus = synth_vendor_machine(ShopKind::Weapons, 5, [0.0, 0.0, 0.0]);
    // Inject an Eridium-priced weapon row to prove cash is never deducted for Eridium stock.
    marcus.stock.insert(
        0,
        VendorStockItem::synthetic(
            "Eridium Test Blaster",
            "LV 5 TEST",
            "Rare",
            [0.2, 0.5, 1.0],
            5,
            25,
            10,
            VendorCurrency::Eridium,
            false,
            false,
            VendorItemKind::Weapon {
                slot: Box::new(synth_weapon("Erid Blaster", WeaponFamily::Pistol, 5, 42.0)),
            },
        ),
    );
    let mut state = VendorsState::from_machines(vec![marcus], 20.0, 5, Vec::new());
    state.open_index(0);

    // With 4 equipped weapons and NO InventoryState, buying a weapon must NOT overwrite slot 0!
    let mut loadout = synth_loadout(4, 5);
    let original_slot0 = loadout.slots[0].formatted_title();
    let mut money = 9999u32;
    let mut eridium = 50u32;
    let mut hp = 100.0f32;
    let mut reserves = [100; 6];
    let caps = [200; 6];
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        };
        let denied = state.confirm(&mut ctx).expect("weapon buy denied");
        assert!(!denied.succeeded);
        assert_eq!(eridium, 50, "eridium must not be charged on denial");
        assert_eq!(money, 9999, "cash must not be charged on denial");
        assert_eq!(loadout.slots[0].formatted_title(), original_slot0);
    }

    // With an InventoryState attached, Eridium purchase deducts Eridium (NOT cash!).
    let mut inv = InventoryState::default();
    let erid_idx = state
        .sorted_buy_indices(0)
        .iter()
        .position(|&i| state.machines()[0].stock[i].title == "Eridium Test Blaster")
        .expect("eridium row present");
    for _ in 0..erid_idx {
        state.move_selection(1, 4);
    }
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        };
        let ok = state.confirm(&mut ctx).expect("eridium buy ok");
        assert!(ok.succeeded);
        assert_eq!(eridium, 40, "eridium must be deducted");
        assert_eq!(money, 9999, "cash must remain untouched");
        assert_eq!(inv.backpack.len(), 1);
    }

    // Sell & Buy Back round-trip preserves exact cash (zero money printing / zero dupe).
    let cash_before_sell = money;
    state.set_page(VendorPage::Sell);
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        };
        let sold = state.confirm(&mut ctx).expect("sell ok");
        assert!(sold.succeeded);
        assert!(money >= cash_before_sell);
    }
    let gained = money - cash_before_sell;
    assert_eq!(state.buy_back_entries().len(), 1);
    state.set_page(VendorPage::BuyBack);
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        };
        let bb = state.confirm(&mut ctx).expect("buyback ok");
        assert!(bb.succeeded);
        assert_eq!(money, cash_before_sell, "sell+buyback must be cash neutral");
        assert!(state.buy_back_entries().is_empty());
        let _ = gained;
    }

    // Gear buy without InventoryState refuses cleanly without charging cash.
    let zed = synth_vendor_machine(ShopKind::Health, 5, [0.0, 0.0, 0.0]);
    let shield_row = zed
        .stock
        .iter()
        .position(|it| matches!(it.kind, VendorItemKind::Gear { .. }))
        .expect("shield row exists");
    let mut zed_state = VendorsState::from_machines(vec![zed], 20.0, 5, Vec::new());
    zed_state.open_index(0);
    let display_pos = zed_state
        .sorted_buy_indices(0)
        .iter()
        .position(|&i| i == shield_row)
        .expect("sorted shield row");
    for _ in 0..display_pos {
        zed_state.move_selection(1, 0);
    }
    let mut cash = bl2_sanctuary_buy_price(500, 5) as u32 + 500;
    let cash_start = cash;
    let mut ctx_no_inv = VendorTransactionContext {
        player_money: &mut cash,
        player_eridium: &mut eridium,
        player_health: &mut hp,
        player_max_health: 100.0,
        ammo_reserves: &mut reserves,
        ammo_caps: &caps,
        loadout: None,
        inventory: None,
    };
    let denied = zed_state.confirm(&mut ctx_no_inv).expect("gear buy denied");
    assert!(!denied.succeeded);
    assert_eq!(cash, cash_start, "cash must never vanish when inventory is absent");
}

// -------------------------------------------------------------------------------------------------
// 3. Dynamic Doors, Elevators (Vertical Carry + Collision), Dual-Leaf Gates & Levers
// -------------------------------------------------------------------------------------------------

#[test]
fn flynt_elevator_keeps_collision_and_carries_player_up_and_down() {
    let lift = Door::synthetic_elevator(
        ExportKey {
            level: 0,
            export: 10,
        },
        "SouthernShelf.PanelHousePlatform_0",
        [0.0, 0.0, 100.0],
        [140.0, 140.0, ],
        24.0,
        400.0,
        1.0,
        Some("flynt_ship_lift".to_string()),
        Some(101),
    );
    let mut doors = DoorsState::from_doors(vec![lift]);
    assert_eq!(
        doors.door_interactivity_class(0),
        Some(DoorInteractivityClass::Elevator)
    );

    let player_shape = Shape::Capsule {
        radius: 34.0,
        half_height: 82.0,
    };
    let mut player_pos = [0.0, 0.0, 100.0 + 82.0]; // feet directly on top of deck (Z = 100)

    // Toggle up via repeatable Flynt lift tag.
    assert_eq!(doors.toggle_by_tag("flynt_ship_lift").len(), 1);
    for _ in 0..60 {
        let res = doors.step_with_rider_carry(1.0 / 60.0, player_pos, &player_shape);
        player_pos[0] += res.rider_carry_delta[0];
        player_pos[1] += res.rider_carry_delta[1];
        player_pos[2] += res.rider_carry_delta[2];
        assert!(
            doors.doors()[0].collision_enabled,
            "elevator collision must stay permanently enabled throughout climb"
        );
    }
    assert!(
        (player_pos[2] - (500.0 + 82.0)).abs() < 2.0,
        "player must ride elevator smoothly to top deck (got Z={})",
        player_pos[2]
    );

    // Toggle back down!
    assert_eq!(doors.toggle_by_tag("flynt_ship_lift").len(), 1);
    for _ in 0..60 {
        let res = doors.step_with_rider_carry(1.0 / 60.0, player_pos, &player_shape);
        player_pos[2] += res.rider_carry_delta[2];
        assert!(
            doors.doors()[0].collision_enabled,
            "elevator collision must stay permanently enabled throughout descent"
        );
    }
    assert!(
        (player_pos[2] - (100.0 + 82.0)).abs() < 2.0,
        "player must ride elevator smoothly back to bottom deck (got Z={})",
        player_pos[2]
    );
}

#[test]
fn dual_leaf_gates_and_first_hour_levers_sync_collision() {
    // Boom & Bewm + Sanctuary main gate dual-leaf sliding arena gates.
    let left_leaf = Door::synthetic_sliding(
        ExportKey {
            level: 0,
            export: 20,
        },
        "Ice.SanctuaryGate_Left",
        [0.0, -90.0, 0.0],
        [0.0, -180.0, 0.0],
        0.5,
        DoorLockState::LockedByStory {
            reason: "Buzz Intercom".to_string(),
        },
        Some("sanctuary_main_gate".to_string()),
        Some(201),
    );
    let right_leaf = Door::synthetic_sliding(
        ExportKey {
            level: 0,
            export: 21,
        },
        "Ice.SanctuaryGate_Right",
        [0.0, 90.0, 0.0],
        [0.0, 180.0, 0.0],
        0.5,
        DoorLockState::LockedByStory {
            reason: "Buzz Intercom".to_string(),
        },
        Some("sanctuary_main_gate".to_string()),
        Some(202),
    );
    let mut doors = DoorsState::from_doors(vec![left_leaf, right_leaf]);
    let mut props_ice = seed_early_game_story_interactables("Ice_P");
    let props_shelf = seed_early_game_story_interactables("SouthernShelf_P");

    assert!(props_ice.get_by_id("three_horns_power_core_socket").is_some());
    assert!(props_ice.get_by_id("sanctuary_main_gate_buzzer").is_some());
    assert!(props_shelf.get_by_id("claptrap_barge_travel").is_some());
    assert!(
        props_shelf
            .get_by_id("flynt_ship_lift_switch")
            .is_some_and(|it| it.repeatable)
    );

    // Locked dual-leaf gate refuses direct toggle.
    assert!(doors.try_toggle_index(0).is_some_and(|o| o.is_locked()));
    assert!(doors.doors()[0].collision_enabled && doors.doors()[1].collision_enabled);

    // Activating the Ice_P Sanctuary Gate buzzer unlocks and opens BOTH leaves symmetrically.
    let ev = props_ice
        .interact_by_id("sanctuary_main_gate_buzzer")
        .expect("buzzer fires");
    let cues = apply_events_to_doors(&[ev], &mut doors);
    assert_eq!(cues.len(), 2);

    let far_player = [900.0, 0.0, 82.0];
    let shape = Shape::Capsule {
        radius: 34.0,
        half_height: 82.0,
    };
    for _ in 0..30 {
        let _ = doors.step(1.0 / 60.0, far_player, &shape);
    }
    assert!(
        !doors.doors()[0].collision_enabled && !doors.doors()[1].collision_enabled,
        "both dual-leaf gate collisions must disable once open"
    );

    // Closing re-enables both leaves cleanly when doorway is clear.
    doors.set_open_by_tag("sanctuary_main_gate", false);
    for _ in 0..40 {
        let _ = doors.step(1.0 / 60.0, far_player, &shape);
    }
    assert!(
        doors.doors()[0].collision_enabled && doors.doors()[1].collision_enabled,
        "both dual-leaf gate collisions must re-enable once closed"
    );
}

#[test]
fn interact_prompt_arbiter_handles_first_hour_vehicle_and_world_kinds() {
    let mut arbiter = InteractPromptArbiter::default();
    let eye = [0.0, 0.0, 64.0];
    let fwd = [1.0, 0.0, 0.0];
    let candidates = [
        InteractCandidate::new(1, InteractCandidateKind::CatchARide, [180.0, 0.0, 64.0]),
        InteractCandidate::new(2, InteractCandidateKind::PowerCoreSocket, [220.0, 60.0, 64.0]),
        InteractCandidate::new(3, InteractCandidateKind::ElevatorSwitch, [220.0, -60.0, 64.0]),
        InteractCandidate::new(4, InteractCandidateKind::VehicleEnter, [260.0, 120.0, 64.0]),
        InteractCandidate::new(5, InteractCandidateKind::MapTravel, [260.0, -120.0, 64.0]),
    ];
    let picked = arbiter.select(eye, fwd, &candidates).expect("catch-a-ride aimed");
    assert_eq!(picked.kind, InteractCandidateKind::CatchARide);
    assert_eq!(picked.primary_prompt, "[E] Catch-A-Ride");
    assert_eq!(picked.hud_frame_hint, "use");
}

// -------------------------------------------------------------------------------------------------
// 4. Optional Real-Install Extraction Check (SouthernShelf_P & Ice_P)
// -------------------------------------------------------------------------------------------------

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_southern_shelf_and_ice_vendor_door_extraction_smoke() {
    let Some(cooked) = discover_bl2_cooked_dir() else {
        eprintln!("Skipping: local BL2 CookedPCConsole not found.");
        return;
    };
    let content_root = cooked
        .parent()
        .and_then(|p| p.parent())
        .unwrap_or(&cooked);
    let census = ow_host::loot::build_scoped_interactive_map_census(
        &cooked,
        &["SouthernShelf_P", "Ice_P"],
    );
    for map_stem in ["SouthernShelf_P", "Ice_P"] {
        let mv = MapView::open_for_mode(&census, content_root, map_stem, ParityMode::Off);
        assert!(mv.is_ok(), "failed to open MapView for {map_stem}: {:?}", mv.err());
    }
}
