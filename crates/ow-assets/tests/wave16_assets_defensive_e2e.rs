//! Wave 16 #3: zero-panic defensive hardening tests for `ow_assets::{anim_seq, skeletal, mesh}`
//! plus a 5-map real-install decode integrity audit (`Menumap`, `Glacial_P`, `SouthernShelf_P`,
//! `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::path::{Path, PathBuf};

use ow_assets::anim_seq::{
    AnimSeqError, decode_anim_sequence, decode_anim_sequences_parallel, decode_polar32,
    decode_polar48, load_anim_set,
};
use ow_assets::mesh::read_mesh;
use ow_assets::texture::AssetError;
use ow_assets::skeletal::read_psk;
use ow_assets::skeletal_lods::lod0_to_skeletal_mesh;
use ow_core::install;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

const AUDIT_MAPS: [&str; 5] = [
    "Menumap",
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
];

fn f32s(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn is_finite3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn is_finite_unit_quat(q: [f32; 4], lo_sq: f64, hi_sq: f64) -> bool {
    if !(q[0].is_finite() && q[1].is_finite() && q[2].is_finite() && q[3].is_finite()) {
        return false;
    }
    let norm_sq = f64::from(q[0]) * f64::from(q[0])
        + f64::from(q[1]) * f64::from(q[1])
        + f64::from(q[2]) * f64::from(q[2])
        + f64::from(q[3]) * f64::from(q[3]);
    (lo_sq..=hi_sq).contains(&norm_sq)
}

fn single_export_pkg(class: &str, payload: Vec<u8>) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, class);
    b.add_export(cls, "Probe", payload);
    Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap()
}

fn anim_seq_pkg(
    num_frames: i32,
    seq_len: f32,
    rate_scale: Option<f32>,
    key_encoding: Option<&str>,
    trans_fmt: Option<&str>,
    rot_fmt: Option<&str>,
    offsets: Option<&[i32]>,
    tail: Vec<u8>,
) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None", "Root"]);
    let cls = b.add_import("Core", "Class", 0, "AnimSequence");
    let mut payload = words(&[0]);
    payload.extend(b.int_tag("NumFrames", num_frames));
    payload.extend(b.float_tag("SequenceLength", seq_len));
    if let Some(rs) = rate_scale {
        payload.extend(b.float_tag("RateScale", rs));
    }
    if let Some(ke) = key_encoding {
        let val = b.fname(ke, 0);
        payload.extend(b.tag("KeyEncodingFormat", "ByteProperty", &val));
    }
    if let Some(tf) = trans_fmt {
        let val = b.fname(tf, 0);
        payload.extend(b.tag("TranslationCompressionFormat", "ByteProperty", &val));
    }
    if let Some(rf) = rot_fmt {
        let val = b.fname(rf, 0);
        payload.extend(b.tag("RotationCompressionFormat", "ByteProperty", &val));
    }
    if let Some(offs) = offsets {
        let mut arr = (offs.len() as i32).to_le_bytes().to_vec();
        for &o in offs {
            arr.extend(o.to_le_bytes());
        }
        payload.extend(b.tag("CompressedTrackOffsets", "ArrayProperty", &arr));
    }
    payload.extend(b.none());
    payload.extend(tail);
    b.add_export(cls, "ProbeSeq", payload);
    Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap()
}

fn actorx_chunk(name: &str, type_flag: u32, record_size: i32, count: i32, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 32];
    for (i, byte) in name.bytes().take(20).enumerate() {
        out[i] = byte;
    }
    out[20..24].copy_from_slice(&type_flag.to_le_bytes());
    out[24..28].copy_from_slice(&record_size.to_le_bytes());
    out[28..32].copy_from_slice(&count.to_le_bytes());
    out.extend_from_slice(body);
    out
}

fn build_synthetic_psk(
    points: &[[f32; 3]],
    wedges: &[(u16, f32, f32, u8)],
    faces: &[(u16, u16, u16, u8)],
    bones: &[(&str, i32, [f32; 4], [f32; 3])],
    weights: &[(f32, i32, i32)],
) -> Vec<u8> {
    let mut out = actorx_chunk("ACTRHEAD", 20100422, 0, 0, &[]);

    let mut p_body = Vec::with_capacity(points.len() * 12);
    for p in points {
        p_body.extend(f32s(p));
    }
    out.extend(actorx_chunk(
        "PNTS0000",
        0,
        12,
        points.len() as i32,
        &p_body,
    ));

    let mut w_body = Vec::with_capacity(wedges.len() * 16);
    for &(pt, u, v, mat) in wedges {
        w_body.extend(pt.to_le_bytes());
        w_body.extend([0, 0]);
        w_body.extend(f32s(&[u, v]));
        w_body.extend([mat, 0, 0, 0]);
    }
    out.extend(actorx_chunk(
        "VTXW0000",
        0,
        16,
        wedges.len() as i32,
        &w_body,
    ));

    let mut f_body = Vec::with_capacity(faces.len() * 12);
    for &(a, b, c, mat) in faces {
        f_body.extend(a.to_le_bytes());
        f_body.extend(b.to_le_bytes());
        f_body.extend(c.to_le_bytes());
        f_body.extend([mat, 0]);
        f_body.extend(1u32.to_le_bytes());
    }
    out.extend(actorx_chunk(
        "FACE0000",
        0,
        12,
        faces.len() as i32,
        &f_body,
    ));

    let mut m_body = vec![0u8; 88];
    m_body[..4].copy_from_slice(b"Mat0");
    out.extend(actorx_chunk("MATT0000", 0, 88, 1, &m_body));

    let mut b_body = Vec::with_capacity(bones.len() * 120);
    for &(name, parent, q, t) in bones {
        let mut rec = vec![0u8; 120];
        for (i, byte) in name.bytes().take(64).enumerate() {
            rec[i] = byte;
        }
        rec[72..76].copy_from_slice(&parent.to_le_bytes());
        rec[76..92].copy_from_slice(&f32s(&q));
        rec[92..104].copy_from_slice(&f32s(&t));
        rec[104..120].copy_from_slice(&f32s(&[1.0, 0.0, 0.0, 0.0]));
        b_body.extend(rec);
    }
    out.extend(actorx_chunk(
        "REFSKELT",
        0,
        120,
        bones.len() as i32,
        &b_body,
    ));

    let mut wt_body = Vec::with_capacity(weights.len() * 12);
    for &(w, p, b) in weights {
        wt_body.extend(w.to_le_bytes());
        wt_body.extend(p.to_le_bytes());
        wt_body.extend(b.to_le_bytes());
    }
    out.extend(actorx_chunk(
        "RAWWEIGHTS",
        0,
        12,
        weights.len() as i32,
        &wt_body,
    ));

    out
}

fn minimal_mesh_payload(
    uv_sets: u32,
    full_uv: bool,
    vertex_count: u32,
    colors: u32,
    index_width: u32,
    indices: &[u32],
    pos_override: Option<[f32; 3]>,
) -> Vec<u8> {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let mut native = vec![0u8; 28 + 4 + 24];
    native.extend(words(&[6, 0, 8, 0, 18, 0, 0, 0, 1]));
    let face_count = (indices.len() / 3) as u32;
    let max_v = vertex_count.saturating_sub(1);
    native.extend(words(&[0, 0, 0, 0, 1]));
    native.extend(words(&[0, 1, 0, 0, 0, face_count, 0, max_v, 0, 0]));
    native.push(0);

    native.extend(words(&[12, vertex_count, 12, vertex_count]));
    for i in 0..vertex_count {
        let p = if i == 0 {
            pos_override.unwrap_or([0.0, 0.0, 0.0])
        } else {
            [i as f32, (i * 2) as f32, 0.0]
        };
        native.extend(f32s(&p));
    }

    let uv_stride = 8 + uv_sets * if full_uv { 8 } else { 4 };
    native.extend(words(&[
        uv_sets,
        uv_stride,
        vertex_count,
        u32::from(full_uv),
        uv_stride,
        vertex_count,
    ]));
    for _ in 0..vertex_count {
        native.extend([128, 128, 128, 255, 128, 128, 255, 255]);
        for _ in 0..uv_sets {
            if full_uv {
                native.extend(f32s(&[0.5, 0.25]));
            } else {
                native.extend([0, 0x38, 0, 0x34]);
            }
        }
    }

    if colors != 0 {
        native.extend(words(&[4, colors, 4, colors]));
        native.extend(vec![128u8; colors as usize * 4]);
    } else {
        native.extend(words(&[0, 0]));
    }

    native.extend(words(&[vertex_count, index_width, indices.len() as u32]));
    if index_width == 2 {
        for &idx in indices {
            native.extend((idx as u16).to_le_bytes());
        }
    } else {
        for &idx in indices {
            native.extend(idx.to_le_bytes());
        }
    }

    let mut payload = words(&[0]);
    payload.extend(b.none());
    payload.extend(native);
    payload
}

/// Simple deterministic xorshift64 PRNG for repeatable adversarial mutation tests.
struct XorShift64(u64);

impl XorShift64 {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

#[test]
fn anim_seq_rejects_malformed_metadata_counts_and_nan_payloads_without_panicking() {
    let bones = vec!["Root".to_string()];

    // Invalid export indices and wrong class.
    let wrong_cls = single_export_pkg("StaticMesh", words(&[0]));
    assert!(matches!(
        decode_anim_sequence(&wrong_cls, 0, &bones),
        Err(AnimSeqError::InvalidExportIndex(0))
    ));
    assert!(matches!(
        decode_anim_sequence(&wrong_cls, 99, &bones),
        Err(AnimSeqError::InvalidExportIndex(99))
    ));
    assert!(matches!(
        decode_anim_sequence(&wrong_cls, usize::MAX, &bones),
        Err(AnimSeqError::InvalidExportIndex(usize::MAX))
    ));
    assert!(matches!(
        decode_anim_sequence(&wrong_cls, 1, &bones),
        Err(AnimSeqError::WrongClass { .. })
    ));

    // Invalid NumFrames, SequenceLength, RateScale.
    for bad_frames in [0, -1, i32::MIN, i32::MAX] {
        let pkg = anim_seq_pkg(bad_frames, 1.0, None, None, None, None, None, words(&[0, 0]));
        assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());
    }
    for bad_len in [0.0f32, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let pkg = anim_seq_pkg(2, bad_len, None, None, None, None, None, words(&[0, 0]));
        assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());
    }
    for bad_rate in [0.0f32, -0.5, f32::NAN, f32::INFINITY] {
        let pkg = anim_seq_pkg(
            2,
            1.0,
            Some(bad_rate),
            None,
            None,
            None,
            None,
            words(&[0, 0]),
        );
        assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());
    }

    // Empty / oversized track_bones.
    let empty_seq = anim_seq_pkg(1, 1.0, None, None, None, None, None, words(&[0, 0]));
    assert!(decode_anim_sequence(&empty_seq, 1, &[]).is_err());

    // Bogus huge RawAnimationData count & negative count.
    for bad_raw in [-1i32, i32::MAX, 50_000] {
        let pkg = anim_seq_pkg(
            2,
            1.0,
            None,
            None,
            None,
            None,
            None,
            words(&[bad_raw as u32, 0]),
        );
        assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());
    }

    // RawAnimationData with NaN position.
    let mut nan_pos_tail = words(&[1, 1]);
    nan_pos_tail.extend(f32s(&[f32::NAN, 0.0, 0.0]));
    nan_pos_tail.extend(words(&[0, 0]));
    let pkg = anim_seq_pkg(1, 1.0, None, None, None, None, None, nan_pos_tail);
    assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());

    // RawAnimationData with zero-norm quaternion.
    let mut zero_quat_tail = words(&[1, 0, 1]);
    zero_quat_tail.extend(f32s(&[0.0, 0.0, 0.0, 0.0]));
    zero_quat_tail.extend(words(&[0]));
    let pkg = anim_seq_pkg(1, 1.0, None, None, None, None, None, zero_quat_tail);
    assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());

    // RawAnimationData with NaN quaternion.
    let mut nan_quat_tail = words(&[1, 0, 1]);
    nan_quat_tail.extend(f32s(&[f32::NAN, 0.0, 0.0, 1.0]));
    nan_quat_tail.extend(words(&[0]));
    let pkg = anim_seq_pkg(1, 1.0, None, None, None, None, None, nan_quat_tail);
    assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());

    // Bogus huge / negative CompressedByteStream lengths.
    for bad_stream in [-1i32, i32::MAX, 128 * 1024 * 1024] {
        let pkg = anim_seq_pkg(
            2,
            1.0,
            None,
            None,
            None,
            None,
            None,
            words(&[0, bad_stream as u32]),
        );
        assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());
    }

    // IntervalFixed32NoW translation whose origin + extent overflows f32 to Inf.
    let mut overflow_stream = f32s(&[f32::MAX, 0.0, 0.0, f32::MAX, 0.0, 0.0]);
    // Packed key with x10 = 1023 (> 511 => positive extent added to f32::MAX => Inf).
    overflow_stream.extend(1023u32.to_le_bytes());
    overflow_stream.extend(0u32.to_le_bytes());
    let mut overflow_tail = words(&[0, overflow_stream.len() as u32]);
    overflow_tail.extend(overflow_stream);
    let pkg = anim_seq_pkg(
        2,
        1.0,
        None,
        Some("AKF_ConstantKeyLerp"),
        Some("ACF_IntervalFixed32NoW"),
        Some("ACF_Identity"),
        Some(&[0, 2, -1, 0]),
        overflow_tail,
    );
    assert!(decode_anim_sequence(&pkg, 1, &bones).is_err());

    // Parallel batch path (>= PARALLEL_ANIM_DECODE_MIN_EXPORTS) with mixed invalid export indices.
    let batch_res = decode_anim_sequences_parallel(&empty_seq, &[0, 1, 2, usize::MAX, 1], &bones);
    assert_eq!(batch_res.len(), 5);
    assert!(batch_res[0].is_err());
    assert!(batch_res[1].is_ok());
    assert!(batch_res[2].is_err());
    assert!(batch_res[3].is_err());
    assert!(batch_res[4].is_ok());
}

#[test]
fn polar32_and_polar48_never_panic_and_always_return_finite_unit_quats() {
    let mut rng = XorShift64(0x5EED_CAFE_BABE_1234);
    for &sample in &[0u32, 1, 0x7FF, 0x3_FFFF << 11, 0x1FFF_FFFF, u32::MAX] {
        let q = decode_polar32(sample);
        assert!(is_finite_unit_quat(q, 0.99, 1.01), "polar32({sample:#x})={q:?}");
    }
    for _ in 0..500 {
        let packed = rng.next() as u32;
        let q = decode_polar32(packed);
        assert!(is_finite_unit_quat(q, 0.99, 1.01), "polar32({packed:#x})={q:?}");
    }

    // Truncated polar48 inputs (0..6 bytes) return Err cleanly.
    for len in 0..6 {
        let buf = vec![0xABu8; len];
        assert!(matches!(
            decode_polar48(&buf, 0),
            Err(AnimSeqError::TruncatedStream { .. })
        ));
    }
    let mut polar48_ok = 0usize;
    let mut polar48_err = 0usize;
    for _ in 0..500 {
        let bytes = rng.next().to_le_bytes();
        match decode_polar48(&bytes[..6], 0) {
            Ok(q) => {
                polar48_ok += 1;
                assert!(is_finite_unit_quat(q, 0.99, 1.01), "polar48={q:?}");
            }
            Err(AnimSeqError::MalformedTrackData { .. }) => {
                polar48_err += 1;
            }
            Err(other) => panic!("unexpected polar48 error: {other}"),
        }
    }
    assert!(polar48_ok > 0 && polar48_err > 0);
}

#[test]
fn skeletal_psk_rejects_malformed_and_mutated_inputs_without_panicking() {
    assert!(read_psk(&[]).is_err());

    // Overflowing record_size * count in chunk header.
    let mut overflow = actorx_chunk("ACTRHEAD", 20100422, 0, 0, &[]);
    overflow.extend(actorx_chunk("PNTS0000", 0, i32::MAX, i32::MAX, &[]));
    assert!(read_psk(&overflow).is_err());

    // Zero-norm quaternion in REFSKELT.
    let zero_q = build_synthetic_psk(
        &[[0.0, 0.0, 0.0]],
        &[(0, 0.0, 0.0, 0)],
        &[(0, 0, 0, 0)],
        &[("Root", 0, [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0])],
        &[(1.0, 0, 0)],
    );
    assert!(read_psk(&zero_q).is_err());

    // NaN position in PNTS0000.
    let nan_pt = build_synthetic_psk(
        &[[f32::NAN, 0.0, 0.0]],
        &[(0, 0.0, 0.0, 0)],
        &[(0, 0, 0, 0)],
        &[("Root", 0, [0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])],
        &[(1.0, 0, 0)],
    );
    assert!(read_psk(&nan_pt).is_err());

    // Degenerate triangle [0, 0, 0] with valid unit bone & weights parses cleanly.
    let degen = build_synthetic_psk(
        &[[1.0, 2.0, 3.0]],
        &[(0, 0.0, 0.0, 0)],
        &[(0, 0, 0, 0)],
        &[("Root", 0, [0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])],
        &[(1.0, 0, 0)],
    );
    let parsed = read_psk(&degen).unwrap();
    assert_eq!(parsed.indices, vec![0, 0, 0]);
    assert!(is_finite_unit_quat(parsed.bones[0].bind.rotation, 0.99, 1.01));

    // Deterministic mutation fuzz sweep (truncations + random byte flips): zero panics.
    let mut rng = XorShift64(0x1234_5678_9ABC_DEF0);
    for end in 0..degen.len() {
        let _ = read_psk(&degen[..end]);
    }
    for _ in 0..256 {
        let mut mutated = degen.clone();
        let flips = 1 + (rng.next() as usize % 6);
        for _ in 0..flips {
            let idx = rng.next() as usize % mutated.len();
            mutated[idx] ^= (rng.next() & 0xFF) as u8;
        }
        let _ = read_psk(&mutated);
    }
}

#[test]
fn static_mesh_rejects_malformed_and_mutated_inputs_without_panicking() {
    let empty_pkg = single_export_pkg("StaticMesh", Vec::new());
    assert!(read_mesh(&empty_pkg, 1, 4, &NoArrayTypes).is_err());

    // Degenerate triangle [0, 0, 0] parses cleanly with finite geometry.
    let degen_payload = minimal_mesh_payload(1, false, 3, 0, 2, &[0, 0, 0], None);
    let degen_pkg = single_export_pkg("StaticMesh", degen_payload.clone());
    let mesh = read_mesh(&degen_pkg, 1, 4, &NoArrayTypes).unwrap();
    assert_eq!(mesh.lods[0].indices, vec![0, 0, 0]);
    assert!(mesh.lods[0].vertices.iter().all(|v| is_finite3(v.position)));

    // NaN / Inf vertex positions refused cleanly.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let payload = minimal_mesh_payload(1, false, 3, 0, 2, &[0, 1, 2], Some([bad, 0.0, 0.0]));
        let pkg = single_export_pkg("StaticMesh", payload);
        assert_eq!(
            read_mesh(&pkg, 1, 4, &NoArrayTypes),
            Err(AssetError::NonFiniteCoordinate)
        );
    }

    // Deterministic mutation fuzz sweep: zero panics.
    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_0001);
    for _ in 0..256 {
        let mut mutated = degen_payload.clone();
        let flips = 1 + (rng.next() as usize % 6);
        for _ in 0..flips {
            let idx = rng.next() as usize % mutated.len();
            mutated[idx] ^= (rng.next() & 0xFF) as u8;
        }
        let pkg = single_export_pkg("StaticMesh", mutated);
        let _ = read_mesh(&pkg, 1, 4, &NoArrayTypes);
    }
}

fn resolve_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["BL2_ROOT", "OPENWILLOW_BL2", "OW_BL2_ROOT"] {
        if let Some(val) = std::env::var_os(var) {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    for root in candidates {
        if let Ok(Some(wg)) = install::resolve_child(&root, "WillowGame")
            && let Ok(Some(cooked)) = install::resolve_child(&wg, "CookedPCConsole")
            && cooked.is_dir()
        {
            return Some(cooked);
        }
        let direct = root.join("WillowGame").join("CookedPCConsole");
        if direct.is_dir() {
            return Some(direct);
        }
    }
    None
}

fn find_map_file(cooked: &Path, map_name: &str) -> Option<PathBuf> {
    let filename = format!("{map_name}.upk");
    install::resolve_child(cooked, &filename)
        .ok()
        .flatten()
        .filter(|p| p.is_file())
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_5map_decode_integrity_audit() {
    let cooked = resolve_bl2_cooked_dir()
        .expect("BL2 install not found (set BL2_ROOT to Borderlands 2 install directory)");

    let mut total_static_ok = 0usize;
    let mut total_static_err = 0usize;
    let mut total_static_nonfinite = 0usize;
    let mut total_static_oob_idx = 0usize;

    let mut total_skel_ok = 0usize;
    let mut total_skel_err = 0usize;
    let mut total_skel_nonfinite = 0usize;
    let mut total_skel_bad_quat = 0usize;
    let mut total_skel_oob_idx = 0usize;

    let mut total_anim_sets_ok = 0usize;
    let mut total_anim_sets_err = 0usize;
    let mut total_anim_seqs_ok = 0usize;
    let mut total_anim_nonfinite_pos = 0usize;
    let mut total_anim_bad_quat = 0usize;

    for map_name in AUDIT_MAPS {
        let map_path = find_map_file(&cooked, map_name)
            .unwrap_or_else(|| panic!("map {map_name}.upk not found under {}", cooked.display()));
        let pkg = Package::load(&map_path)
            .unwrap_or_else(|e| panic!("failed to load {map_name}.upk: {e}"));

        let mut static_ok = 0usize;
        let mut static_err = 0usize;
        let mut skel_ok = 0usize;
        let mut skel_err = 0usize;
        let mut anim_sets_ok = 0usize;
        let mut anim_sets_err = 0usize;
        let mut anim_seqs_ok = 0usize;

        for idx in 1..=pkg.exports.len() {
            let export_ref = idx as i32;
            let Ok(obj) = pkg.object(export_ref) else {
                continue;
            };
            if obj.class == 0 {
                continue;
            }
            let Ok(cls) = pkg.object(obj.class) else {
                continue;
            };

            match cls.name.as_str() {
                "StaticMesh" | "WiringMesh" => match read_mesh(&pkg, export_ref, 4, &NoArrayTypes) {
                    Ok(mesh) => {
                        static_ok += 1;
                        for lod in &mesh.lods {
                            let vcount = lod.vertices.len();
                            for v in &lod.vertices {
                                if !is_finite3(v.position)
                                    || !is_finite3(v.normal)
                                    || !v.uvs.iter().all(|uv| uv[0].is_finite() && uv[1].is_finite())
                                {
                                    total_static_nonfinite += 1;
                                }
                            }
                            for &i in &lod.indices {
                                if i as usize >= vcount {
                                    total_static_oob_idx += 1;
                                }
                            }
                        }
                    }
                    Err(_) => {
                        static_err += 1;
                    }
                },
                "SkeletalMesh" => match lod0_to_skeletal_mesh(&pkg, export_ref) {
                    Ok(native) => {
                        skel_ok += 1;
                        let sk = &native.mesh;
                        let vcount = sk.vertices.len();
                        for b in &sk.bones {
                            if !is_finite3(b.bind.translation) {
                                total_skel_nonfinite += 1;
                            }
                            if !is_finite_unit_quat(b.bind.rotation, 0.96, 1.04) {
                                total_skel_bad_quat += 1;
                            }
                        }
                        for v in &sk.vertices {
                            if !is_finite3(v.position)
                                || !(v.uv[0].is_finite() && v.uv[1].is_finite())
                            {
                                total_skel_nonfinite += 1;
                            }
                        }
                        for &i in &sk.indices {
                            if i as usize >= vcount {
                                total_skel_oob_idx += 1;
                            }
                        }
                    }
                    Err(_) => {
                        skel_err += 1;
                    }
                },
                "AnimSet" => {
                    let Ok(path) = pkg.path_of(export_ref) else {
                        continue;
                    };
                    match load_anim_set(&pkg, &path) {
                        Ok(set) => {
                            anim_sets_ok += 1;
                            anim_seqs_ok += set.sequences.len();
                            for seq in &set.sequences {
                                for k in &seq.keys {
                                    if !is_finite3(k.translation) {
                                        total_anim_nonfinite_pos += 1;
                                    }
                                    if !is_finite_unit_quat(k.rotation, 0.96, 1.04) {
                                        total_anim_bad_quat += 1;
                                    }
                                }
                            }
                        }
                        Err(_) => {
                            anim_sets_err += 1;
                        }
                    }
                }
                _ => {}
            }
        }

        println!(
            "[5-map audit] {map_name}: StaticMesh ok={static_ok} err={static_err} | \
             SkeletalMesh ok={skel_ok} err={skel_err} | \
             AnimSet ok={anim_sets_ok} err={anim_sets_err} (seqs={anim_seqs_ok})"
        );
        total_static_ok += static_ok;
        total_static_err += static_err;
        total_skel_ok += skel_ok;
        total_skel_err += skel_err;
        total_anim_sets_ok += anim_sets_ok;
        total_anim_sets_err += anim_sets_err;
        total_anim_seqs_ok += anim_seqs_ok;
    }

    println!(
        "[5-map audit TOTAL] StaticMesh ok={total_static_ok} err={total_static_err} \
         nonfinite={total_static_nonfinite} oob_idx={total_static_oob_idx} | \
         SkeletalMesh ok={total_skel_ok} err={total_skel_err} \
         nonfinite={total_skel_nonfinite} bad_quat={total_skel_bad_quat} oob_idx={total_skel_oob_idx} | \
         AnimSet ok={total_anim_sets_ok} err={total_anim_sets_err} seqs={total_anim_seqs_ok} \
         nonfinite_pos={total_anim_nonfinite_pos} bad_quat={total_anim_bad_quat}"
    );

    assert_eq!(total_static_nonfinite, 0, "non-finite StaticMesh geometry");
    assert_eq!(total_static_oob_idx, 0, "out-of-bounds StaticMesh index");
    assert_eq!(total_skel_nonfinite, 0, "non-finite SkeletalMesh geometry");
    assert_eq!(total_skel_bad_quat, 0, "non-unit SkeletalMesh bone quat");
    assert_eq!(total_skel_oob_idx, 0, "out-of-bounds SkeletalMesh index");
    assert_eq!(total_anim_nonfinite_pos, 0, "non-finite AnimSequence pos");
    assert_eq!(total_anim_bad_quat, 0, "non-unit AnimSequence quat");
}
