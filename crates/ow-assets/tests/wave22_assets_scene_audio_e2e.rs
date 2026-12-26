//! Wave 22B #4: zero-panic defensive hardening & fuzz tests for
//! `ow_assets::{wwise, sound_volumes, terrain, scene}` plus a 5-map real-install
//! audit (`Menumap`, `Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::path::{Path, PathBuf};

use ow_assets::movement::collide::{Brush, Plane};
use ow_assets::scene::{Pose, Scene, SceneAssets, cooked_texture_references};
use ow_assets::sound_volumes::{
    MAX_HULL_PLANES, SoundVolumeOcclusion, WwiseSoundVolumeZone, compute_sound_volume_occlusion,
    extract_soundscape_from_package, extract_soundscape_from_scene,
};
use ow_assets::terrain::{
    DecodedAlphaMaps, TerrainActorTransform, TerrainError, WeightedMaterialEntry,
    build_terrain_mesh, decode_terrain, decode_terrain_component, validate_component_bounds,
    verify_weightmap_bytes,
};
use ow_assets::wwise::{
    PckArchive, WwiseAudioStore, WwiseBank, WwiseVoCatalog, parse_music_ran_seq_container_v62,
    parse_music_segment_v62, parse_music_switch_container_v62, parse_music_track_v62,
    parse_ran_seq_container_v62, parse_switch_container_v62, parse_wem_header,
};
use ow_core::{PackageName, ParityMode, install};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;
use ow_package::testkit::{Export, PackageBuilder, words};

const AUDIT_MAPS: [&str; 5] = [
    "Menumap",
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
];

fn resolve_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["OPENWILLOW_BL2", "OW_BL2_ROOT"] {
        if let Some(val) = std::env::var_os(var) {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(home.join(".steam/steam/steamapps/common/Borderlands 2"));
    }

    for root in candidates {
        if let Ok(Some(cooked)) = install::cooked_folder(&root)
            && cooked.is_dir()
        {
            return Some(cooked);
        }
        if let Ok(Some(wg)) = install::resolve_child(&root, "WillowGame")
            && let Ok(Some(cooked)) = install::resolve_child(&wg, "CookedPCConsole")
            && cooked.is_dir()
        {
            return Some(cooked);
        }
        for rel in [
            "WillowGame/CookedPCConsole",
            "steamassets/willowgame/cookedpcconsole",
        ] {
            let p = root.join(rel);
            if p.is_dir() {
                return Some(p);
            }
        }
        if root.is_dir()
            && root
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            return Some(root);
        }
    }
    None
}

fn find_map_file(cooked: &Path, map_name: &str) -> Option<PathBuf> {
    let filename = format!("{map_name}.upk");
    if let Ok(Some(path)) = install::resolve_child(cooked, &filename)
        && path.is_file()
    {
        return Some(path);
    }
    None
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("ow_w22_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn build_akpk_header(
    header_size: u32,
    version: u32,
    lang_size: u32,
    bank_size: u32,
    sound_size: u32,
    ext_size: u32,
    extra: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(28 + extra.len());
    out.extend_from_slice(b"AKPK");
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&lang_size.to_le_bytes());
    out.extend_from_slice(&bank_size.to_le_bytes());
    out.extend_from_slice(&sound_size.to_le_bytes());
    out.extend_from_slice(&ext_size.to_le_bytes());
    out.extend_from_slice(extra);
    out
}

fn bnk_chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn valid_bkhd() -> Vec<u8> {
    let mut payload = Vec::with_capacity(8);
    payload.extend_from_slice(&62u32.to_le_bytes());
    payload.extend_from_slice(&0x1234_5678u32.to_le_bytes());
    bnk_chunk(b"BKHD", &payload)
}

#[test]
fn wwise_rejects_truncated_and_crafted_akpk_bnk_and_hirc() {
    let dir = unique_temp_dir("wwise_fuzz");
    let pck_path = dir.join("bad.pck");

    // 1. Truncated AKPK headers (0..28) and bad magic.
    for len in 0..28 {
        let mut bytes = vec![b'A'; len];
        if len >= 4 {
            bytes[..4].copy_from_slice(b"AKPK");
        }
        std::fs::write(&pck_path, &bytes).expect("write truncated pck");
        assert!(PckArchive::open(&pck_path).is_err());
    }
    let bad_magic = build_akpk_header(20, 1, 0, 0, 0, 0, &[]);
    let mut bad_magic = bad_magic;
    bad_magic[..4].copy_from_slice(b"NOPE");
    std::fs::write(&pck_path, &bad_magic).expect("write bad magic pck");
    assert!(PckArchive::open(&pck_path).is_err());

    // 2. Overflowing header_size / huge table size claims.
    for crafted in [
        build_akpk_header(u32::MAX, 1, 0, 0, 0, 0, &[]),
        build_akpk_header(20, 1, u32::MAX, u32::MAX, u32::MAX, u32::MAX, &[]),
        build_akpk_header(u32::MAX, 1, u32::MAX, 0, 0, 0, &[]),
        // Valid header claiming 1 bank entry with block_size = 0.
        {
            let mut tbl = Vec::new();
            tbl.extend_from_slice(&1u32.to_le_bytes());
            tbl.extend_from_slice(&0x11u32.to_le_bytes()); // id
            tbl.extend_from_slice(&0u32.to_le_bytes()); // block_size = 0
            tbl.extend_from_slice(&8u32.to_le_bytes()); // size
            tbl.extend_from_slice(&1u32.to_le_bytes()); // start_block
            tbl.extend_from_slice(&0u32.to_le_bytes()); // lang_id
            build_akpk_header(20 + tbl.len() as u32, 1, 0, tbl.len() as u32, 0, 0, &tbl)
        },
        // Language entry with unterminated UTF-16LE string.
        {
            let mut tbl = Vec::new();
            tbl.extend_from_slice(&1u32.to_le_bytes()); // count = 1
            tbl.extend_from_slice(&12u32.to_le_bytes()); // off = 12
            tbl.extend_from_slice(&0u32.to_le_bytes()); // lang_id
            tbl.extend_from_slice(&b"E\0N\0".to_vec()); // no null terminator
            build_akpk_header(20 + tbl.len() as u32, 1, tbl.len() as u32, 0, 0, 0, &tbl)
        },
        // Bank entry spanning past EOF.
        {
            let mut tbl = Vec::new();
            tbl.extend_from_slice(&1u32.to_le_bytes());
            tbl.extend_from_slice(&0x22u32.to_le_bytes());
            tbl.extend_from_slice(&16u32.to_le_bytes());
            tbl.extend_from_slice(&u32::MAX.to_le_bytes());
            tbl.extend_from_slice(&4u32.to_le_bytes());
            tbl.extend_from_slice(&0u32.to_le_bytes());
            build_akpk_header(20 + tbl.len() as u32, 1, 0, tbl.len() as u32, 0, 0, &tbl)
        },
    ] {
        std::fs::write(&pck_path, &crafted).expect("write crafted pck");
        assert!(PckArchive::open(&pck_path).is_err());
    }

    // 3. Truncated / corrupted BNK payloads.
    assert!(WwiseBank::parse(&[]).is_err());
    assert!(WwiseBank::parse(b"BKHD\x04\0\0\0\x01\0\0\0").is_err()); // short BKHD
    assert!(WwiseBank::parse(b"BKHD\xff\xff\xff\xff").is_err()); // huge chunk_len
    assert!(WwiseBank::parse(&bnk_chunk(b"DATA", &[1, 2, 3, 4])).is_err()); // missing BKHD

    // Misaligned DIDX
    let mut misaligned_didx = valid_bkhd();
    misaligned_didx.extend(bnk_chunk(b"DIDX", &[0u8; 5]));
    assert!(WwiseBank::parse(&misaligned_didx).is_err());

    // DIDX without DATA
    let mut didx_no_data = valid_bkhd();
    didx_no_data.extend(bnk_chunk(b"DIDX", &[0u8; 12]));
    assert!(WwiseBank::parse(&didx_no_data).is_err());

    // DIDX overflowing DATA
    let mut didx_overflow = valid_bkhd();
    let mut d = Vec::new();
    d.extend_from_slice(&1u32.to_le_bytes());
    d.extend_from_slice(&u32::MAX.to_le_bytes());
    d.extend_from_slice(&16u32.to_le_bytes());
    didx_overflow.extend(bnk_chunk(b"DIDX", &d));
    didx_overflow.extend(bnk_chunk(b"DATA", &[0u8; 8]));
    assert!(WwiseBank::parse(&didx_overflow).is_err());

    // STID huge count / name_len past EOF
    let mut bad_stid = valid_bkhd();
    bad_stid.extend(bnk_chunk(b"STID", &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]));
    assert!(WwiseBank::parse(&bad_stid).is_err());

    let mut bad_stid_str = valid_bkhd();
    let mut s = Vec::new();
    s.extend_from_slice(&0u32.to_le_bytes());
    s.extend_from_slice(&1u32.to_le_bytes());
    s.extend_from_slice(&7u32.to_le_bytes());
    s.push(250); // name_len far past end
    bad_stid_str.extend(bnk_chunk(b"STID", &s));
    assert!(WwiseBank::parse(&bad_stid_str).is_err());

    // HIRC length < 4, huge length, huge event action_count
    let mut hirc_short = valid_bkhd();
    hirc_short.extend(bnk_chunk(
        b"HIRC",
        &[1, 0, 0, 0, 0x04, 2, 0, 0, 0, 1, 2],
    ));
    assert!(WwiseBank::parse(&hirc_short).is_err());

    let mut hirc_huge = valid_bkhd();
    hirc_huge.extend(bnk_chunk(
        b"HIRC",
        &[1, 0, 0, 0, 0x04, 0xff, 0xff, 0xff, 0xff],
    ));
    assert!(WwiseBank::parse(&hirc_huge).is_err());

    let mut hirc_huge_evt = valid_bkhd();
    let mut h = Vec::new();
    h.extend_from_slice(&1u32.to_le_bytes()); // count = 1
    h.push(0x04); // HIRC_EVENT
    h.extend_from_slice(&8u32.to_le_bytes()); // length = 8
    h.extend_from_slice(&0x99u32.to_le_bytes()); // event id
    h.extend_from_slice(&u32::MAX.to_le_bytes()); // action_count = u32::MAX
    hirc_huge_evt.extend(bnk_chunk(b"HIRC", &h));
    let parsed_evt = WwiseBank::parse(&hirc_huge_evt).expect("bogus event count safely skipped");
    assert!(parsed_evt.events.is_empty());

    // 4. Deterministic pseudo-random fuzz across all v62 HIRC body parsers (0 panics).
    let mut state = 0xDEAD_BEEF_CAFE_BABEu64;
    let mut next_byte = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state & 0xFF) as u8
    };
    for len in 0..=64 {
        let mut buf = Vec::with_capacity(len);
        for _ in 0..len {
            buf.push(next_byte());
        }
        let _ = parse_switch_container_v62(&buf);
        let _ = parse_music_segment_v62(&buf);
        let _ = parse_music_track_v62(&buf);
        let _ = parse_music_switch_container_v62(&buf);
        let _ = parse_music_ran_seq_container_v62(&buf);
        let _ = parse_ran_seq_container_v62(&buf);
        let _ = parse_wem_header(&buf);
        let mut bnk = valid_bkhd();
        bnk.extend(bnk_chunk(b"HIRC", &buf));
        let _ = WwiseBank::parse(&bnk);
    }

    // Crafted RIFF/WAVE with overflowing chunk length.
    let mut bad_wem = Vec::new();
    bad_wem.extend_from_slice(b"RIFF\x10\0\0\0WAVEfmt \xff\xff\xff\xff");
    assert!(parse_wem_header(&bad_wem).is_err());

    // Discover on corrupted dir and nonexistent dir never panics.
    let cat = WwiseVoCatalog::discover(&dir, Some("English(US)"));
    assert!(cat.is_empty());
    let missing = dir.join("does_not_exist");
    assert!(WwiseVoCatalog::discover(&missing, None).is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sound_volumes_reject_non_finite_bounds_and_crafted_exports() {
    // Non-finite AABB with empty convex_hulls MUST return false (previously NaN comparisons bypassed rejection).
    let nan_bounds_zone = WwiseSoundVolumeZone {
        level: "Test_Audio".into(),
        actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_NaN".into(),
        name: "WwiseSoundVolume_NaN".into(),
        location: [0.0; 3],
        midpoint_uu: [0.0; 3],
        radius_uu: 100.0,
        bounds_min: Some([f64::NAN, -10.0, -10.0]),
        bounds_max: Some([10.0, 10.0, 10.0]),
        convex_hulls: Vec::new(),
        ambient_sound_event: Some("Ak_Play_Interior_Room".into()),
        ambient_sound_event_path: None,
        reverb_effect: None,
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: vec![SoundVolumeOcclusion {
            sound_volume_path: Some("TheWorld.PersistentLevel.WwiseSoundVolume_Other".into()),
            max_occlusion: f32::INFINITY,
            fade_distance: f32::NAN,
            fade_in: false,
            external_fade: false,
        }],
        suppressed_environments: Vec::new(),
    };
    assert!(!nan_bounds_zone.contains_point([0.0, 0.0, 0.0]));

    // Non-finite brush lo/hi or plane coefficients MUST return false.
    let nan_brush_zone = WwiseSoundVolumeZone {
        bounds_min: None,
        bounds_max: None,
        convex_hulls: vec![Brush {
            planes: vec![Plane {
                n: [f64::NAN, 0.0, 1.0],
                d: 10.0,
            }],
            lo: [f64::NAN, -10.0, -10.0],
            hi: [10.0, 10.0, 10.0],
            source: 1,
        }],
        ..nan_bounds_zone.clone()
    };
    assert!(!nan_brush_zone.contains_point([0.0, 0.0, 0.0]));

    // Oversized hull > MAX_HULL_PLANES rejected.
    let huge_brush = Brush {
        planes: (0..=MAX_HULL_PLANES)
            .map(|_| Plane {
                n: [1.0, 0.0, 0.0],
                d: 50.0,
            })
            .collect(),
        lo: [-50.0; 3],
        hi: [50.0; 3],
        source: 2,
    };
    let huge_hull_zone = WwiseSoundVolumeZone {
        convex_hulls: vec![huge_brush],
        ..nan_brush_zone.clone()
    };
    assert!(!huge_hull_zone.contains_point([0.0, 0.0, 0.0]));

    // Non-finite midpoint sphere fallback returns false.
    let nan_mid_zone = WwiseSoundVolumeZone {
        bounds_min: None,
        bounds_max: None,
        convex_hulls: Vec::new(),
        midpoint_uu: [f32::INFINITY, 0.0, 0.0],
        ..nan_bounds_zone.clone()
    };
    assert!(!nan_mid_zone.contains_point([0.0, 0.0, 0.0]));

    // Occlusion helper clamps non-finite coords/values cleanly.
    assert_eq!(compute_sound_volume_occlusion(&[], [0.0; 3], [0.0; 3]), 0.0);
    assert_eq!(
        compute_sound_volume_occlusion(&[nan_bounds_zone], [f64::NAN, 0.0, 0.0], [0.0; 3]),
        0.0
    );

    // Package with NaN location & huge DrawScale/FarthestVertexDistance skips cleanly.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let world_cls = b.add_import("Core", "Class", 0, "World");
    let level_cls = b.add_import("Core", "Class", 0, "Level");
    let vol_cls = b.add_import("AkAudio", "Class", 0, "WwiseSoundVolume");
    let amb_cls = b.add_import("WillowGame", "Class", 0, "WillowReplicatedAmbientSound");
    let w = b.add_export(world_cls, "TheWorld", vec![0; 4]);
    let mut level_exp = Export::new(level_cls, "PersistentLevel", vec![0; 4]);
    level_exp.outer = w;
    let l = b.add_export_with(level_exp);

    let mut bad_vol_payload = words(&[0]);
    bad_vol_payload.extend(b.float_tag("FarthestVertexDistance", f32::INFINITY));
    bad_vol_payload.extend(b.float_tag("DrawScale", f32::NAN));
    bad_vol_payload.extend(b.none());
    let mut vol_exp = Export::new(vol_cls, "WwiseSoundVolume_Bad", bad_vol_payload);
    vol_exp.outer = l;
    b.add_export_with(vol_exp);

    let mut bad_amb_payload = words(&[0]);
    let mut loc = Vec::new();
    loc.extend(b.float_tag("X", f32::NAN));
    loc.extend(b.float_tag("Y", 0.0));
    loc.extend(b.float_tag("Z", 0.0));
    loc.extend(b.none());
    bad_amb_payload.extend(b.struct_tag("Location", "Vector", &loc));
    bad_amb_payload.extend(b.none());
    let mut amb_exp = Export::new(amb_cls, "WillowReplicatedAmbientSound_Bad", bad_amb_payload);
    amb_exp.outer = l;
    b.add_export_with(amb_exp);

    let pkg = Package::from_decoded(Default::default(), "bad_audio".into(), b.build())
        .expect("build synthetic bad_audio package");
    let extracted = extract_soundscape_from_package(&pkg, "bad_audio");
    assert!(extracted.sound_volumes.is_empty());
    assert!(extracted.replicated_ambient_sounds.is_empty());
}

fn terrain_pkg(payload: Vec<u8>) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, "Terrain");
    b.add_export(cls, "Terrain_Bad", payload);
    Package::from_decoded(Default::default(), "bad_terrain".into(), b.build())
        .expect("build bad_terrain")
}

#[test]
fn terrain_rejects_malformed_heights_components_non_finite_and_huge_claims() {
    // 1. Overflowing / zero / negative dimensions & bad tessellation.
    for (px, py, tess) in [(0, 4, 1), (4, 0, 1), (-1, 4, 1), (i32::MAX, 2, 1), (4, 4, 0), (4, 4, -2)] {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let cls = b.add_import("Core", "Class", 0, "Terrain");
        let mut p = vec![0u8; 26];
        p.extend(b.int_tag("NumPatchesX", px));
        p.extend(b.int_tag("NumPatchesY", py));
        p.extend(b.int_tag("WeightmapTesselationLevel", tess));
        p.extend(b.none());
        b.add_export(cls, "Terrain_Bad", p);
        let pkg = Package::from_decoded(Default::default(), "bad_t".into(), b.build())
            .expect("build bad_t");
        assert!(decode_terrain(&pkg, 1).is_err());
    }

    // 2. Non-finite DrawScale in Terrain tags.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, "Terrain");
    let mut p = vec![0u8; 26];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.float_tag("DrawScale", f32::NAN));
    p.extend(b.none());
    b.add_export(cls, "Terrain_NaN", p);
    let pkg = Package::from_decoded(Default::default(), "nan_t".into(), b.build()).expect("build nan_t");
    let res_nan = decode_terrain(&pkg, 1);
    assert!(
        matches!(
            res_nan,
            Err(TerrainError::NonFiniteTransform)
                | Err(TerrainError::Props(ow_package::props::PropError::NonFiniteFloat))
        ),
        "expected non-finite error, got {res_nan:?}"
    );

    // 3. Valid 1x1 terrain header with DecoLayer claiming AlphaMapIndex = i32::MAX and trailing
    //    alpha-map header claiming i32::MAX layers -> must NOT OOM/panic!
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, "Terrain");
    let mut p = vec![0u8; 26];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    let mut deco_fields = Vec::new();
    deco_fields.extend(b.int_tag("AlphaMapIndex", i32::MAX - 1));
    deco_fields.extend(b.none());
    p.extend(b.array_tag("DecoLayers", 1, &deco_fields));
    p.extend(b.none());
    // Heights: count=4, 4 u16 samples; InfoData: count=4, 4 bytes; alpha header claiming i32::MAX maps.
    p.extend(4u32.to_le_bytes());
    p.extend([0u8; 8]);
    p.extend(4u32.to_le_bytes());
    p.extend([0u8; 4]);
    p.extend((i32::MAX as u32).to_le_bytes());
    b.add_export(cls, "Terrain_HugeAlpha", p);
    let pkg = Package::from_decoded(Default::default(), "huge_alpha".into(), b.build())
        .expect("build huge_alpha");
    let decoded = decode_terrain(&pkg, 1).expect("huge alpha header cleanly ignored");
    assert!(decoded.alpha_maps.is_none());

    // 4. Truncated heights payload fails with typed error.
    assert!(decode_terrain(&terrain_pkg(words(&[0])), 1).is_err());

    // 5. verify_weightmap_bytes rejects truncated entry.data cleanly (previously panicked).
    let truncated_entry = WeightedMaterialEntry {
        data: vec![1, 2],
        size_x: 2,
        size_y: 2,
        owner: 1,
        terrain_material: 2,
        weightmap_texture: 3,
    };
    assert!(verify_weightmap_bytes(&truncated_entry, 2, 2, &[1, 2, 3, 4]).is_err());
    assert!(verify_weightmap_bytes(&truncated_entry, usize::MAX, 2, &[]).is_err());

    // 6. decode_terrain_component rejects non-finite/inverted bounds and bogus counts.
    let mut cb = PackageBuilder::new_empty();
    cb.names(["None"]);
    let c_cls = cb.add_import("Core", "Class", 0, "TerrainComponent");
    let mut cp = vec![0u8; 8]; // Component prefix
    cp.extend(cb.int_tag("SectionBaseX", 0));
    cp.extend(cb.int_tag("SectionBaseY", 0));
    cp.extend(cb.int_tag("SectionSizeX", 1));
    cp.extend(cb.int_tag("SectionSizeY", 1));
    cp.extend(cb.none());
    cp.extend(1u32.to_le_bytes()); // count = 1
    // 6 floats (inverted/NaN bounds) + valid(1) + leaf(1) + 4 words
    for v in [f32::NAN, 0.0, 0.0, 1.0, 1.0, 1.0] {
        cp.extend(v.to_le_bytes());
    }
    cp.push(1);
    cp.extend(1u32.to_le_bytes());
    cp.extend([1u16, 1, 1, 1].iter().flat_map(|w| w.to_le_bytes()));
    cb.add_export(c_cls, "TerrainComponent_Bad", cp);
    let cpkg = Package::from_decoded(Default::default(), "bad_comp".into(), cb.build())
        .expect("build bad_comp");
    assert!(decode_terrain_component(&cpkg, 1).is_err());

    // 7. Directly constructed corrupted DecodedTerrain never panics on sampling, bounds, or meshing.
    let mut corrupt = decoded;
    corrupt.heights.clear();
    corrupt.info_data.clear();
    corrupt.alpha_maps = Some(DecodedAlphaMaps {
        maps: vec![vec![255u8; 2]],
        weight_width: 2,
        weight_height: 2,
        end_offset: 0,
    });
    assert!(corrupt.sample_surface_at_patch(f64::NAN, 0.5).is_none());
    assert_eq!(corrupt.sample_alpha_weight(0, 0.5, 0.5), 0.0);
    assert_eq!(corrupt.sample_alpha_weight(0, f64::INFINITY, 0.5), 0.0);
    // Build a valid minimal component, then validate against truncated heights -> Err, 0 panics.
    let mut gcb = PackageBuilder::new_empty();
    gcb.names(["None"]);
    let gc_cls = gcb.add_import("Core", "Class", 0, "TerrainComponent");
    let mut gcp = vec![0u8; 8];
    gcp.extend(gcb.int_tag("SectionBaseX", 0));
    gcp.extend(gcb.int_tag("SectionBaseY", 0));
    gcp.extend(gcb.int_tag("SectionSizeX", 1));
    gcp.extend(gcb.int_tag("SectionSizeY", 1));
    gcp.extend(gcb.none());
    gcp.extend(1u32.to_le_bytes()); // 1 leaf node
    for v in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
        gcp.extend(v.to_le_bytes());
    }
    gcp.push(1); // valid
    gcp.extend(1u32.to_le_bytes()); // leaf = 1
    gcp.extend([0u16, 0, 1, 1].iter().flat_map(|w| w.to_le_bytes()));
    gcb.add_export(gc_cls, "TerrainComponent_Good", gcp);
    let gcpkg = Package::from_decoded(Default::default(), "good_comp".into(), gcb.build())
        .expect("build good_comp");
    let valid_comp = decode_terrain_component(&gcpkg, 1).expect("decode valid minimal component");
    assert!(validate_component_bounds(&corrupt, &valid_comp).is_err());
    assert!(build_terrain_mesh(None, &corrupt, &[], None).is_err());

    corrupt.transform = TerrainActorTransform {
        draw_scale: f32::INFINITY,
        ..TerrainActorTransform::default()
    };
    assert!(corrupt.sample_surface_at_patch(0.5, 0.5).is_none());
    assert!(build_terrain_mesh(None, &corrupt, &[], None).is_err());
}

#[test]
fn scene_cooked_texture_refs_rejects_crafted_prefixes_and_counts() {
    assert!(cooked_texture_references(&[]).is_err());
    assert!(cooked_texture_references(&[0u8; 35]).is_err());
    let mut non_zero_err = vec![0u8; 36];
    non_zero_err[0..4].copy_from_slice(&1i32.to_le_bytes());
    assert!(cooked_texture_references(&non_zero_err).is_err());

    let mut huge_count = vec![0u8; 40];
    huge_count[32..36].copy_from_slice(&i32::MAX.to_le_bytes());
    assert!(cooked_texture_references(&huge_count).is_err());

    let mut neg_count = vec![0u8; 40];
    neg_count[32..36].copy_from_slice(&(-1i32).to_le_bytes());
    assert!(cooked_texture_references(&neg_count).is_err());

    let mut ok = vec![0u8; 40];
    ok[32..36].copy_from_slice(&1i32.to_le_bytes());
    ok[36..40].copy_from_slice(&(-5i32).to_le_bytes());
    assert_eq!(cooked_texture_references(&ok), Ok(vec![-5]));
}

fn pose_is_finite(pose: &Pose) -> bool {
    match pose {
        Pose::Attached { actor, component } => {
            actor.location.iter().all(|v| v.is_finite())
                && actor.draw_scale.is_finite()
                && actor.draw_scale3d.iter().all(|v| v.is_finite())
                && component.translation.iter().all(|v| v.is_finite())
                && component.scale.is_finite()
                && component.scale3d.iter().all(|v| v.is_finite())
        }
        Pose::Collection {
            matrix,
            scale3d,
            scale,
            ..
        } => {
            matrix.iter().all(|v| v.is_finite())
                && scale3d.iter().all(|v| v.is_finite())
                && scale.is_finite()
        }
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn wave22_five_map_real_install_scene_audio_terrain_audit() {
    let cooked = resolve_bl2_cooked_dir()
        .expect("BL2 CookedPCConsole required (set OPENWILLOW_BL2 or OW_BL2_ROOT)");
    println!("BL2 CookedPCConsole: {}", cooked.display());

    // 1. Wwise audio store + VO catalog audit.
    let wwise = WwiseAudioStore::open(&cooked).expect("open WwiseAudioStore");
    let vo_catalog = WwiseVoCatalog::discover(&cooked, Some("English(US)"));
    let mut wem_headers_ok = 0usize;
    let mut wem_headers_err = 0usize;
    let mut wem_efx_skipped = 0usize;
    for bank in wwise.banks().filter(|b| b.name().is_none_or(|n| !n.starts_with("a_EFX_"))).take(12) {
        if let Some(&source_id) = bank.didx.keys().next() {
            let src = ow_assets::wwise::WwiseSourceRef {
                bank_id: bank.bank_id,
                source_id,
                in_bank: true,
            };
            match wwise.read_wem(&src) {
                Ok(bytes) => match parse_wem_header(&bytes) {
                    Ok(_) => wem_headers_ok += 1,
                    Err(e) => {
                        wem_headers_err += 1;
                        println!(
                            "WEM ERR bank=0x{:08x} ({:?}) src=0x{:08x} len={}: {e}",
                            bank.bank_id,
                            bank.name(),
                            source_id,
                            bytes.len()
                        );
                    }
                },
                Err(e) => {
                    wem_headers_err += 1;
                    println!(
                        "WEM READ ERR bank=0x{:08x} src=0x{:08x}: {e}",
                        bank.bank_id, source_id
                    );
                }
            }
        }
    }
    for bank in wwise.banks().filter(|b| b.name().is_some_and(|n| n.starts_with("a_EFX_"))) {
        if let Some(&source_id) = bank.didx.keys().next() {
            let src = ow_assets::wwise::WwiseSourceRef {
                bank_id: bank.bank_id,
                source_id,
                in_bank: true,
            };
            if let Ok(bytes) = wwise.read_wem(&src)
                && parse_wem_header(&bytes).is_err()
            {
                wem_efx_skipped += 1;
            }
        }
    }
    println!(
        "WWISE: pcks={} banks={} distinct_events={} bank_events={} streams={} \
         vo_archives={} vo_banks={} vo_streams={} vo_externals={} \
         sample_wem_headers_ok={wem_headers_ok} sample_wem_headers_err={wem_headers_err} \
         efx_non_riff_clean_err={wem_efx_skipped}",
        wwise.pck_count(),
        wwise.bank_count(),
        wwise.event_count(),
        wwise.bank_event_count(),
        wwise.stream_count(),
        vo_catalog.archive_count(),
        vo_catalog.bank_count(),
        vo_catalog.stream_count(),
        vo_catalog.external_count(),
    );
    assert!(wwise.pck_count() > 0 && wwise.bank_count() > 0);
    assert!(wem_headers_ok > 0);
    assert_eq!(wem_headers_err, 0);

    // 2. 5-map audit across scene, sound_volumes, and terrain.
    for map_stem in AUDIT_MAPS {
        let map_file = find_map_file(&cooked, map_stem)
            .unwrap_or_else(|| panic!("missing map package {map_stem}.upk under {}", cooked.display()));
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("open DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(cooked.clone());
        let map_name = PackageName::parse(map_stem).expect("valid map PackageName");

        let scene = Scene::load_at(&mut defs, &mut space, &assets, &map_name, Some(&map_file))
            .unwrap_or_else(|e| panic!("Scene::load_at failed on {map_stem}: {e:?}"));

        // Verify 100% of scene placements have finite poses.
        let mut non_finite_poses = 0usize;
        for placement in scene.placements.values() {
            if !pose_is_finite(&placement.pose) {
                non_finite_poses += 1;
            }
        }
        assert_eq!(non_finite_poses, 0, "{map_stem}: found non-finite placement pose");

        // Sound volumes & ambient sounds.
        let soundscape = extract_soundscape_from_scene(&defs, &scene);
        let mut hull_vols = 0usize;
        let mut interior_vols = 0usize;
        let mut bad_sound_vols = 0usize;
        for vol in &soundscape.sound_volumes {
            let ok_mid = vol.midpoint_uu.iter().all(|c| c.is_finite());
            let ok_rad = vol.radius_uu.is_finite() && vol.radius_uu > 0.0;
            let ok_bounds = match (vol.bounds_min, vol.bounds_max) {
                (Some(lo), Some(hi)) => (0..3)
                    .all(|a| lo[a].is_finite() && hi[a].is_finite() && lo[a] <= hi[a]),
                (None, None) => true,
                _ => false,
            };
            if !ok_mid || !ok_rad || !ok_bounds {
                bad_sound_vols += 1;
            }
            if !vol.convex_hulls.is_empty() {
                hull_vols += 1;
            }
            if vol.is_interior_zone() {
                interior_vols += 1;
            }
        }
        let sample_occ = soundscape.compute_occlusion([0.0; 3], [1000.0, 0.0, 0.0]);
        assert!(sample_occ.is_finite() && (0.0..=1.0).contains(&sample_occ));
        assert_eq!(bad_sound_vols, 0, "{map_stem}: invalid sound volume bounds");

        // Terrain decode across every loaded level package in this map.
        let packages = defs.packages();
        let mut terrains_decoded = 0usize;
        let mut terrains_err = 0usize;
        let mut terrain_components_ok = 0usize;
        let mut terrain_components_err = 0usize;
        let mut terrain_triangles = 0u64;
        let mut terrain_non_finite = 0usize;
        let terrain_bundle = scene.decode_terrains(&defs);
        for mesh in &terrain_bundle.meshes {
            terrain_triangles = terrain_triangles.saturating_add(mesh.triangle_count as u64);
            for v in &mesh.vertices {
                if !v.position.iter().all(|c| c.is_finite())
                    || !v.normal.iter().all(|c| c.is_finite())
                    || !v.uv.iter().all(|c| c.is_finite())
                    || !v.layer_weights.iter().all(|c| c.is_finite())
                {
                    terrain_non_finite += 1;
                }
            }
        }
        for (key, _actor) in scene.terrains.iter() {
            let Some(level) = scene.levels.get(key.level as usize) else {
                continue;
            };
            let pkg = packages.get(level.package);
            match decode_terrain(pkg, key.export) {
                Ok(t) => {
                    terrains_decoded += 1;
                    for &comp_ref in &t.components {
                        match decode_terrain_component(pkg, comp_ref) {
                            Ok(_) => terrain_components_ok += 1,
                            Err(_) => terrain_components_err += 1,
                        }
                    }
                }
                Err(_) => terrains_err += 1,
            }
        }
        assert_eq!(terrain_non_finite, 0, "{map_stem}: non-finite terrain vertex");

        println!(
            "MAP {map_stem}: levels={} placements={} meshes={} materials={} excluded={} gaps={} \
             non_finite_poses={non_finite_poses} \
             sound_vols={} (hulls={hull_vols}, interior={interior_vols}, bad={bad_sound_vols}) \
             replicated_amb={} sample_occ={} \
             terrains_scene={} terrains_decoded={terrains_decoded} terrains_err={terrains_err} \
             terrain_comps_ok={terrain_components_ok} terrain_comps_err={terrain_components_err} \
             terrain_meshes={} terrain_tris={terrain_triangles} terrain_bundle_errs={}",
            scene.levels.len(),
            scene.placements.len(),
            scene.meshes.len(),
            scene.materials.len(),
            scene.excluded.len(),
            scene.gaps.len(),
            soundscape.sound_volumes.len(),
            soundscape.replicated_ambient_sounds.len(),
            sample_occ,
            scene.terrains.len(),
            terrain_bundle.meshes.len(),
            terrain_bundle.errors.len(),
        );
    }
}
