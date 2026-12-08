//! Synthetic unit tests (AGENTS.md rule 9: invented values only) and `#[ignore]` installed-game tests for
//! [`crate::anim_seq`].

use std::path::Path;

use ow_core::num::sqrt_f64;
use ow_package::package::Package;
use ow_package::testkit::{Export, PackageBuilder};

use super::*;
use crate::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};

fn quat_len(q: [f32; 4]) -> f64 {
    sqrt_f64(
        f64::from(q[0]) * f64::from(q[0])
            + f64::from(q[1]) * f64::from(q[1])
            + f64::from(q[2]) * f64::from(q[2])
            + f64::from(q[3]) * f64::from(q[3]),
    )
}

fn quat_angular_err(a: [f32; 4], b: [f32; 4]) -> f64 {
    let d1 = (0..4)
        .map(|i| (f64::from(a[i]) - f64::from(b[i])).abs())
        .fold(0.0f64, f64::max);
    let d2 = (0..4)
        .map(|i| (f64::from(a[i]) + f64::from(b[i])).abs())
        .fold(0.0f64, f64::max);
    d1.min(d2)
}

fn vec3_err(a: [f32; 3], b: [f32; 3]) -> f64 {
    (0..3)
        .map(|i| (f64::from(a[i]) - f64::from(b[i])).abs())
        .fold(0.0f64, f64::max)
}

fn encode_polar32(q: [f64; 4]) -> u32 {
    let (mut x, mut y, mut z, mut w) = (q[0], q[1], q[2], q[3]);
    if w < 0.0 {
        x = -x;
        y = -y;
        z = -z;
        w = -w;
    }
    let sx = if x >= 0.0 { 1u32 } else { 0u32 };
    let sy = if y >= 0.0 { 1u32 } else { 0u32 };
    let sz = if z >= 0.0 { 1u32 } else { 0u32 };
    let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
    let r = sqrt_f64(ax * ax + ay * ay + az * az);
    let (ring, rem) = if r > 1e-12 {
        let theta = acos_f64((az / r).clamp(-1.0, 1.0));
        let ring = ((theta / POLAR_HALF_PI) * 511.0).round().clamp(0.0, 511.0) as u32;
        let phi = ow_core::num::atan2_f64(ay, ax);
        let rem = if ring > 0 {
            ((phi / POLAR_HALF_PI) * f64::from(2 * ring))
                .round()
                .clamp(0.0, f64::from(2 * ring)) as u32
        } else {
            0
        };
        (ring, rem)
    } else {
        (0, 0)
    };
    let b18 = ring * ring + rem;
    let b11 = (sqrt_f64((1.0 - w).max(0.0)) * 2047.0)
        .round()
        .clamp(0.0, 2047.0) as u32;
    (sx << 31) | (sy << 30) | (sz << 29) | ((b18 & 0x3_FFFF) << 11) | (b11 & 0x7FF)
}

fn encode_polar48(q: [f64; 4]) -> [u8; 6] {
    let (mut x, mut y, mut z, mut w) = (q[0], q[1], q[2], q[3]);
    if w < 0.0 {
        x = -x;
        y = -y;
        z = -z;
        w = -w;
    }
    let sx = if x >= 0.0 { 1u32 } else { 0u32 };
    let sy = if y >= 0.0 { 1u32 } else { 0u32 };
    let sz = if z >= 0.0 { 1u32 } else { 0u32 };
    let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
    let r = sqrt_f64(ax * ax + ay * ay + az * az);
    let (ring, rem) = if r > 1e-12 {
        let theta = acos_f64((az / r).clamp(-1.0, 1.0));
        let ring = ((theta / POLAR_HALF_PI) * 16383.0)
            .round()
            .clamp(0.0, 16383.0) as u32;
        let phi = ow_core::num::atan2_f64(ay, ax);
        let rem = if ring > 0 {
            ((phi / POLAR_HALF_PI) * f64::from(2 * ring))
                .round()
                .clamp(0.0, f64::from(2 * ring)) as u32
        } else {
            0
        };
        (ring, rem)
    } else {
        (0, 0)
    };
    let idx = ring * ring + rem;
    let b16 = (sqrt_f64((1.0 - w).max(0.0)) * 65535.0)
        .round()
        .clamp(0.0, 65535.0) as u16;
    let hi = (sx << 31) | (sy << 30) | (sz << 29) | (idx & 0x1FFF_FFFF);
    let lo_b = b16.to_le_bytes();
    let hi_b = hi.to_le_bytes();
    [lo_b[0], lo_b[1], hi_b[0], hi_b[1], hi_b[2], hi_b[3]]
}

fn push_enum_tag(pb: &mut PackageBuilder, prop: &str, enum_ty: &str, enum_val: &str) -> Vec<u8> {
    let detail = pb.fname(enum_ty, 0);
    let val = pb.fname(enum_val, 0);
    pb.tag_detail(prop, "ByteProperty", &detail, &val)
}

fn push_int_array_tag(pb: &mut PackageBuilder, prop: &str, vals: &[i32]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + vals.len() * 4);
    body.extend_from_slice(&(vals.len() as i32).to_le_bytes());
    for &v in vals {
        body.extend_from_slice(&v.to_le_bytes());
    }
    pb.tag(prop, "ArrayProperty", &body)
}

fn push_name_array_tag(pb: &mut PackageBuilder, prop: &str, names: &[&str]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + names.len() * 8);
    body.extend_from_slice(&(names.len() as i32).to_le_bytes());
    for &n in names {
        body.extend_from_slice(&pb.fname(n, 0));
    }
    pb.tag(prop, "ArrayProperty", &body)
}

fn push_obj_array_tag(pb: &mut PackageBuilder, prop: &str, refs: &[i32]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + refs.len() * 4);
    body.extend_from_slice(&(refs.len() as i32).to_le_bytes());
    for &r in refs {
        body.extend_from_slice(&r.to_le_bytes());
    }
    pb.tag(prop, "ArrayProperty", &body)
}

struct SyntheticSeqSpec<'a> {
    seq_name: &'a str,
    num_frames: i32,
    seq_len: f32,
    rate_scale: Option<f32>,
    key_encoding: Option<&'a str>,
    trans_fmt: Option<&'a str>,
    rot_fmt: Option<&'a str>,
    offsets: &'a [i32],
    raw_tracks_bytes: &'a [u8],
    raw_track_count: i32,
    stream: &'a [u8],
    trailing_bytes: &'a [u8],
}

fn build_single_seq_pkg(spec: &SyntheticSeqSpec<'_>) -> Package {
    let mut pb = PackageBuilder::new_empty();
    let cls_seq = pb.add_import("Core", "Class", 0, "AnimSequence");
    let mut payload = vec![0u8; ANIM_PROPERTY_OFFSET];
    payload.extend_from_slice(&pb.name_tag("SequenceName", spec.seq_name));
    payload.extend_from_slice(&pb.int_tag("NumFrames", spec.num_frames));
    payload.extend_from_slice(&pb.float_tag("SequenceLength", spec.seq_len));
    if let Some(rs) = spec.rate_scale {
        payload.extend_from_slice(&pb.float_tag("RateScale", rs));
    }
    if let Some(ke) = spec.key_encoding {
        payload.extend_from_slice(&push_enum_tag(
            &mut pb,
            "KeyEncodingFormat",
            "AnimationKeyFormat",
            ke,
        ));
    }
    if let Some(tf) = spec.trans_fmt {
        payload.extend_from_slice(&push_enum_tag(
            &mut pb,
            "TranslationCompressionFormat",
            "AnimationCompressionFormat",
            tf,
        ));
    }
    if let Some(rf) = spec.rot_fmt {
        payload.extend_from_slice(&push_enum_tag(
            &mut pb,
            "RotationCompressionFormat",
            "AnimationCompressionFormat",
            rf,
        ));
    }
    if !spec.offsets.is_empty() {
        payload.extend_from_slice(&push_int_array_tag(
            &mut pb,
            "CompressedTrackOffsets",
            spec.offsets,
        ));
    }
    payload.extend_from_slice(&pb.fname("None", 0));
    payload.extend_from_slice(&spec.raw_track_count.to_le_bytes());
    payload.extend_from_slice(spec.raw_tracks_bytes);
    payload.extend_from_slice(&(spec.stream.len() as i32).to_le_bytes());
    payload.extend_from_slice(spec.stream);
    payload.extend_from_slice(spec.trailing_bytes);

    pb.add_export(cls_seq, "SynthSeq", payload);
    Package::from_decoded(std::path::PathBuf::new(), "SynthPkg".into(), pb.build())
        .expect("valid synthetic package")
}

#[test]
fn polar32_and_polar48_round_trip_invented_quaternions() {
    let cases = [
        [0.0, 0.0, 0.0, 1.0],
        [0.5, -0.5, 0.5, 0.5],
        [-0.5, 0.5, -0.5, 0.5],
        [0.0, 0.0, 0.6, 0.8],
        [0.7, -0.2, -0.2, 0.6557438524302],
        [-0.25, 0.35, 0.45, 0.7826237921249264],
    ];
    for q in cases {
        let p32 = encode_polar32(q);
        let d32 = decode_polar32(p32);
        assert!((quat_len(d32) - 1.0).abs() < 1e-5, "d32 not unit: {d32:?}");
        let err32 = quat_angular_err(d32, [q[0] as f32, q[1] as f32, q[2] as f32, q[3] as f32]);
        assert!(err32 < 4e-3, "polar32 roundtrip err {err32} for {q:?} -> {d32:?}");

        let p48 = encode_polar48(q);
        let d48 = decode_polar48(&p48, 0).unwrap();
        assert!((quat_len(d48) - 1.0).abs() < 1e-6, "d48 not unit: {d48:?}");
        let err48 = quat_angular_err(d48, [q[0] as f32, q[1] as f32, q[2] as f32, q[3] as f32]);
        assert!(err48 < 2e-4, "polar48 roundtrip err {err48} for {q:?} -> {d48:?}");
    }
}

#[test]
fn decodes_constant_key_lerp_interval_trans_and_polar32_rot_and_binds() {
    // Two invented bones: "ToyRoot", "ToyChild", 3 frames, 15 fps (seq_len = 0.2).
    // Track 0 (root): 1 trans key [1.0, 2.0, 3.0], 1 rot key (Float96NoW: [-0.0, -0.0, -0.6] -> q_bt=[0, 0, 0.6, 0.8])
    // Track 1 (child): 2 IntervalFixed32NoW trans keys, 2 PolarEncoded32 rot keys resampled to 3 frames.
    let mut stream = Vec::new();
    // Track 0 trans (12B) at 0
    for f in [1.0f32, 2.0, 3.0] {
        stream.extend_from_slice(&f.to_le_bytes());
    }
    // Track 0 rot (12B Float96NoW) at 12: stores (-x, -y, -z) for w > 0
    for f in [0.0f32, 0.0, -0.6] {
        stream.extend_from_slice(&f.to_le_bytes());
    }
    // Track 1 trans at 24: origins=[10, 20, 30], extents=[2, 4, 6], 2 keys:
    // key 0: x10=511 (0), y11=1023 (0), z11=1023 (0) -> [10, 20, 30]
    // key 1: x10=1022 (+1), y11=0 (-1), z11=2046 (+1) -> [12, 16, 36]
    let t1_off = stream.len() as i32;
    for f in [10.0f32, 20.0, 30.0, 2.0, 4.0, 6.0] {
        stream.extend_from_slice(&f.to_le_bytes());
    }
    let k0: u32 = 511 | (1023 << 10) | (1023 << 21);
    let k1: u32 = 1022 | (0 << 10) | (2046 << 21);
    stream.extend_from_slice(&k0.to_le_bytes());
    stream.extend_from_slice(&k1.to_le_bytes());
    // Track 1 rot at 56: 2 PolarEncoded32 keys
    let r1_off = stream.len() as i32;
    let q_child_0 = [0.0, 0.0, 0.0, 1.0];
    let q_child_1 = [0.0, 0.0, 0.6, 0.8];
    stream.extend_from_slice(&encode_polar32(q_child_0).to_le_bytes());
    stream.extend_from_slice(&encode_polar32(q_child_1).to_le_bytes());

    let offsets = [0, 1, 12, 1, t1_off, 2, r1_off, 2];
    let pkg = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "ToyClip",
        num_frames: 3,
        seq_len: 0.2,
        rate_scale: Some(2.0),
        key_encoding: Some("AKF_ConstantKeyLerp"),
        trans_fmt: Some("ACF_IntervalFixed32NoW"),
        rot_fmt: Some("ACF_PolarEncoded32"),
        offsets: &offsets,
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &stream,
        trailing_bytes: &[],
    });

    let bones = vec!["ToyRoot".to_string(), "ToyChild".to_string()];
    let seq = decode_anim_sequence(&pkg, 1, &bones).expect("decode succeeds");
    assert_eq!(seq.name, "ToyClip");
    assert_eq!(seq.frame_count, 3);
    assert!((seq.frame_rate - 30.0).abs() < 1e-4, "rate={}", seq.frame_rate);
    assert_eq!(seq.keys.len(), 6);

    // Frame 1 (midpoint) of child translation should interpolate to [11, 18, 33].
    let mid_child = seq.key(1, 1, 2).unwrap();
    assert!(vec3_err(mid_child.translation, [11.0, 18.0, 33.0]) < 1e-3);

    // Verify AnimSet::bind produces exact BoneTransform rotations for root (not conjugated) and child (conjugated).
    let set = AnimSet {
        version: 0,
        track_bones: bones,
        sequences: vec![seq],
        ignored_chunks: Vec::new(),
    };
    let mesh = SkeletalMesh::new(
        vec![
            Bone::new("ToyRoot", None, BoneTransform::IDENTITY),
            Bone::new("ToyChild", Some(0), BoneTransform::IDENTITY),
        ],
        vec![SkinVertex::new(
            [0.0; 3],
            [0.0; 2],
            0,
            vec![Influence::new(0, 1.0)],
        )],
        vec![0, 0, 0],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat0".into()],
    );
    let bound = set.bind(0, &mesh).expect("bind succeeds");
    let root_f0 = bound.tracks[0].as_ref().unwrap()[0];
    assert!(quat_angular_err(root_f0.rotation, [0.0, 0.0, 0.6, 0.8]) < 1e-5);
    assert!(root_f0.rotation[2] > 0.5, "root must stay +0.6, got {:?}", root_f0.rotation);

    let child_f2 = bound.tracks[1].as_ref().unwrap()[2];
    assert!(quat_angular_err(child_f2.rotation, [0.0, 0.0, 0.6, 0.8]) < 3e-3);
    assert!(
        child_f2.rotation[2] > 0.5,
        "child bound rotation must stay +0.6 after bind conjugation, got {:?}",
        child_f2.rotation
    );
}

#[test]
fn decodes_per_track_compression_with_partial_masks_polar48_and_u16_timetables() {
    // 300 frames (> 255 -> u16 time table!), 2 tracks:
    // Track 0: trans = -1 (identity), rot = PolarEncoded48 (fmt=10) with 3 keys + u16 time table (odd nkeys tests 4B align!)
    // Track 1: trans = IntervalFixed32NoW (fmt=3) mask=0b101 (X+Z), 2 keys + u16 time table; rot = Float96NoW (fmt=1) mask=0b111, 1 key
    let mut stream = Vec::new();
    let r0_off = stream.len() as i32;
    let hdr_r0: u32 = (10u32 << 28) | (1u32 << 27) | (7u32 << 24) | 3;
    stream.extend_from_slice(&hdr_r0.to_le_bytes());
    let q0 = [0.0, 0.0, 0.0, 1.0];
    let q1 = [0.5, -0.5, 0.5, 0.5];
    let q2 = [0.0, 0.0, 0.6, 0.8];
    stream.extend_from_slice(&encode_polar48(q0));
    stream.extend_from_slice(&encode_polar48(q1));
    stream.extend_from_slice(&encode_polar48(q2));
    // 4 + 18 = 22 -> align4 to 24 before time table!
    stream.extend_from_slice(&[0u8; 2]);
    for t in [0u16, 150, 299] {
        stream.extend_from_slice(&t.to_le_bytes());
    }
    // 24 + 6 = 30 -> align4 to 32!
    stream.extend_from_slice(&[0u8; 2]);

    let t1_off = stream.len() as i32;
    let hdr_t1: u32 = (3u32 << 28) | (1u32 << 27) | (5u32 << 24) | 2;
    stream.extend_from_slice(&hdr_t1.to_le_bytes());
    // Interleaved X (origin=5, extent=1), Z (origin=-3, extent=2)
    for f in [5.0f32, 1.0, -3.0, 2.0] {
        stream.extend_from_slice(&f.to_le_bytes());
    }
    let pk0: u32 = 511 | (1023 << 10) | (1023 << 21); // X=5, Y=0, Z=-3
    let pk1: u32 = 1022 | (1023 << 10) | (2046 << 21); // X=6, Y=0, Z=-1
    stream.extend_from_slice(&pk0.to_le_bytes());
    stream.extend_from_slice(&pk1.to_le_bytes());
    for t in [0u16, 299] {
        stream.extend_from_slice(&t.to_le_bytes());
    }

    let r1_off = stream.len() as i32;
    let hdr_r1: u32 = (1u32 << 28) | (7u32 << 24) | 1;
    stream.extend_from_slice(&hdr_r1.to_le_bytes());
    for f in [0.0f32, 0.0, 0.0] {
        stream.extend_from_slice(&f.to_le_bytes());
    }

    let offsets = [-1, r0_off, t1_off, r1_off];
    let pkg = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "LongPerTrack",
        num_frames: 300,
        seq_len: 10.0,
        rate_scale: None,
        key_encoding: Some("AKF_PerTrackCompression"),
        trans_fmt: Some("ACF_Identity"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &offsets,
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &stream,
        trailing_bytes: &[],
    });

    let bones = vec!["ToyRoot".to_string(), "ToyChild".to_string()];
    let seq = decode_anim_sequence(&pkg, 1, &bones).expect("decode per-track succeeds");
    assert_eq!(seq.frame_count, 300);
    assert!(quat_angular_err(seq.key(150, 0, 2).unwrap().rotation, [0.5, -0.5, 0.5, 0.5]) < 2e-4);
    assert!(vec3_err(seq.key(0, 1, 2).unwrap().translation, [5.0, 0.0, -3.0]) < 1e-4);
    assert!(vec3_err(seq.key(299, 1, 2).unwrap().translation, [6.0, 0.0, -1.0]) < 1e-4);
}

#[test]
fn decodes_remaining_standard_formats_and_variable_key_lerp_and_raw_data() {
    // 1. ACF_None + ACF_Fixed48NoW + AKF_VariableKeyLerp
    let mut stream = Vec::new();
    // Track 0 trans (2 ACF_None keys = 24B) + u8 time table [0, 3] (2B -> pad 4B = 28B)
    for f in [0.0f32, 0.0, 0.0, 4.0, 8.0, 12.0] {
        stream.extend_from_slice(&f.to_le_bytes());
    }
    stream.extend_from_slice(&[0u8, 3u8, 0, 0]);
    let rot_off = stream.len() as i32;
    // Track 0 rot (2 ACF_Fixed48NoW keys = 12B) + u8 time table [0, 3] (2B -> pad 4B = 16B)
    for u in [32767u16, 32767, 32767, 32767, 32767, 13107] {
        stream.extend_from_slice(&u.to_le_bytes());
    }
    stream.extend_from_slice(&[0u8, 3u8, 0, 0]);
    let offsets = [0, 2, rot_off, 2];
    let pkg = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "VarLerp",
        num_frames: 4,
        seq_len: 0.4,
        rate_scale: None,
        key_encoding: Some("AKF_VariableKeyLerp"),
        trans_fmt: Some("ACF_None"),
        rot_fmt: Some("ACF_Fixed48NoW"),
        offsets: &offsets,
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &stream,
        trailing_bytes: &[],
    });
    let bones = vec!["ToyRoot".to_string()];
    let seq = decode_anim_sequence(&pkg, 1, &bones).expect("VariableKeyLerp Fixed48NoW");
    assert!(vec3_err(seq.key(1, 0, 1).unwrap().translation, [4.0 / 3.0, 8.0 / 3.0, 4.0]) < 1e-4);
    assert!((quat_len(seq.key(3, 0, 1).unwrap().rotation) - 1.0).abs() < 1e-5);

    // 2. ACF_Fixed32NoW & ACF_Float32NoW & ACF_Identity
    let q_f32 = unpack_fixed32_quat((1023 << 21) | (1023 << 10) | 511);
    assert!(quat_angular_err(q_f32, [0.0, 0.0, 0.0, 1.0]) < 1e-5);
    let q_fl32 = unpack_float32_quat(0);
    assert!(quat_angular_err(q_fl32, [0.0, 0.0, 0.0, 1.0]) < 1e-5);

    // 3. RawAnimationData fallback when CompressedByteStream is empty
    let mut raw = Vec::new();
    raw.extend_from_slice(&1i32.to_le_bytes()); // 1 pos key
    for f in [7.0f32, -2.0, 4.0] {
        raw.extend_from_slice(&f.to_le_bytes());
    }
    raw.extend_from_slice(&1i32.to_le_bytes()); // 1 rot key
    for f in [0.0f32, 0.0, 0.6, 0.8] {
        raw.extend_from_slice(&f.to_le_bytes());
    }
    let raw_pkg = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "RawOnly",
        num_frames: 2,
        seq_len: 0.1,
        rate_scale: None,
        key_encoding: None,
        trans_fmt: None,
        rot_fmt: None,
        offsets: &[],
        raw_tracks_bytes: &raw,
        raw_track_count: 1,
        stream: &[],
        trailing_bytes: &[],
    });
    let raw_seq = decode_anim_sequence(&raw_pkg, 1, &bones).expect("raw track decode");
    assert_eq!(raw_seq.key(0, 0, 1).unwrap().translation, [7.0, -2.0, 4.0]);
    assert!(quat_angular_err(raw_seq.key(1, 0, 1).unwrap().rotation, [0.0, 0.0, 0.6, 0.8]) < 1e-5);
}

#[test]
fn load_anim_set_reads_track_bones_and_sequences() {
    let mut pb = PackageBuilder::new_empty();
    let cls_set = pb.add_import("Core", "Class", 0, "AnimSet");
    let cls_seq = pb.add_import("Core", "Class", 0, "AnimSequence");
    let pkg_cls = pb.add_import("Core", "Class", 0, "Package");
    let group_ref = pb.add_export(pkg_cls, "ToyGroup", Vec::new());

    // Build AnimSequence export (export 2)
    let mut stream = Vec::new();
    let hdr_r: u32 = (9u32 << 28) | (7u32 << 24) | 1;
    stream.extend_from_slice(&hdr_r.to_le_bytes());
    stream.extend_from_slice(&encode_polar32([0.0, 0.0, 0.0, 1.0]).to_le_bytes());
    let mut seq_payload = vec![0u8; ANIM_PROPERTY_OFFSET];
    seq_payload.extend_from_slice(&pb.name_tag("SequenceName", "ToyIdle"));
    seq_payload.extend_from_slice(&pb.int_tag("NumFrames", 2));
    seq_payload.extend_from_slice(&pb.float_tag("SequenceLength", 0.1));
    seq_payload.extend_from_slice(&push_enum_tag(
        &mut pb,
        "KeyEncodingFormat",
        "AnimationKeyFormat",
        "AKF_PerTrackCompression",
    ));
    seq_payload.extend_from_slice(&push_int_array_tag(
        &mut pb,
        "CompressedTrackOffsets",
        &[-1, 0],
    ));
    seq_payload.extend_from_slice(&pb.fname("None", 0));
    seq_payload.extend_from_slice(&0i32.to_le_bytes());
    seq_payload.extend_from_slice(&(stream.len() as i32).to_le_bytes());
    seq_payload.extend_from_slice(&stream);
    let seq_ref = pb.add_export(cls_seq, "AnimSequence_0", seq_payload);

    // Build AnimSet export (export 3) under ToyGroup
    let mut set_payload = vec![0u8; ANIM_PROPERTY_OFFSET];
    set_payload.extend_from_slice(&push_name_array_tag(
        &mut pb,
        "TrackBoneNames",
        &["ToyRoot"],
    ));
    set_payload.extend_from_slice(&push_obj_array_tag(&mut pb, "Sequences", &[seq_ref]));
    set_payload.extend_from_slice(&pb.fname("None", 0));
    let mut set_exp = Export::new(cls_set, "ToySet", set_payload);
    set_exp.outer = group_ref;
    pb.add_export_with(set_exp);

    let pkg = Package::from_decoded(std::path::PathBuf::new(), "SynthSetPkg".into(), pb.build())
        .expect("build pkg");
    let anim_set = load_anim_set(&pkg, "ToyGroup.ToySet").expect("load_anim_set");
    assert_eq!(anim_set.track_bones, vec!["ToyRoot".to_string()]);
    assert_eq!(anim_set.sequences.len(), 1);
    assert_eq!(anim_set.sequences[0].name, "ToyIdle");
    assert!(matches!(
        load_anim_set(&pkg, "ToyGroup.Missing"),
        Err(AnimSeqError::AnimSetNotFound(_))
    ));
}

#[test]
fn rejects_malformed_and_truncated_streams_without_panicking() {
    let bones = vec!["ToyRoot".to_string()];

    // 1. Trailing bytes after CompressedByteStream
    let pkg_trailing = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "BadTail",
        num_frames: 2,
        seq_len: 0.1,
        rate_scale: None,
        key_encoding: Some("AKF_PerTrackCompression"),
        trans_fmt: Some("ACF_Identity"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &[-1, -1],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &[],
        trailing_bytes: &[0xDE, 0xAD],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_trailing, 1, &bones),
        Err(AnimSeqError::TrailingBytes { leftover: 2, .. })
    ));

    // 2. Invalid export index (0 and out-of-range)
    assert!(matches!(
        decode_anim_sequence(&pkg_trailing, 0, &bones),
        Err(AnimSeqError::InvalidExportIndex(0))
    ));
    assert!(matches!(
        decode_anim_sequence(&pkg_trailing, 99, &bones),
        Err(AnimSeqError::InvalidExportIndex(99))
    ));

    // 3. Truncated per-track payload
    let trunc_stream = [0x01u8, 0x00, 0x00, 0x97, 0x11, 0x22]; // claims 1 Polar32 key (needs 4B), only 2B
    let pkg_trunc = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "Trunc",
        num_frames: 2,
        seq_len: 0.1,
        rate_scale: None,
        key_encoding: Some("AKF_PerTrackCompression"),
        trans_fmt: Some("ACF_Identity"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &[-1, 0],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &trunc_stream,
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_trunc, 1, &bones),
        Err(AnimSeqError::TruncatedStream { .. })
    ));

    // 4. Unsupported compression format (ACF_Delta40NoW)
    let pkg_delta = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "Delta",
        num_frames: 2,
        seq_len: 0.1,
        rate_scale: None,
        key_encoding: Some("AKF_ConstantKeyLerp"),
        trans_fmt: Some("ACF_None"),
        rot_fmt: Some("ACF_Delta40NoW"),
        offsets: &[-1, 0, 0, 2],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &[0u8; 16],
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_delta, 1, &bones),
        Err(AnimSeqError::UnsupportedFormat(_))
    ));

    // 5. Non-positive NumFrames
    let pkg_zero_frames = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "Zero",
        num_frames: 0,
        seq_len: 0.1,
        rate_scale: None,
        key_encoding: None,
        trans_fmt: None,
        rot_fmt: None,
        offsets: &[],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &[],
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_zero_frames, 1, &bones),
        Err(AnimSeqError::InvalidMetadata(_))
    ));

    // 6. PolarEncoded48 out-of-range ring (> 16383)
    assert!(matches!(
        decode_polar48(&[0, 0, 0xFF, 0xFF, 0xFF, 0x1F], 0),
        Err(AnimSeqError::MalformedTrackData { .. })
    ));
}

#[test]
#[ignore = "needs installed Borderlands 2 CookedPCConsole packages"]
fn installed_bl2_siren_hands_and_packages_decode_cleanly() {
    let cooked = Path::new(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    );
    if !cooked.is_dir() {
        panic!("BL2 CookedPCConsole directory not found at {}", cooked.display());
    }

    // 1. Load all 9 Maya first-person hands AnimSets via load_siren_hands_anim_sets
    let hands_sets = load_siren_hands_anim_sets(cooked).expect("load_siren_hands_anim_sets");
    assert_eq!(hands_sets.len(), SIREN_HANDS_ANIM_SETS.len());

    // Decode Char_Siren.Hands_Siren natively and verify every clip in every hands AnimSet binds cleanly!
    let siren_pkg = Package::load(&cooked.join(SIREN_STREAMING_PACKAGE)).expect("load siren pkg");
    let hands_mesh_ref = siren_pkg
        .find_export("Char_Siren.Hands_Siren")
        .expect("find_export")
        .expect("Hands_Siren export present");
    let hands_mesh = crate::skeletal_lods::lod0_to_skeletal_mesh(&siren_pkg, hands_mesh_ref)
        .expect("lod0_to_skeletal_mesh Hands_Siren")
        .mesh;
    assert_eq!(hands_mesh.bones.len(), 47);

    let mut total_hands_seqs = 0usize;
    let mut found_phaselock_lift = false;
    for (set_path, anim_set) in &hands_sets {
        assert_eq!(
            anim_set.track_bones.len(),
            47,
            "{set_path} expected 47 hand tracks"
        );
        assert!(!anim_set.sequences.is_empty(), "{set_path} has no sequences");
        for (idx, seq) in anim_set.sequences.iter().enumerate() {
            total_hands_seqs += 1;
            assert!(seq.frame_count > 0, "{set_path}.{} empty frames", seq.name);
            assert!(
                seq.frame_rate.is_finite() && seq.frame_rate > 0.0,
                "{set_path}.{} bad rate {}",
                seq.name,
                seq.frame_rate
            );
            assert_eq!(seq.keys.len(), seq.frame_count * anim_set.track_bones.len());
            for k in &seq.keys {
                assert!(all_finite_3(k.translation), "NaN translation in {set_path}.{}", seq.name);
                assert!(
                    k.rotation.iter().all(|c| c.is_finite()),
                    "NaN rotation in {set_path}.{}",
                    seq.name
                );
                let len = quat_len(k.rotation);
                assert!(
                    (len - 1.0).abs() < 1e-3,
                    "non-unit quat (len={len}) in {set_path}.{}",
                    seq.name
                );
            }
            let bound = anim_set
                .bind(idx, &hands_mesh)
                .unwrap_or_else(|e| panic!("bind failed for {set_path}.{}: {e}", seq.name));
            assert_eq!(bound.frame_count, seq.frame_count);
            if set_path == "Anim_Siren.Siren_1st" && seq.name == "Phase_Lock_Lift" {
                found_phaselock_lift = true;
                assert_eq!(seq.frame_count, 26);
                assert!((seq.frame_rate - 30.0).abs() < 0.05);
            }
        }
        println!("  [OK] {set_path}: {} sequences decoded & bound to Hands_Siren", anim_set.sequences.len());
    }
    assert!(found_phaselock_lift, "Phase_Lock_Lift must be present in Anim_Siren.Siren_1st");
    println!("Total Siren hands sequences decoded & bound: {total_hands_seqs}");

    // 2. Verify EVERY AnimSet and AnimSequence in GD_Siren_Streaming_SF.upk, Startup.upk, and Sanctuary_Dynamic.upk!
    for pkg_name in [SIREN_STREAMING_PACKAGE, "Startup.upk", "Sanctuary_Dynamic.upk"] {
        let pkg = Package::load(&cooked.join(pkg_name)).expect("load pkg");
        let mut set_count = 0usize;
        let mut seq_count = 0usize;
        for i in 1..=(pkg.exports.len() as i32) {
            if export_class_name(&pkg, i).unwrap_or_default() == "AnimSet" {
                let p = pkg.path_of(i).expect("path_of");
                let set = load_anim_set(&pkg, &p)
                    .unwrap_or_else(|e| panic!("load_anim_set({pkg_name}, {p}) failed: {e}"));
                set_count += 1;
                seq_count += set.sequences.len();
            }
        }
        println!("  [OK] {pkg_name}: {set_count} AnimSets, {seq_count} AnimSequences decoded with exact byte exhaustion");
        assert!(set_count > 0 && seq_count > 0);
    }
}

#[test]
fn sample_time_table_clamps_frames_above_u16_max_without_wrapping() {
    let times = [0u16, 10, 100];
    // Frames past u16::MAX (65_536) must hold the final key, never wrap to frame 0.
    assert_eq!(sample_time_table(&times, 65_536), (2, 2, 0.0));
    assert_eq!(sample_time_table(&times, 70_000), (2, 2, 0.0));
    assert_eq!(sample_time_table(&times, 5), (0, 1, 0.5));
}

#[test]
fn decode_uniform_rotation_identity_single_key_does_not_read_stream() {
    let (keys, times, end) =
        decode_uniform_rotation_track(&[], 0, 1, CompressionFormat::Identity, false, 1, 0)
            .expect("single-key Identity track must succeed with empty stream");
    assert_eq!(keys, vec![[0.0, 0.0, 0.0, 1.0]]);
    assert!(times.is_none());
    assert_eq!(end, 0);
}
