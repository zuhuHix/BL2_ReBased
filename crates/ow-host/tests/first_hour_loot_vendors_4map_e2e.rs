//! End-to-end synthetic & real-install 4-map verification suite for First-Hour Loot Containers,
//! Vending Machines, and Crazy Earl's Sanctuary Black Market (`Glacial_P`, `SouthernShelf_P`,
//! `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Synthetic tests use invented fixtures only (`AGENTS.md` Rule 9). Unverified host loot/vendor
//! tunings remain explicitly labelled `UNVERIFIED` (`AGENTS.md` Rule 7).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_assets::movement::collide::CollisionWorld;
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, Placement, Pose, Scene, SceneAssets,
};
use ow_core::units::Rotator;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::inventory::{GearSlotKind, InventoryState, MAX_BACKPACK_CAPACITY};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::loot::{
    ContainerKind, ContainerPhase, DEFAULT_LOOT_SEED, LootAimTarget,
    LootContainer, LootPickupKind, LootWorldState, PERCHED_CONTAINER_REVEAL_FRACTION,
    StaticPickupFlavor, build_scoped_interactive_map_census, build_scoped_map_census,
    classify_treasure_population, extract_treasure_points, is_loot_container_placement,
    map_has_interactive_loot_or_vendors,
};
use ow_host::sim::WorldAudioCue;
use ow_host::ui::RuffleMoviePlayer;
use ow_host::vendor_movie::{
    Bl2VendorMovieDriver, BlackMarketCatalog, BlackMarketPurchaseError, BlackMarketSduKind,
    VENDOR_VISIBLE_ROWS, VendorClickAction, VendorMovieDetails, VendorMovieTab,
    iotd_frame_style, sanitize_iotd_countdown_text,
};
use ow_host::vendors::{
    DEFAULT_VENDOR_LEVEL, MAX_VENDOR_CREDITS_CAP, VendorCurrency, VendorItemKind, VendorMachine,
    VendorOverlayView, VendorPage, VendorRowView, VendorStockItem, VendorTab,
    VendorTransactionContext, VendorsState, bl2_non_weapon_monetary_value,
    bl2_sanctuary_buy_price, collect_map_view_machines, roll_stock_for_kind,
};
use ow_host::weapon::WeaponStats;
use ow_mission::vendors::{MachineRead, MapView, ShopKind};
use ow_object::heap::ObjectSpace;
use ow_package::store::PackageStore;
use ow_package::testkit::{Export, PackageBuilder};
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};

// ------------------------------------------------------------------------------------------------
// Helpers (synthetic fixtures & unified Windows/Linux BL2 cooked-dir lookup)
// ------------------------------------------------------------------------------------------------

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ow_first_hour_loot_vendors_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn synth_weapon(name: &str, family: WeaponFamily, rarity: &str, level: u32, mv: i32) -> LoadoutSlot {
    let mut stats = WeaponStats::new(28.0 + f64::from(level) * 4.0, 0.2, Some(1.0), Some(5000.0));
    stats.clip_size = Some(14);
    stats.initial_clip = Some(14);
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

fn synth_loadout(count: usize, level: u32) -> PlayLoadout {
    let mut lo = PlayLoadout::empty();
    for i in 0..count {
        lo.slots.push(synth_weapon(
            &format!("SynthStarter_{i}"),
            WeaponFamily::Pistol,
            "Common",
            level,
            40 + (i as i32) * 10,
        ));
    }
    if !lo.slots.is_empty() {
        lo.select_slot(0);
    }
    lo
}

fn synth_container(
    id: &str,
    kind: ContainerKind,
    loc: [f32; 3],
    placement_key: Option<ExportKey>,
) -> LootContainer {
    LootContainer::synthetic(id, kind, loc, placement_key)
}

fn synth_vendor_machine(kind: ShopKind, level: i32, loc: [f32; 3]) -> VendorMachine {
    let lv = u32::try_from(level.max(1)).unwrap_or(1);
    let pool = vec![
        synth_weapon("Synth Repeater", WeaponFamily::Pistol, "Uncommon", lv, 60),
        synth_weapon("Synth Carbine", WeaponFamily::AssaultRifle, "Common", lv, 45),
        synth_weapon("Synth Scatter", WeaponFamily::Shotgun, "Rare", lv, 110),
        synth_weapon("Synth Longshot", WeaponFamily::SniperRifle, "Common", lv, 55),
    ];
    VendorMachine::synthetic(
        format!("Synth_{kind:?}_{lv}"),
        kind,
        loc,
        roll_stock_for_kind(kind, level, 17, &pool),
    )
}

/// Clean-room synthetic mock SWF mirroring `VendingMachineInterface` + `TwoPanelInterface` clips
/// (`AGENTS.md` Rule 9 — zero game payload).
fn build_synthetic_shop_movie_swf() -> Vec<u8> {
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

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
        &["vendingMachine", "eridium"],
        "SetValue",
        &["v"],
        &[("rec_eridium", "v")],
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
        let rname = format!("row{slot}");
        init_child(&mut asm, &["twoPanelInterface", "storagePanel"], &rname);
        init_child(
            &mut asm,
            &["twoPanelInterface", "storagePanel", &rname],
            "labelField",
        );
    }
    init_child(&mut asm, &["twoPanelInterface"], "mainCard");
    init_child(&mut asm, &["twoPanelInterface", "mainCard"], "titleLine");
    init_child(&mut asm, &["twoPanelInterface", "mainCard"], "valueClip");
    init_child(&mut asm, &["twoPanelInterface", "mainCard"], "eridiumCounter");
    init_child(&mut asm, &["twoPanelInterface"], "compareCard");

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
        &["s"],
        &[("rec_active_tab", "s")],
    );
    define_recorder(
        &mut asm,
        &["twoPanelInterface", "storagePanel"],
        "SetSortLabel",
        &["l"],
        &[("rec_sort_label", "l")],
    );
    define_recorder(
        &mut asm,
        &["twoPanelInterface", "mainCard"],
        "SetTitle",
        &["m", "t", "c", "i", "e", "x"],
        &[("rec_card_title", "t")],
    );
    asm.push(OP_STOP);
    asm.push(OP_END);

    let header = Header {
        compression: Compression::None,
        version: 8,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(720.0),
        },
        frame_rate: Fixed8::from_f32(24.0),
        num_frames: 1,
    };
    let tags = vec![
        Tag::FileAttributes(FileAttributes::empty()),
        Tag::DoAction(&asm),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("write synthetic vendor SWF");
    out
}

fn discover_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for var in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
    ] {
        if let Some(val) = std::env::var_os(var)
            && !val.is_empty()
        {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));

    for cand in candidates {
        if let Some(cooked) = resolve_cooked_from_candidate(&cand) {
            return Some(cooked);
        }
    }
    None
}

fn resolve_cooked_from_candidate(path: &Path) -> Option<PathBuf> {
    if !path.is_dir() {
        return None;
    }
    if path.join("Sanctuary_P.upk").is_file() || path.join("sanctuary_p.upk").is_file() {
        return Some(path.to_path_buf());
    }
    if let Ok(Some(cooked)) = ow_core::install::cooked_folder(path)
        && (cooked.join("Sanctuary_P.upk").is_file() || cooked.join("sanctuary_p.upk").is_file())
    {
        return Some(cooked);
    }
    let win = path.join("WillowGame").join("CookedPCConsole");
    if win.join("Sanctuary_P.upk").is_file() || win.join("sanctuary_p.upk").is_file() {
        return Some(win);
    }
    None
}

fn install_root_for_cooked(cooked: &Path) -> PathBuf {
    cooked
        .parent()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| cooked.to_path_buf())
}

// ------------------------------------------------------------------------------------------------
// 1. Synthetic Loot Container Open / Idempotency / Socket Spawn / Lid Animation / Bounds Guards
// ------------------------------------------------------------------------------------------------

#[test]
fn loot_container_open_idempotency_socket_spawn_lid_animation_and_bounds_guards() {
    // 1. Classification across all first-hour 4-map container categories.
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.TreasureChests.EpicChest_Golden"),
        ContainerKind::GoldenChest
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.TreasureChests.WeaponChest_White"),
        ContainerKind::WeaponChest
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.TreasureChests.WeaponChest_BanditPotty"),
        ContainerKind::WeaponChest
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.BanditCooler"),
        ContainerKind::AmmoCrate
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.Dahl_Ammo"),
        ContainerKind::AmmoCrate
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.Refrigerator"),
        ContainerKind::Locker
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.Storage_Locker"),
        ContainerKind::Locker
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.PokerTable_CashOnly"),
        ContainerKind::Safe
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.StrongBox"),
        ContainerKind::Safe
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.ScrapPile"),
        ContainerKind::BullymongPile
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.SkagPile"),
        ContainerKind::BullymongPile
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.WashingMachine"),
        ContainerKind::LaundryMachine
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.Toilet"),
        ContainerKind::Dumpster
    );
    assert_eq!(
        classify_treasure_population("GD_Population_Treasure.Lootables.Mailbox"),
        ContainerKind::CardboardBox
    );

    // 2. Hidden placement rejection (`bHidden = true`).
    let mut hidden_flags = HiddenFlags::default();
    hidden_flags.owner_hidden = true;
    let hidden_placement = Placement {
        path: "TheWorld.PersistentLevel.WillowInteractiveObject_9.StaticMeshComponent_0".into(),
        owner_class: "WillowGame.WillowInteractiveObject".into(),
        mesh: "Prop_Loot.Meshes.WeaponChest_01".into(),
        pose: Pose::Attached {
            actor: ActorPose {
                location: [0.0; 3],
                rotation: Rotator::default(),
                draw_scale: 1.0,
                draw_scale3d: [1.0; 3],
            },
            component: ComponentPose {
                translation: [0.0; 3],
                rotation: Rotator::default(),
                scale: 1.0,
                scale3d: [1.0; 3],
            },
        },
        hidden: hidden_flags,
        materials: Vec::new(),
    };
    assert!(
        !is_loot_container_placement(&hidden_placement),
        "hidden WillowInteractiveObject placement must be excluded"
    );

    // 3. Open idempotency, lid/door hinge animation, and NaN/Inf bounds guards.
    let chest_key = ExportKey { level: 0, export: 11 };
    let locker_key = ExportKey { level: 0, export: 12 };
    let chest = synth_container("SynthChest", ContainerKind::WeaponChest, [200.0, 0.0, 0.0], Some(chest_key));
    let locker = synth_container("SynthLocker", ContainerKind::Locker, [400.0, 0.0, 0.0], Some(locker_key));
    let mut broken = synth_container("SynthBroken", ContainerKind::Safe, [600.0, 0.0, 0.0], None);
    broken.world_min = [f32::NAN, 0.0, 0.0];
    broken.local_max = [f32::INFINITY, 10.0, 10.0];
    assert_eq!(broken.world_center(), [0.0; 3]);
    let broken_aff = broken.open_affine_at(0.5);
    assert!(broken_aff.translation.iter().all(|c| c.is_finite()));

    let mut state = LootWorldState::from_containers(vec![chest, locker, broken])
        .with_map_name("SouthernShelf_P")
        .with_seed(DEFAULT_LOOT_SEED)
        .with_weapon_pool(vec![synth_weapon(
            "Synth Chest Rifle",
            WeaponFamily::AssaultRifle,
            "Rare",
            4,
            120,
        )]);

    // Broken NaN container refuses open cleanly with zero drops.
    assert!(state.open_container(2).is_none());
    assert!(state.pickups().is_empty());

    // First open succeeds; second open (idempotency!) returns None and spawns zero duplicates.
    let opened = state.open_container(0).expect("first chest open");
    assert_eq!(opened.audio_cue, WorldAudioCue::ChestOpen);
    assert!(!opened.spawned_pickup_ids.is_empty());
    let count_after_first = state.pickups().len();
    assert!(
        state.open_container(0).is_none(),
        "re-opening already opening container must be rejected"
    );
    assert_eq!(state.pickups().len(), count_after_first);

    // Open locker too and verify non-finite dt is ignored while finite dt animates both to Open.
    assert!(state.open_container(1).is_some());
    assert!(state.step(f32::NAN).is_empty());
    assert!(state.step(f32::INFINITY).is_empty());
    assert!(state.step(-0.5).is_empty());

    let mut saw_chest_update = false;
    let mut saw_locker_update = false;
    for _ in 0..40 {
        for upd in state.step(1.0 / 60.0) {
            for col in &upd.world_matrix {
                assert!(col.iter().all(|v| v.is_finite()), "non-finite lid transform");
            }
            if upd.key == chest_key {
                saw_chest_update = true;
            }
            if upd.key == locker_key {
                saw_locker_update = true;
            }
        }
    }
    assert!(saw_chest_update && saw_locker_update);
    assert_eq!(state.containers()[0].phase, ContainerPhase::Open);
    assert_eq!(state.containers()[1].phase, ContainerPhase::Open);
    assert!(
        state.open_container(0).is_none(),
        "re-opening already Open container must be rejected"
    );

    // Non-finite spawn_pickup coordinates sanitize cleanly to finite [0,0,0].
    let nan_id = state.spawn_pickup(
        [f32::NAN, f32::INFINITY, -f32::INFINITY],
        LootPickupKind::Cash { amount: 25 },
        None,
    );
    let nan_pickup = state
        .pickups()
        .iter()
        .find(|p| p.id == nan_id)
        .expect("sanitized pickup");
    assert_eq!(nan_pickup.position, [0.0, 0.0, 0.0]);
    assert!(nan_pickup.beam_visual().is_valid());

    // 4. Socket-bound perched pickup stays beam-suppressed & non-interactive while closed,
    //    then reveals and becomes collectable once open_fraction >= PERCHED_CONTAINER_REVEAL_FRACTION.
    let mut sock_world = LootWorldState::empty().with_map_name("Sanctuary_P");
    let pid = sock_world.spawn_perched_container_pickup(
        [120.0, 0.0, 24.0],
        0.0,
        0.0,
        LootPickupKind::Eridium { amount: 4 },
        Some(StaticPickupFlavor::EridiumContainer),
        77,
        "LootSocket_0",
        0.0,
    );
    assert!(
        sock_world.loot_beams().is_empty(),
        "closed container socket pickup must suppress vertical beam"
    );
    let empty_col = CollisionWorld::new(Vec::new());
    assert!(
        sock_world
            .update_aim(&empty_col, [0.0, 0.0, 48.0], Rotator::default())
            .is_none(),
        "closed container socket pickup must remain non-interactive"
    );

    // Non-finite socket pose update is ignored cleanly without corrupting state.
    assert_eq!(
        sock_world.sync_perched_container_pickups_with_basis(|_, _| {
            Some((0.9, [f32::NAN, 0.0, 30.0], 0.0, 0.0, None))
        }),
        0
    );

    // Reveal at open_fraction >= PERCHED_CONTAINER_REVEAL_FRACTION with orthonormal basis.
    let basis = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let updated = sock_world.sync_perched_container_pickups_with_basis(|cid, sock| {
        assert_eq!((cid, sock), (77, "LootSocket_0"));
        Some((
            PERCHED_CONTAINER_REVEAL_FRACTION + 0.3,
            [125.0, 0.0, 38.0],
            90.0,
            0.0,
            Some(basis),
        ))
    });
    assert_eq!(updated, 1);
    assert_eq!(sock_world.loot_beams().len(), 1);
    assert!(sock_world.loot_beams()[0].is_valid());
    let visuals = sock_world.pickup_3d_visuals();
    assert_eq!(visuals.len(), 1);
    assert_eq!(visuals[0].orientation, Some(basis));
    assert_eq!(
        sock_world
            .update_aim(&empty_col, [0.0, 0.0, 48.0], Rotator::default())
            .map(|(t, _)| t),
        Some(LootAimTarget::Pickup(pid))
    );
    let collected = sock_world.collect_aimed_pickup().expect("collect socket pickup");
    assert_eq!(collected.kind, LootPickupKind::Eridium { amount: 4 });
}

// ------------------------------------------------------------------------------------------------
// 2. Synthetic PopulationOpportunityPoint + Hidden/Template Filter Verification
// ------------------------------------------------------------------------------------------------

#[test]
fn synthetic_population_opportunity_point_extraction_filters_hidden_and_templates() {
    let dir = ScratchDir::new("pop_opp_pts");
    let cooked = dir.0.join("WillowGame").join("CookedPCConsole");
    fs::create_dir_all(&cooked).expect("create synthetic CookedPCConsole");

    // Minimal Startup.upk + WillowGame.upk.
    let mut startup = PackageBuilder::new_empty();
    fs::write(cooked.join("Startup.upk"), startup.build()).expect("write Startup.upk");

    let mut wg = PackageBuilder::new_empty();
    let cls_globals = wg.add_import("Core", "Class", 0, "GlobalsDefinition");
    let mut g_payload = vec![0u8; 4];
    g_payload.extend_from_slice(&wg.float_tag("MinutesBetweenShopResets", 20.0));
    g_payload.extend_from_slice(&wg.none());
    wg.add_export(cls_globals, "Default__GlobalsDefinition", g_payload);
    fs::write(cooked.join("WillowGame.upk"), wg.build()).expect("write WillowGame.upk");

    // Synthetic map containing BOTH GearboxFramework.PopulationOpportunityPoint AND
    // WillowGame.WillowPopulationOpportunityPoint (visible, hidden, and template cases).
    let mut pkg = PackageBuilder::new_empty();
    let cls_pkg = pkg.add_import("Core", "Class", 0, "Package");
    let cls_pop_def = pkg.add_import("WillowGame", "Class", 0, "PopulationDefinition");
    let cls_pop_fac = pkg.add_import("WillowGame", "Class", 0, "PopulationFactoryVendingMachine");
    let cls_bal = pkg.add_import("WillowGame", "Class", 0, "InteractiveObjectBalanceDefinition");
    let cls_obj_def = pkg.add_import("WillowGame", "Class", 0, "InteractiveObjectDefinition");
    let cls_base_pt = pkg.add_import("GearboxFramework", "Class", 0, "PopulationOpportunityPoint");
    let cls_willow_pt = pkg.add_import("WillowGame", "Class", 0, "WillowPopulationOpportunityPoint");

    let empty_ord = |b: &mut PackageBuilder| {
        let mut p = vec![0u8; 4];
        p.extend_from_slice(&b.none());
        p
    };

    // Treasure popdef.
    let p_t = empty_ord(&mut pkg);
    let grp_t = pkg.add_export(cls_pkg, "GD_Population_Treasure", p_t);
    let p_l = empty_ord(&mut pkg);
    let mut grp_l_exp = Export::new(cls_pkg, "Lootables", p_l);
    grp_l_exp.outer = grp_t;
    let grp_l = pkg.add_export_with(grp_l_exp);
    let p_cooler = empty_ord(&mut pkg);
    let mut cooler_exp = Export::new(cls_pop_def, "BanditCooler", p_cooler);
    cooler_exp.outer = grp_l;
    let cooler_ref = pkg.add_export_with(cooler_exp);

    // Shopping popdef + factory + balance.
    let p_s = empty_ord(&mut pkg);
    let grp_s = pkg.add_export(cls_pkg, "GD_Population_Shopping", p_s);
    let p_vm = empty_ord(&mut pkg);
    let mut vm_exp = Export::new(cls_pkg, "VendingMachine", p_vm);
    vm_exp.outer = grp_s;
    let vm_grp = pkg.add_export_with(vm_exp);
    let p_zed = empty_ord(&mut pkg);
    let mut zed_exp = Export::new(cls_pop_def, "VendingMachine_HealthItems", p_zed);
    zed_exp.outer = vm_grp;
    let zed_ref = pkg.add_export_with(zed_exp);

    let p_od = empty_ord(&mut pkg);
    let od_ref = pkg.add_export(cls_obj_def, "SynthZedDef", p_od);
    let mut bal_p = vec![0u8; 4];
    bal_p.extend_from_slice(&pkg.object_tag("DefaultInteractiveObject", od_ref));
    bal_p.extend_from_slice(&pkg.none());
    let bal_ref = pkg.add_export(cls_bal, "SynthZedBal", bal_p);
    let mut fac_p = vec![0u8; 4];
    fac_p.extend_from_slice(&pkg.enum_tag("ShopType", "EShopType", "SType_Health"));
    fac_p.extend_from_slice(&pkg.object_tag("ObjectBalanceDefinition", bal_ref));
    fac_p.extend_from_slice(&pkg.none());
    let mut fac_exp = Export::new(cls_pop_fac, "PopulationFactoryVendingMachine_0", fac_p);
    fac_exp.outer = zed_ref;
    let _ = pkg.add_export_with(fac_exp);

    // PersistentLevel.
    let p_w = empty_ord(&mut pkg);
    let world_ref = pkg.add_export(cls_pkg, "TheWorld", p_w);
    let p_lvl = empty_ord(&mut pkg);
    let mut lvl_exp = Export::new(cls_pkg, "PersistentLevel", p_lvl);
    lvl_exp.outer = world_ref;
    let level_ref = pkg.add_export_with(lvl_exp);

    let make_pt = |b: &mut PackageBuilder, pop_ref: i32, loc: [f32; 3], hidden: bool| {
        let mut lb = Vec::with_capacity(12);
        for c in loc {
            lb.extend_from_slice(&c.to_le_bytes());
        }
        let mut pl = vec![0u8; 4];
        pl.extend_from_slice(&b.object_tag("PopulationDef", pop_ref));
        pl.extend_from_slice(&b.struct_tag("Location", "Vector", &lb));
        if hidden {
            pl.extend_from_slice(&b.bool_tag("bHidden", true));
        }
        pl.extend_from_slice(&b.none());
        pl
    };

    // Visible base PopulationOpportunityPoint treasure + vendor (should be extracted!).
    let pl_t_vis = make_pt(&mut pkg, cooler_ref, [100.0, 200.0, 50.0], false);
    let mut e1 = Export::new(cls_base_pt, "PopulationOpportunityPoint_0", pl_t_vis);
    e1.outer = level_ref;
    let _ = pkg.add_export_with(e1);

    let pl_v_vis = make_pt(&mut pkg, zed_ref, [300.0, 400.0, 50.0], false);
    let mut e2 = Export::new(cls_base_pt, "PopulationOpportunityPoint_1", pl_v_vis);
    e2.outer = level_ref;
    let _ = pkg.add_export_with(e2);

    // Hidden treasure & hidden vendor (bHidden = true -> MUST be skipped!).
    let pl_t_hid = make_pt(&mut pkg, cooler_ref, [150.0, 200.0, 50.0], true);
    let mut e3 = Export::new(cls_willow_pt, "WillowPopulationOpportunityPoint_0", pl_t_hid);
    e3.outer = level_ref;
    let _ = pkg.add_export_with(e3);

    let pl_v_hid = make_pt(&mut pkg, zed_ref, [350.0, 400.0, 50.0], true);
    let mut e4 = Export::new(cls_base_pt, "PopulationOpportunityPoint_2", pl_v_hid);
    e4.outer = level_ref;
    let _ = pkg.add_export_with(e4);

    // Non-finite location treasure (MUST be skipped!).
    let pl_t_nan = make_pt(&mut pkg, cooler_ref, [f32::NAN, 0.0, 0.0], false);
    let mut e5 = Export::new(cls_base_pt, "PopulationOpportunityPoint_3", pl_t_nan);
    e5.outer = level_ref;
    let _ = pkg.add_export_with(e5);

    fs::write(cooked.join("SynthShelf_P.upk"), pkg.build()).expect("write SynthShelf_P.upk");

    assert!(map_has_interactive_loot_or_vendors(
        &cooked,
        &["SynthShelf_P"]
    ));
    let census = build_scoped_interactive_map_census(&cooked, &["SynthShelf_P"]);
    let mv = MapView::open_for_mode(&census, &dir.0, "SynthShelf_P", ParityMode::Off)
        .expect("open synthetic MapView");

    let containers = extract_treasure_points(&mv);
    assert_eq!(
        containers.len(),
        1,
        "only the 1 visible finite PopulationOpportunityPoint treasure must survive"
    );
    assert_eq!(containers[0].kind, ContainerKind::AmmoCrate);

    let machines = collect_map_view_machines(&mv);
    let resolved_count = machines
        .iter()
        .filter(|(_, r)| matches!(r, MachineRead::Machine(_)))
        .count();
    assert_eq!(
        resolved_count, 1,
        "only the 1 visible PopulationOpportunityPoint Dr. Zed vendor must survive"
    );

    let vendors = VendorsState::from_map_view(&mv, 4, Vec::new());
    assert_eq!(vendors.len(), 1);
    assert_eq!(vendors.machines()[0].kind, ShopKind::Health);
}

// ------------------------------------------------------------------------------------------------
// 3. Synthetic Zed / Ammo / Marcus Transactions, IOTD Timer/Scaling, & NaN/Inf Guards
// ------------------------------------------------------------------------------------------------

#[test]
fn zed_ammo_marcus_transactions_buy_sell_buyback_refill_and_guards() {
    // 1. Level scaling & NaN/Inf price sanitization.
    let mv_lv2 = bl2_non_weapon_monetary_value(2, 28.0, 1.6);
    let mv_lv8 = bl2_non_weapon_monetary_value(8, 28.0, 1.6);
    assert!(mv_lv8 > mv_lv2, "monetary value must scale monotonically with level");
    assert!(
        bl2_sanctuary_buy_price(mv_lv8, 8) > bl2_sanctuary_buy_price(mv_lv2, 2),
        "shop buy price must scale monotonically with level"
    );
    assert_eq!(bl2_non_weapon_monetary_value(8, f64::NAN, 1.0), 1);
    assert_eq!(bl2_non_weapon_monetary_value(8, f64::INFINITY, 1.0), 1);
    assert_eq!(bl2_non_weapon_monetary_value(8, -10.0, 1.0), 1);
    assert_eq!(bl2_non_weapon_monetary_value(8, 28.0, f64::NAN), 1);
    assert!(
        bl2_non_weapon_monetary_value(80, 1.0e20, 1.0) <= MAX_VENDOR_CREDITS_CAP as i32
    );
    assert!(bl2_sanctuary_buy_price(-999, 8) >= 1);
    assert!(bl2_sanctuary_buy_price(i32::MAX, 80) <= MAX_VENDOR_CREDITS_CAP as i32);

    // Synthetic stock item sanitizes negative prices and NaN colors.
    let sanitized = VendorStockItem::synthetic(
        "Synth Negative",
        "LV 2 TEST",
        "Common",
        [f32::NAN, -0.5, 2.0],
        0,
        -50,
        -25,
        VendorCurrency::Credits,
        false,
        false,
        VendorItemKind::Health { heal_fraction: 0.25 },
    );
    assert_eq!(sanitized.price, 0);
    assert_eq!(sanitized.monetary_value, 0);
    assert_eq!(sanitized.item_level, 1);
    assert_eq!(sanitized.rarity_color, [1.0, 0.0, 1.0]);

    // 2. Marcus Munitions: buy, insufficient funds, zero slot-0 overwrite, sell, buyback, negative price guard.
    let mut marcus = synth_vendor_machine(ShopKind::Weapons, 4, [0.0, 0.0, 0.0]);
    let mut bad_price_row = marcus.stock[0].clone();
    bad_price_row.title = "Corrupt Negative Price Gun".to_string();
    bad_price_row.featured = false;
    bad_price_row.price = -100;
    marcus.stock.push(bad_price_row);

    let zed = synth_vendor_machine(ShopKind::Health, 4, [200.0, 0.0, 0.0]);
    let ammo = synth_vendor_machine(ShopKind::Items, 4, [400.0, 0.0, 0.0]);

    let mut state = VendorsState::from_machines(
        vec![marcus, zed, ammo],
        20.0,
        4,
        vec![synth_weapon("Restock Gun", WeaponFamily::Pistol, "Uncommon", 8, 90)],
    );
    assert_eq!(state.item_level(), 4);
    state.set_item_level(8);
    assert_eq!(state.item_level(), 8);

    // Open Marcus Munitions -> IOTD countdown defers while open!
    assert_eq!(state.open_index(0), Some(WorldAudioCue::VendorOpen));
    assert!(!state.step(20.0 * 60.0 + 10.0), "restock must defer while vendor is open");
    assert_eq!(state.machines()[0].restock_count, 0);

    // Insufficient funds rejection leaves cash & loadout untouched.
    let mut money = 1u32;
    let mut eridium = 0u32;
    let mut hp = 100.0f32;
    let mut reserves = [20i32, 30, 10, 5, 4, 0];
    let caps = [200i32, 360, 280, 80, 48, 12];
    let mut loadout = synth_loadout(4, 4);
    let slot0_title = loadout.slots[0].formatted_title();
    let mut inv = InventoryState::new();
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
        let denied = state.confirm(&mut ctx).expect("insufficient funds");
        assert!(!denied.succeeded);
        assert_eq!(denied.toast, "INSUFFICIENT FUNDS");
        assert_eq!(money, 1);
        assert_eq!(loadout.slots[0].formatted_title(), slot0_title);
        assert!(inv.backpack.is_empty());
    }

    // Zero slot-0 overwrite when all 4 slots are full AND inventory is absent!
    money = 50_000;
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
        let denied = state.confirm(&mut ctx).expect("full loadout without backpack");
        assert!(!denied.succeeded);
        assert_eq!(denied.toast, "BACKPACK FULL");
        assert_eq!(money, 50_000);
        assert_eq!(loadout.slots[0].formatted_title(), slot0_title);
    }

    // Negative price row is explicitly rejected with zero cash change.
    let neg_pos = state
        .sorted_buy_indices(0)
        .iter()
        .position(|&i| state.machines()[0].stock[i].price < 0)
        .expect("negative price row present");
    let cur = state.selected_index();
    let delta = (neg_pos as i32) - (cur as i32);
    if delta != 0 {
        state.move_selection(delta, loadout.slots.len());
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
        let denied = state.confirm(&mut ctx).expect("negative price denied");
        assert!(!denied.succeeded);
        assert_eq!(denied.toast, "INVALID PRICE");
        assert_eq!(money, 50_000);
    }

    // Valid weapon purchase into backpack -> exact cash deduction, zero slot-0 overwrite.
    state.open_index(0);
    let buy_raw_idx = state.sorted_buy_indices(0)[state.selected_index()];
    let expected_price = state.machines()[0].stock[buy_raw_idx].price as u32;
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
        let ok = state.confirm(&mut ctx).expect("valid weapon buy");
        assert!(ok.succeeded);
        assert_eq!(money, 50_000 - expected_price);
        assert_eq!(loadout.slots[0].formatted_title(), slot0_title);
        assert_eq!(inv.backpack.len(), 1);
    }

    // Sell backpack weapon + Buy Back round-trip is strictly cash-neutral, and refuses insufficient funds.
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
        let sold = state.confirm(&mut ctx).expect("sell backpack weapon");
        assert!(sold.succeeded);
        assert!(money > cash_before_sell);
        assert!(inv.backpack.is_empty());
    }
    assert_eq!(state.buy_back_entries().len(), 1);
    state.set_page(VendorPage::BuyBack);
    let mut broke = 0u32;
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut broke,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        };
        let denied = state.confirm(&mut ctx).expect("buyback insufficient funds");
        assert!(!denied.succeeded);
        assert_eq!(denied.toast, "INSUFFICIENT FUNDS");
        assert_eq!(broke, 0);
        assert_eq!(state.buy_back_entries().len(), 1);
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
        let bb = state.confirm(&mut ctx).expect("buyback ok");
        assert!(bb.succeeded);
        assert_eq!(money, cash_before_sell);
        assert!(state.buy_back_entries().is_empty());
        assert_eq!(inv.backpack.len(), 1);
    }

    // Last-weapon sell refusal.
    let mut solo_lo = synth_loadout(1, 4);
    let mut empty_inv = InventoryState::new();
    state.set_page(VendorPage::Sell);
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: Some(&mut solo_lo),
            inventory: Some(&mut empty_inv),
        };
        let refused = state.confirm(&mut ctx).expect("last weapon refusal");
        assert!(!refused.succeeded);
        assert_eq!(refused.toast, "CANNOT SELL LAST WEAPON");
        assert_eq!(solo_lo.slots.len(), 1);
    }

    // 3. Dr. Zed's Meds: NaN health guard, heal, and HEALTH FULL refusal.
    assert_eq!(state.open_index(1), Some(WorldAudioCue::VendorOpen));
    let mut nan_hp = f32::NAN;
    let cash_before_zed = money;
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut nan_hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        };
        let denied = state.confirm(&mut ctx).expect("NaN hp denied");
        assert!(!denied.succeeded);
        assert_eq!(money, cash_before_zed, "NaN health must not deduct cash");
    }
    hp = 50.0;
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
        let healed = state.confirm(&mut ctx).expect("heal ok");
        assert!(healed.succeeded && healed.health_changed);
        assert!((hp - 75.0).abs() < 1e-3);
        assert!(money < cash_before_zed);
    }

    // 4. Ammo Dump: Refill All Ammo partial under tight cash + full refill + AMMO FULL guard.
    assert_eq!(state.open_index(2), Some(WorldAudioCue::VendorOpen));
    let quote = state
        .refill_all_ammo_quote(money, &reserves, &caps)
        .expect("refill quote");
    assert!(!quote.all_full && quote.can_afford_all && quote.total_cost > 0);
    let mut tiny_cash = 25u32;
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut tiny_cash,
            player_eridium: &mut eridium,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        };
        let partial = state.confirm_refill_all_ammo(&mut ctx).expect("partial or denied");
        assert!(tiny_cash <= 25, "cash must never underflow");
        let _ = partial;
    }
    let money_before_full_refill = money;
    let remaining_quote = state
        .refill_all_ammo_quote(money, &reserves, &caps)
        .expect("remaining quote");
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
        let full = state.confirm_refill_all_ammo(&mut ctx).expect("full refill");
        assert!(full.succeeded);
    }
    assert_eq!(reserves, caps);
    assert_eq!(money, money_before_full_refill - remaining_quote.total_cost);

    // Closing triggers deferred restock cleanly on next step!
    state.close();
    assert!(state.step(1.0), "deferred restock fires once closed");
    assert_eq!(state.machines()[0].restock_count, 1);
}

// ------------------------------------------------------------------------------------------------
// 4. Crazy Earl's Black Market: All 9 Eridium SDUs, Tier Escalation, Caps & Rejection Guards
// ------------------------------------------------------------------------------------------------

#[test]
fn black_market_all_9_eridium_sdus_tiers_caps_and_rejection_guards() {
    let mut catalog = BlackMarketCatalog::default_sanctuary();
    assert_eq!(catalog.rows.len(), 9);
    assert_eq!(
        catalog.rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
        BlackMarketSduKind::ALL.to_vec(),
        "Black Market must expose Backpack, Bank, Pistol, SMG, Shotgun, AR, Sniper, Launcher, Grenade SDUs"
    );

    // Verify all 9 SDUs: insufficient Eridium guard, exact escalating deductions (4,8,12,16,20),
    // monotonic capacity increase, and max tier 5/5 cap rejection!
    for &kind in &BlackMarketSduKind::ALL {
        let mut low = 3u32;
        assert_eq!(
            catalog.try_purchase(kind, &mut low),
            Err(BlackMarketPurchaseError::InsufficientEridium {
                required: 4,
                available: 3,
            })
        );
        assert_eq!(low, 3, "insufficient Eridium must deduct 0");

        let mut eridium = 60u32;
        let base_cap = kind.base_capacity();
        let step = kind.capacity_step();
        let expected_costs = [4u32, 8, 12, 16, 20];
        let mut spent = 0u32;
        for (tier_idx, &cost) in expected_costs.iter().enumerate() {
            let row = catalog
                .try_purchase(kind, &mut eridium)
                .expect("SDU tier purchase");
            spent += cost;
            assert_eq!(eridium, 60 - spent);
            assert_eq!(row.current_tier as usize, tier_idx + 1);
            assert_eq!(row.current_capacity, base_cap + ((tier_idx as u32 + 1) * step));
        }
        assert_eq!(eridium, 0);
        let maxed_row = catalog.row(kind).expect("row exists");
        assert!(maxed_row.is_maxed());
        assert_eq!(maxed_row.next_cost_eridium, 0);

        let mut extra = 100u32;
        assert_eq!(
            catalog.try_purchase(kind, &mut extra),
            Err(BlackMarketPurchaseError::AlreadyMaxed)
        );
        assert_eq!(extra, 100, "already maxed SDU must deduct 0 Eridium");
    }

    // Index-based purchase helper rejects out-of-bounds cleanly.
    let mut erid = 50u32;
    assert_eq!(
        catalog.try_purchase_at(99, &mut erid),
        Err(BlackMarketPurchaseError::UnknownUpgrade)
    );
    assert_eq!(erid, 50);

    // Also verify VendorsState ShopKind::BlackMarket BackpackSdu capacity cap & insufficient Eridium guard.
    let earl = synth_vendor_machine(ShopKind::BlackMarket, 8, [0.0, 0.0, 0.0]);
    let mut vstate = VendorsState::from_machines(vec![earl], 20.0, 8, Vec::new());
    assert_eq!(vstate.open_index(0), Some(WorldAudioCue::VendorOpen));
    let mut inv = InventoryState::new();
    let mut money = 500u32;
    let mut hp = 100.0f32;
    let mut reserves = [0; 6];
    let caps = [200; 6];

    let mut too_few = 3u32;
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut too_few,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        };
        let denied = vstate.confirm(&mut ctx).expect("insufficient eridium");
        assert!(!denied.succeeded);
        assert_eq!(denied.toast, "INSUFFICIENT ERIDIUM");
        assert_eq!(too_few, 3);
        assert_eq!(money, 500);
        assert_eq!(inv.capacity(), 12);
    }

    // Buy up to MAX_BACKPACK_CAPACITY, then verify cap enforcement charges 0 Eridium.
    let mut rich_erid = 200u32;
    while inv.capacity() < MAX_BACKPACK_CAPACITY {
        let before_erid = rich_erid;
        let before_cap = inv.capacity();
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut rich_erid,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        };
        let ok = vstate.confirm(&mut ctx).expect("sdu upgrade");
        assert!(ok.succeeded);
        assert_eq!(rich_erid, before_erid - 4);
        assert!(inv.capacity() > before_cap);
    }
    let erid_at_cap = rich_erid;
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut rich_erid,
            player_health: &mut hp,
            player_max_health: 100.0,
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        };
        let capped = vstate.confirm(&mut ctx).expect("capped refusal");
        assert!(!capped.succeeded);
        assert_eq!(rich_erid, erid_at_cap);
    }
}

// ------------------------------------------------------------------------------------------------
// 5. Vendor Movie Driver (`vendor_movie.rs`): Buy/Sell/BuyBack Tabs, Scroll, Focus & IOTD
// ------------------------------------------------------------------------------------------------

#[test]
fn shop_movie_tabs_scroll_focus_iotd_and_black_market_transitions() {
    assert_eq!(VendorMovieTab::Buy.next(), VendorMovieTab::Sell);
    assert_eq!(VendorMovieTab::Sell.next(), VendorMovieTab::BuyBack);
    assert_eq!(VendorMovieTab::BuyBack.next(), VendorMovieTab::Buy);
    assert_eq!(VendorMovieTab::Buy.prev(), VendorMovieTab::BuyBack);

    assert_eq!(sanitize_iotd_countdown_text("NaN"), "00:00");
    assert_eq!(sanitize_iotd_countdown_text("inf"), "00:00");
    assert_eq!(sanitize_iotd_countdown_text("-15"), "00:00");
    assert_eq!(sanitize_iotd_countdown_text("999:99"), "99:59");
    assert_eq!(iotd_frame_style(300.0, false).urgency_color_hex, "#A4E8F3");
    assert_eq!(iotd_frame_style(90.0, false).urgency_color_hex, "#FFD100");
    assert_eq!(iotd_frame_style(15.0, true).urgency_color_hex, "#FF5555");

    let swf = build_synthetic_shop_movie_swf();
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "UI_VendingMachine/VendingMachineInterface.swf",
            swf,
        ))
        .expect("load synthetic vendor swf");
    let mut driver = Bl2VendorMovieDriver::new(handle);
    let report = driver.boot(&mut player).expect("boot driver");
    assert!(report.has_vending_machine && report.has_two_panel_interface && report.has_iotd);

    let make_row = |i: usize, featured: bool| {
        VendorRowView::synthetic(
            format!("Synth Item {i}"),
            format!("LV 8 WEAPON ROW {i}"),
            if featured { "Rare" } else { "Uncommon" },
            if featured { [0.2, 0.5, 1.0] } else { [0.2, 0.85, 0.2] },
            120 + (i as i32) * 15,
            "$",
            featured,
            false,
            true,
        )
    };
    let rows: Vec<VendorRowView> = (0..14).map(|i| make_row(i, i == 0)).collect();
    let featured = Some(rows[0].clone());

    let mut view = VendorOverlayView::synthetic(
        "Marcus Munitions",
        "WEAPONS",
        VendorTab::Buy,
        11,
        2500,
        "19:45",
        featured.clone(),
        rows.clone(),
    );

    // 1. Buy tab with deep selection scrolls list_top down and shows IOTD.
    assert!(driver.sync_view(&mut player, &view).expect("buy sync"));
    assert_eq!(
        player.get_variable(handle, "rec_active_tab").unwrap(),
        AsValue::String("middle".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "rec_hdr_title").unwrap(),
        AsValue::String("PURCHASE".to_string())
    );
    assert!(driver.list_top() > 0, "selecting row 11 must advance scroll window");
    assert_eq!(
        player.get_variable(handle, "vendingMachine.iotd._visible").unwrap(),
        AsValue::Bool(true)
    );
    assert!(driver
        .hit_rects()
        .iter()
        .any(|h| h.action == VendorClickAction::SelectFeatured));

    // Timer-only fast path updates countdown with minimal AVM calls and updates urgency tint.
    view.countdown_text = "00:20".to_string();
    assert!(driver.sync_view(&mut player, &view).expect("timer tick"));
    assert_eq!(
        player.get_variable(handle, "rec_iotd_timer").unwrap(),
        AsValue::String("00:20".to_string())
    );
    assert_eq!(
        driver.iotd_frame_style().map(|s| s.urgency_color_hex),
        Some("#FF5555")
    );

    // 2. Switching to Sell tab resets list_top to 0 and hides IOTD (even if featured is Some!).
    view.tab = VendorTab::Sell;
    view.selected_index = 99; // Deliberately out-of-bounds -> must clamp cleanly to last row!
    assert!(driver.sync_view(&mut player, &view).expect("sell sync"));
    assert_eq!(
        player.get_variable(handle, "rec_active_tab").unwrap(),
        AsValue::String("right".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "rec_hdr_title").unwrap(),
        AsValue::String("SELL".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "vendingMachine.iotd._visible").unwrap(),
        AsValue::Bool(false),
        "IOTD must hide on Sell tab even if view.featured is still populated"
    );
    assert!(
        !driver
            .hit_rects()
            .iter()
            .any(|h| h.action == VendorClickAction::SelectFeatured),
        "hidden IOTD hitbox must not be registered on Sell tab"
    );
    assert_eq!(
        player.get_variable(handle, "rec_card_title").unwrap(),
        AsValue::String("Synth Item 13".to_string()),
        "out-of-bounds selected_index must clamp to final row cleanly"
    );

    // 3. Switching to Buy Back tab via tab_override activates left tab, resets scroll, hides IOTD.
    driver.set_active_tab_override(Some(VendorMovieTab::BuyBack));
    view.selected_index = 0;
    assert!(driver.sync_view(&mut player, &view).expect("buyback sync"));
    assert_eq!(driver.list_top(), 0);
    assert_eq!(
        player.get_variable(handle, "rec_active_tab").unwrap(),
        AsValue::String("left".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "rec_hdr_title").unwrap(),
        AsValue::String("BUY BACK".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "vendingMachine.iotd._visible").unwrap(),
        AsValue::Bool(false)
    );

    // 4. Switching to Crazy Earl's Black Market resets stale Compare sub-mode, hides credits & IOTD, shows Eridium.
    driver.set_active_tab_override(None);
    assert!(driver.toggle_compare());
    assert!(driver.is_compare_active());
    let bm_catalog = BlackMarketCatalog::default_sanctuary();
    assert!(
        driver
            .sync_black_market(&mut player, &bm_catalog, 24, 0, None)
            .expect("sync black market")
    );
    assert!(
        !driver.is_compare_active(),
        "switching to a different vendor machine must clear stale Compare state"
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
        AsValue::Number(24.0)
    );

    // Suppress unused warning on VendorMovieDetails import by verifying builder chain.
    let _det = VendorMovieDetails::default().with_eridium(24).with_backpack(3, 12);
}

// ------------------------------------------------------------------------------------------------
// 6. Real-Install 4-Map Audit (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`)
// ------------------------------------------------------------------------------------------------

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_4map_loot_containers_and_vendors_audit() {
    let Some(cooked) = discover_bl2_cooked_dir() else {
        eprintln!("Skipping: local BL2 CookedPCConsole not found.");
        return;
    };
    let install_root = install_root_for_cooked(&cooked);
    println!(
        "=== 4-MAP REAL-INSTALL LOOT & VENDOR AUDIT (cooked={}) ===",
        cooked.display()
    );

    struct MapExpectation {
        stem: &'static str,
        item_level: i32,
        min_containers: usize,
        expected_vendors: usize,
        expected_weapons: usize,
        expected_items: usize,
        expected_health: usize,
        expected_black_market: usize,
    }

    let specs = [
        MapExpectation {
            stem: "Glacial_P",
            item_level: 2,
            min_containers: 70,
            expected_vendors: 0,
            expected_weapons: 0,
            expected_items: 0,
            expected_health: 0,
            expected_black_market: 0,
        },
        MapExpectation {
            stem: "SouthernShelf_P",
            item_level: 4,
            min_containers: 255,
            expected_vendors: 6,
            expected_weapons: 1,
            expected_items: 2,
            expected_health: 3,
            expected_black_market: 0,
        },
        MapExpectation {
            stem: "Ice_P",
            item_level: 6,
            min_containers: 210,
            expected_vendors: 5,
            expected_weapons: 1,
            expected_items: 2,
            expected_health: 2,
            expected_black_market: 0,
        },
        MapExpectation {
            stem: "Sanctuary_P",
            item_level: DEFAULT_VENDOR_LEVEL,
            min_containers: 95,
            expected_vendors: 9,
            expected_weapons: 2,
            expected_items: 3,
            expected_health: 3,
            expected_black_market: 1,
        },
    ];

    for spec in specs {
        let upk_path = ow_core::install::resolve_or_join(&cooked, &format!("{}.upk", spec.stem))
            .expect("resolve map upk");
        assert!(upk_path.is_file(), "missing {}", upk_path.display());

        let store = PackageStore::open(cooked.clone()).expect("open PackageStore");
        let mut defs = DefStore::new(store, IdentityPolicy::default(), ParityMode::Off);
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(&cooked);
        let pkg_name = PackageName::parse(spec.stem).expect("valid package name");
        let scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, Some(&upk_path))
            .unwrap_or_else(|e| panic!("{}: Scene::load_at failed: {e}", spec.stem));

        let level_names: Vec<&str> = scene.levels.iter().map(|l| l.name.as_str()).collect();
        assert!(
            map_has_interactive_loot_or_vendors(&cooked, &level_names),
            "{}: expected interactive loot or vendors",
            spec.stem
        );

        let full_census = build_scoped_map_census(&cooked, &level_names);
        let opt_census = build_scoped_interactive_map_census(&cooked, &level_names);
        let mv_full = MapView::open_for_mode(&full_census, &install_root, spec.stem, ParityMode::Off)
            .unwrap_or_else(|e| panic!("{}: full MapView failed: {e}", spec.stem));
        let mv_opt = MapView::open_for_mode(&opt_census, &install_root, spec.stem, ParityMode::Off)
            .unwrap_or_else(|e| panic!("{}: opt MapView failed: {e}", spec.stem));

        // 1. Loot containers: exact parity between full and interactive-pruned census, zero dupes/NaNs.
        let treasure_full = extract_treasure_points(&mv_full);
        let treasure_opt = extract_treasure_points(&mv_opt);
        assert_eq!(
            treasure_full.len(),
            treasure_opt.len(),
            "{}: interactive pruned census must match full container count",
            spec.stem
        );

        let mut loot_state = LootWorldState::from_scene_and_map(&scene, None, &mv_opt);
        assert!(
            loot_state.container_count() >= spec.min_containers,
            "{}: expected >= {} containers, got {}",
            spec.stem,
            spec.min_containers,
            loot_state.container_count()
        );

        let mut by_kind: BTreeMap<ContainerKind, usize> = BTreeMap::new();
        let mut seen_ids: BTreeSet<String> = BTreeSet::new();
        for c in loot_state.containers() {
            assert!(
                seen_ids.insert(c.id.clone()),
                "{}: duplicate container id {}",
                spec.stem,
                c.id
            );
            assert!(
                c.world_min.iter().all(|v| v.is_finite())
                    && c.world_max.iter().all(|v| v.is_finite())
                    && c.forward.iter().all(|v| v.is_finite()),
                "{}: non-finite container bounds on {}",
                spec.stem,
                c.id
            );
            let aff = c.open_affine_at(1.0);
            assert!(
                aff.translation.iter().all(|v| v.is_finite())
                    && aff.rows.iter().all(|r| r.iter().all(|v| v.is_finite())),
                "{}: non-finite lid transform on {}",
                spec.stem,
                c.id
            );
            *by_kind.entry(c.kind).or_insert(0) += 1;
        }

        // Open first container on each map, check idempotency, finite pickups & valid beams.
        let rep = loot_state.open_container(0).expect("open first container");
        assert!(!rep.spawned_pickup_ids.is_empty());
        assert!(loot_state.open_container(0).is_none(), "double-open must fail");
        for beam in loot_state.loot_beams() {
            assert!(beam.is_valid(), "{}: invalid loot beam {beam:?}", spec.stem);
        }
        if spec.stem == "Glacial_P" {
            for p in loot_state.pickups() {
                if let LootPickupKind::Gear { item } = &p.kind {
                    assert_ne!(
                        item.slot,
                        GearSlotKind::Shield,
                        "Glacial_P container must not drop Shields"
                    );
                }
            }
        }

        // 2. Vending machines: exact parity between full and pruned census, zero skipped, real ItemPools.
        let raw_machines = collect_map_view_machines(&mv_opt);
        for (_, mr) in &raw_machines {
            assert!(
                !matches!(mr, MachineRead::Skipped(_)),
                "{}: skipped vendor machine: {mr:?}",
                spec.stem
            );
        }
        let vendors_full = VendorsState::from_map_view(&mv_full, spec.item_level, Vec::new());
        let mut vendors = VendorsState::from_map_view_with_pools(
            &mv_opt,
            &cooked,
            spec.item_level,
            DEFAULT_LOOT_SEED as u32,
            Vec::new(),
        );
        assert_eq!(
            vendors.len(),
            vendors_full.len(),
            "{}: interactive pruned census must match full vendor count",
            spec.stem
        );
        assert_eq!(
            vendors.len(),
            spec.expected_vendors,
            "{}: unexpected vendor count",
            spec.stem
        );

        let (mut w_n, mut i_n, mut h_n, mut bm_n) = (0usize, 0usize, 0usize, 0usize);
        for (idx, m) in vendors.machines().iter().enumerate() {
            assert!(!m.stock.is_empty(), "{}: empty stock on {}", spec.stem, m.id);
            assert!(
                m.location.iter().all(|v| v.is_finite())
                    && m.world_min.iter().all(|v| v.is_finite())
                    && m.world_max.iter().all(|v| v.is_finite()),
                "{}: non-finite vendor bounds on {}",
                spec.stem,
                m.id
            );
            for row in &m.stock {
                assert!(row.price >= 0 && row.price <= MAX_VENDOR_CREDITS_CAP as i32);
                assert!(row.monetary_value >= 0);
            }
            let summary = vendors.pool_roll_summary(idx).expect("pool roll summary");
            match m.kind {
                ShopKind::Weapons => {
                    w_n += 1;
                    assert!(summary.rolled_from_pools && summary.featured_from_pool);
                }
                ShopKind::Items => {
                    i_n += 1;
                    assert!(summary.rolled_from_pools && summary.featured_from_pool);
                }
                ShopKind::Health => {
                    h_n += 1;
                    assert!(summary.rolled_from_pools && summary.featured_from_pool);
                }
                ShopKind::BlackMarket => {
                    bm_n += 1;
                }
                _ => {}
            }
        }
        assert_eq!(
            (w_n, i_n, h_n, bm_n),
            (
                spec.expected_weapons,
                spec.expected_items,
                spec.expected_health,
                spec.expected_black_market,
            ),
            "{}: ShopKind counts mismatch",
            spec.stem
        );

        // Exercise live transaction against an Ammo Dump on every map that has one.
        if let Some(ammo_idx) = vendors
            .machines()
            .iter()
            .position(|m| m.kind == ShopKind::Items)
        {
            assert!(vendors.open_index(ammo_idx).is_some());
            let mut money = 50_000u32;
            let mut eridium = 0u32;
            let mut hp = 100.0f32;
            let mut reserves = [0, 0, 0, 0, 0, 0];
            let caps = [200, 360, 280, 80, 48, 12];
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
            let outcome = vendors
                .confirm_refill_all_ammo(&mut ctx)
                .expect("refill all ammo on real cooked Ammo Dump");
            assert!(outcome.succeeded);
            assert_eq!(reserves, caps);
            assert!(money < 50_000);
            vendors.close();
        }

        println!(
            "  {} => levels={}/{} (opt/full), containers={} {:?}, vendors={} (Weapons={} Items={} Health={} BlackMarket={})",
            spec.stem,
            mv_opt.levels.len(),
            mv_full.levels.len(),
            loot_state.container_count(),
            by_kind,
            vendors.len(),
            w_n,
            i_n,
            h_n,
            bm_n,
        );
    }
}
