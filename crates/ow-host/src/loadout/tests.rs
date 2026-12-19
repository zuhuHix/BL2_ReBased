//! Synthetic unit tests for [`super`] (`crates/ow-host/src/loadout.rs`).
//!
//! Invented objects, names, stats, and coordinates only (AGENTS.md rule 9): zero game data.
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::testkit::{PackageBuilder, ints};

use super::*;
use crate::movement::collide::{Brush, CollisionWorld};

static NEXT_TMP: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ow_host_loadout_{tag}_{}_{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn empty_world() -> CollisionWorld {
    CollisionWorld::new(Vec::new())
}

fn wall_world(x: f64) -> CollisionWorld {
    let (lo, hi) = ([x, -500.0, -500.0], [x + 40.0, 500.0, 500.0]);
    let mut pts = Vec::new();
    for i in 0..8 {
        pts.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    CollisionWorld::new(vec![Brush::from_hull(&pts, &[], 3).unwrap()])
}

fn toy_stats(damage: f64, fire_interval: f64, clip_size: i32, reload_time: f64) -> WeaponStats {
    let mut ws = WeaponStats::new(damage, fire_interval, Some(1.0), Some(4000.0));
    ws.clip_size = Some(clip_size);
    ws.initial_clip = Some(clip_size);
    ws.shot_cost = 1;
    ws.reload_time = Some(reload_time);
    ws
}

fn toy_loadout() -> PlayLoadout {
    let slots = vec![
        LoadoutSlot::new(
            "ToySidearm",
            "Acme",
            WeaponFamily::Pistol,
            "Rare",
            8,
            toy_stats(25.0, 0.20, 12, 1.8),
            GestaltParts::default(),
        ),
        LoadoutSlot::new(
            "ToySub",
            "Boreal",
            WeaponFamily::Smg,
            "Uncommon",
            8,
            toy_stats(14.0, 0.10, 28, 2.0),
            GestaltParts::default(),
        ),
        LoadoutSlot::new(
            "ToyCarbine",
            "Cobalt",
            WeaponFamily::AssaultRifle,
            "Epic",
            8,
            toy_stats(30.0, 0.16, 24, 2.4),
            GestaltParts::default(),
        ),
        LoadoutSlot::new(
            "ToyScatter",
            "Dune",
            WeaponFamily::Shotgun,
            "Legendary",
            8,
            toy_stats(18.0, 0.60, 6, 2.8),
            GestaltParts::default(),
        ),
    ];
    PlayLoadout::new(slots)
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Slot switching, wrap-around cycling, out-of-range clamp, reload abort & per-slot magazine preservation
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn slot_switching_clamps_cycles_and_preserves_magazines_and_aborts_reload() {
    let mut loadout = toy_loadout();
    let world = wall_world(500.0);
    let dt = 1.0 / 60.0;

    assert_eq!(loadout.len(), 4);
    assert_eq!(loadout.active_index(), 0);
    assert!(!loadout.select_slot(0), "re-selecting active slot is a no-op");
    assert!(!loadout.select_key(0), "1-based key 0 is ignored");

    // Fire 2 rounds from slot 0 (12 -> 10), then start reloading.
    let mut step = 1u64;
    let slot0 = loadout.active_slot_mut().unwrap();
    assert!(slot0.gun.step(&world, true, [0.0; 3], Rotator::default(), dt, step).is_some());
    for _ in 0..15 {
        step += 1;
        slot0.gun.step(&world, true, [0.0; 3], Rotator::default(), dt, step);
    }
    assert_eq!(slot0.gun.ammo().unwrap().in_clip, 10);
    assert!(slot0.gun.begin_reload(), "manual reload should start on partial clip");
    assert!(slot0.gun.is_reloading());

    // Re-selecting slot 0 while reloading must NOT abort reload.
    assert!(!loadout.select_slot(0));
    assert!(loadout.active_slot().unwrap().gun.is_reloading());

    // Switching to slot 2 via 1-based key '2' aborts slot 0's reload and preserves its 10/12 rounds.
    assert!(loadout.select_key(2));
    assert_eq!(loadout.active_index(), 1);
    assert!(!loadout.slots[0].gun.is_reloading(), "outgoing slot reload must abort cleanly");
    assert_eq!(loadout.slots[0].gun.ammo().unwrap().in_clip, 10, "slot 0 magazine preserved");
    assert_eq!(loadout.slots[1].gun.ammo().unwrap().in_clip, 28, "slot 1 magazine untouched");

    // Fire 1 round from slot 1 (28 -> 27).
    let slot1 = loadout.active_slot_mut().unwrap();
    assert!(slot1.gun.step(&world, true, [0.0; 3], Rotator::default(), dt, 100).is_some());
    assert_eq!(slot1.gun.ammo().unwrap().in_clip, 27);

    // Out-of-range clamp: index 99 clamps to the last valid slot (index 3).
    assert!(loadout.select_slot(99));
    assert_eq!(loadout.active_index(), 3);
    assert!(!loadout.select_slot(42), "clamping to already-active last slot is a no-op");

    // Wrap-around cycling: +1 from slot 3 wraps to 0; -1 from slot 0 wraps to 3.
    assert!(loadout.cycle(1));
    assert_eq!(loadout.active_index(), 0);
    assert_eq!(loadout.active_slot().unwrap().gun.ammo().unwrap().in_clip, 10);
    assert!(loadout.cycle(-1));
    assert_eq!(loadout.active_index(), 3);
    assert!(!loadout.cycle(0));

    // Switch back to slot 1 and verify its 27/28 magazine survived round-trip.
    assert!(loadout.select_slot(1));
    assert_eq!(loadout.active_slot().unwrap().gun.ammo().unwrap().in_clip, 27);
}

#[test]
fn empty_and_single_slot_loadout_edge_cases_and_hud_summary() {
    let mut empty = PlayLoadout::empty();
    assert!(empty.is_empty());
    assert!(!empty.select_slot(0));
    assert!(!empty.cycle(1));
    assert_eq!(empty.hud_summary(), "[--] Unarmed");

    let mut loadout = toy_loadout();
    let pl = PhaselockPlayState::new();
    assert_eq!(
        loadout.hud_summary_with_phaselock(&pl),
        "[1] Acme ToySidearm (Rare) | 12/12 | Phaselock READY"
    );

    // Triggering reload surfaces [RELOAD] in HUD summary.
    let world = empty_world();
    loadout.active_slot_mut().unwrap().gun.step(&world, true, [0.0; 3], Rotator::default(), 1.0 / 60.0, 1);
    assert!(loadout.active_slot_mut().unwrap().gun.begin_reload());
    assert_eq!(loadout.hud_summary(), "[1] Acme ToySidearm (Rare) | 11/12 [RELOAD]");

    // Single-slot cycle is a no-op.
    let mut single = PlayLoadout::new(vec![loadout.slots[0].clone()]);
    assert!(!single.cycle(1));
    assert!(!single.cycle(-1));
}

#[test]
fn weapon_family_and_rarity_palette_helpers() {
    assert_eq!(WeaponFamily::infer_from_path("Syn.Weap_Pistol.Bal_A"), WeaponFamily::Pistol);
    assert_eq!(WeaponFamily::infer_from_path("Syn.Weap_SMG.Bal_B"), WeaponFamily::Smg);
    assert_eq!(WeaponFamily::infer_from_path("Syn.Weap_AssaultRifle.Bal_C"), WeaponFamily::AssaultRifle);
    assert_eq!(WeaponFamily::infer_from_path("Syn.Weap_Shotgun.Bal_D"), WeaponFamily::Shotgun);
    assert_eq!(WeaponFamily::infer_from_path("Syn.Weap_SniperRifle.Bal_E"), WeaponFamily::SniperRifle);
    assert_eq!(WeaponFamily::infer_from_path("Syn.Weap_Launcher.Bal_F"), WeaponFamily::Launcher);

    assert_eq!(normalize_rarity_name(Some("RARITY_VeryRare")), "Epic");
    assert_eq!(normalize_rarity_name(Some("Legendary")), "Legendary");
    assert_eq!(normalize_rarity_name(None), "Common");

    // Distinct non-black display colours for the 5 primary tiers.
    let common = rarity_color_for_band("Common");
    let uncommon = rarity_color_for_band("Uncommon");
    let rare = rarity_color_for_band("Rare");
    let epic = rarity_color_for_band("Epic");
    let legendary = rarity_color_for_band("Legendary");
    assert_ne!(common, uncommon);
    assert_ne!(uncommon, rare);
    assert_ne!(rare, epic);
    assert_ne!(epic, legendary);
    for c in [common, uncommon, rare, epic, legendary] {
        assert!(c.iter().all(|ch| ch.is_finite() && (0.0..=1.0).contains(ch)));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Gestalt fragment & skin material extraction from synthetic PackageBuilder packages
// ---------------------------------------------------------------------------------------------------------------

fn tagged_payload(p: &mut PackageBuilder, chunks: &[Vec<u8>]) -> Vec<u8> {
    // 4-byte NetIndex prefix followed by tagged property stream and None terminator.
    let mut body = ints(&[0]);
    for c in chunks {
        body.extend_from_slice(c);
    }
    body.extend_from_slice(&p.none());
    body
}

fn add_child_export(p: &mut PackageBuilder, class: i32, outer: i32, name: &str, payload: Vec<u8>) -> i32 {
    let mut exp = ow_package::testkit::Export::new(class, name, payload);
    exp.outer = outer;
    p.add_export_with(exp)
}

fn build_synthetic_gestalt_package() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let core_pkg = p.add_import("Core", "Package", 0, "Core");
    let willow_pkg = p.add_import("Core", "Package", 0, "WillowGame");
    let engine_pkg = p.add_import("Core", "Package", 0, "Engine");

    let cls_package = p.add_import("Core", "Class", core_pkg, "Package");
    let cls_wtype = p.add_import("Core", "Class", willow_pkg, "WeaponTypeDefinition");
    let cls_wpart = p.add_import("Core", "Class", willow_pkg, "WeaponPartDefinition");
    let cls_gestalt = p.add_import("Core", "Class", willow_pkg, "GestaltSkeletalMeshDefinition");
    let cls_skel = p.add_import("Core", "Class", engine_pkg, "SkeletalMesh");
    let cls_mic = p.add_import("Core", "Class", engine_pkg, "MaterialInstanceConstant");

    let empty = tagged_payload(&mut p, &[]);
    let root = p.add_export(cls_package, "SynWeap", empty.clone());

    let gestalt_def = add_child_export(&mut p, cls_gestalt, root, "GestaltDef_ToyPistol", empty.clone());
    let nongestalt_mesh = add_child_export(&mut p, cls_skel, root, "Mesh_Grip_NG", empty.clone());
    let mic_gestalt = add_child_export(&mut p, cls_mic, root, "MIC_ToySkin_Gestalt", empty.clone());
    let mic_fallback = add_child_export(&mut p, cls_mic, root, "MIC_ToySkin_Fallback", empty);

    // WeaponTypeDefinition pointing to GestaltDef_ToyPistol.
    let wt_tags = [p.object_tag("GestaltMesh", gestalt_def)];
    let wt_body = tagged_payload(&mut p, &wt_tags);
    let _wt = add_child_export(&mut p, cls_wtype, root, "ToyType_Pistol", wt_body);

    // Body part: bIsGestaltMode = true, primary + static array AdditionalGestaltModeSkeletalMeshNames (with a "None").
    let extra0 = p.fname("Body_A_Rail", 0);
    let extra1 = p.fname("None", 0);
    let extra2 = p.fname("Body_A_Bolt", 0);
    let body_tags = [
        p.bool_tag("bIsGestaltMode", true),
        p.name_tag("GestaltModeSkeletalMeshName", "Body_A"),
        p.tag_full("AdditionalGestaltModeSkeletalMeshNames", 0, "NameProperty", 8, &[], &extra0),
        p.tag_full("AdditionalGestaltModeSkeletalMeshNames", 1, "NameProperty", 8, &[], &extra1),
        p.tag_full("AdditionalGestaltModeSkeletalMeshNames", 2, "NameProperty", 8, &[], &extra2),
    ];
    let body_payload = tagged_payload(&mut p, &body_tags);
    let _part_body = add_child_export(&mut p, cls_wpart, root, "Part_Body_A", body_payload);

    // Grip part: bIsGestaltMode = false -> must ignore GestaltModeSkeletalMeshName and use NongestaltSkeletalMesh name.
    let grip_tags = [
        p.bool_tag("bIsGestaltMode", false),
        p.name_tag("GestaltModeSkeletalMeshName", "ShouldBeIgnored"),
        p.object_tag("NongestaltSkeletalMesh", nongestalt_mesh),
    ];
    let grip_payload = tagged_payload(&mut p, &grip_tags);
    let _part_grip = add_child_export(&mut p, cls_wpart, root, "Part_Grip_NonGestalt", grip_payload);

    // Barrel part: bIsGestaltMode untagged (defaults to true), primary + duplicate extra fragment.
    let dup_extra = p.fname("Body_A_Rail", 0);
    let unique_extra = p.fname("Barrel_B_Tip", 0);
    let barrel_tags = [
        p.name_tag("GestaltModeSkeletalMeshName", "Barrel_B"),
        p.tag_full("AdditionalGestaltModeSkeletalMeshNames", 0, "NameProperty", 8, &[], &dup_extra),
        p.tag_full("AdditionalGestaltModeSkeletalMeshNames", 1, "NameProperty", 8, &[], &unique_extra),
    ];
    let barrel_payload = tagged_payload(&mut p, &barrel_tags);
    let _part_barrel = add_child_export(&mut p, cls_wpart, root, "Part_Barrel_B", barrel_payload);

    // Sight part ending in _None: must be skipped even if it carries a name tag.
    let none_sight_tags = [p.name_tag("GestaltModeSkeletalMeshName", "Sight_Skipped")];
    let none_sight_payload = tagged_payload(&mut p, &none_sight_tags);
    let _part_sight_none = add_child_export(&mut p, cls_wpart, root, "Part_Sight_None", none_sight_payload);

    // Material part 1: both GestaltModeMaterial and Material set -> GestaltModeMaterial wins.
    let mat1_tags = [
        p.object_tag("GestaltModeMaterial", mic_gestalt),
        p.object_tag("Material", mic_fallback),
    ];
    let mat1_payload = tagged_payload(&mut p, &mat1_tags);
    let _part_mat1 = add_child_export(&mut p, cls_wpart, root, "Part_Mat_Primary", mat1_payload);

    // Material part 2: only Material set -> fallback works.
    let mat2_tags = [p.object_tag("Material", mic_fallback)];
    let mat2_payload = tagged_payload(&mut p, &mat2_tags);
    let _part_mat2 = add_child_export(&mut p, cls_wpart, root, "Part_Mat_Fallback", mat2_payload);

    p.build()
}

#[test]
fn gestalt_fragments_and_skin_material_extract_from_synthetic_package_and_rolldata() {
    let bytes = build_synthetic_gestalt_package();
    let pkg = Package::from_bytes(PathBuf::from("SynWeap.upk"), "SynWeap".to_string(), &bytes).unwrap();

    // Pass parts intentionally out of order to prove extraction enforces WEAPON_ALL_PARTS walk order:
    // Body -> Grip -> Barrel -> Sight(_None) -> Material.
    let parts_primary = vec![
        (WeaponSlot::Material, "SynWeap.Part_Mat_Primary".to_string()),
        (WeaponSlot::Barrel, "SynWeap.Part_Barrel_B".to_string()),
        (WeaponSlot::Sight, "SynWeap.Part_Sight_None".to_string()),
        (WeaponSlot::Grip, "SynWeap.Part_Grip_NonGestalt".to_string()),
        (WeaponSlot::Body, "SynWeap.Part_Body_A".to_string()),
    ];

    let extracted = extract_gestalt_parts_from_package(&pkg, "SynWeap.ToyType_Pistol", &parts_primary);
    assert_eq!(extracted.gestalt_def_path.as_deref(), Some("SynWeap.GestaltDef_ToyPistol"));
    assert_eq!(
        extracted.gestalt_fragments,
        vec![
            "Body_A",
            "Body_A_Rail",
            "Body_A_Bolt",
            "Mesh_Grip_NG",
            "Barrel_B",
            "Barrel_B_Tip",
        ]
    );
    assert_eq!(extracted.skin_material_path.as_deref(), Some("SynWeap.MIC_ToySkin_Gestalt"));

    // Material fallback when GestaltModeMaterial is absent.
    let parts_fallback = vec![
        (WeaponSlot::Body, "SynWeap.Part_Body_A".to_string()),
        (WeaponSlot::Material, "SynWeap.Part_Mat_Fallback".to_string()),
    ];
    let extracted_fb = extract_gestalt_parts_from_package(&pkg, "SynWeap.ToyType_Pistol", &parts_fallback);
    assert_eq!(extracted_fb.skin_material_path.as_deref(), Some("SynWeap.MIC_ToySkin_Fallback"));

    // Verify RollData path (the same path roll_starter_loadout uses) gives identical results on disk.
    let tmp = TempDir::new("gestalt");
    tmp.write("SynWeap.upk", &bytes);
    let (census, notes) = build_fast_weapon_census(&tmp.0);
    assert!(notes.is_empty(), "unexpected census diagnostics: {notes:?}");
    let data = RollData::new(&census).unwrap();
    let from_data = extract_gestalt_parts_from_data(&data, "SynWeap.ToyType_Pistol", &parts_primary);
    assert_eq!(from_data, extracted);
    let from_data_fb = extract_gestalt_parts_from_data(&data, "SynWeap.ToyType_Pistol", &parts_fallback);
    assert_eq!(from_data_fb, extracted_fb);
}

#[test]
fn roll_starter_loadout_degrades_gracefully_on_empty_folder_and_is_deterministic() {
    let tmp = TempDir::new("empty_roll");
    let cfg = LoadoutConfig::default();
    let (loadout_a, notes_a) = roll_starter_loadout_with_report(&tmp.0, &cfg, None);
    let (loadout_b, notes_b) = roll_starter_loadout_with_report(&tmp.0, &cfg, None);
    assert!(loadout_a.is_empty());
    assert_eq!(loadout_a, loadout_b);
    assert_eq!(notes_a, notes_b);
    assert!(!notes_a.is_empty(), "empty cooked folder should report a diagnostic note");
}

fn build_synthetic_rollable_weapons_package() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let core_pkg = p.add_import("Core", "Package", 0, "Core");
    let willow_pkg = p.add_import("Core", "Package", 0, "WillowGame");
    let engine_pkg = p.add_import("Core", "Package", 0, "Engine");

    let cls_package = p.add_import("Core", "Class", core_pkg, "Package");
    let cls_wbal = p.add_import("Core", "Class", willow_pkg, "WeaponBalanceDefinition");
    let cls_wcoll = p.add_import("Core", "Class", willow_pkg, "WeaponPartListCollectionDefinition");
    let cls_wtype = p.add_import("Core", "Class", willow_pkg, "WeaponTypeDefinition");
    let cls_wpart = p.add_import("Core", "Class", willow_pkg, "WeaponPartDefinition");
    let cls_wname = p.add_import("Core", "Class", willow_pkg, "WeaponNamePartDefinition");
    let cls_mfg = p.add_import("Core", "Class", willow_pkg, "ManufacturerDefinition");
    let cls_gestalt = p.add_import("Core", "Class", willow_pkg, "GestaltSkeletalMeshDefinition");
    let cls_mic = p.add_import("Core", "Class", engine_pkg, "MaterialInstanceConstant");

    let empty = tagged_payload(&mut p, &[]);
    let root = p.add_export(cls_package, "SynRoll", empty.clone());

    let mfg_tags = [p.str_tag("ManufacturerName", "Acme")];
    let mfg_payload = tagged_payload(&mut p, &mfg_tags);
    let mfg = add_child_export(&mut p, cls_mfg, root, "Mfg_Acme", mfg_payload);

    let title_pistol_tags = [p.str_tag("PartName", "Viper")];
    let title_pistol_payload = tagged_payload(&mut p, &title_pistol_tags);
    let title_pistol = add_child_export(&mut p, cls_wname, root, "Title_Viper", title_pistol_payload);

    let title_smg_tags = [p.str_tag("PartName", "Hornet")];
    let title_smg_payload = tagged_payload(&mut p, &title_smg_tags);
    let title_smg = add_child_export(&mut p, cls_wname, root, "Title_Hornet", title_smg_payload);

    let gestalt_pistol = add_child_export(&mut p, cls_gestalt, root, "GestaltDef_SynPistol", empty.clone());
    let gestalt_smg = add_child_export(&mut p, cls_gestalt, root, "GestaltDef_SynSMG", empty.clone());
    let mic_pistol = add_child_export(&mut p, cls_mic, root, "MIC_SynPistol_Skin", empty.clone());
    let mic_smg = add_child_export(&mut p, cls_mic, root, "MIC_SynSMG_Skin", empty);

    // Helper: WeaponPartListData struct holding one flat-weighted part.
    let make_part_data = |p: &mut PackageBuilder, slot_prop: &str, part_ref: i32| -> Vec<u8> {
        let mut wp = Vec::new();
        wp.extend_from_slice(&p.object_tag("Part", part_ref));
        wp.extend_from_slice(&p.none());
        let weighted_arr = p.array_tag("WeightedParts", 1, &wp);
        let mut list_body = Vec::new();
        list_body.extend_from_slice(&p.bool_tag("bEnabled", true));
        list_body.extend_from_slice(&weighted_arr);
        list_body.extend_from_slice(&p.none());
        p.struct_tag(slot_prop, "WeaponPartListData", &list_body)
    };

    // Helper: Manufacturers array with 1 grade covering levels 1..100.
    let make_manufacturers = |p: &mut PackageBuilder, mfg_ref: i32| -> Vec<u8> {
        let mut grade = Vec::new();
        grade.extend_from_slice(&p.int_tag("MinGameStage", 1));
        grade.extend_from_slice(&p.int_tag("MaxGameStage", 100));
        grade.extend_from_slice(&p.int_tag("ExpLevel", 1));
        grade.extend_from_slice(&p.none());
        let grades_arr = p.array_tag("Grades", 1, &grade);
        let mut entry = Vec::new();
        entry.extend_from_slice(&p.object_tag("Manufacturer", mfg_ref));
        entry.extend_from_slice(&grades_arr);
        entry.extend_from_slice(&p.none());
        p.array_tag("Manufacturers", 1, &entry)
    };

    // --- Pistol family ---
    let pistol_body_tags = [p.name_tag("GestaltModeSkeletalMeshName", "SynPistol_Body")];
    let pistol_body_payload = tagged_payload(&mut p, &pistol_body_tags);
    let pistol_body = add_child_export(&mut p, cls_wpart, root, "Part_SynPistol_Body", pistol_body_payload);

    let pistol_mat_tags = [p.object_tag("GestaltModeMaterial", mic_pistol)];
    let pistol_mat_payload = tagged_payload(&mut p, &pistol_mat_tags);
    let pistol_mat = add_child_export(&mut p, cls_wpart, root, "Part_SynPistol_Mat", pistol_mat_payload);

    let title_pistol_arr = p.array_tag("TitleList", 1, &title_pistol.to_le_bytes());
    let wt_pistol_tags = [
        p.object_tag("GestaltMesh", gestalt_pistol),
        p.float_tag("InstantHitDamage", 42.0),
        p.float_tag("FireRate", 0.25),
        p.int_tag("ClipSize", 14),
        p.float_tag("ReloadTime", 1.9),
        p.float_tag("WeaponRange", 3500.0),
        title_pistol_arr,
    ];
    let wt_pistol_payload = tagged_payload(&mut p, &wt_pistol_tags);
    let wt_pistol = add_child_export(&mut p, cls_wtype, root, "Weap_Pistol_Type", wt_pistol_payload);

    let coll_pistol_tags = [
        make_part_data(&mut p, "BodyPartData", pistol_body),
        make_part_data(&mut p, "MaterialPartData", pistol_mat),
    ];
    let coll_pistol_payload = tagged_payload(&mut p, &coll_pistol_tags);
    let coll_pistol = add_child_export(&mut p, cls_wcoll, root, "Weap_Pistol_Coll", coll_pistol_payload);

    let bal_pistol_tags = [
        p.object_tag("InventoryDefinition", wt_pistol),
        make_manufacturers(&mut p, mfg),
        p.object_tag("WeaponPartListCollection", coll_pistol),
    ];
    let bal_pistol_payload = tagged_payload(&mut p, &bal_pistol_tags);
    let _bal_pistol = add_child_export(&mut p, cls_wbal, root, "Weap_Pistol_Bal", bal_pistol_payload);

    // --- SMG family ---
    let smg_body_tags = [p.name_tag("GestaltModeSkeletalMeshName", "SynSMG_Body")];
    let smg_body_payload = tagged_payload(&mut p, &smg_body_tags);
    let smg_body = add_child_export(&mut p, cls_wpart, root, "Part_SynSMG_Body", smg_body_payload);

    let smg_mat_tags = [p.object_tag("Material", mic_smg)];
    let smg_mat_payload = tagged_payload(&mut p, &smg_mat_tags);
    let smg_mat = add_child_export(&mut p, cls_wpart, root, "Part_SynSMG_Mat", smg_mat_payload);

    let title_smg_arr = p.array_tag("TitleList", 1, &title_smg.to_le_bytes());
    let wt_smg_tags = [
        p.object_tag("GestaltMesh", gestalt_smg),
        p.float_tag("InstantHitDamage", 19.0),
        p.float_tag("FireRate", 0.11),
        p.int_tag("ClipSize", 30),
        p.float_tag("ReloadTime", 2.2),
        p.float_tag("WeaponRange", 3200.0),
        title_smg_arr,
    ];
    let wt_smg_payload = tagged_payload(&mut p, &wt_smg_tags);
    let wt_smg = add_child_export(&mut p, cls_wtype, root, "Weap_SMG_Type", wt_smg_payload);

    let coll_smg_tags = [
        make_part_data(&mut p, "BodyPartData", smg_body),
        make_part_data(&mut p, "MaterialPartData", smg_mat),
    ];
    let coll_smg_payload = tagged_payload(&mut p, &coll_smg_tags);
    let coll_smg = add_child_export(&mut p, cls_wcoll, root, "Weap_SMG_Coll", coll_smg_payload);

    let bal_smg_tags = [
        p.object_tag("InventoryDefinition", wt_smg),
        make_manufacturers(&mut p, mfg),
        p.object_tag("WeaponPartListCollection", coll_smg),
    ];
    let bal_smg_payload = tagged_payload(&mut p, &bal_smg_tags);
    let _bal_smg = add_child_export(&mut p, cls_wbal, root, "Weap_SMG_Bal", bal_smg_payload);

    p.build()
}

#[test]
fn roll_starter_loadout_rolls_distinct_families_and_honors_slot0_override() {
    let tmp = TempDir::new("syn_roll");
    let bytes = build_synthetic_rollable_weapons_package();
    tmp.write("SynRoll.upk", &bytes);

    let loadout = roll_starter_loadout(&tmp.0, 42, 8, None);
    assert_eq!(loadout.len(), 2, "both synthetic families should roll: {loadout:?}");
    assert_eq!(loadout.slots[0].weapon_type, WeaponFamily::Pistol);
    assert_eq!(loadout.slots[0].display_name, "Viper");
    assert_eq!(loadout.slots[0].manufacturer, "Acme");
    assert_eq!(loadout.slots[0].gestalt_def_path.as_deref(), Some("SynRoll.GestaltDef_SynPistol"));
    assert_eq!(loadout.slots[0].gestalt_fragments, vec!["SynPistol_Body"]);
    assert_eq!(loadout.slots[0].skin_material_path.as_deref(), Some("SynRoll.MIC_SynPistol_Skin"));
    assert_eq!(loadout.slots[0].stats.clip_size, Some(14));
    assert_eq!(loadout.slots[0].gun.ammo().unwrap().in_clip, 14);

    assert_eq!(loadout.slots[1].weapon_type, WeaponFamily::Smg);
    assert_eq!(loadout.slots[1].display_name, "Hornet");
    assert_eq!(loadout.slots[1].gestalt_def_path.as_deref(), Some("SynRoll.GestaltDef_SynSMG"));
    assert_eq!(loadout.slots[1].gestalt_fragments, vec!["SynSMG_Body"]);
    assert_eq!(loadout.slots[1].skin_material_path.as_deref(), Some("SynRoll.MIC_SynSMG_Skin"));
    assert_eq!(loadout.slots[1].stats.clip_size, Some(30));

    // Providing a --weapon override puts the SMG spec into slot 0 and rolls the remaining Pistol family in slot 1.
    let mut override_spec = WeaponSpec::default();
    override_spec.definition = "SynRoll.Weap_SMG_Type".to_string();
    override_spec.manufacturer = Some("SynRoll.Mfg_Acme".to_string());
    override_spec.parts = vec![
        ("Body".to_string(), "SynRoll.Part_SynSMG_Body".to_string()),
        ("Material".to_string(), "SynRoll.Part_SynSMG_Mat".to_string()),
    ];
    override_spec.title = Some("SynRoll.Title_Hornet".to_string());
    override_spec.level = 12;

    let with_override = roll_starter_loadout(&tmp.0, 42, 8, Some(&override_spec));
    assert_eq!(with_override.len(), 2);
    assert_eq!(with_override.slots[0].weapon_type, WeaponFamily::Smg);
    assert_eq!(with_override.slots[0].level, 12);
    assert_eq!(with_override.slots[0].display_name, "Hornet");
    assert_eq!(with_override.slots[1].weapon_type, WeaponFamily::Pistol);
}

// ---------------------------------------------------------------------------------------------------------------
// 3. WeaponFeel: deterministic recoil kick, equip dip, walk bob, reload offset & finite convergence
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn weapon_feel_fire_kick_is_deterministic_scales_by_family_and_recovers_to_rest() {
    let mut pistol_a = WeaponFeel::new();
    let mut pistol_b = WeaponFeel::new();
    let mut shotgun = WeaponFeel::new();
    let mut smg = WeaponFeel::new();

    pistol_a.kick_fire(WeaponFamily::Pistol);
    pistol_b.kick_fire(WeaponFamily::Pistol);
    shotgun.kick_fire(WeaponFamily::Shotgun);
    smg.kick_fire(WeaponFamily::Smg);

    pistol_a.step(1.0 / 60.0, 0.0, true, false);
    pistol_b.step(1.0 / 60.0, 0.0, true, false);
    shotgun.step(1.0 / 60.0, 0.0, true, false);
    smg.step(1.0 / 60.0, 0.0, true, false);

    assert_eq!(pistol_a.local_offset(), pistol_b.local_offset());
    let (p_pos, p_rot) = pistol_a.local_offset();
    let (sg_pos, sg_rot) = shotgun.local_offset();
    let (smg_pos, smg_rot) = smg.local_offset();

    // Kickback pushes -X and pitches upward (+pitch), scaling SMG < Pistol < Shotgun.
    assert!(smg_pos[0] < 0.0 && p_pos[0] < smg_pos[0] && sg_pos[0] < p_pos[0]);
    assert!(smg_rot[0] > 0.0 && p_rot[0] > smg_rot[0] && sg_rot[0] > p_rot[0]);

    // Second shot flips roll kick sign deterministically.
    let mut alternating = WeaponFeel::new();
    alternating.kick_fire(WeaponFamily::Pistol);
    let (_, r1) = alternating.local_offset();
    let mut second = WeaponFeel::new();
    second.kick_fire(WeaponFamily::Pistol);
    for _ in 0..180 {
        second.step(1.0 / 60.0, 0.0, true, false);
    }
    assert!(second.is_at_rest(), "fire kick must converge cleanly to rest");
    second.kick_fire(WeaponFamily::Pistol);
    let (_, r2) = second.local_offset();
    assert!(r1[2] > 0.0 && r2[2] < 0.0, "roll sign alternates across shots: r1={r1:?} r2={r2:?}");
}

#[test]
fn weapon_feel_equip_dip_walk_bob_reload_and_non_finite_clamping() {
    let mut feel = WeaponFeel::new();
    feel.kick_equip();
    let (pos0, rot0) = feel.local_offset();
    assert!(pos0[2] < -5.0 && rot0[0] < -0.2, "equip kick starts dipped: pos={pos0:?} rot={rot0:?}");
    for _ in 0..180 {
        feel.step(1.0 / 60.0, 0.0, true, false);
    }
    assert!(feel.is_at_rest(), "equip dip must converge back to rest");

    // Walk bob when grounded & moving vs aiming attenuation vs airborne decay.
    let mut hip = WeaponFeel::new();
    let mut ads = WeaponFeel::new();
    for _ in 0..30 {
        hip.step(1.0 / 60.0, 440.0, true, false);
        ads.step(1.0 / 60.0, 440.0, true, true);
    }
    let hip_mag = hip.bob_offset[1].abs() + hip.bob_offset[2].abs();
    let ads_mag = ads.bob_offset[1].abs() + ads.bob_offset[2].abs();
    assert!(hip_mag > 0.1, "grounded movement should produce walk bob: {:?}", hip.bob_offset);
    assert!(ads_mag < hip_mag, "aiming should damp walk bob: ads={ads_mag} hip={hip_mag}");
    for _ in 0..180 {
        hip.step(1.0 / 60.0, 440.0, false, false);
    }
    assert_eq!(hip.bob_offset, [0.0; 3], "airborne walk bob must decay to zero");

    // Reload offset endpoints and peak.
    assert_eq!(WeaponFeel::reload_offset(0.0), ([0.0; 3], [0.0; 3]));
    assert_eq!(WeaponFeel::reload_offset(1.0), ([0.0; 3], [0.0; 3]));
    assert_eq!(WeaponFeel::reload_offset(f32::NAN), ([0.0; 3], [0.0; 3]));
    let (mid_p, mid_r) = WeaponFeel::reload_offset(0.5);
    assert!(mid_p[2] < -4.0 && mid_r[2] > 0.25, "mid-reload should tilt/dip: {mid_p:?} {mid_r:?}");

    // Stress test: 100 rapid launcher kicks + NaN/Inf/huge dt stay strictly finite and clamped.
    let mut stress = WeaponFeel::new();
    for _ in 0..100 {
        stress.kick_fire(WeaponFamily::Launcher);
    }
    stress.step(f32::NAN, f32::INFINITY, true, false);
    stress.step(-0.5, f32::NEG_INFINITY, true, false);
    let (sp, sr) = stress.local_offset();
    assert!(sp.iter().all(|v| v.is_finite() && v.abs() <= MAX_FEEL_POS_UU as f32));
    assert!(sr.iter().all(|v| v.is_finite() && v.abs() <= MAX_FEEL_ROT_RAD as f32));
    stress.step(10.0, 0.0, true, false);
    assert!(stress.is_at_rest(), "large dt must decay stably to rest");
}

// ---------------------------------------------------------------------------------------------------------------
// 4. PhaselockPlayState: enemy-only target lock, magnetism cone, NoTarget whiff lockout & refusal rules
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn phaselock_locks_hostile_enemy_tracks_duration_and_cooldown_and_refuses_until_ready() {
    let mut pl = PhaselockPlayState::new();
    assert!(pl.is_ready());
    assert_eq!(pl.duration, PHASELOCK_DURATION_SECONDS);
    assert_eq!(pl.cooldown, PHASELOCK_COOLDOWN_SECONDS);
    assert_eq!(pl.range, PHASELOCK_RANGE_UU);
    assert_eq!(pl.hud_label(), "Phaselock READY");

    let eye = [0.0, 0.0, 70.0];
    let fwd = [1.0, 0.0, 0.0];
    let targets = [
        PhaselockTargetCandidate::enemy([600.0, 0.0, 70.0], 42.0, false, true), // dead -> ignored
        PhaselockTargetCandidate::friendly([500.0, 0.0, 70.0], 42.0, true),     // friendly NPC -> ignored
        PhaselockTargetCandidate::enemy([900.0, 20.0, 70.0], 42.0, true, true), // aimed hostile alive -> chosen
        PhaselockTargetCandidate::enemy([400.0, 350.0, 70.0], 42.0, true, true), // outside magnetism cone -> ignored
        PhaselockTargetCandidate::enemy([3000.0, 0.0, 70.0], 42.0, true, true), // beyond range -> ignored
    ];

    let res = pl.try_cast(eye, fwd, Some([1500.0, 0.0, 70.0]), &targets);
    assert_eq!(
        res,
        PhaselockCastResult::LockedEnemy {
            target_index: 2,
            orb_position: [900.0, 20.0, 70.0 + PHASELOCK_LIFT_HEIGHT_UU],
        }
    );
    assert!(pl.is_active());
    assert_eq!(pl.locked_target_index, Some(2));
    assert_eq!(pl.orb_position, Some([900.0, 20.0, 70.0 + PHASELOCK_LIFT_HEIGHT_UU]));
    assert_eq!(pl.try_cast(eye, fwd, None, &targets), PhaselockCastResult::AlreadyActive);

    let hud_active = pl.to_hud_state();
    assert!(hud_active.lifted && !hud_active.on_cooldown);
    assert_eq!(hud_active.active_target.as_deref(), Some("target#2"));
    assert_eq!(hud_active.state_name.as_deref(), Some("Active"));

    // Step 2.0 s into active duration -> still active with 3.0 s remaining.
    pl.step(2.0);
    assert!(pl.is_active());
    assert!((pl.active_remaining - 3.0).abs() < 1e-4);
    assert_eq!(pl.hud_label(), "Phaselock ACTIVE (3.0s)");

    // Step 3.5 s -> active expires with 0.5 s overflow carried into 13.0 s cooldown -> 12.5 s cooldown left.
    pl.step(3.5);
    assert!(!pl.is_active());
    assert!(pl.is_on_cooldown());
    assert_eq!(pl.orb_position, None);
    assert_eq!(pl.locked_target_index, None);
    assert!((pl.cooldown_remaining - 12.5).abs() < 1e-4);
    assert_eq!(pl.hud_label(), "Phaselock CD (12.5s)");

    // Casting while on cooldown is refused with remaining time.
    match pl.try_cast(eye, fwd, None, &targets) {
        PhaselockCastResult::OnCooldown { remaining } => assert!((remaining - 12.5).abs() < 1e-4),
        other => panic!("expected OnCooldown, got {other:?}"),
    }

    // Step remaining cooldown -> ready again.
    pl.step(12.5);
    assert!(pl.is_ready());
    assert_eq!(pl.cooldown_remaining, 0.0);
    assert_eq!(pl.hud_label(), "Phaselock READY");
}

#[test]
fn phaselock_miss_fizzle_release_buffer_drains_and_snaps_cooldown_without_orb_or_clobber() {
    let mut pl = PhaselockPlayState::new();
    let eye = [0.0, 0.0, 70.0];
    let fwd = [1.0, 0.0, 0.0];

    // 1. Non-finite or zero forward direction refused without mutating state.
    assert_eq!(pl.try_cast([f32::NAN, 0.0, 0.0], fwd, None, &[]), PhaselockCastResult::InvalidInput);
    assert_eq!(pl.try_cast(eye, [0.0, 0.0, 0.0], None, &[]), PhaselockCastResult::InvalidInput);
    assert!(pl.is_ready());
    assert!(!pl.is_fizzling());

    // 2. Empty world / thin air -> NoTarget (`FizzleOut`): NO orb, `lifted == false`, `on_cooldown == true` with
    //    pool starting at 13.0 s, draining at 1.0 /s during `PHASELOCK_RELEASE_BUFFER_SECONDS` (1.0 s), and NO
    //    "NO TARGET" label!
    assert_eq!(pl.try_cast(eye, fwd, None, &[]), PhaselockCastResult::NoTarget);
    assert!(!pl.is_active());
    assert!(pl.is_fizzling());
    assert!(pl.is_on_cooldown());
    assert!(!pl.is_ready());
    assert!((pl.cooldown_remaining - PHASELOCK_COOLDOWN_SECONDS).abs() < 1e-4);
    assert_eq!(pl.orb_position, None);
    assert_eq!(pl.locked_target_index, None);
    assert_eq!(pl.hud_label(), "Phaselock CD (13.0s)");
    assert!(!pl.hud_label().contains("NO TARGET"));
    let hud_miss = pl.to_hud_state();
    assert_eq!(hud_miss.state_name.as_deref(), Some("Fizzled"));
    assert!(!hud_miss.lifted && hud_miss.on_cooldown);
    assert_eq!(hud_miss.cooldown_remaining, Some(PHASELOCK_COOLDOWN_SECONDS));
    assert_eq!(hud_miss.cooldown_max, Some(PHASELOCK_COOLDOWN_SECONDS));

    // Re-pressing F during the 1.0 s ReleaseBufferTime fizzle window is blocked (`Fizzling`) and never resets timers.
    assert!(matches!(
        pl.try_cast(eye, fwd, None, &[]),
        PhaselockCastResult::Fizzling { remaining } if (remaining - PHASELOCK_RELEASE_BUFFER_SECONDS).abs() < 1e-4
    ));

    // At t = 0.5 s into fizzle: still blocked, pool drained at 1.0 /s to 12.5 s of 13.0 s.
    pl.step(0.5);
    assert!(pl.is_fizzling() && pl.is_on_cooldown());
    assert!((pl.cooldown_remaining - 12.5).abs() < 1e-4);
    assert_eq!(pl.hud_label(), "Phaselock CD (12.5s)");
    assert!(matches!(
        pl.try_cast(eye, fwd, None, &[]),
        PhaselockCastResult::Fizzling { remaining } if (remaining - 0.5).abs() < 1e-4
    ));

    // At t >= 1.0 s (`EndSkill`): pool snaps IMMEDIATELY back to 0.0 (`on_cooldown == false`, ready)!
    pl.step(0.5);
    assert!(!pl.is_fizzling());
    assert!(!pl.is_on_cooldown());
    assert!(pl.is_ready());
    assert_eq!(pl.cooldown_remaining, 0.0);
    assert_eq!(pl.hud_label(), "Phaselock READY");
    let hud_ready = pl.to_hud_state();
    assert_eq!(hud_ready.state_name.as_deref(), Some("Ready"));
    assert!(!hud_ready.lifted && !hud_ready.on_cooldown);
    assert_eq!(hud_ready.cooldown_remaining, None);

    // 3. Friendly NPC directly in crosshair -> NoTarget fizzle, NO orb, snaps back to ready at 1.0 s.
    let friendly = [PhaselockTargetCandidate::friendly([600.0, 0.0, 70.0], 42.0, true)];
    assert_eq!(pl.try_cast(eye, fwd, None, &friendly), PhaselockCastResult::NoTarget);
    assert_eq!(pl.orb_position, None);
    assert!(pl.is_fizzling() && pl.is_on_cooldown());
    pl.step(PHASELOCK_RELEASE_BUFFER_SECONDS);
    assert!(pl.is_ready() && pl.cooldown_remaining == 0.0);

    // 4. Hostile enemy behind a solid wall (line_of_sight = false OR closer world_hit_point) -> NoTarget fizzle.
    let blocked_los = [PhaselockTargetCandidate::enemy([1000.0, 0.0, 70.0], 42.0, true, false)];
    assert_eq!(pl.try_cast(eye, fwd, None, &blocked_los), PhaselockCastResult::NoTarget);
    assert_eq!(pl.orb_position, None);
    pl.step(PHASELOCK_RELEASE_BUFFER_SECONDS);
    assert!(pl.is_ready());

    let behind_wall = [PhaselockTargetCandidate::enemy([1000.0, 0.0, 70.0], 42.0, true, true)];
    assert_eq!(
        pl.try_cast(eye, fwd, Some([500.0, 0.0, 70.0]), &behind_wall),
        PhaselockCastResult::NoTarget
    );
    assert_eq!(pl.orb_position, None);
    pl.step(PHASELOCK_RELEASE_BUFFER_SECONDS);
    assert!(pl.is_ready());

    // 5. Off-crosshair hostile enemy locks; pressing F during active lock or real 13.0 s cooldown must NOT clobber
    //    state or snap the real cooldown to 0.0 after 1.0 s!
    let magnet_enemy = [PhaselockTargetCandidate::enemy([1000.0, 100.0, 70.0], 42.0, true, true)];
    assert_eq!(
        pl.try_cast(eye, fwd, None, &magnet_enemy),
        PhaselockCastResult::LockedEnemy {
            target_index: 0,
            orb_position: [1000.0, 100.0, 70.0 + PHASELOCK_LIFT_HEIGHT_UU],
        }
    );
    assert_eq!(pl.try_cast(eye, fwd, None, &[]), PhaselockCastResult::AlreadyActive);
    assert!(!pl.is_fizzling());
    assert!(pl.is_active());

    pl.cancel();
    assert!(!pl.is_active() && pl.is_on_cooldown() && !pl.is_fizzling());
    assert_eq!(pl.orb_position, None);
    assert!((pl.cooldown_remaining - PHASELOCK_COOLDOWN_SECONDS).abs() < 1e-4);

    // Pressing F with empty targets during real 13.0 s cooldown returns OnCooldown and does NOT arm fizzle!
    assert!(matches!(
        pl.try_cast(eye, fwd, None, &[]),
        PhaselockCastResult::OnCooldown { remaining } if (remaining - PHASELOCK_COOLDOWN_SECONDS).abs() < 1e-4
    ));
    assert!(!pl.is_fizzling());
    pl.step(1.5);
    assert!(
        pl.is_on_cooldown() && (pl.cooldown_remaining - 11.5).abs() < 1e-4,
        "real 13.0 s cooldown must NEVER snap to 0.0 after pressing F on empty air: got {}",
        pl.cooldown_remaining
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 5. Per-part MaterialVectorParameterValues (p_EmissiveColor) extraction in WEAPON_ALL_PARTS order
// ---------------------------------------------------------------------------------------------------------------

fn vector_param_array_tag(p: &mut PackageBuilder, entries: &[(&str, [f32; 4])]) -> Vec<u8> {
    let mut elem_bytes = Vec::new();
    for &(param_name, rgba) in entries {
        let mut lc = Vec::with_capacity(16);
        for c in rgba {
            lc.extend_from_slice(&c.to_le_bytes());
        }
        elem_bytes.extend_from_slice(&p.name_tag("ParameterName", param_name));
        elem_bytes.extend_from_slice(&p.struct_tag("ParameterValue", "LinearColor", &lc));
        elem_bytes.extend_from_slice(&p.none());
    }
    p.array_tag("MaterialVectorParameterValues", entries.len() as i32, &elem_bytes)
}

#[test]
fn part_vector_overrides_extract_in_weapon_all_parts_order_later_slot_wins_and_non_finite_ignored() {
    let mut p = PackageBuilder::new_empty();
    let core_pkg = p.add_import("Core", "Package", 0, "Core");
    let willow_pkg = p.add_import("Core", "Package", 0, "WillowGame");
    let cls_package = p.add_import("Core", "Class", core_pkg, "Package");
    let cls_wtype = p.add_import("Core", "Class", willow_pkg, "WeaponTypeDefinition");
    let cls_wpart = p.add_import("Core", "Class", willow_pkg, "WeaponPartDefinition");

    let empty = tagged_payload(&mut p, &[]);
    let root = p.add_export(cls_package, "SynEmis", empty.clone());
    let _wt = add_child_export(&mut p, cls_wtype, root, "ToyType_AlienPistol", empty);

    // Body (slot 0): sets an initial p_EmissiveColor and a separate custom vector.
    let body_tags = [
        p.name_tag("GestaltModeSkeletalMeshName", "Body_Alien"),
        vector_param_array_tag(
            &mut p,
            &[
                ("p_EmissiveColor", [0.2, 0.4, 0.8, 1.0]),
                ("p_CustomTint", [0.5, 0.6, 0.7, 1.0]),
            ],
        ),
    ];
    let body_payload = tagged_payload(&mut p, &body_tags);
    let _body = add_child_export(&mut p, cls_wpart, root, "Part_Body_Alien", body_payload);

    // Sight placeholder (*_None): must be skipped even if it has MaterialVectorParameterValues.
    let sight_none_tags = [vector_param_array_tag(
        &mut p,
        &[("p_EmissiveColor", [9.0, 9.0, 9.0, 1.0])],
    )];
    let sight_none_payload = tagged_payload(&mut p, &sight_none_tags);
    let _sight_none = add_child_export(&mut p, cls_wpart, root, "Part_Sight_None", sight_none_payload);

    // Elemental (slot 5): overwrites p_EmissiveColor case-insensitively with linear fire HDR glow.
    let elem_tags = [
        p.name_tag("GestaltModeSkeletalMeshName", "Acc_Elem_Fire"),
        vector_param_array_tag(&mut p, &[("p_emissivecolor", [4.02, 0.27, 0.0, 1.0])]),
    ];
    let elem_payload = tagged_payload(&mut p, &elem_tags);
    let _elem = add_child_export(&mut p, cls_wpart, root, "Part_Elem_Fire", elem_payload);

    // Accessory1 (slot 6): adds a distinct vector without clobbering p_EmissiveColor.
    let acc_tags = [vector_param_array_tag(
        &mut p,
        &[("p_AccessoryGlow", [0.1, 0.9, 0.3, 1.0])],
    )];
    let acc_payload = tagged_payload(&mut p, &acc_tags);
    let _acc = add_child_export(&mut p, cls_wpart, root, "Part_Acc1", acc_payload);

    // Barrel (slot 2): corrupt NaN inside LinearColor must fail safely without losing the barrel fragment.
    let bad_barrel_tags = [
        p.name_tag("GestaltModeSkeletalMeshName", "Barrel_Alien"),
        vector_param_array_tag(&mut p, &[("p_EmissiveColor", [f32::NAN, 0.5, 0.0, 1.0])]),
    ];
    let bad_barrel_payload = tagged_payload(&mut p, &bad_barrel_tags);
    let _barrel = add_child_export(&mut p, cls_wpart, root, "Part_Barrel_BadFloat", bad_barrel_payload);

    let bytes = p.build();
    let pkg = Package::from_bytes(PathBuf::from("SynEmis.upk"), "SynEmis".to_string(), &bytes).unwrap();

    // Pass slots intentionally out of order to prove WEAPON_ALL_PARTS walk order:
    // Body -> Barrel(NaN ignored) -> Sight(_None skipped) -> Elemental (wins over Body) -> Accessory1.
    let parts = vec![
        (WeaponSlot::Elemental, "SynEmis.Part_Elem_Fire".to_string()),
        (WeaponSlot::Accessory1, "SynEmis.Part_Acc1".to_string()),
        (WeaponSlot::Sight, "SynEmis.Part_Sight_None".to_string()),
        (WeaponSlot::Body, "SynEmis.Part_Body_Alien".to_string()),
        (WeaponSlot::Barrel, "SynEmis.Part_Barrel_BadFloat".to_string()),
    ];

    let extracted = extract_gestalt_parts_from_package(&pkg, "SynEmis.ToyType_AlienPistol", &parts);
    assert_eq!(
        extracted.gestalt_fragments,
        vec!["Body_Alien", "Barrel_Alien", "Acc_Elem_Fire"]
    );
    assert_eq!(extracted.part_vector_overrides.len(), 3);
    let find = |k: &str| {
        extracted
            .part_vector_overrides
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| *v)
    };
    assert_eq!(find("p_EmissiveColor"), Some([4.02, 0.27, 0.0, 1.0]));
    assert_eq!(find("p_CustomTint"), Some([0.5, 0.6, 0.7, 1.0]));
    assert_eq!(find("p_AccessoryGlow"), Some([0.1, 0.9, 0.3, 1.0]));

    // Direct upsert guard ignores NaN/Inf/empty/"None".
    let mut v = Vec::new();
    upsert_vector_override(&mut v, "p_EmissiveColor", [f32::NAN, 1.0, 0.0, 1.0]);
    upsert_vector_override(&mut v, "p_EmissiveColor", [f32::INFINITY, 1.0, 0.0, 1.0]);
    upsert_vector_override(&mut v, "None", [1.0, 1.0, 1.0, 1.0]);
    upsert_vector_override(&mut v, "  ", [1.0, 1.0, 1.0, 1.0]);
    assert!(v.is_empty());
}

#[test]
fn roll_starter_loadout_and_override_populate_part_vector_overrides() {
    let mut p = PackageBuilder::new_empty();
    let core_pkg = p.add_import("Core", "Package", 0, "Core");
    let willow_pkg = p.add_import("Core", "Package", 0, "WillowGame");
    let engine_pkg = p.add_import("Core", "Package", 0, "Engine");

    let cls_package = p.add_import("Core", "Class", core_pkg, "Package");
    let cls_wbal = p.add_import("Core", "Class", willow_pkg, "WeaponBalanceDefinition");
    let cls_wcoll = p.add_import("Core", "Class", willow_pkg, "WeaponPartListCollectionDefinition");
    let cls_wtype = p.add_import("Core", "Class", willow_pkg, "WeaponTypeDefinition");
    let cls_wpart = p.add_import("Core", "Class", willow_pkg, "WeaponPartDefinition");
    let cls_wname = p.add_import("Core", "Class", willow_pkg, "WeaponNamePartDefinition");
    let cls_mfg = p.add_import("Core", "Class", willow_pkg, "ManufacturerDefinition");
    let cls_gestalt = p.add_import("Core", "Class", willow_pkg, "GestaltSkeletalMeshDefinition");
    let cls_mic = p.add_import("Core", "Class", engine_pkg, "MaterialInstanceConstant");

    let empty = tagged_payload(&mut p, &[]);
    let root = p.add_export(cls_package, "SynFire", empty.clone());

    let mfg_tags = [p.str_tag("ManufacturerName", "Acme")];
    let mfg_payload = tagged_payload(&mut p, &mfg_tags);
    let mfg = add_child_export(&mut p, cls_mfg, root, "Mfg_Acme", mfg_payload);

    let title_tags = [p.str_tag("PartName", "Dart")];
    let title_payload = tagged_payload(&mut p, &title_tags);
    let title = add_child_export(&mut p, cls_wname, root, "Title_Dart", title_payload);

    let gestalt = add_child_export(&mut p, cls_gestalt, root, "GestaltDef_FirePistol", empty.clone());
    let mic = add_child_export(&mut p, cls_mic, root, "MIC_FirePistol_Skin", empty);

    let body_tags = [p.name_tag("GestaltModeSkeletalMeshName", "FirePistol_Body")];
    let body_payload = tagged_payload(&mut p, &body_tags);
    let body = add_child_export(&mut p, cls_wpart, root, "Part_FirePistol_Body", body_payload);

    let elem_tags = [
        p.name_tag("GestaltModeSkeletalMeshName", "Acc_Barrel_Elemental2"),
        vector_param_array_tag(&mut p, &[("p_EmissiveColor", [4.02, 0.27, 0.0, 1.0])]),
    ];
    let elem_payload = tagged_payload(&mut p, &elem_tags);
    let elem = add_child_export(&mut p, cls_wpart, root, "Part_FirePistol_Elem", elem_payload);

    let mat_tags = [p.object_tag("GestaltModeMaterial", mic)];
    let mat_payload = tagged_payload(&mut p, &mat_tags);
    let mat = add_child_export(&mut p, cls_wpart, root, "Part_FirePistol_Mat", mat_payload);

    let make_part_data = |p: &mut PackageBuilder, slot_prop: &str, part_ref: i32| -> Vec<u8> {
        let mut wp = Vec::new();
        wp.extend_from_slice(&p.object_tag("Part", part_ref));
        wp.extend_from_slice(&p.none());
        let weighted_arr = p.array_tag("WeightedParts", 1, &wp);
        let mut list_body = Vec::new();
        list_body.extend_from_slice(&p.bool_tag("bEnabled", true));
        list_body.extend_from_slice(&weighted_arr);
        list_body.extend_from_slice(&p.none());
        p.struct_tag(slot_prop, "WeaponPartListData", &list_body)
    };

    let mut grade = Vec::new();
    grade.extend_from_slice(&p.int_tag("MinGameStage", 1));
    grade.extend_from_slice(&p.int_tag("MaxGameStage", 100));
    grade.extend_from_slice(&p.int_tag("ExpLevel", 1));
    grade.extend_from_slice(&p.none());
    let grades_arr = p.array_tag("Grades", 1, &grade);
    let mut mfg_entry = Vec::new();
    mfg_entry.extend_from_slice(&p.object_tag("Manufacturer", mfg));
    mfg_entry.extend_from_slice(&grades_arr);
    mfg_entry.extend_from_slice(&p.none());
    let mfgs_arr = p.array_tag("Manufacturers", 1, &mfg_entry);

    let title_arr = p.array_tag("TitleList", 1, &title.to_le_bytes());
    let wt_tags = [
        p.object_tag("GestaltMesh", gestalt),
        p.float_tag("InstantHitDamage", 48.0),
        p.float_tag("FireRate", 0.22),
        p.int_tag("ClipSize", 16),
        p.float_tag("ReloadTime", 1.7),
        p.float_tag("WeaponRange", 3500.0),
        title_arr,
    ];
    let wt_payload = tagged_payload(&mut p, &wt_tags);
    let wt = add_child_export(&mut p, cls_wtype, root, "Weap_Pistol_Fire", wt_payload);

    let coll_tags = [
        make_part_data(&mut p, "BodyPartData", body),
        make_part_data(&mut p, "ElementalPartData", elem),
        make_part_data(&mut p, "MaterialPartData", mat),
    ];
    let coll_payload = tagged_payload(&mut p, &coll_tags);
    let coll = add_child_export(&mut p, cls_wcoll, root, "Weap_Pistol_Fire_Coll", coll_payload);

    let bal_tags = [
        p.object_tag("InventoryDefinition", wt),
        mfgs_arr,
        p.object_tag("WeaponPartListCollection", coll),
    ];
    let bal_payload = tagged_payload(&mut p, &bal_tags);
    let _bal = add_child_export(&mut p, cls_wbal, root, "Weap_Pistol_Fire_Bal", bal_payload);

    let tmp = TempDir::new("fire_emissive");
    tmp.write("SynFire.upk", &p.build());

    // Rolled slot carries Elemental p_EmissiveColor.
    let rolled = roll_starter_loadout(&tmp.0, 7, 8, None);
    assert_eq!(rolled.len(), 1);
    assert_eq!(
        rolled.slots[0].part_vector_overrides,
        vec![("p_EmissiveColor".to_string(), [4.02, 0.27, 0.0, 1.0])]
    );

    // Override slot (--weapon FILE) also carries Elemental p_EmissiveColor.
    let mut override_spec = WeaponSpec::default();
    override_spec.definition = "SynFire.Weap_Pistol_Fire".to_string();
    override_spec.manufacturer = Some("SynFire.Mfg_Acme".to_string());
    override_spec.parts = vec![
        ("Body".to_string(), "SynFire.Part_FirePistol_Body".to_string()),
        ("Elemental".to_string(), "SynFire.Part_FirePistol_Elem".to_string()),
        ("Material".to_string(), "SynFire.Part_FirePistol_Mat".to_string()),
    ];
    override_spec.title = Some("SynFire.Title_Dart".to_string());
    override_spec.level = 8;
    let overridden = roll_starter_loadout(&tmp.0, 7, 8, Some(&override_spec));
    assert_eq!(
        overridden.slots[0].part_vector_overrides,
        vec![("p_EmissiveColor".to_string(), [4.02, 0.27, 0.0, 1.0])]
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 5. Full ow_items::cards::weapon_card() metadata retention on LoadoutSlot (Lane P2-CARDS-STATE)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn normalize_card_element_maps_all_bl2_swf_frame_names_and_skips_non_elemental() {
    assert_eq!(normalize_card_element("Fire").as_deref(), Some("fire"));
    assert_eq!(normalize_card_element("Incendiary").as_deref(), Some("fire"));
    assert_eq!(normalize_card_element("DAMAGE_TYPE_Incindiary").as_deref(), Some("fire"));
    assert_eq!(normalize_card_element("Shock").as_deref(), Some("shock"));
    assert_eq!(normalize_card_element("Corrosive").as_deref(), Some("corrosive"));
    assert_eq!(normalize_card_element("Explosive").as_deref(), Some("explosive"));
    assert_eq!(normalize_card_element("Slag").as_deref(), Some("slag"));
    assert_eq!(normalize_card_element("None"), None);
    assert_eq!(normalize_card_element(""), None);
}

#[test]
fn rollout_retains_full_weapon_card_element_status_accuracy_text_and_mission_flags() {
    let mut p = PackageBuilder::new_empty();
    let core_pkg = p.add_import("Core", "Package", 0, "Core");
    let willow_pkg = p.add_import("Core", "Package", 0, "WillowGame");
    let engine_pkg = p.add_import("Core", "Package", 0, "Engine");

    let cls_package = p.add_import("Core", "Class", core_pkg, "Package");
    let cls_mbal = p.add_import("Core", "Class", willow_pkg, "MissionWeaponBalanceDefinition");
    let cls_wcoll = p.add_import("Core", "Class", willow_pkg, "WeaponPartListCollectionDefinition");
    let cls_wtype = p.add_import("Core", "Class", willow_pkg, "WeaponTypeDefinition");
    let cls_wpart = p.add_import("Core", "Class", willow_pkg, "WeaponPartDefinition");
    let cls_wname = p.add_import("Core", "Class", willow_pkg, "WeaponNamePartDefinition");
    let cls_mfg = p.add_import("Core", "Class", willow_pkg, "ManufacturerDefinition");
    let cls_pres = p.add_import("Core", "Class", willow_pkg, "AttributePresentationDefinition");
    let cls_dmg = p.add_import("Core", "Class", willow_pkg, "WillowDmgSource");
    let cls_mic = p.add_import("Core", "Class", engine_pkg, "MaterialInstanceConstant");

    let empty = tagged_payload(&mut p, &[]);
    let root = p.add_export(cls_package, "SynCard", empty.clone());

    // Build GD_AttributePresentation.Weapons.AttrPresent_WeaponSpread so weapon_card computes exact accuracy remap!
    let attr_root = p.add_export(cls_package, "GD_AttributePresentation", empty.clone());
    let attr_weapons = add_child_export(&mut p, cls_package, attr_root, "Weapons", empty.clone());
    let bvc = |p: &mut PackageBuilder, field: &str, v: f32| -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&p.float_tag("BaseValueConstant", v));
        body.extend_from_slice(&p.none());
        p.struct_tag(field, "AttributeInitializationData", &body)
    };
    let mut remap_body = Vec::new();
    remap_body.extend_from_slice(&bvc(&mut p, "InputValueMn", 0.0));
    remap_body.extend_from_slice(&bvc(&mut p, "InputValueMx", 10.0));
    remap_body.extend_from_slice(&bvc(&mut p, "OutputValueMn", 100.0));
    remap_body.extend_from_slice(&bvc(&mut p, "OutputValueMx", 0.0));
    remap_body.extend_from_slice(&p.none());
    let spread_pres_tags = [
        p.struct_tag("RemappingData", "RemappingData", &remap_body),
        p.int_tag("FloatPrecision", 1),
    ];
    let spread_pres_payload = tagged_payload(&mut p, &spread_pres_tags);
    let _spread_pres = add_child_export(
        &mut p,
        cls_pres,
        attr_weapons,
        "AttrPresent_WeaponSpread",
        spread_pres_payload,
    );

    // Custom flavor presentation and StatusEffect definition so weapon_card populates status chance + text lines.
    let cls_status = p.add_import("Core", "Class", willow_pkg, "StatusEffectDefinition");
    let flavor_pres_tags = [
        p.str_tag("Description", "Synthetic fiery flavor line."),
        p.bool_tag("bDontDisplayNumber", true),
    ];
    let flavor_pres_payload = tagged_payload(&mut p, &flavor_pres_tags);
    let flavor_pres = add_child_export(&mut p, cls_pres, root, "Pres_Flavor", flavor_pres_payload);

    let mut surf_row = Vec::new();
    surf_row.extend_from_slice(&p.enum_tag("SurfaceType", "EDamageSurfaceType", "DMGSURFACE_Generic"));
    surf_row.extend_from_slice(&bvc(&mut p, "BaseChance", 15.0));
    surf_row.extend_from_slice(&p.none());
    let surf_arr = p.array_tag("DamageSurfaceChanceModifiers", 1, &surf_row);
    let status_tags = [
        p.bool_tag("bDoesDamageOverTime", true),
        surf_arr,
    ];
    let status_payload = tagged_payload(&mut p, &status_tags);
    let status_fire = add_child_export(&mut p, cls_status, root, "Status_Fire", status_payload);

    let dmg_tags = [
        p.enum_tag("DamageType", "EDamageType", "DAMAGE_TYPE_Incindiary"),
        p.object_tag("StatusEffect", status_fire),
    ];
    let dmg_payload = tagged_payload(&mut p, &dmg_tags);
    let dmg_fire = add_child_export(&mut p, cls_dmg, root, "Dmg_Fire", dmg_payload);

    let mfg_tags = [p.str_tag("ManufacturerName", "Acme")];
    let mfg_payload = tagged_payload(&mut p, &mfg_tags);
    let mfg = add_child_export(&mut p, cls_mfg, root, "Mfg_Acme", mfg_payload);

    let custom_pres_arr = p.array_tag("CustomPresentations", 1, &flavor_pres.to_le_bytes());
    let title_tags = [p.str_tag("PartName", "Torch"), custom_pres_arr];
    let title_payload = tagged_payload(&mut p, &title_tags);
    let title = add_child_export(&mut p, cls_wname, root, "Title_Torch", title_payload);

    let body_tags = [p.name_tag("GestaltModeSkeletalMeshName", "Torch_Body")];
    let body_payload = tagged_payload(&mut p, &body_tags);
    let body = add_child_export(&mut p, cls_wpart, root, "Part_Torch_Body", body_payload);

    let elem_tags = [p.object_tag("CustomDamageTypeDefinition", dmg_fire)];
    let elem_payload = tagged_payload(&mut p, &elem_tags);
    let elem = add_child_export(&mut p, cls_wpart, root, "Part_Torch_Fire", elem_payload);

    let mic = add_child_export(&mut p, cls_mic, root, "MIC_Torch", empty);
    let mat_tags = [p.object_tag("Material", mic)];
    let mat_payload = tagged_payload(&mut p, &mat_tags);
    let mat = add_child_export(&mut p, cls_wpart, root, "Part_Torch_Mat", mat_payload);

    let title_arr = p.array_tag("TitleList", 1, &title.to_le_bytes());
    let wt_tags = [
        p.float_tag("InstantHitDamage", 36.0),
        p.float_tag("FireRate", 0.25),
        p.int_tag("ClipSize", 12),
        p.float_tag("ReloadTime", 2.0),
        p.float_tag("Spread", 1.5),
        p.float_tag("StatusEffectDamage", 24.5),
        p.float_tag("WeaponRange", 3500.0),
        title_arr,
    ];
    let wt_payload = tagged_payload(&mut p, &wt_tags);
    let wt = add_child_export(&mut p, cls_wtype, root, "Weap_Pistol_Torch", wt_payload);

    let make_part_data = |p: &mut PackageBuilder, slot_prop: &str, part_ref: i32| -> Vec<u8> {
        let mut wp = Vec::new();
        wp.extend_from_slice(&p.object_tag("Part", part_ref));
        wp.extend_from_slice(&p.none());
        let weighted_arr = p.array_tag("WeightedParts", 1, &wp);
        let mut list_body = Vec::new();
        list_body.extend_from_slice(&p.bool_tag("bEnabled", true));
        list_body.extend_from_slice(&weighted_arr);
        list_body.extend_from_slice(&p.none());
        p.struct_tag(slot_prop, "WeaponPartListData", &list_body)
    };
    let coll_tags = [
        make_part_data(&mut p, "BodyPartData", body),
        make_part_data(&mut p, "ElementalPartData", elem),
        make_part_data(&mut p, "MaterialPartData", mat),
    ];
    let coll_payload = tagged_payload(&mut p, &coll_tags);
    let coll = add_child_export(&mut p, cls_wcoll, root, "Weap_Pistol_Torch_Coll", coll_payload);

    let mut grade = Vec::new();
    grade.extend_from_slice(&p.int_tag("MinGameStage", 1));
    grade.extend_from_slice(&p.int_tag("MaxGameStage", 100));
    grade.extend_from_slice(&p.int_tag("ExpLevel", 1));
    grade.extend_from_slice(&p.none());
    let grades_arr = p.array_tag("Grades", 1, &grade);
    let mut mfg_entry = Vec::new();
    mfg_entry.extend_from_slice(&p.object_tag("Manufacturer", mfg));
    mfg_entry.extend_from_slice(&grades_arr);
    mfg_entry.extend_from_slice(&p.none());
    let mfgs_arr = p.array_tag("Manufacturers", 1, &mfg_entry);

    let bal_tags = [
        p.object_tag("InventoryDefinition", wt),
        mfgs_arr,
        p.object_tag("WeaponPartListCollection", coll),
    ];
    let bal_payload = tagged_payload(&mut p, &bal_tags);
    let _bal = add_child_export(&mut p, cls_mbal, root, "Weap_Pistol_Torch_Bal", bal_payload);

    let tmp = TempDir::new("card_fields");
    tmp.write("SynCard.upk", &p.build());

    let loadout = roll_starter_loadout(&tmp.0, 99, 8, None);
    assert_eq!(loadout.len(), 1);
    let slot = &loadout.slots[0];
    assert_eq!(slot.card_element.as_deref(), Some("fire"));
    assert!(
        slot.card_accuracy.is_some_and(|a| (a - 85.0).abs() < 0.1),
        "expected AttrPresent_WeaponSpread remap 85.0, got {:?}",
        slot.card_accuracy
    );
    assert!(
        slot.card_status_chance.is_some_and(|c| (c - 15.0).abs() < 0.1),
        "expected status chance 15.0, got {:?}",
        slot.card_status_chance
    );
    assert!(
        slot.card_status_dps.is_some_and(|d| (d - 24.5).abs() < 0.1),
        "expected status dps 24.5, got {:?}",
        slot.card_status_dps
    );
    assert!(
        slot.card_text_lines.iter().any(|l| l.contains("Synthetic fiery flavor line.")),
        "expected custom presentation line, got {:?}",
        slot.card_text_lines
    );
    assert!(
        slot.card_fun_stats_markup
            .as_deref()
            .is_some_and(|m| m.contains("<font color=") && m.contains("Synthetic fiery flavor line.")),
        "expected Scaleform HTML markup, got {:?}",
        slot.card_fun_stats_markup
    );
    assert!(slot.mission_weapon, "MissionWeaponBalanceDefinition must set mission_weapon = true");

    // Verify all card fields survive Clone intact.
    let cloned = slot.clone();
    assert_eq!(cloned.card_element, slot.card_element);
    assert_eq!(cloned.card_status_dps, slot.card_status_dps);
    assert_eq!(cloned.card_status_chance, slot.card_status_chance);
    assert_eq!(cloned.card_accuracy, slot.card_accuracy);
    assert_eq!(cloned.card_text_lines, slot.card_text_lines);
    assert_eq!(cloned.card_fun_stats_markup, slot.card_fun_stats_markup);
    assert_eq!(cloned.mission_weapon, slot.mission_weapon);
    assert_eq!(cloned.grade_index, slot.grade_index);
}

// ---------------------------------------------------------------------------------------------------------------
// 6. Base + DLC weapon package discovery, 6-family classification & arbitrary balance rolling (W1-ALL-GUNS-REGISTRY)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn weapon_family_classification_covers_all_six_families_for_base_and_synthetic_dlc_paths() {
    // EWeaponType tag decoding (both enum names and numeric byte indices 0..=5).
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Str("WT_Pistol".into())), Some(WeaponFamily::Pistol));
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Str("WT_Shotgun".into())), Some(WeaponFamily::Shotgun));
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Str("WT_SMG".into())), Some(WeaponFamily::Smg));
    assert_eq!(
        WeaponFamily::from_weapon_type_tag(&Pv::Str("WT_SniperRifle".into())),
        Some(WeaponFamily::SniperRifle)
    );
    assert_eq!(
        WeaponFamily::from_weapon_type_tag(&Pv::Str("WT_AssaultRifle".into())),
        Some(WeaponFamily::AssaultRifle)
    );
    assert_eq!(
        WeaponFamily::from_weapon_type_tag(&Pv::Str("WT_RocketLauncher".into())),
        Some(WeaponFamily::Launcher)
    );
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Int(0)), Some(WeaponFamily::Pistol));
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Int(1)), Some(WeaponFamily::Shotgun));
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Int(2)), Some(WeaponFamily::Smg));
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Int(3)), Some(WeaponFamily::SniperRifle));
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Int(4)), Some(WeaponFamily::AssaultRifle));
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Int(5)), Some(WeaponFamily::Launcher));
    assert_eq!(WeaponFamily::from_weapon_type_tag(&Pv::Int(99)), None);

    // Synthetic DLC-prefixed paths across all 9 DLC prefixes and all 6 weapon families.
    let cases = [
        ("GD_Anemone_Weapons.Shotgun.SynBal_Alpha", WeaponFamily::Shotgun),
        ("GD_Aster_Weapons.Pistols.SynBal_Beta", WeaponFamily::Pistol),
        ("GD_Orchid_Weapons.SMG.SynBal_Gamma", WeaponFamily::Smg),
        ("GD_Sage_Weapons.AssaultRifle.SynBal_Delta", WeaponFamily::AssaultRifle),
        ("GD_Iris_Weapons.SniperRifle.SynBal_Epsilon", WeaponFamily::SniperRifle),
        ("GD_Gladiolus_Weapons.Launchers.SynBal_Zeta", WeaponFamily::Launcher),
        ("GD_Lobelia_Weapons.Weap_SG.SynBal_Eta", WeaponFamily::Shotgun),
        ("GD_Lilac_Weapons.Weap_AR.SynBal_Theta", WeaponFamily::AssaultRifle),
        ("GD_Allium_Weapons.Weap_RL.SynBal_Iota", WeaponFamily::Launcher),
        ("GD_SynDlc_Weapons.SR.SynBal_Kappa", WeaponFamily::SniperRifle),
    ];
    for (path, expected) in cases {
        assert_eq!(
            WeaponFamily::try_infer_from_path(path),
            Some(expected),
            "path {path} should classify as {expected:?}"
        );
        assert_eq!(WeaponFamily::classify(None, Some(path), None), expected);
    }

    // When a DLC balance path has no family keyword (only lore/unique name), weapon_type_path decides the family!
    assert_eq!(
        WeaponFamily::classify(
            None,
            Some("GD_Orchid_Weapons.Uniques.SynBal_Mystery"),
            Some("GD_Weap_Shotgun.A_Weapons.SynType_Shotgun"),
        ),
        WeaponFamily::Shotgun
    );
    assert_eq!(
        WeaponFamily::classify(
            None,
            Some("GD_Anemone_Weapons.Uniques.SynBal_Mystery"),
            Some("GD_Weap_Launchers.A_Weapons.SynType_Rocket"),
        ),
        WeaponFamily::Launcher
    );
}

#[test]
fn discover_weapon_packages_handles_windows_linux_layouts_missing_dlc_and_bad_magic() {
    let valid_bytes = build_synthetic_rollable_weapons_package();

    let assert_tails = |got: &[PathBuf], expected_tails: &[&str]| {
        assert_eq!(got.len(), expected_tails.len(), "got={got:?}, expected={expected_tails:?}");
        for (p, tail) in got.iter().zip(expected_tails) {
            assert!(
                ow_core::install::ends_with(p, tail),
                "expected path ending with {tail:?}, got {p:?}"
            );
            assert!(p.is_file(), "discovered path must exist on disk: {p:?}");
        }
    };

    // 1. Windows mixed-case layout with valid DLC UPKs, a corrupt bad-magic UPK, and non-weapon CD_/GuidCache UPKs.
    let win = TempDir::new("discover_win");
    let _win_startup = win.write("WillowGame/CookedPCConsole/Startup.upk", &valid_bytes);
    let _win_dlc_a = win.write("DLC/SynAlpha/Compat/Content/SynAlpha_Startup_SF.upk", &valid_bytes);
    let _win_dlc_b = win.write("DLC/SynBeta/Lic/Content/Remaster/SynBeta_StartupRemaster.upk", &valid_bytes);
    let _bad_magic = win.write("DLC/SynBeta/Lic/Content/Remaster/Bad_Textures_Meta.upk", b"NOPE12345678");
    let _empty_bad = win.write("DLC/SynBeta/Compat/Content/Truncated.upk", b"AB");
    let _guid_cache = win.write("DLC/SynAlpha/Compat/Content/GuidCache_synalpha.upk", &valid_bytes);
    let _cosmetic = win.write("DLC/SynAlpha/Compat/Content/CD_Siren_Head_Syn_SF.upk", &valid_bytes);
    let _non_upk = win.write("DLC/SynAlpha/Compat/Content/Notes.txt", &valid_bytes);

    let win_expected_all = [
        "WillowGame/CookedPCConsole/Startup.upk",
        "DLC/SynAlpha/Compat/Content/SynAlpha_Startup_SF.upk",
        "DLC/SynBeta/Lic/Content/Remaster/SynBeta_StartupRemaster.upk",
    ];
    assert_tails(
        &discover_weapon_packages(&win.0, WeaponRegistryScope::BaseStartupOnly),
        &["WillowGame/CookedPCConsole/Startup.upk"],
    );
    assert_tails(
        &discover_weapon_packages(&win.0, WeaponRegistryScope::BaseAndDlc),
        &win_expected_all,
    );

    // Passing the CookedPCConsole folder directly resolves the same DLC tree via its install parent.
    let win_cooked = win.0.join("WillowGame").join("CookedPCConsole");
    assert_tails(
        &discover_weapon_packages(&win_cooked, WeaponRegistryScope::BaseAndDlc),
        &win_expected_all,
    );

    // 2. Aspyr Linux lowercase layout (`steamassets/willowgame/cookedpcconsole` + `steamassets/dlc`).
    let lin = TempDir::new("discover_linux");
    let _lin_startup = lin.write("steamassets/willowgame/cookedpcconsole/startup.upk", &valid_bytes);
    let _lin_dlc = lin.write("steamassets/dlc/syngamma/compat/content/syngamma_startup_sf.upk", &valid_bytes);
    let _lin_bad = lin.write("steamassets/dlc/syngamma/lic/content/bad_meta.upk", b"\x00\x00\x00\x00");

    let lin_expected_all = [
        "steamassets/willowgame/cookedpcconsole/startup.upk",
        "steamassets/dlc/syngamma/compat/content/syngamma_startup_sf.upk",
    ];
    assert_tails(
        &discover_weapon_packages(&lin.0, WeaponRegistryScope::BaseStartupOnly),
        &["steamassets/willowgame/cookedpcconsole/startup.upk"],
    );
    assert_tails(
        &discover_weapon_packages(&lin.0, WeaponRegistryScope::BaseAndDlc),
        &lin_expected_all,
    );
    let lin_cooked = lin.0.join("steamassets").join("willowgame").join("cookedpcconsole");
    assert_tails(
        &discover_weapon_packages(&lin_cooked, WeaponRegistryScope::BaseAndDlc),
        &lin_expected_all,
    );

    // 3. Install with zero DLC folders tolerates BaseAndDlc cleanly.
    let no_dlc = TempDir::new("discover_no_dlc");
    let _solo_startup = no_dlc.write("WillowGame/CookedPCConsole/Startup.upk", &valid_bytes);
    assert_tails(
        &discover_weapon_packages(&no_dlc.0, WeaponRegistryScope::BaseAndDlc),
        &["WillowGame/CookedPCConsole/Startup.upk"],
    );
}

fn build_synthetic_dlc_launcher_package() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let core_pkg = p.add_import("Core", "Package", 0, "Core");
    let willow_pkg = p.add_import("Core", "Package", 0, "WillowGame");
    let engine_pkg = p.add_import("Core", "Package", 0, "Engine");

    let cls_package = p.add_import("Core", "Class", core_pkg, "Package");
    let cls_wbal = p.add_import("Core", "Class", willow_pkg, "WeaponBalanceDefinition");
    let cls_wcoll = p.add_import("Core", "Class", willow_pkg, "WeaponPartListCollectionDefinition");
    let cls_wtype = p.add_import("Core", "Class", willow_pkg, "WeaponTypeDefinition");
    let cls_wpart = p.add_import("Core", "Class", willow_pkg, "WeaponPartDefinition");
    let cls_wname = p.add_import("Core", "Class", willow_pkg, "WeaponNamePartDefinition");
    let cls_mfg = p.add_import("Core", "Class", willow_pkg, "ManufacturerDefinition");
    let cls_gestalt = p.add_import("Core", "Class", willow_pkg, "GestaltSkeletalMeshDefinition");
    let cls_skel = p.add_import("Core", "Class", engine_pkg, "SkeletalMesh");
    let cls_mic = p.add_import("Core", "Class", engine_pkg, "MaterialInstanceConstant");

    let empty = tagged_payload(&mut p, &[]);
    let root = p.add_export(cls_package, "GD_SynDelta_Weapons", empty.clone());

    let mfg_tags = [p.str_tag("ManufacturerName", "DeltaWorks")];
    let mfg_payload = tagged_payload(&mut p, &mfg_tags);
    let mfg = add_child_export(&mut p, cls_mfg, root, "Mfg_DeltaWorks", mfg_payload);

    let title_tags = [p.str_tag("PartName", "Comet")];
    let title_payload = tagged_payload(&mut p, &title_tags);
    let title = add_child_export(&mut p, cls_wname, root, "Title_Comet", title_payload);

    let gestalt_rl = add_child_export(&mut p, cls_gestalt, root, "GestaltDef_SynLauncher", empty.clone());
    let nongestalt_tube = add_child_export(&mut p, cls_skel, root, "SK_SynLauncher_TubeNG", empty.clone());
    let mic_rl = add_child_export(&mut p, cls_mic, root, "MIC_SynLauncher_Skin", empty);

    let body_tags = [
        p.name_tag("GestaltModeSkeletalMeshName", "SynLauncher_Body"),
        vector_param_array_tag(&mut p, &[("p_EmissiveColor", [0.4, 2.5, 4.0, 1.0])]),
    ];
    let body_payload = tagged_payload(&mut p, &body_tags);
    let body = add_child_export(&mut p, cls_wpart, root, "Part_SynLauncher_Body", body_payload);

    let barrel_tags = [
        p.bool_tag("bIsGestaltMode", false),
        p.object_tag("NongestaltSkeletalMesh", nongestalt_tube),
    ];
    let barrel_payload = tagged_payload(&mut p, &barrel_tags);
    let barrel = add_child_export(&mut p, cls_wpart, root, "Part_SynLauncher_BarrelNG", barrel_payload);

    let mat_tags = [p.object_tag("GestaltModeMaterial", mic_rl)];
    let mat_payload = tagged_payload(&mut p, &mat_tags);
    let mat = add_child_export(&mut p, cls_wpart, root, "Part_SynLauncher_Mat", mat_payload);

    let make_part_data = |p: &mut PackageBuilder, slot_prop: &str, part_ref: i32| -> Vec<u8> {
        let mut wp = Vec::new();
        wp.extend_from_slice(&p.object_tag("Part", part_ref));
        wp.extend_from_slice(&p.none());
        let weighted_arr = p.array_tag("WeightedParts", 1, &wp);
        let mut list_body = Vec::new();
        list_body.extend_from_slice(&p.bool_tag("bEnabled", true));
        list_body.extend_from_slice(&weighted_arr);
        list_body.extend_from_slice(&p.none());
        p.struct_tag(slot_prop, "WeaponPartListData", &list_body)
    };

    let mut grade = Vec::new();
    grade.extend_from_slice(&p.int_tag("MinGameStage", 1));
    grade.extend_from_slice(&p.int_tag("MaxGameStage", 100));
    grade.extend_from_slice(&p.int_tag("ExpLevel", 1));
    grade.extend_from_slice(&p.none());
    let grades_arr = p.array_tag("Grades", 1, &grade);
    let mut mfg_entry = Vec::new();
    mfg_entry.extend_from_slice(&p.object_tag("Manufacturer", mfg));
    mfg_entry.extend_from_slice(&grades_arr);
    mfg_entry.extend_from_slice(&p.none());
    let mfgs_arr = p.array_tag("Manufacturers", 1, &mfg_entry);

    let title_arr = p.array_tag("TitleList", 1, &title.to_le_bytes());
    let wt_tags = [
        p.enum_tag("WeaponType", "EWeaponType", "WT_RocketLauncher"),
        p.object_tag("GestaltMesh", gestalt_rl),
        p.float_tag("InstantHitDamage", 220.0),
        p.float_tag("FireRate", 1.25),
        p.int_tag("ClipSize", 4),
        p.float_tag("ReloadTime", 3.4),
        p.float_tag("WeaponRange", 5000.0),
        title_arr,
    ];
    let wt_payload = tagged_payload(&mut p, &wt_tags);
    let wt = add_child_export(&mut p, cls_wtype, root, "SynType_SpecialUnique", wt_payload);

    let coll_tags = [
        make_part_data(&mut p, "BodyPartData", body),
        make_part_data(&mut p, "BarrelPartData", barrel),
        make_part_data(&mut p, "MaterialPartData", mat),
    ];
    let coll_payload = tagged_payload(&mut p, &coll_tags);
    let coll = add_child_export(&mut p, cls_wcoll, root, "SynColl_SpecialUnique", coll_payload);

    let bal_tags = [
        p.object_tag("InventoryDefinition", wt),
        mfgs_arr,
        p.object_tag("WeaponPartListCollection", coll),
    ];
    let bal_payload = tagged_payload(&mut p, &bal_tags);
    // Balance path intentionally has NO "Launcher" keyword to verify WeaponTypeDefinition.WeaponType classification!
    let _bal = add_child_export(&mut p, cls_wbal, root, "SynBal_CometUnique", bal_payload);

    p.build()
}

#[test]
fn roll_weapon_balance_and_census_work_across_base_and_dlc_packages_with_query_matching() {
    let tmp = TempDir::new("base_and_dlc_roll");
    let base_pkg = tmp.write(
        "WillowGame/CookedPCConsole/Startup.upk",
        &build_synthetic_rollable_weapons_package(),
    );
    let dlc_pkg = tmp.write(
        "DLC/SynDelta/Compat/Content/SynDelta_Startup_SF.upk",
        &build_synthetic_dlc_launcher_package(),
    );
    // Add a corrupt bad-magic UPK alongside the DLC package to verify census/rolling stays clean.
    let _bad_pkg = tmp.write("DLC/SynDelta/Lic/Content/Remaster/Bad_Textures_Meta.upk", b"BAD!");

    // BaseStartupOnly lists only the 2 base balances.
    let base_list = list_weapon_balances(&tmp.0, WeaponRegistryScope::BaseStartupOnly).unwrap();
    assert_eq!(base_list.len(), 2);
    assert!(base_list.iter().all(|e| e.source_package == base_pkg));

    // BaseAndDlc lists all 3 balances (Pistol + SMG in Startup.upk, Launcher in DLC UPK).
    let full_list = list_weapon_balances(&tmp.0, WeaponRegistryScope::BaseAndDlc).unwrap();
    assert_eq!(full_list.len(), 3);
    let dlc_entry = full_list
        .iter()
        .find(|e| e.balance_path == "GD_SynDelta_Weapons.SynBal_CometUnique")
        .expect("DLC balance should be discovered");
    assert_eq!(dlc_entry.family, WeaponFamily::Launcher);
    assert_eq!(dlc_entry.source_package, dlc_pkg);

    // Exact balance path query rolls the DLC Launcher with full gestalt + nongestalt + material + vector overrides.
    let exact = roll_weapon_balance(
        &tmp.0,
        WeaponRegistryScope::BaseAndDlc,
        "GD_SynDelta_Weapons.SynBal_CometUnique",
        15,
        1234,
    )
    .unwrap();
    assert_eq!(exact.weapon_type, WeaponFamily::Launcher);
    assert_eq!(exact.display_name, "Comet");
    assert_eq!(exact.manufacturer, "DeltaWorks");
    assert_eq!(exact.level, 15);
    assert_eq!(exact.gestalt_def_path.as_deref(), Some("GD_SynDelta_Weapons.GestaltDef_SynLauncher"));
    assert_eq!(exact.gestalt_fragments, vec!["SynLauncher_Body", "SK_SynLauncher_TubeNG"]);
    assert_eq!(exact.nongestalt_meshes, vec!["GD_SynDelta_Weapons.SK_SynLauncher_TubeNG"]);
    assert_eq!(exact.skin_material_path.as_deref(), Some("GD_SynDelta_Weapons.MIC_SynLauncher_Skin"));
    assert_eq!(
        exact.part_vector_overrides,
        vec![("p_EmissiveColor".to_string(), [0.4, 2.5, 4.0, 1.0])]
    );
    assert_eq!(exact.stats.clip_size, Some(4));

    // Case-insensitive unique substring query resolves the exact same DLC weapon deterministically.
    let sub = roll_weapon_balance(&tmp.0, WeaponRegistryScope::BaseAndDlc, "cometunique", 15, 1234).unwrap();
    assert_eq!(sub, exact);

    // Multi-match substring ("weap_") resolves deterministically to the first sorted matching balance.
    let multi_a = roll_weapon_balance(&tmp.0, WeaponRegistryScope::BaseAndDlc, "weap_", 8, 77).unwrap();
    let multi_b = roll_weapon_balance(&tmp.0, WeaponRegistryScope::BaseAndDlc, "WEAP_", 8, 77).unwrap();
    assert_eq!(multi_a, multi_b);
    assert_eq!(multi_a.balance_path.as_deref(), Some("SynRoll.Weap_Pistol_Bal"));

    // Error handling: empty query, unmatched query, missing root directory, and DLC query under BaseStartupOnly.
    assert!(roll_weapon_balance(&tmp.0, WeaponRegistryScope::BaseAndDlc, "   ", 8, 1).is_err());
    assert!(roll_weapon_balance(&tmp.0, WeaponRegistryScope::BaseAndDlc, "NoSuchWeaponXYZ", 8, 1).is_err());
    assert!(roll_weapon_balance(&tmp.0, WeaponRegistryScope::BaseStartupOnly, "cometunique", 8, 1).is_err());
    assert!(roll_weapon_balance(&tmp.0.join("does_not_exist"), WeaponRegistryScope::BaseAndDlc, "weap_", 8, 1).is_err());

    // Shared-pass census across BaseAndDlc rolls all 3 balances with 0 failures.
    let report = roll_all_weapon_balances_census(&tmp.0, WeaponRegistryScope::BaseAndDlc, 12, 99).unwrap();
    assert_eq!(report.scope, WeaponRegistryScope::BaseAndDlc);
    assert_eq!(report.packages_scanned, 2);
    assert_eq!(report.total_balances, 3);
    assert_eq!(report.rolled_ok, 3);
    assert_eq!(report.with_gestalt_or_mesh, 3);
    assert_eq!(report.with_material, 3);
    assert_eq!(report.total_failures, 0);
    assert!(report.failures.is_empty());
    assert_eq!(report.per_family_counts.get(&WeaponFamily::Pistol), Some(&1));
    assert_eq!(report.per_family_counts.get(&WeaponFamily::Smg), Some(&1));
    assert_eq!(report.per_family_counts.get(&WeaponFamily::Launcher), Some(&1));
}

#[test]
fn infer_from_path_prioritizes_full_family_keywords_over_secondary_nouns() {
    assert_eq!(
        WeaponFamily::try_infer_from_path("GD_Weap_Pistol.Balance.WeaponBalance_Torgue_RocketPistol"),
        Some(WeaponFamily::Pistol),
        "full keyword 'pistol' must beat secondary noun 'rocket'"
    );
    assert_eq!(
        WeaponFamily::try_infer_from_path("GD_Weap_Shotgun.Balance.WeaponBalance_RifleSlug"),
        Some(WeaponFamily::Shotgun),
        "full keyword 'shotgun' must beat secondary noun 'rifle'"
    );
    assert_eq!(
        WeaponFamily::try_infer_from_path("GD_Aster_Weapons.Balance.Weap_RL_Cannon"),
        Some(WeaponFamily::Launcher)
    );
}

#[test]
fn package_cache_evicts_least_recently_used_entry() {
    let dir = TempDir::new("pkg_cache_lru");
    let make_pkg = |name: &str| {
        let mut p = PackageBuilder::new_empty();
        let core_pkg = p.add_import("Core", "Package", 0, "Core");
        let cls_pkg = p.add_import("Core", "Class", core_pkg, "Package");
        let empty = tagged_payload(&mut p, &[]);
        p.add_export(cls_pkg, name, empty);
        dir.write(&format!("{name}.upk"), &p.build())
    };
    let a = make_pkg("CacheA");
    let b = make_pkg("CacheB");
    let c = make_pkg("CacheC");

    let mut cache = PackageCache::new(2);
    assert!(cache.get_or_load(&a).is_some());
    assert!(cache.get_or_load(&b).is_some());
    assert_eq!(cache.entries.len(), 2);

    // Touch `a` so `b` becomes least-recently-used.
    assert!(cache.get_or_load(&a).is_some());
    assert!(cache.get_or_load(&c).is_some());
    assert_eq!(cache.entries.len(), 2);
    assert!(cache.entries.iter().any(|(p, _)| p == &a), "recently touched 'a' must remain cached");
    assert!(cache.entries.iter().any(|(p, _)| p == &c), "newly inserted 'c' must be cached");
    assert!(!cache.entries.iter().any(|(p, _)| p == &b), "LRU entry 'b' must be evicted");
}

#[test]
fn build_holder_index_prefers_last_export_within_owning_file() {
    let startup = PathBuf::from("Startup.upk");
    let dlc = PathBuf::from("DLC_Pack.upk");
    let mut input = CensusInput::new(PathBuf::from("."));
    input.paths.push(PathHolders::new(
        "GD_Test.WeaponPart_Dup".to_string(),
        vec![
            Holder::new(startup.clone(), "WeaponPartDefinition".to_string(), 10),
            Holder::new(dlc, "WeaponPartDefinition".to_string(), 99),
            Holder::new(startup.clone(), "WeaponPartDefinition".to_string(), 42),
        ],
    ));
    let index = build_holder_index(&input);
    assert_eq!(
        index.get("gd_test.weaponpart_dup"),
        Some(&(startup, 42)),
        "should keep first owning file (Startup.upk) while taking its last holder export"
    );
}

fn find_installed_bl2_root() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        Some(PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")),
    ];
    for cand in candidates.into_iter().flatten() {
        if ow_core::install::cooked_folder(&cand).ok().flatten().is_some() {
            return Some(cand);
        }
    }
    None
}

#[test]
#[ignore = "reads the installed Borderlands 2 Base + DLC packages"]
fn installed_all_base_and_dlc_balances_roll_and_extract_parts() {
    let root = find_installed_bl2_root()
        .expect("installed Borderlands 2 folder not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");

    let t0 = std::time::Instant::now();
    let base_report = roll_all_weapon_balances_census(
        &root,
        WeaponRegistryScope::BaseStartupOnly,
        50,
        DEFAULT_LOADOUT_SEED,
    )
    .expect("BaseStartupOnly census failed");
    let base_elapsed = t0.elapsed();

    let t1 = std::time::Instant::now();
    let full_report = roll_all_weapon_balances_census(
        &root,
        WeaponRegistryScope::BaseAndDlc,
        50,
        DEFAULT_LOADOUT_SEED,
    )
    .expect("BaseAndDlc census failed");
    let full_elapsed = t1.elapsed();

    // Counts-only diagnostic summary (no game object paths/names logged into tracked files).
    println!(
        "[BaseStartupOnly] elapsed={}s packages={} total_balances={} rolled_ok={} with_gestalt_or_mesh={} with_material={} failures={}",
        fmt_f(base_elapsed.as_secs_f64(), 2),
        base_report.packages_scanned,
        base_report.total_balances,
        base_report.rolled_ok,
        base_report.with_gestalt_or_mesh,
        base_report.with_material,
        base_report.total_failures,
    );
    for fam in WeaponFamily::ALL {
        println!(
            "  base {:<13}: discovered={} rolled_ok={}",
            fam.label(),
            base_report.per_family_counts.get(&fam).copied().unwrap_or(0),
            base_report.per_family_rolled_ok.get(&fam).copied().unwrap_or(0),
        );
    }

    println!(
        "[BaseAndDlc] elapsed={}s packages={} total_balances={} rolled_ok={} with_gestalt_or_mesh={} with_material={} failures={}",
        fmt_f(full_elapsed.as_secs_f64(), 2),
        full_report.packages_scanned,
        full_report.total_balances,
        full_report.rolled_ok,
        full_report.with_gestalt_or_mesh,
        full_report.with_material,
        full_report.total_failures,
    );
    for fam in WeaponFamily::ALL {
        println!(
            "  full {:<13}: discovered={} rolled_ok={}",
            fam.label(),
            full_report.per_family_counts.get(&fam).copied().unwrap_or(0),
            full_report.per_family_rolled_ok.get(&fam).copied().unwrap_or(0),
        );
    }

    // Aggregate failure reasons by category (counts only, no object paths).
    let mut reason_counts: DetMap<&'static str, usize> = DetMap::new();
    for f in &full_report.failures {
        let bucket = if f.reason.starts_with("not_rollable") {
            "not_rollable"
        } else if f.reason.starts_with("weapon stat evaluation failed") {
            "stat_eval_failed"
        } else if f.reason.starts_with("roll error") {
            "roll_error"
        } else if f.reason.starts_with("invalid path") {
            "invalid_path"
        } else {
            "other"
        };
        *reason_counts.entry(bucket).or_insert(0) += 1;
    }
    if !reason_counts.is_empty() {
        println!("  failure_buckets (first {}): {:?}", full_report.failures.len(), reason_counts);
    }

    assert!(
        base_report.total_balances >= 249,
        "expected >= 249 base Startup balances, got {}",
        base_report.total_balances
    );
    assert!(
        full_report.total_balances > base_report.total_balances,
        "BaseAndDlc ({}) must discover DLC balances beyond BaseStartupOnly ({})",
        full_report.total_balances,
        base_report.total_balances
    );
    assert!(
        full_report.rolled_ok >= 300,
        "expected >= 300 rolled weapons across Base + DLC, got {}",
        full_report.rolled_ok
    );
    for fam in WeaponFamily::ALL {
        let count = full_report.per_family_rolled_ok.get(&fam).copied().unwrap_or(0);
        assert!(count > 0, "expected rolled weapons in family {:?}", fam);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Campaign-accurate progression profiles, early-game rarity filtering & BL2 starter pistol tests (PARITY-C)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn bl2_player_max_health_for_level_matches_campaign_progression_and_clamps() {
    // Live-confirmed base formula `HealthPool.MaxValueBaseValue = 80 * 1.13^L`
    // (`docs/verification/REALGAME_GROUND_TRUTH.md`), rounded to integer HUD HP.
    assert_eq!(bl2_player_max_health_for_level(0), 90.0);
    assert_eq!(bl2_player_max_health_for_level(1), 90.0);
    assert_eq!(bl2_player_max_health_for_level(2), 102.0);
    assert_eq!(bl2_player_max_health_for_level(3), 115.0);
    assert_eq!(bl2_player_max_health_for_level(6), 167.0);
    assert_eq!(bl2_player_max_health_for_level(8), 213.0);

    let lv80 = bl2_player_max_health_for_level(80);
    assert!(lv80.is_finite() && lv80 > 213.0);
    assert_eq!(bl2_player_max_health_for_level(999), lv80);

    let mut prev = 0.0f32;
    for lv in 1..=80 {
        let hp = bl2_player_max_health_for_level(lv);
        assert!(hp.is_finite() && hp > prev, "level {lv} hp {hp} must increase strictly over {prev}");
        prev = hp;
    }
}

#[test]
fn campaign_start_profile_for_map_covers_glacial_southern_shelf_ice_and_sanctuary() {
    let glacial = CampaignStartProfile::for_map("Glacial_P");
    assert_eq!(glacial.level, 1);
    assert_eq!(glacial.max_health, 90.0);
    assert_eq!(glacial.unlocked_weapon_slots, 2);
    assert!(glacial.starts_unarmed, "Glacial_P must start unarmed until Ep1_WeaponLocker");
    assert_eq!(glacial.starter_weapon_balances, vec![BL2_STARTER_PISTOL_BALANCE]);
    assert!(glacial.extra_common_families.is_empty());
    assert!(glacial.prefer_common_rarity);
    assert!(!glacial.equip_starter_shield);
    assert!(!glacial.equip_starter_grenade_mod);
    assert!(!glacial.equip_starter_class_mod);
    assert!(!glacial.equip_starter_relic);
    assert_eq!(glacial.starting_grenades, 0);
    assert_eq!(glacial.starting_eridium, 0);
    assert_eq!(glacial.starting_money, 0);
    assert!(!glacial.include_starter_backpack_weapons);
    assert!(!glacial.is_sanctuary_sandbox);
    assert_eq!(glacial.starting_skill_points(), 0);
    for kind in GearSlotKind::ALL {
        assert!(!glacial.equips_gear_slot(kind));
    }
    assert_eq!(
        CampaignStartProfile::for_map(r"CookedPCConsole\GLACIAL_P.upk"),
        glacial
    );

    let shelf = CampaignStartProfile::for_map("SouthernShelf_P");
    assert_eq!(shelf.level, 3);
    assert_eq!(shelf.max_health, 115.0);
    assert_eq!(shelf.unlocked_weapon_slots, 2);
    assert!(!shelf.starts_unarmed, "SouthernShelf_P must start armed");
    assert_eq!(shelf.starter_weapon_balances, vec![BL2_STARTER_PISTOL_BALANCE]);
    assert_eq!(shelf.extra_common_families, vec![WeaponFamily::Smg]);
    assert!(shelf.prefer_common_rarity);
    assert!(shelf.equip_starter_shield);
    assert!(!shelf.equip_starter_grenade_mod);
    assert!(!shelf.equip_starter_class_mod);
    assert!(!shelf.equip_starter_relic);
    assert_eq!(shelf.starting_grenades, 0);
    assert_eq!(shelf.starting_eridium, 0);
    assert_eq!(shelf.starting_money, 120);
    assert!(!shelf.include_starter_backpack_weapons);
    assert!(!shelf.is_sanctuary_sandbox);
    assert_eq!(shelf.starting_skill_points(), 0);

    let ice = CampaignStartProfile::for_map("Ice_P");
    assert_eq!(ice.level, 6);
    assert_eq!(ice.max_health, 167.0);
    assert_eq!(ice.unlocked_weapon_slots, 3);
    assert!(!ice.starts_unarmed, "Ice_P must start armed");
    assert!(ice.starter_weapon_balances.is_empty());
    assert_eq!(
        ice.extra_common_families,
        vec![WeaponFamily::Pistol, WeaponFamily::Smg, WeaponFamily::Shotgun]
    );
    assert!(ice.prefer_common_rarity);
    assert!(ice.equip_starter_shield);
    assert!(ice.equip_starter_grenade_mod);
    assert!(!ice.equip_starter_class_mod);
    assert!(!ice.equip_starter_relic);
    assert_eq!(ice.starting_grenades, 3);
    assert_eq!(ice.starting_eridium, 2);
    assert_eq!(ice.starting_money, 600);
    assert!(ice.include_starter_backpack_weapons);
    assert!(!ice.is_sanctuary_sandbox);
    assert_eq!(ice.starting_skill_points(), 2);

    let sanctuary = CampaignStartProfile::for_map("Sanctuary_P");
    assert_eq!(sanctuary.level, DEFAULT_LOADOUT_LEVEL);
    assert_eq!(sanctuary.max_health, 213.0);
    assert_eq!(sanctuary.unlocked_weapon_slots, MAX_LOADOUT_SLOTS);
    assert!(!sanctuary.starts_unarmed, "Sanctuary_P must start armed");
    assert!(sanctuary.starter_weapon_balances.is_empty());
    assert_eq!(sanctuary.extra_common_families, STARTER_FAMILIES.to_vec());
    assert!(!sanctuary.prefer_common_rarity);
    assert!(sanctuary.equip_starter_shield);
    assert!(sanctuary.equip_starter_grenade_mod);
    assert!(sanctuary.equip_starter_class_mod);
    assert!(sanctuary.equip_starter_relic);
    assert_eq!(sanctuary.starting_grenades, 3);
    assert_eq!(sanctuary.starting_eridium, 8);
    assert_eq!(sanctuary.starting_money, 1250);
    assert!(sanctuary.include_starter_backpack_weapons);
    assert!(sanctuary.is_sanctuary_sandbox);
    assert_eq!(CampaignStartProfile::for_map("Synth_Other_Map_P"), sanctuary);
    assert_eq!(CampaignStartProfile::default(), sanctuary);
}

#[test]
fn filter_early_campaign_balances_rejects_high_rarity_tiers_and_respects_uncommon_flag() {
    let candidates = vec![
        "Syn.SMG_Brand_1_Common".to_string(),
        "Syn.SMG_Brand_2_Uncommon".to_string(),
        "Syn.SMG_Brand_3_Rare".to_string(),
        "Syn.SMG_Brand_4_VeryRare".to_string(),
        "Syn.SMG_Brand_5_Alien".to_string(),
        "Syn.SMG_Brand_6_Legendary".to_string(),
        "Syn.A_Weapons_Unique.SMG_Brand_Special".to_string(),
        "Syn.SMG_Brand_Base".to_string(),
    ];

    let strict_common = filter_early_campaign_balances(&candidates, false);
    assert_eq!(strict_common, vec!["Syn.SMG_Brand_1_Common".to_string()]);

    let common_or_uncommon = filter_early_campaign_balances(&candidates, true);
    assert_eq!(
        common_or_uncommon,
        vec![
            "Syn.SMG_Brand_1_Common".to_string(),
            "Syn.SMG_Brand_2_Uncommon".to_string(),
        ]
    );

    // When no explicit _1_Common balance exists, falls back to untagged base balance while still rejecting Rare+.
    let base_and_high = vec![
        "Syn.Pistol_Base".to_string(),
        "Syn.Pistol_3_Rare".to_string(),
        "Syn.Pistol_5_Alien".to_string(),
        "Syn.Pistol_Legendary".to_string(),
    ];
    assert_eq!(
        filter_early_campaign_balances(&base_and_high, false),
        vec!["Syn.Pistol_Base".to_string()]
    );
    assert_eq!(
        filter_early_campaign_balances(&base_and_high, true),
        vec!["Syn.Pistol_Base".to_string()]
    );
}

/// Synthetic `Startup.upk` containing an invented weapon at the exact `BL2_STARTER_PISTOL_BALANCE` object path
/// plus Common and VeryRare SMG / Shotgun / Pistol balances so campaign loadout progression can be verified
/// end-to-end without any game files (AGENTS.md rule 9: synthetic fixtures only).
fn build_synthetic_campaign_startup_package() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let core_pkg = p.add_import("Core", "Package", 0, "Core");
    let willow_pkg = p.add_import("Core", "Package", 0, "WillowGame");
    let engine_pkg = p.add_import("Core", "Package", 0, "Engine");

    let cls_package = p.add_import("Core", "Class", core_pkg, "Package");
    let cls_wbal = p.add_import("Core", "Class", willow_pkg, "WeaponBalanceDefinition");
    let cls_wcoll = p.add_import("Core", "Class", willow_pkg, "WeaponPartListCollectionDefinition");
    let cls_wtype = p.add_import("Core", "Class", willow_pkg, "WeaponTypeDefinition");
    let cls_wpart = p.add_import("Core", "Class", willow_pkg, "WeaponPartDefinition");
    let cls_wname = p.add_import("Core", "Class", willow_pkg, "WeaponNamePartDefinition");
    let cls_mfg = p.add_import("Core", "Class", willow_pkg, "ManufacturerDefinition");
    let cls_gestalt = p.add_import("Core", "Class", willow_pkg, "GestaltSkeletalMeshDefinition");
    let cls_mic = p.add_import("Core", "Class", engine_pkg, "MaterialInstanceConstant");

    let empty = tagged_payload(&mut p, &[]);
    let root_pistol = p.add_export(cls_package, "GD_Weap_Pistol", empty.clone());
    let unique_pistol_grp = add_child_export(&mut p, cls_package, root_pistol, "A_Weapons_Unique", empty.clone());
    let syn_root = p.add_export(cls_package, "SynCamp", empty.clone());

    let mfg_tags = [p.str_tag("ManufacturerName", "SynMaker")];
    let mfg_payload = tagged_payload(&mut p, &mfg_tags);
    let mfg = add_child_export(&mut p, cls_mfg, syn_root, "Mfg_SynMaker", mfg_payload);

    let make_name = |p: &mut PackageBuilder, export_name: &str, text: &str| -> i32 {
        let tags = [p.str_tag("PartName", text)];
        let payload = tagged_payload(p, &tags);
        add_child_export(p, cls_wname, syn_root, export_name, payload)
    };
    let title_starter = make_name(&mut p, "Title_SynStarter", "Basic SynthSidearm");
    let title_common_smg = make_name(&mut p, "Title_SynCommonSmg", "Common SynthSub");
    let title_epic_smg = make_name(&mut p, "Title_SynEpicSmg", "Epic SynthSub");
    let title_common_sg = make_name(&mut p, "Title_SynCommonSg", "Common SynthScatter");
    let title_common_pi = make_name(&mut p, "Title_SynCommonPi", "Common SynthPistol");

    let gestalt_pi = add_child_export(&mut p, cls_gestalt, syn_root, "GestaltDef_SynPi", empty.clone());
    let gestalt_smg = add_child_export(&mut p, cls_gestalt, syn_root, "GestaltDef_SynSmg", empty.clone());
    let gestalt_sg = add_child_export(&mut p, cls_gestalt, syn_root, "GestaltDef_SynSg", empty.clone());
    let mic_common = add_child_export(&mut p, cls_mic, syn_root, "MIC_SynCommon", empty);

    let make_part = |p: &mut PackageBuilder, name: &str, frag: &str, title: Option<i32>, mat: Option<i32>| -> i32 {
        let mut tags = Vec::new();
        if !frag.is_empty() {
            tags.push(p.name_tag("GestaltModeSkeletalMeshName", frag));
        }
        if let Some(t) = title {
            tags.push(p.array_tag("TitleList", 1, &t.to_le_bytes()));
        }
        if let Some(m) = mat {
            tags.push(p.object_tag("GestaltModeMaterial", m));
        }
        let payload = tagged_payload(p, &tags);
        add_child_export(p, cls_wpart, syn_root, name, payload)
    };

    let body_starter = make_part(&mut p, "Part_StarterBody", "SynStarter_Body", Some(title_starter), None);
    let body_common_smg = make_part(&mut p, "Part_CommonSmgBody", "SynSmg_Body", Some(title_common_smg), None);
    let body_epic_smg = make_part(&mut p, "Part_EpicSmgBody", "SynEpicSmg_Body", Some(title_epic_smg), None);
    let body_common_sg = make_part(&mut p, "Part_CommonSgBody", "SynSg_Body", Some(title_common_sg), None);
    let body_common_pi = make_part(&mut p, "Part_CommonPiBody", "SynPi_Body", Some(title_common_pi), None);
    let mat_part = make_part(&mut p, "Part_SynMat", "", None, Some(mic_common));

    let make_wtype = |p: &mut PackageBuilder, name: &str, wt_enum: &str, gestalt: i32, dmg: f32, clip: i32| -> i32 {
        let tags = [
            p.enum_tag("WeaponType", "EWeaponType", wt_enum),
            p.object_tag("GestaltMesh", gestalt),
            p.float_tag("InstantHitDamage", dmg),
            p.float_tag("FireRate", 5.0),
            p.int_tag("ClipSize", clip),
            p.float_tag("ReloadTime", 1.6),
            p.float_tag("WeaponRange", 5000.0),
        ];
        let payload = tagged_payload(p, &tags);
        add_child_export(p, cls_wtype, syn_root, name, payload)
    };
    let wt_pistol = make_wtype(&mut p, "SynType_Pistol", "WT_Pistol", gestalt_pi, 14.0, 12);
    let wt_smg = make_wtype(&mut p, "SynType_SMG", "WT_SMG", gestalt_smg, 11.0, 24);
    let wt_sg = make_wtype(&mut p, "SynType_Shotgun", "WT_Shotgun", gestalt_sg, 22.0, 6);

    let make_part_data = |p: &mut PackageBuilder, field: &str, part_export: i32| -> Vec<u8> {
        let mut entry = Vec::new();
        entry.extend_from_slice(&p.object_tag("Part", part_export));
        entry.extend_from_slice(&p.none());
        let mut s = Vec::new();
        s.extend_from_slice(&p.bool_tag("bEnabled", true));
        s.extend_from_slice(&p.array_tag("WeightedParts", 1, &entry));
        s.extend_from_slice(&p.none());
        p.struct_tag(field, "WeaponPartListData", &s)
    };
    let make_mfgs = |p: &mut PackageBuilder, mfg_exp: i32| -> Vec<u8> {
        let mut grade = Vec::new();
        grade.extend_from_slice(&p.int_tag("MinGameStage", 1));
        grade.extend_from_slice(&p.int_tag("MaxGameStage", 100));
        grade.extend_from_slice(&p.int_tag("ExpLevel", 1));
        grade.extend_from_slice(&p.none());
        let grades_arr = p.array_tag("Grades", 1, &grade);
        let mut inner = Vec::new();
        inner.extend_from_slice(&p.object_tag("Manufacturer", mfg_exp));
        inner.extend_from_slice(&grades_arr);
        inner.extend_from_slice(&p.none());
        p.array_tag("Manufacturers", 1, &inner)
    };

    let add_bal = |p: &mut PackageBuilder,
                   parent: i32,
                   bal_name: &str,
                   coll_name: &str,
                   wt: i32,
                   body: i32| {
        let coll_tags = [
            make_part_data(p, "BodyPartData", body),
            make_part_data(p, "MaterialPartData", mat_part),
        ];
        let coll_payload = tagged_payload(p, &coll_tags);
        let coll = add_child_export(p, cls_wcoll, syn_root, coll_name, coll_payload);
        let mfgs_arr = make_mfgs(p, mfg);
        let bal_tags = [
            p.object_tag("InventoryDefinition", wt),
            mfgs_arr,
            p.object_tag("WeaponPartListCollection", coll),
        ];
        let bal_payload = tagged_payload(p, &bal_tags);
        let _ = add_child_export(p, cls_wbal, parent, bal_name, bal_payload);
    };

    // Exact Mission 1 starter balance path: GD_Weap_Pistol.A_Weapons_Unique.Pistol_Dahl_Starter
    add_bal(
        &mut p,
        unique_pistol_grp,
        "Pistol_Dahl_Starter",
        "Coll_Starter",
        wt_pistol,
        body_starter,
    );
    add_bal(&mut p, syn_root, "Pistol_Syn_1_Common", "Coll_PiCommon", wt_pistol, body_common_pi);
    add_bal(&mut p, syn_root, "SMG_Syn_1_Common", "Coll_SmgCommon", wt_smg, body_common_smg);
    add_bal(&mut p, syn_root, "SMG_Syn_4_VeryRare", "Coll_SmgEpic", wt_smg, body_epic_smg);
    add_bal(&mut p, syn_root, "Shotgun_Syn_1_Common", "Coll_SgCommon", wt_sg, body_common_sg);

    p.build()
}

#[test]
fn roll_campaign_loadout_and_starter_pistol_on_synthetic_startup_package() {
    let tmp = TempDir::new("campaign_loadout_roll");
    let _startup = tmp.write(
        "WillowGame/CookedPCConsole/Startup.upk",
        &build_synthetic_campaign_startup_package(),
    );

    // 1. Standalone and session starter pistol roll cleanly with Gestalt parts & skin material.
    let standalone = roll_bl2_starter_pistol(&tmp.0, 1, DEFAULT_LOADOUT_SEED).expect("standalone starter roll");
    assert_eq!(standalone.balance_path.as_deref(), Some(BL2_STARTER_PISTOL_BALANCE));
    assert_eq!(standalone.level, 1);
    assert_eq!(standalone.weapon_type, WeaponFamily::Pistol);
    assert_eq!(standalone.rarity_name, "Common");
    assert_eq!(standalone.gestalt_fragments, vec!["SynStarter_Body"]);
    assert_eq!(standalone.skin_material_path.as_deref(), Some("SynCamp.MIC_SynCommon"));

    let mut session = WeaponRollSession::open(&tmp.0);
    let via_session = session
        .roll_starter_pistol_slot(1, DEFAULT_LOADOUT_SEED)
        .expect("session starter roll");
    assert_eq!(via_session, standalone);

    // 2. Glacial_P starts unarmed until Ep1_WeaponLocker pickup, while `roll_starter_pistol_slot`
    //    pre-rolls the real cooked Level 1 Common Pistol_Dahl_Starter for zero-hitch cabinet looting.
    let glacial_profile = CampaignStartProfile::for_map("Glacial_P");
    assert!(glacial_profile.starts_unarmed);
    let (glacial_lo, glacial_notes) =
        session.roll_campaign_loadout_with_report(&glacial_profile, DEFAULT_LOADOUT_SEED, None);
    assert!(
        glacial_lo.is_empty(),
        "Glacial_P must start unarmed (empty PlayLoadout) when no --weapon override is supplied"
    );
    assert!(
        glacial_notes.iter().any(|n| n.contains("Ep1_WeaponLocker")),
        "unarmed start report must mention Ep1_WeaponLocker: {glacial_notes:?}"
    );
    let pre_rolled_pistol = roll_starter_pistol_slot(&tmp.0, &glacial_profile, DEFAULT_LOADOUT_SEED)
        .expect("roll_starter_pistol_slot must roll Level 1 Pistol_Dahl_Starter");
    assert_eq!(pre_rolled_pistol, standalone);

    // 3. SouthernShelf_P rolls Level 3 starter pistol + Level 3 Common SMG (skipping _4_VeryRare).
    let shelf_profile = CampaignStartProfile::for_map("SouthernShelf_P");
    let (shelf_lo, _notes) = session.roll_campaign_loadout_with_report(&shelf_profile, DEFAULT_LOADOUT_SEED, None);
    assert_eq!(shelf_lo.len(), 2, "SouthernShelf_P must start with 2 weapons");
    assert_eq!(shelf_lo.slots[0].balance_path.as_deref(), Some(BL2_STARTER_PISTOL_BALANCE));
    assert_eq!(shelf_lo.slots[0].level, 3);
    assert_eq!(shelf_lo.slots[1].weapon_type, WeaponFamily::Smg);
    assert_eq!(shelf_lo.slots[1].level, 3);
    assert_eq!(
        shelf_lo.slots[1].balance_path.as_deref(),
        Some("SynCamp.SMG_Syn_1_Common"),
        "prefer_common_rarity must select _1_Common instead of _4_VeryRare"
    );

    // 4. Ice_P rolls Level 6 Pistol + SMG + Shotgun across 3 slots (skipping _4_VeryRare).
    let ice_profile = CampaignStartProfile::for_map("Ice_P");
    let (ice_lo, _notes) = session.roll_campaign_loadout_with_report(&ice_profile, DEFAULT_LOADOUT_SEED, None);
    assert_eq!(ice_lo.len(), 3, "Ice_P must start with 3 weapons");
    assert_eq!(ice_lo.slots[0].weapon_type, WeaponFamily::Pistol);
    assert_eq!(ice_lo.slots[1].weapon_type, WeaponFamily::Smg);
    assert_eq!(ice_lo.slots[2].weapon_type, WeaponFamily::Shotgun);
    assert!(ice_lo.slots.iter().all(|s| s.level == 6));
    assert_eq!(ice_lo.slots[1].balance_path.as_deref(), Some("SynCamp.SMG_Syn_1_Common"));

    // 5. Sanctuary_P delegates identically to roll_starter_with_report(&LoadoutConfig::default(), None).
    let sanctuary_profile = CampaignStartProfile::for_map("Sanctuary_P");
    let (sanc_campaign, sanc_campaign_notes) =
        session.roll_campaign_loadout_with_report(&sanctuary_profile, DEFAULT_LOADOUT_SEED, None);
    let (sanc_default, sanc_default_notes) =
        session.roll_starter_with_report(&LoadoutConfig::default(), None);
    assert_eq!(sanc_campaign, sanc_default);
    assert_eq!(sanc_campaign_notes, sanc_default_notes);
}

#[test]
#[ignore = "reads the installed Borderlands 2 Startup.upk"]
fn installed_bl2_starter_pistol_and_campaign_profiles_roll_cleanly() {
    let root = find_installed_bl2_root()
        .expect("installed Borderlands 2 folder not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");

    let mut session = WeaponRollSession::open(&root);
    let starter = session
        .roll_starter_pistol_slot(1, DEFAULT_LOADOUT_SEED)
        .expect("GD_Weap_Pistol.A_Weapons_Unique.Pistol_Dahl_Starter must roll cleanly from Startup.upk");
    assert_eq!(starter.balance_path.as_deref(), Some(BL2_STARTER_PISTOL_BALANCE));
    assert_eq!(starter.weapon_type, WeaponFamily::Pistol);
    assert_eq!(starter.level, 1);
    assert_eq!(starter.rarity_name, "Common");
    assert!(starter.stats.damage.is_finite() && starter.stats.damage > 0.0);
    assert!(starter.stats.clip_size.unwrap_or(0) > 0);
    assert!(!starter.gestalt_fragments.is_empty(), "starter pistol must have gestalt 3D fragments");

    println!(
        "[PARITY-C Startup.upk] title={:?} manufacturer={:?} rarity={} level={} damage={} clip={:?} gestalt_parts={} skin={:?}",
        starter.formatted_title(),
        starter.manufacturer,
        starter.rarity_name,
        starter.level,
        fmt_f(starter.stats.damage, 2),
        starter.stats.clip_size,
        starter.gestalt_fragments.len(),
        starter.skin_material_path,
    );

    let (gl_lo, gl_notes) = session.roll_campaign_loadout_with_report(
        &CampaignStartProfile::for_map("Glacial_P"),
        DEFAULT_LOADOUT_SEED,
        None,
    );
    assert!(gl_lo.is_empty(), "Glacial_P must start unarmed until Ep1_WeaponLocker");
    assert!(gl_notes.iter().any(|n| n.contains("Ep1_WeaponLocker")));

    let (ss_lo, _) = session.roll_campaign_loadout_with_report(
        &CampaignStartProfile::for_map("SouthernShelf_P"),
        DEFAULT_LOADOUT_SEED,
        None,
    );
    assert_eq!(ss_lo.len(), 2);
    assert_eq!(ss_lo.slots[0].balance_path.as_deref(), Some(BL2_STARTER_PISTOL_BALANCE));
    assert_eq!(ss_lo.slots[0].level, 3);
    assert_eq!(ss_lo.slots[1].weapon_type, WeaponFamily::Smg);
    assert_eq!(ss_lo.slots[1].level, 3);
    assert_eq!(ss_lo.slots[1].rarity_name, "Common");

    let (ice_lo, _) = session.roll_campaign_loadout_with_report(
        &CampaignStartProfile::for_map("Ice_P"),
        DEFAULT_LOADOUT_SEED,
        None,
    );
    assert_eq!(ice_lo.len(), 3);
    assert!(ice_lo.slots.iter().all(|s| s.level == 6));
    assert!(
        ice_lo
            .slots
            .iter()
            .all(|s| matches!(s.rarity_name.as_str(), "Common" | "Uncommon")),
        "Ice_P weapons must stay Common/Uncommon, got {:?}",
        ice_lo.slots.iter().map(|s| &s.rarity_name).collect::<Vec<_>>()
    );

    let (sanc_lo, _) = session.roll_campaign_loadout_with_report(
        &CampaignStartProfile::for_map("Sanctuary_P"),
        DEFAULT_LOADOUT_SEED,
        None,
    );
    let (default_lo, _) = session.roll_starter_with_report(&LoadoutConfig::default(), None);
    assert_eq!(sanc_lo, default_lo);
}

// ---------------------------------------------------------------------------------------------------------------
// Lane PERF-2: Runtime Cooked `GlobalsDefinition` (`RarityLevelColors` & Level-Difference Damage Scaling) tests
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn cooked_globals_rarity_lookup_range_matching_and_band_fallback() {
    let globals = CookedGlobalsData {
        rarity_colors: vec![
            CookedRarityColorEntry {
                min_level: 1,
                max_level: 1,
                linear_rgb: [0.80, 0.80, 0.80],
                srgb_rgba: [231, 231, 231, 255],
            },
            CookedRarityColorEntry {
                min_level: 2,
                max_level: 3,
                linear_rgb: [0.10, 0.70, 0.20],
                srgb_rgba: [89, 218, 123, 255],
            },
            // Overlapping range after [2, 3]: first-match ordering must pick [2, 3] for level 3.
            CookedRarityColorEntry {
                min_level: 3,
                max_level: 4,
                linear_rgb: [0.50, 0.15, 0.85],
                srgb_rgba: [187, 108, 238, 255],
            },
        ],
        player_damage_by_level_diff: Vec::new(),
        ai_damage_by_level_diff: Vec::new(),
    };

    assert_eq!(globals.rarity_color_for_level(1), Some([0.80, 0.80, 0.80]));
    assert_eq!(globals.rarity_srgb_for_level(1), Some([231, 231, 231, 255]));
    assert_eq!(globals.rarity_color_for_level(2), Some([0.10, 0.70, 0.20]));
    assert_eq!(
        globals.rarity_color_for_level(3),
        Some([0.10, 0.70, 0.20]),
        "first matching RarityLevelColors range must win"
    );
    assert_eq!(globals.rarity_color_for_level(4), Some([0.50, 0.15, 0.85]));
    assert_eq!(globals.rarity_color_for_level(99), None);
    assert_eq!(globals.rarity_srgb_for_level(99), None);

    // Band lookup returns normalized sRGB [0..1] for UI/card callers and linear RGB via the linear accessor.
    let uncommon_srgb = rarity_color_for_band_with(Some(&globals), "RARITY_Uncommon");
    assert!((uncommon_srgb[0] - 89.0 / 255.0).abs() < 1e-6);
    assert!((uncommon_srgb[1] - 218.0 / 255.0).abs() < 1e-6);
    assert!((uncommon_srgb[2] - 123.0 / 255.0).abs() < 1e-6);
    let epic_srgb = rarity_color_for_band_with(Some(&globals), "Epic");
    assert!((epic_srgb[0] - 187.0 / 255.0).abs() < 1e-6);
    assert!((epic_srgb[1] - 108.0 / 255.0).abs() < 1e-6);
    assert!((epic_srgb[2] - 238.0 / 255.0).abs() < 1e-6);
    assert_eq!(
        rarity_linear_color_for_band_with(Some(&globals), "RARITY_Uncommon"),
        [0.10, 0.70, 0.20]
    );
    assert_eq!(
        rarity_linear_color_for_band_with(Some(&globals), "Epic"),
        [0.50, 0.15, 0.85]
    );
    assert_eq!(
        rarity_color_for_band_with(Some(&globals), "Legendary"),
        rarity_color_for_band_with(None, "Legendary"),
        "missing tier in cooked table must fall back to stand-in palette"
    );
}

#[test]
fn cooked_globals_damage_scale_lookup_interpolation_and_clamping() {
    // Deliberately unsorted entries to verify order-independent evaluation.
    let globals = CookedGlobalsData {
        rarity_colors: Vec::new(),
        player_damage_by_level_diff: vec![
            CookedLevelDamageEntry {
                level_diff: 6,
                higher_level_attacker_scale: 2.2,
                lower_level_attacker_scale: 0.2,
            },
            CookedLevelDamageEntry {
                level_diff: 2,
                higher_level_attacker_scale: 1.4,
                lower_level_attacker_scale: 0.6,
            },
        ],
        ai_damage_by_level_diff: vec![
            CookedLevelDamageEntry {
                level_diff: 1,
                higher_level_attacker_scale: 1.2,
                lower_level_attacker_scale: 0.9,
            },
            CookedLevelDamageEntry {
                level_diff: 5,
                higher_level_attacker_scale: 3.0,
                lower_level_attacker_scale: 0.4,
            },
        ],
    };

    // Equal levels always return 1.0.
    assert_eq!(globals.player_damage_scale(10, 10), Some(1.0));
    assert_eq!(globals.ai_damage_scale(10, 10), Some(1.0));

    // Exact matches.
    assert!((globals.player_damage_scale(12, 10).unwrap() - 1.4).abs() < 1e-6);
    assert!((globals.player_damage_scale(10, 12).unwrap() - 0.6).abs() < 1e-6);

    // Below-first entry interpolates linearly from (0, 1.0) to (2, 1.4 / 0.6).
    assert!((globals.player_damage_scale(11, 10).unwrap() - 1.2).abs() < 1e-6);
    assert!((globals.player_damage_scale(10, 11).unwrap() - 0.8).abs() < 1e-6);

    // Midpoint between 2 and 6 (diff = 4).
    assert!((globals.player_damage_scale(14, 10).unwrap() - 1.8).abs() < 1e-6);
    assert!((globals.player_damage_scale(10, 14).unwrap() - 0.4).abs() < 1e-6);

    // Above max entry clamps to max entry.
    assert!((globals.player_damage_scale(30, 10).unwrap() - 2.2).abs() < 1e-6);
    assert!((globals.player_damage_scale(10, 30).unwrap() - 0.2).abs() < 1e-6);

    // AI table checks.
    assert!((globals.ai_damage_scale(11, 10).unwrap() - 1.2).abs() < 1e-6);
    assert!((globals.ai_damage_scale(10, 11).unwrap() - 0.9).abs() < 1e-6);
    assert!((globals.ai_damage_scale(13, 10).unwrap() - 2.1).abs() < 1e-5);
    assert!((globals.ai_damage_scale(20, 10).unwrap() - 3.0).abs() < 1e-6);

    // Clamping bounds in `level_difference_damage_multiplier_with`.
    let extreme = CookedGlobalsData {
        rarity_colors: Vec::new(),
        player_damage_by_level_diff: vec![CookedLevelDamageEntry {
            level_diff: 1,
            higher_level_attacker_scale: 99.0,
            lower_level_attacker_scale: 0.0005,
        }],
        ai_damage_by_level_diff: Vec::new(),
    };
    assert_eq!(
        level_difference_damage_multiplier_with(&extreme, 5, 4, true),
        LEVEL_DIFF_DAMAGE_MAX_MULT
    );
    assert_eq!(
        level_difference_damage_multiplier_with(&extreme, 4, 5, true),
        LEVEL_DIFF_DAMAGE_MIN_MULT
    );
    assert_eq!(level_difference_damage_multiplier_with(&extreme, 5, 4, false), 1.0);
}

#[test]
fn load_cooked_globals_data_decodes_synthetic_startup_package() {
    let mut b = PackageBuilder::new_empty();
    let pkg_cls = b.add_import("Core", "Class", 0, "Package");
    let gd_cls = b.add_import("WillowGame", "Class", 0, "GlobalsDefinition");

    let outer_root = b.add_export(pkg_cls, "GD_Globals", Vec::new());
    let outer_general = b.add_export(pkg_cls, "General", Vec::new());
    b.set_outer(outer_general, outer_root);

    // Build 2 synthetic RarityLevelColors entries (UE3 Color byte layout is B, G, R, A).
    let mut rarity_body = Vec::new();
    for (min_lvl, max_lvl, bgra) in [
        (1i32, 1i32, [200u8, 210u8, 220u8, 255u8]),
        (3i32, 3i32, [240u8, 128u8, 32u8, 255u8]),
    ] {
        rarity_body.extend(b.int_tag("MinLevel", min_lvl));
        rarity_body.extend(b.int_tag("MaxLevel", max_lvl));
        rarity_body.extend(b.struct_tag("Color", "Color", &bgra));
        rarity_body.extend(b.none());
    }
    let rarity_arr = b.array_tag("RarityLevelColors", 2, &rarity_body);

    // Build 2 synthetic PlayerDamageScaleByLevelDifference entries (unsorted to verify sorting).
    let mut player_dmg_body = Vec::new();
    for (diff, hi, lo) in [(3i32, 1.75f32, 0.55f32), (1i32, 1.15f32, 0.90f32)] {
        player_dmg_body.extend(b.int_tag("LevelDifference", diff));
        player_dmg_body.extend(b.float_tag("HigherLevelAttackerDmgScale", hi));
        player_dmg_body.extend(b.float_tag("LowerLevelAttackerDmgScale", lo));
        player_dmg_body.extend(b.none());
    }
    let player_dmg_arr = b.array_tag("PlayerDamageScaleByLevelDifference", 2, &player_dmg_body);

    // Build 1 synthetic AIDamageScaleByLevelDifference entry.
    let mut ai_dmg_body = Vec::new();
    ai_dmg_body.extend(b.int_tag("LevelDifference", 2));
    ai_dmg_body.extend(b.float_tag("HigherLevelAttackerDmgScale", 1.35));
    ai_dmg_body.extend(b.float_tag("LowerLevelAttackerDmgScale", 0.80));
    ai_dmg_body.extend(b.none());
    let ai_dmg_arr = b.array_tag("AIDamageScaleByLevelDifference", 1, &ai_dmg_body);

    let payload = tagged_payload(&mut b, &[rarity_arr, player_dmg_arr, ai_dmg_arr]);
    let globals_exp = b.add_export(gd_cls, "Globals", payload);
    b.set_outer(globals_exp, outer_general);

    let tmp = TempDir::new("perf2_synthetic_globals");
    tmp.write("Startup.upk", &b.build());

    let decoded = load_cooked_globals_data(&tmp.0)
        .expect("load_cooked_globals_data must decode synthetic Startup.upk");
    assert_eq!(decoded.rarity_colors.len(), 2);
    assert_eq!(decoded.rarity_srgb_for_level(1), Some([220, 210, 200, 255]));
    assert_eq!(decoded.rarity_srgb_for_level(3), Some([32, 128, 240, 255]));
    let rare_lin = decoded.rarity_color_for_level(3).unwrap();
    assert!(rare_lin[2] > rare_lin[1] && rare_lin[1] > rare_lin[0]);

    // Player damage entries must be deterministically sorted by level_diff ascending.
    assert_eq!(decoded.player_damage_by_level_diff.len(), 2);
    assert_eq!(decoded.player_damage_by_level_diff[0].level_diff, 1);
    assert_eq!(decoded.player_damage_by_level_diff[1].level_diff, 3);
    assert!((decoded.player_damage_scale(6, 5).unwrap() - 1.15).abs() < 1e-6);
    assert!((decoded.player_damage_scale(5, 8).unwrap() - 0.55).abs() < 1e-6);

    assert_eq!(decoded.ai_damage_by_level_diff.len(), 1);
    assert!((decoded.ai_damage_scale(7, 5).unwrap() - 1.35).abs() < 1e-6);
    assert!((decoded.ai_damage_scale(5, 7).unwrap() - 0.80).abs() < 1e-6);
}

#[test]
fn install_and_clear_cooked_globals_runtime_cache_roundtrip() {
    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            clear_cooked_globals();
        }
    }

    let _guard = ResetGuard;
    // Populate distinct valid colours for tiers 1..=5 plus a distinctive synthetic Seraph (501) tier so any
    // concurrent test querying primary tiers still sees valid distinct colours.
    let synthetic = CookedGlobalsData {
        rarity_colors: vec![
            CookedRarityColorEntry {
                min_level: 1,
                max_level: 1,
                linear_rgb: [0.85, 0.85, 0.85],
                srgb_rgba: [238, 238, 238, 255],
            },
            CookedRarityColorEntry {
                min_level: 2,
                max_level: 2,
                linear_rgb: [0.15, 0.78, 0.22],
                srgb_rgba: [108, 229, 129, 255],
            },
            CookedRarityColorEntry {
                min_level: 3,
                max_level: 3,
                linear_rgb: [0.14, 0.48, 0.92],
                srgb_rgba: [104, 183, 246, 255],
            },
            CookedRarityColorEntry {
                min_level: 4,
                max_level: 4,
                linear_rgb: [0.60, 0.24, 0.90],
                srgb_rgba: [203, 134, 244, 255],
            },
            CookedRarityColorEntry {
                min_level: 5,
                max_level: 5,
                linear_rgb: [0.94, 0.56, 0.08],
                srgb_rgba: [248, 197, 81, 255],
            },
            CookedRarityColorEntry {
                min_level: 501,
                max_level: 501,
                linear_rgb: [0.88, 0.12, 0.44],
                srgb_rgba: [241, 97, 176, 255],
            },
        ],
        player_damage_by_level_diff: vec![CookedLevelDamageEntry {
            level_diff: 2,
            higher_level_attacker_scale: 1.5,
            lower_level_attacker_scale: 0.65,
        }],
        ai_damage_by_level_diff: Vec::new(),
    };

    let installed = install_cooked_globals(synthetic.clone());
    assert_eq!(*installed, synthetic);
    assert!(installed_cooked_globals().is_some());
    // `rarity_color_for_band` preserves the normalized sRGB [0..1] UI contract (no double-gamma darkening),
    // while `rarity_linear_color_for_band_with` provides HDR linear RGB for 3D VFX beams.
    let seraph_srgb = rarity_color_for_band("Seraph");
    assert!((seraph_srgb[0] - 241.0 / 255.0).abs() < 1e-6);
    assert!((seraph_srgb[1] - 97.0 / 255.0).abs() < 1e-6);
    assert!((seraph_srgb[2] - 176.0 / 255.0).abs() < 1e-6);
    assert_eq!(
        rarity_linear_color_for_band_with(Some(&synthetic), "Seraph"),
        [0.88, 0.12, 0.44]
    );
    assert!((level_difference_damage_multiplier(10, 8, true) - 1.5).abs() < 1e-6);

    clear_cooked_globals();
    assert!(installed_cooked_globals().is_none());
    assert!((level_difference_damage_multiplier(10, 8, true) - 1.0).abs() < 1e-6);
}

#[test]
#[ignore = "reads the installed Borderlands 2 Startup.upk"]
fn installed_bl2_cooked_globals_extracts_rarity_and_level_damage_tables() {
    let root = find_installed_bl2_root()
        .expect("installed Borderlands 2 folder not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");
    let (cooked_dir, _) = resolve_cooked_and_content_root(&root);

    let via_package = load_cooked_globals_data(&root)
        .expect("load_cooked_globals_data must decode installed Startup.upk");
    assert!(
        !via_package.rarity_colors.is_empty(),
        "RarityLevelColors must be non-empty"
    );
    assert!(
        !via_package.player_damage_by_level_diff.is_empty(),
        "PlayerDamageScaleByLevelDifference must be non-empty"
    );
    assert!(
        !via_package.ai_damage_by_level_diff.is_empty(),
        "AIDamageScaleByLevelDifference must be non-empty"
    );

    // Cross-check against full DefStore + ObjectSpace extraction.
    let mut defs = DefStore::open(cooked_dir, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("open DefStore on installed CookedPCConsole");
    let mut space = ObjectSpace::new();
    let via_store = load_cooked_globals_from_store(&mut defs, &mut space)
        .expect("load_cooked_globals_from_store must decode GD_Globals.General.Globals");
    assert_eq!(
        via_package, via_store,
        "SchemaTyper fast path and DefStore reflection path must match identically"
    );

    // Structural sanity checks without hardcoding any game payload values.
    let tiers = ["Common", "Uncommon", "Rare", "Epic", "Legendary"];
    let tier_colors: Vec<[f32; 3]> = tiers
        .iter()
        .map(|t| via_package.rarity_color_for_band(t).expect("tier must resolve"))
        .collect();
    for pair in tier_colors.windows(2) {
        assert_ne!(pair[0], pair[1], "adjacent rarity tiers must have distinct cooked colours");
    }
    assert!(via_package.player_damage_by_level_diff.windows(2).all(|w| w[0].level_diff < w[1].level_diff));
    assert!(via_package.ai_damage_by_level_diff.windows(2).all(|w| w[0].level_diff < w[1].level_diff));
    assert_eq!(via_package.player_damage_scale(10, 10), Some(1.0));
    assert_eq!(via_package.ai_damage_scale(10, 10), Some(1.0));
    let player_up = via_package.player_damage_scale(15, 10).unwrap();
    let player_down = via_package.player_damage_scale(10, 15).unwrap();
    assert!(player_up.is_finite() && player_up > 0.0);
    assert!(player_down.is_finite() && player_down > 0.0 && player_down < player_up);

    println!(
        "[PERF-2 Startup.upk] rarity_colors={} player_damage_entries={} ai_damage_entries={} (DefStore parity exact)",
        via_package.rarity_colors.len(),
        via_package.player_damage_by_level_diff.len(),
        via_package.ai_damage_by_level_diff.len(),
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Wave B Lane WB-5 (Flaw #15): Loadout manufacturer wiring, WeaponFeel Hyperion/ADS sway, & Per-Pellet Amp Split
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn wb5_loadout_slot_wires_hyperion_tediore_vladof_and_preserves_custom_profile() {
    let hyp = LoadoutSlot::new(
        "SynStabilizer",
        "Hyperion",
        WeaponFamily::Smg,
        "Rare",
        10,
        toy_stats(24.0, 0.10, 32, 2.0),
        GestaltParts::default(),
    );
    assert!(hyp.gun.is_hyperion_reverse_recoil());
    assert!(!hyp.gun.is_tediore_reload_throw_enabled());
    assert!(!hyp.gun.is_vladof_spin_up());
    assert_eq!(hyp.gun.weapon_family(), WeaponFamily::Smg);

    let mut ted = LoadoutSlot::new(
        "SynDisposer",
        "Tediore",
        WeaponFamily::Pistol,
        "Uncommon",
        10,
        toy_stats(45.0, 0.18, 8, 1.4),
        GestaltParts::default(),
    );
    assert!(ted.gun.is_tediore_reload_throw_enabled());
    assert!(!ted.gun.is_hyperion_reverse_recoil());
    assert!(!ted.gun.is_vladof_spin_up());
    // Empty-mag reload on a Tediore LoadoutSlot emits a base-damage throw request.
    ted.gun.sync_ammo(0, Some(24));
    let (started, req) = ted.gun.begin_reload_with_throw();
    assert!(started);
    let throw_req = req.expect("empty-mag reload on Tediore LoadoutSlot must emit throw");
    assert!(throw_req.empty_mag);
    assert_eq!(throw_req.rounds_left, 0);
    assert!((throw_req.total_throw_damage - 45.0).abs() < 1e-6);

    // Vladof automatic AR/Pistol/Shotgun enable spin-up; Vladof Sniper/Launcher & Dahl do not.
    for (maker, family, expect_spin) in [
        ("Vladof", WeaponFamily::AssaultRifle, true),
        ("Vladof", WeaponFamily::Pistol, true),
        ("Vladof", WeaponFamily::Shotgun, true),
        ("Vladof", WeaponFamily::SniperRifle, false),
        ("Vladof", WeaponFamily::Launcher, false),
        ("Dahl", WeaponFamily::AssaultRifle, false),
    ] {
        let slot = LoadoutSlot::new(
            "SynRifle",
            maker,
            family,
            "Rare",
            10,
            toy_stats(30.0, 0.14, 30, 2.2),
            GestaltParts::default(),
        );
        assert_eq!(slot.gun.is_vladof_spin_up(), expect_spin, "{maker} {family:?} spin-up mismatch");
        assert_eq!(slot.gun.weapon_family(), family);
    }

    // Generic manufacturer ("Acme") preserves explicitly configured firing_profile quirks without clobbering.
    let mut custom_stats = toy_stats(50.0, 0.12, 16, 1.8);
    custom_stats.firing_profile.quirks.hyperion_reverse_recoil = true;
    let custom_slot = LoadoutSlot::new(
        "SynCustom",
        "Acme",
        WeaponFamily::Smg,
        "Epic",
        10,
        custom_stats,
        GestaltParts::default(),
    );
    assert!(custom_slot.gun.is_hyperion_reverse_recoil());
}

#[test]
fn wb5_weapon_feel_hyperion_reverse_bloom_stabilizing_kick_and_ads_sway() {
    let deg_to_rad = std::f64::consts::PI / 180.0;

    // 1. Hyperion WeaponFeel starts wide, narrows bloom monotonically, dampens kick, and recovers on pause.
    let mut hyp = WeaponFeel::new();
    hyp.set_manufacturer(Some("Hyperion"));
    assert!(hyp.is_hyperion_reverse_recoil());
    let init_bloom = hyp.bloom_degrees();
    assert!(init_bloom > 9.0, "Hyperion WeaponFeel must start with wide bloom, got {init_bloom:?}");

    hyp.kick_fire(WeaponFamily::Smg);
    let shot1_bloom = hyp.bloom_degrees();
    let shot1_kick_pitch = hyp.view_kick().target_pitch.abs();
    assert!(shot1_bloom < init_bloom, "Hyperion shot 1 must narrow bloom: {init_bloom:?} -> {shot1_bloom:?}");

    // Repeated same-manufacturer sync (like per-tick play.rs sync) must be idempotent and not reset stabilization.
    hyp.set_manufacturer(Some("Hyperion"));
    assert!((hyp.bloom_degrees() - shot1_bloom).abs() < 1e-6);
    assert!(hyp.hyperion_stabilization() > 0.0);

    let mut prev_bloom = shot1_bloom;
    for _ in 0..7 {
        hyp.kick_fire(WeaponFamily::Smg);
        let cur = hyp.bloom_degrees();
        assert!(cur <= prev_bloom, "sustained Hyperion shots must never widen bloom: {prev_bloom:?} -> {cur:?}");
        prev_bloom = cur;
    }
    assert!(prev_bloom < shot1_bloom, "8 Hyperion shots must strictly tighten bloom");
    assert!((hyp.hyperion_stabilization() - 1.0).abs() < 1e-6);

    // Measure kick delta of a single fresh shot at full stabilization vs shot 1: stabilized kick is strictly smaller.
    let mut hyp_stabilized_probe = hyp.clone();
    // Let kick settle briefly while keeping sustained shots warm (< 0.2 s hold window).
    for _ in 0..5 {
        hyp_stabilized_probe.step(0.02, 0.0, true, false);
    }
    let pitch_before = hyp_stabilized_probe.view_kick().target_pitch.abs();
    hyp_stabilized_probe.kick_fire(WeaponFamily::Smg);
    let stabilized_kick_delta = (hyp_stabilized_probe.view_kick().target_pitch.abs() - pitch_before).abs();
    assert!(
        stabilized_kick_delta < shot1_kick_pitch,
        "stabilized Hyperion kick must be gentler than initial kick: init={shot1_kick_pitch:?} stab={stabilized_kick_delta:?}"
    );

    // Pausing 2.5 s recovers Hyperion bloom and stabilization back to idle defaults.
    for _ in 0..150 {
        hyp.step(1.0 / 60.0, 0.0, true, false);
    }
    assert!((hyp.bloom_degrees() - init_bloom).abs() < 1e-4);
    assert!(hyp.hyperion_stabilization() < 1e-6);

    // 2. Non-Hyperion (Jakobs) still starts at 0 bloom and widens outward on shots.
    let mut jakobs = WeaponFeel::new();
    jakobs.set_manufacturer(Some("Jakobs"));
    assert!(!jakobs.is_hyperion_reverse_recoil());
    assert!(jakobs.bloom_degrees() < 1e-6);
    jakobs.kick_fire(WeaponFamily::Pistol);
    assert!(jakobs.bloom_degrees() > 0.0);

    // 3. WeaponFeel ADS sniper breathing sway: 0 at hipfire, bounded smooth sway when ADS, damped when crouched,
    //    and leaves `local_offset` / `is_at_rest` untouched.
    let mut sniper = WeaponFeel::new();
    sniper.set_weapon_family(WeaponFamily::SniperRifle);
    for _ in 0..60 {
        sniper.step(1.0 / 60.0, 0.0, true, false);
        assert_eq!(sniper.ads_sway_offsets_rad(), (0.0, 0.0));
    }
    for _ in 0..20 {
        sniper.step(1.0 / 60.0, 0.0, true, true);
    }
    assert!((sniper.zoom_effect() - 1.0).abs() < 1e-6);
    assert!(sniper.is_at_rest(), "ADS breathing sway must not break WeaponFeel::is_at_rest()");

    let mut peak_yaw_deg = 0.0f64;
    let mut peak_pitch_deg = 0.0f64;
    for _ in 0..300 {
        sniper.step(1.0 / 60.0, 0.0, true, true);
        let (yaw, pitch) = sniper.ads_sway_offsets_rad();
        let (cy, cp) = sniper.ads_sway_offsets_rad_with_crouch(1.0);
        assert!(yaw.is_finite() && pitch.is_finite() && cy.is_finite() && cp.is_finite());
        assert!(cy.abs() <= yaw.abs() + 1e-6 && cp.abs() <= pitch.abs() + 1e-6);
        peak_yaw_deg = peak_yaw_deg.max(f64::from(yaw).abs() / deg_to_rad);
        peak_pitch_deg = peak_pitch_deg.max(f64::from(pitch).abs() / deg_to_rad);
    }
    assert!(
        (0.35..=0.55).contains(&peak_yaw_deg) && (0.35..=0.55).contains(&peak_pitch_deg),
        "WeaponFeel sniper ADS sway must stay in 0.35..=0.55 deg, got yaw={peak_yaw_deg:?}, pitch={peak_pitch_deg:?}"
    );
}

#[test]
fn wb5_amp_shield_splits_bonus_evenly_across_shotgun_pellets_and_drains_cleanly() {
    let amp_shield = EquippedShieldStats {
        capacity: 500.0,
        recharge_rate: 80.0,
        recharge_delay_s: 3.5,
        special: ShieldSpecialKind::Amp { amp_damage: 400.0, amp_drain: 60.0 },
        ..EquippedShieldStats::default()
    };

    // 1. 8-pellet shotgun: each pellet receives 400 / 8 = 50, sum across all 8 pellets == 1x Amp (400),
    //    shield drain is 60 once for the shot.
    let (per_pellet_8, drain_8) = eval_amp_shot_for_pellets(500.0, 500.0, &amp_shield, 8);
    assert!((per_pellet_8 - 50.0).abs() < 1e-5);
    assert!((per_pellet_8 * 8.0 - 400.0).abs() < 1e-4, "sum across 8 pellets must equal 1x Amp bonus");
    assert!((drain_8 - 60.0).abs() < 1e-5);

    // Applying shield drain once brings shield to 440, so the immediate next shot does not trigger Amp.
    let after_drain = apply_amp_shield_drain(500.0, drain_8);
    assert!((after_drain - 440.0).abs() < 1e-5);
    assert_eq!(eval_amp_shot_for_pellets(after_drain, 500.0, &amp_shield, 8), (0.0, 0.0));

    // 2. Double-accessory pistol (x2 pellets): each pellet gets 200, sum == 400.
    let (per_pellet_2, drain_2) = eval_amp_shot_for_pellets(500.0, 500.0, &amp_shield, 2);
    assert!((per_pellet_2 - 200.0).abs() < 1e-5);
    assert!((per_pellet_2 * 2.0 - 400.0).abs() < 1e-4);
    assert!((drain_2 - 60.0).abs() < 1e-5);

    // 3. Single-pellet weapon (x1): receives full 100% Amp bonus (400).
    let (per_pellet_1, drain_1) = eval_amp_shot_for_pellets(500.0, 500.0, &amp_shield, 1);
    assert!((per_pellet_1 - 400.0).abs() < 1e-5);
    assert!((drain_1 - 60.0).abs() < 1e-5);

    // 4. `eval_amp_shot_for_weapon` reads `WeaponStats::listed_pellet_count()` automatically.
    let sg_stats = WeaponStats::new(25.0, 0.5, Some(8.0), Some(2000.0));
    let rifle_stats = WeaponStats::new(100.0, 0.2, Some(1.0), Some(4000.0));
    assert_eq!(eval_amp_shot_for_weapon(500.0, 500.0, &amp_shield, &sg_stats), (50.0, 60.0));
    assert_eq!(eval_amp_shot_for_weapon(500.0, 500.0, &amp_shield, &rifle_stats), (400.0, 60.0));

    // 5. Zero-drain Amp shield (Bee-style): still splits across 8 pellets, shield stays full with 0 drain.
    let zero_drain_amp = EquippedShieldStats {
        capacity: 500.0,
        recharge_rate: 120.0,
        recharge_delay_s: 5.0,
        special: ShieldSpecialKind::Amp { amp_damage: 800.0, amp_drain: 0.0 },
        ..EquippedShieldStats::default()
    };
    let (bee_pellet, bee_drain) = eval_amp_shot_for_pellets(500.0, 500.0, &zero_drain_amp, 8);
    assert!((bee_pellet - 100.0).abs() < 1e-5);
    assert!((bee_pellet * 8.0 - 800.0).abs() < 1e-4);
    assert_eq!(bee_drain, 0.0);
    assert_eq!(apply_amp_shield_drain(500.0, bee_drain), 500.0);

    // 6. Edge-case sanitization: 0 pellets clamps to 1, excessive drain clamps to 0, NaN/Inf safe.
    assert!((split_amp_bonus_per_pellet(400.0, 0) - 400.0).abs() < 1e-5);
    assert_eq!(split_amp_bonus_per_pellet(f32::NAN, 8), 0.0);
    assert_eq!(split_amp_bonus_per_pellet(-50.0, 8), 0.0);
    assert_eq!(apply_amp_shield_drain(50.0, 200.0), 0.0);
    assert_eq!(apply_amp_shield_drain(f32::NAN, 60.0), 0.0);
    assert_eq!(apply_amp_shield_drain(100.0, f32::INFINITY), 100.0);
}
