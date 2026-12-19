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

fn ref_decode_polar32(packed: u32) -> [f32; 4] {
    let sx = if ((packed >> 31) & 1) != 0 { 1.0 } else { -1.0 };
    let sy = if ((packed >> 30) & 1) != 0 { 1.0 } else { -1.0 };
    let sz = if ((packed >> 29) & 1) != 0 { 1.0 } else { -1.0 };
    let b18 = (packed >> 11) & 0x3_FFFF;
    let b11 = packed & 0x7FF;
    let ring = isqrt_u32(b18);
    let rem = b18 - ring * ring;
    let theta = (f64::from(ring) / 511.0) * POLAR_HALF_PI;
    let phi = if ring > 0 {
        (f64::from(rem) / f64::from(2 * ring)) * POLAR_HALF_PI
    } else {
        0.0
    };
    let uw = f64::from(b11) / 2047.0;
    let w = 1.0 - uw * uw;
    let rad = sqrt_f64((1.0 - w * w).max(0.0));
    let st = sin_f64(theta);
    let ct = cos_f64(theta);
    normalize_quat_f64([
        sx * rad * st * cos_f64(phi),
        sy * rad * st * sin_f64(phi),
        sz * rad * ct,
        w,
    ])
}

fn ref_decode_polar48(bytes: &[u8]) -> [f32; 4] {
    let b16 = u16::from_le_bytes([bytes[0], bytes[1]]);
    let hi = u32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
    let sx = if ((hi >> 31) & 1) != 0 { 1.0 } else { -1.0 };
    let sy = if ((hi >> 30) & 1) != 0 { 1.0 } else { -1.0 };
    let sz = if ((hi >> 29) & 1) != 0 { 1.0 } else { -1.0 };
    let idx = hi & 0x1FFF_FFFF;
    let ring = isqrt_u32(idx);
    let rem = idx - ring * ring;
    let theta = (f64::from(ring) / 16383.0) * POLAR_HALF_PI;
    let phi = if ring > 0 {
        (f64::from(rem) / f64::from(2 * ring)) * POLAR_HALF_PI
    } else {
        0.0
    };
    let uw = f64::from(b16) / 65535.0;
    let w = 1.0 - uw * uw;
    let rad = sqrt_f64((1.0 - w * w).max(0.0));
    let st = sin_f64(theta);
    let ct = cos_f64(theta);
    normalize_quat_f64([
        sx * rad * st * cos_f64(phi),
        sy * rad * st * sin_f64(phi),
        sz * rad * ct,
        w,
    ])
}

fn ref_slerp_quat(a: [f32; 4], b: [f32; 4], t: f64) -> [f32; 4] {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let qa = [
        f64::from(a[0]),
        f64::from(a[1]),
        f64::from(a[2]),
        f64::from(a[3]),
    ];
    let mut qb = [
        f64::from(b[0]),
        f64::from(b[1]),
        f64::from(b[2]),
        f64::from(b[3]),
    ];
    let mut dot = qa[0] * qb[0] + qa[1] * qb[1] + qa[2] * qb[2] + qa[3] * qb[3];
    if dot < 0.0 {
        dot = -dot;
        for c in &mut qb {
            *c = -*c;
        }
    }
    if dot > 0.9995 {
        let inv = 1.0 - t;
        return normalize_quat_f64([
            qa[0] * inv + qb[0] * t,
            qa[1] * inv + qb[1] * t,
            qa[2] * inv + qb[2] * t,
            qa[3] * inv + qb[3] * t,
        ]);
    }
    let theta = acos_f64(dot.clamp(-1.0, 1.0));
    let sin_theta = sin_f64(theta);
    if sin_theta.abs() <= 1e-12 {
        return a;
    }
    let s0 = sin_f64((1.0 - t) * theta) / sin_theta;
    let s1 = sin_f64(t * theta) / sin_theta;
    normalize_quat_f64([
        qa[0] * s0 + qb[0] * s1,
        qa[1] * s0 + qb[1] * s1,
        qa[2] * s0 + qb[2] * s1,
        qa[3] * s0 + qb[3] * s1,
    ])
}

#[test]
fn polar_slerp_and_direct_resampling_match_reference_bit_for_bit() {
    // 1. PolarEncoded32 bit-for-bit check across all 8 sign octants, zero/max b11, and boundary rings.
    for signs in 0u32..8 {
        for b11 in [0u32, 1, 511, 1024, 2047] {
            for ring in [0u32, 1, 17, 255, 511] {
                let rems: &[u32] = if ring == 0 {
                    &[0]
                } else {
                    &[0, 1, ring, 2 * ring]
                };
                for &rem in rems {
                    let b18 = ring * ring + rem;
                    if b18 > 0x3_FFFF {
                        continue;
                    }
                    let packed = (signs << 29) | (b18 << 11) | b11;
                    let got = decode_polar32(packed);
                    let expected = ref_decode_polar32(packed);
                    assert_eq!(
                        got.map(f32::to_bits),
                        expected.map(f32::to_bits),
                        "polar32 bit mismatch for packed={packed:#010x}: got {got:?} vs {expected:?}"
                    );
                }
            }
        }
    }

    // 2. PolarEncoded48 bit-for-bit check across sign octants, zero/max b16, and boundary rings.
    for signs in 0u32..8 {
        for b16 in [0u16, 1, 32767, 65535] {
            for ring in [0u32, 1, 500, 16383] {
                let rems: &[u32] = if ring == 0 {
                    &[0]
                } else {
                    &[0, 1, ring, 2 * ring]
                };
                for &rem in rems {
                    let idx = ring * ring + rem;
                    let hi = (signs << 29) | (idx & 0x1FFF_FFFF);
                    let lo_b = b16.to_le_bytes();
                    let hi_b = hi.to_le_bytes();
                    let raw = [lo_b[0], lo_b[1], hi_b[0], hi_b[1], hi_b[2], hi_b[3]];
                    let got = decode_polar48(&raw, 0).expect("valid polar48");
                    let expected = ref_decode_polar48(&raw);
                    assert_eq!(
                        got.map(f32::to_bits),
                        expected.map(f32::to_bits),
                        "polar48 bit mismatch for ring={ring} rem={rem} b16={b16}: got {got:?} vs {expected:?}"
                    );
                }
            }
        }
    }

    // 3. Cached SlerpSpan / slerp_quat matches direct reference bit-for-bit.
    let pairs: [([f32; 4], [f32; 4]); 4] = [
        ([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.01, 0.99995]),   // linear threshold (> 0.9995)
        ([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.6, 0.8]),        // acute spherical
        ([0.0, 0.0, 0.6, 0.8], [0.0, 0.0, -0.6, -0.8]),      // antipodal / hemisphere flip
        ([0.5, -0.5, 0.5, 0.5], [-0.5, -0.5, -0.5, 0.5]),    // obtuse hemisphere flip
    ];
    for (a, b) in pairs {
        let span = SlerpSpan::new(a, b);
        for t in [0.0, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0] {
            let expected = ref_slerp_quat(a, b, t);
            assert_eq!(
                slerp_quat(a, b, t).map(f32::to_bits),
                expected.map(f32::to_bits),
                "slerp_quat mismatch for t={t:?}"
            );
            if t > 0.0 && t < 1.0 {
                assert_eq!(
                    span.sample(t).map(f32::to_bits),
                    expected.map(f32::to_bits),
                    "SlerpSpan mismatch for t={t:?}"
                );
            }
        }
    }

    // 4. Direct-to-out_keys resampling with monotonic cursor matches binary-search `sample_time_table`
    // bit-for-bit across duplicate timestamps, constant timestamps, and both root & non-root tracks.
    let pos_keys = [
        [0.0f32, 1.0, -2.0],
        [3.0, 4.0, 5.0],
        [6.0, -1.0, 2.0],
        [9.0, 2.0, -4.0],
        [12.0, 5.0, 8.0],
    ];
    let rot_keys = [
        [0.0f32, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.6, 0.8],
        [0.5, -0.5, 0.5, 0.5],
        [-0.5, 0.5, -0.5, 0.5],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let dup_times = [0u16, 4, 4, 9, 12];
    let frame_count = 15usize;
    let track_count = 2usize;
    let mut out = vec![
        RawKey {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
        };
        frame_count * track_count
    ];
    for track in 0..track_count {
        write_resampled_translations(&mut out, track, track_count, frame_count, &pos_keys, Some(&dup_times))
            .expect("resample pos");
        write_resampled_rotations(&mut out, track, track_count, frame_count, &rot_keys, Some(&dup_times))
            .expect("resample rot");
        for frame in 0..frame_count {
            let (i0, i1, alpha) = sample_time_table(&dup_times, frame);
            let exp_pos = lerp_vec3(pos_keys[i0], pos_keys[i1], alpha);
            let exp_rot_raw = ref_slerp_quat(rot_keys[i0], rot_keys[i1], alpha);
            let exp_rot = if track == 0 { exp_rot_raw } else { conjugate(exp_rot_raw) };
            let got = out[frame * track_count + track];
            assert_eq!(got.translation.map(f32::to_bits), exp_pos.map(f32::to_bits));
            assert_eq!(got.rotation.map(f32::to_bits), exp_rot.map(f32::to_bits));
        }
    }

    // Constant-timestamp edge case (`t_first == t_last == 3`).
    let const_pos = [[1.0f32, 2.0, 3.0], [4.0, 5.0, 6.0]];
    let const_rot = [[0.0f32, 0.0, 0.0, 1.0], [0.0, 0.0, 0.6, 0.8]];
    let const_ts = [3u16, 3];
    let mut out_c = vec![
        RawKey {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
        };
        6
    ];
    write_resampled_translations(&mut out_c, 0, 1, 6, &const_pos, Some(&const_ts)).unwrap();
    write_resampled_rotations(&mut out_c, 0, 1, 6, &const_rot, Some(&const_ts)).unwrap();
    for frame in 0..6 {
        let (i0, i1, alpha) = sample_time_table(&const_ts, frame);
        let exp_pos = lerp_vec3(const_pos[i0], const_pos[i1], alpha);
        let exp_rot = ref_slerp_quat(const_rot[i0], const_rot[i1], alpha);
        assert_eq!(out_c[frame].translation.map(f32::to_bits), exp_pos.map(f32::to_bits));
        assert_eq!(out_c[frame].rotation.map(f32::to_bits), exp_rot.map(f32::to_bits));
    }
}

fn build_seq_payload(pb: &mut PackageBuilder, spec: &SyntheticSeqSpec<'_>) -> Vec<u8> {
    let mut payload = vec![0u8; ANIM_PROPERTY_OFFSET];
    payload.extend_from_slice(&pb.name_tag("SequenceName", spec.seq_name));
    payload.extend_from_slice(&pb.int_tag("NumFrames", spec.num_frames));
    payload.extend_from_slice(&pb.float_tag("SequenceLength", spec.seq_len));
    if let Some(rs) = spec.rate_scale {
        payload.extend_from_slice(&pb.float_tag("RateScale", rs));
    }
    if let Some(ke) = spec.key_encoding {
        payload.extend_from_slice(&push_enum_tag(
            pb,
            "KeyEncodingFormat",
            "AnimationKeyFormat",
            ke,
        ));
    }
    if let Some(tf) = spec.trans_fmt {
        payload.extend_from_slice(&push_enum_tag(
            pb,
            "TranslationCompressionFormat",
            "AnimationCompressionFormat",
            tf,
        ));
    }
    if let Some(rf) = spec.rot_fmt {
        payload.extend_from_slice(&push_enum_tag(
            pb,
            "RotationCompressionFormat",
            "AnimationCompressionFormat",
            rf,
        ));
    }
    if !spec.offsets.is_empty() {
        payload.extend_from_slice(&push_int_array_tag(
            pb,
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
    payload
}

fn assert_anim_seq_bit_identical(a: &AnimSequence, b: &AnimSequence) {
    assert_eq!(a.name, b.name);
    assert_eq!(a.group, b.group);
    assert_eq!(a.frame_rate.to_bits(), b.frame_rate.to_bits());
    assert_eq!(a.frame_count, b.frame_count);
    assert_eq!(a.track_time.to_bits(), b.track_time.to_bits());
    assert_eq!(a.keys.len(), b.keys.len());
    for (i, (ka, kb)) in a.keys.iter().zip(&b.keys).enumerate() {
        assert_eq!(
            ka.translation.map(f32::to_bits),
            kb.translation.map(f32::to_bits),
            "key {i} translation bits differ in {}",
            a.name
        );
        assert_eq!(
            ka.rotation.map(f32::to_bits),
            kb.rotation.map(f32::to_bits),
            "key {i} rotation bits differ in {}",
            a.name
        );
    }
}

fn assert_anim_result_bit_identical(
    a: &Result<AnimSequence, AnimSeqError>,
    b: &Result<AnimSequence, AnimSeqError>,
) {
    match (a, b) {
        (Ok(sa), Ok(sb)) => assert_anim_seq_bit_identical(sa, sb),
        (Err(ea), Err(eb)) => assert_eq!(ea, eb),
        (lhs, rhs) => panic!("result mismatch: parallel={lhs:?} vs sequential={rhs:?}"),
    }
}

#[test]
fn decode_anim_sequences_parallel_matches_sequential_bit_for_bit_including_mixed_errors() {
    let mut pb = PackageBuilder::new_empty();
    let cls_set = pb.add_import("Core", "Class", 0, "AnimSet");
    let cls_seq = pb.add_import("Core", "Class", 0, "AnimSequence");
    let cls_mesh = pb.add_import("Core", "Class", 0, "StaticMesh");
    let pkg_cls = pb.add_import("Core", "Class", 0, "Package");
    let group_ref = pb.add_export(pkg_cls, "ToyBatchGroup", Vec::new());

    let bones = vec![
        "ToyRoot".to_string(),
        "ToySpine".to_string(),
        "ToyHand".to_string(),
    ];

    // Export A: ConstantKeyLerp + IntervalFixed32NoW trans + PolarEncoded32 rot (7 frames, 3 tracks)
    let mut s_a = Vec::new();
    for f in [1.0f32, -2.0, 3.0] {
        s_a.extend_from_slice(&f.to_le_bytes());
    }
    for f in [0.0f32, 0.0, -0.6] {
        s_a.extend_from_slice(&f.to_le_bytes());
    }
    let a_t1 = s_a.len() as i32;
    for f in [10.0f32, 20.0, 30.0, 2.0, 4.0, 6.0] {
        s_a.extend_from_slice(&f.to_le_bytes());
    }
    for pk in [511u32 | (1023 << 10) | (1023 << 21), 1022 | (2046 << 21)] {
        s_a.extend_from_slice(&pk.to_le_bytes());
    }
    let a_r1 = s_a.len() as i32;
    for q in [[0.0, 0.0, 0.0, 1.0], [0.5, -0.5, 0.5, 0.5], [0.0, 0.0, 0.6, 0.8]] {
        s_a.extend_from_slice(&encode_polar32(q).to_le_bytes());
    }
    let off_a = [0, 1, 12, 1, a_t1, 2, a_r1, 3, -1, 0, -1, 0];
    let p_a = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_ConstPolar32",
            num_frames: 7,
            seq_len: 0.35,
            rate_scale: Some(1.5),
            key_encoding: Some("AKF_ConstantKeyLerp"),
            trans_fmt: Some("ACF_IntervalFixed32NoW"),
            rot_fmt: Some("ACF_PolarEncoded32"),
            offsets: &off_a,
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &s_a,
            trailing_bytes: &[],
        },
    );
    let exp_a = pb.add_export(cls_seq, "SeqA", p_a) as usize;

    // Export B: VariableKeyLerp + ACF_None trans + ACF_Fixed48NoW rot with u8 time tables (12 frames)
    let mut s_b = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 3.0, 6.0, 9.0, 12.0, 15.0, 18.0] {
        s_b.extend_from_slice(&f.to_le_bytes());
    }
    s_b.extend_from_slice(&[0u8, 5, 11, 0]);
    let b_r0 = s_b.len() as i32;
    for u in [32767u16, 32767, 32767, 32767, 32767, 13107, 45000, 32767, 32767] {
        s_b.extend_from_slice(&u.to_le_bytes());
    }
    s_b.extend_from_slice(&[0u8, 0]); // pad 18 -> 20 before time table
    s_b.extend_from_slice(&[0u8, 6, 11, 0]);
    let off_b = [0, 3, b_r0, 3, -1, 0, -1, 0, -1, 0, -1, 0];
    let p_b = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_VarFixed48",
            num_frames: 12,
            seq_len: 0.4,
            rate_scale: None,
            key_encoding: Some("AKF_VariableKeyLerp"),
            trans_fmt: Some("ACF_None"),
            rot_fmt: Some("ACF_Fixed48NoW"),
            offsets: &off_b,
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &s_b,
            trailing_bytes: &[],
        },
    );
    let exp_b = pb.add_export(cls_seq, "SeqB", p_b) as usize;

    // Export C: PerTrackCompression + partial-mask Float96 + PolarEncoded48 + u16 time tables (270 frames)
    let mut s_c = Vec::new();
    let c_r0 = s_c.len() as i32;
    let hdr_c_r0: u32 = (10u32 << 28) | (1u32 << 27) | (7u32 << 24) | 3;
    s_c.extend_from_slice(&hdr_c_r0.to_le_bytes());
    for q in [[0.0, 0.0, 0.0, 1.0], [0.5, -0.5, 0.5, 0.5], [0.0, 0.0, 0.6, 0.8]] {
        s_c.extend_from_slice(&encode_polar48(q));
    }
    s_c.extend_from_slice(&[0u8; 2]); // 4+18=22 -> 24
    for t in [0u16, 120, 269] {
        s_c.extend_from_slice(&t.to_le_bytes());
    }
    s_c.extend_from_slice(&[0u8; 2]); // 24+6=30 -> 32
    let c_t1 = s_c.len() as i32;
    let hdr_c_t1: u32 = (1u32 << 28) | (1u32 << 27) | (0b101u32 << 24) | 2;
    s_c.extend_from_slice(&hdr_c_t1.to_le_bytes());
    for f in [2.5f32, -1.5, 7.5, 4.5] {
        s_c.extend_from_slice(&f.to_le_bytes());
    }
    for t in [0u16, 269] {
        s_c.extend_from_slice(&t.to_le_bytes());
    }
    let c_r2 = s_c.len() as i32;
    let hdr_c_r2: u32 = (2u32 << 28) | (0b010u32 << 24) | 2; // Fixed48NoW mask=Y only
    s_c.extend_from_slice(&hdr_c_r2.to_le_bytes());
    for u in [32767u16, 16384] {
        s_c.extend_from_slice(&u.to_le_bytes());
    }
    let off_c = [-1, c_r0, c_t1, -1, -1, c_r2];
    let p_c = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_PerTrackPolar48",
            num_frames: 270,
            seq_len: 9.0,
            rate_scale: None,
            key_encoding: Some("AKF_PerTrackCompression"),
            trans_fmt: Some("ACF_Identity"),
            rot_fmt: Some("ACF_Identity"),
            offsets: &off_c,
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &s_c,
            trailing_bytes: &[],
        },
    );
    let exp_c = pb.add_export(cls_seq, "SeqC", p_c) as usize;

    // Export D: PerTrackCompression + partial-mask IntervalFixed32 + Fixed32NoW + Float32NoW (5 frames)
    let mut s_d = Vec::new();
    let d_t0 = s_d.len() as i32;
    let hdr_d_t0: u32 = (3u32 << 28) | (0b011u32 << 24) | 2; // X+Y
    s_d.extend_from_slice(&hdr_d_t0.to_le_bytes());
    for f in [1.0f32, 2.0, -3.0, 4.0] {
        s_d.extend_from_slice(&f.to_le_bytes());
    }
    for pk in [511u32 | (1023 << 10), 1022 | (2046 << 10)] {
        s_d.extend_from_slice(&pk.to_le_bytes());
    }
    let d_r0 = s_d.len() as i32;
    let hdr_d_r0: u32 = (4u32 << 28) | (7u32 << 24) | 2; // Fixed32NoW
    s_d.extend_from_slice(&hdr_d_r0.to_le_bytes());
    for pk in [(1023u32 << 21) | (1023 << 10) | 511, (1023 << 21) | (1023 << 10) | 767] {
        s_d.extend_from_slice(&pk.to_le_bytes());
    }
    let d_r1 = s_d.len() as i32;
    let hdr_d_r1: u32 = (5u32 << 28) | (7u32 << 24) | 2; // Float32NoW
    s_d.extend_from_slice(&hdr_d_r1.to_le_bytes());
    for pk in [0u32, 0u32] {
        s_d.extend_from_slice(&pk.to_le_bytes());
    }
    let off_d = [d_t0, d_r0, -1, d_r1, -1, -1];
    let p_d = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_PerTrackFixedFloat32",
            num_frames: 5,
            seq_len: 0.25,
            rate_scale: None,
            key_encoding: Some("AKF_PerTrackCompression"),
            trans_fmt: Some("ACF_Identity"),
            rot_fmt: Some("ACF_Identity"),
            offsets: &off_d,
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &s_d,
            trailing_bytes: &[],
        },
    );
    let exp_d = pb.add_export(cls_seq, "SeqD", p_d) as usize;

    // Export E: ConstantKeyLerp + Fixed48NoW trans + Float96NoW rot (4 frames)
    let mut s_e = Vec::new();
    for u in [32767u16, 32767, 32767, 49150, 16384, 32767] {
        s_e.extend_from_slice(&u.to_le_bytes());
    }
    let e_r0 = s_e.len() as i32;
    for f in [0.0f32, 0.0, 0.0, 0.0, 0.0, -0.6] {
        s_e.extend_from_slice(&f.to_le_bytes());
    }
    let off_e = [0, 2, e_r0, 2, -1, 0, -1, 0, -1, 0, -1, 0];
    let p_e = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_Fixed48Float96",
            num_frames: 4,
            seq_len: 0.2,
            rate_scale: None,
            key_encoding: Some("AKF_ConstantKeyLerp"),
            trans_fmt: Some("ACF_Fixed48NoW"),
            rot_fmt: Some("ACF_Float96NoW"),
            offsets: &off_e,
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &s_e,
            trailing_bytes: &[],
        },
    );
    let exp_e = pb.add_export(cls_seq, "SeqE", p_e) as usize;

    // Export F: RawAnimationData fallback (3 tracks, 4 frames)
    let mut raw_f = Vec::new();
    for t in 0..3 {
        raw_f.extend_from_slice(&2i32.to_le_bytes());
        for f in [t as f32, 0.0, 1.0, (t + 2) as f32, 2.0, -1.0] {
            raw_f.extend_from_slice(&f.to_le_bytes());
        }
        raw_f.extend_from_slice(&1i32.to_le_bytes());
        for f in [0.0f32, 0.0, 0.6, 0.8] {
            raw_f.extend_from_slice(&f.to_le_bytes());
        }
    }
    let p_f = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_RawTracks",
            num_frames: 4,
            seq_len: 0.2,
            rate_scale: None,
            key_encoding: None,
            trans_fmt: None,
            rot_fmt: None,
            offsets: &[],
            raw_tracks_bytes: &raw_f,
            raw_track_count: 3,
            stream: &[],
            trailing_bytes: &[],
        },
    );
    let exp_f = pb.add_export(cls_seq, "SeqF", p_f) as usize;

    // Export G: All-identity PerTrackCompression (6 frames)
    let off_g = [-1, -1, -1, -1, -1, -1];
    let p_g = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_AllIdentity",
            num_frames: 6,
            seq_len: 0.3,
            rate_scale: None,
            key_encoding: Some("AKF_PerTrackCompression"),
            trans_fmt: Some("ACF_Identity"),
            rot_fmt: Some("ACF_Identity"),
            offsets: &off_g,
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &[],
            trailing_bytes: &[],
        },
    );
    let exp_g = pb.add_export(cls_seq, "SeqG", p_g) as usize;

    // Export H: PerTrackCompression ACF_None full 16B quats (3 frames)
    let mut s_h = Vec::new();
    let hdr_h: u32 = (0u32 << 28) | (7u32 << 24) | 2;
    s_h.extend_from_slice(&hdr_h.to_le_bytes());
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.6, 0.8] {
        s_h.extend_from_slice(&f.to_le_bytes());
    }
    let off_h = [-1, 0, -1, -1, -1, -1];
    let p_h = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_PerTrackNoneQuat",
            num_frames: 3,
            seq_len: 0.15,
            rate_scale: None,
            key_encoding: Some("AKF_PerTrackCompression"),
            trans_fmt: Some("ACF_Identity"),
            rot_fmt: Some("ACF_Identity"),
            offsets: &off_h,
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &s_h,
            trailing_bytes: &[],
        },
    );
    let exp_h = pb.add_export(cls_seq, "SeqH", p_h) as usize;

    // Invalid exports for mixed-error verification:
    let exp_wrong_cls = pb.add_export(cls_mesh, "NotAnAnim", vec![0u8; 16]) as usize;
    let p_trunc = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_BadTrunc",
            num_frames: 3,
            seq_len: 0.1,
            rate_scale: None,
            key_encoding: Some("AKF_PerTrackCompression"),
            trans_fmt: Some("ACF_Identity"),
            rot_fmt: Some("ACF_Identity"),
            offsets: &[-1, 0, -1, -1, -1, -1],
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &[0x01, 0x00, 0x00, 0x97, 0xAA, 0xBB],
            trailing_bytes: &[],
        },
    );
    let exp_trunc = pb.add_export(cls_seq, "SeqBadTrunc", p_trunc) as usize;

    let p_trail = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_BadTail",
            num_frames: 2,
            seq_len: 0.1,
            rate_scale: None,
            key_encoding: Some("AKF_PerTrackCompression"),
            trans_fmt: Some("ACF_Identity"),
            rot_fmt: Some("ACF_Identity"),
            offsets: &[-1, -1, -1, -1, -1, -1],
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &[],
            trailing_bytes: &[0xCA, 0xFE, 0xBA],
        },
    );
    let exp_trail = pb.add_export(cls_seq, "SeqBadTail", p_trail) as usize;

    let p_delta = build_seq_payload(
        &mut pb,
        &SyntheticSeqSpec {
            seq_name: "Batch_BadDelta",
            num_frames: 2,
            seq_len: 0.1,
            rate_scale: None,
            key_encoding: Some("AKF_ConstantKeyLerp"),
            trans_fmt: Some("ACF_None"),
            rot_fmt: Some("ACF_Delta48NoW"),
            offsets: &[-1, 0, 0, 2, -1, 0, -1, 0, -1, 0, -1, 0],
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &[0u8; 16],
            trailing_bytes: &[],
        },
    );
    let exp_delta = pb.add_export(cls_seq, "SeqBadDelta", p_delta) as usize;

    // Valid AnimSet with 8 sequences (>= PARALLEL_ANIM_DECODE_MIN_EXPORTS)
    let valid_refs: Vec<i32> = [exp_a, exp_b, exp_c, exp_d, exp_e, exp_f, exp_g, exp_h]
        .into_iter()
        .map(|u| u as i32)
        .collect();
    let mut set_ok_payload = vec![0u8; ANIM_PROPERTY_OFFSET];
    set_ok_payload.extend_from_slice(&push_name_array_tag(
        &mut pb,
        "TrackBoneNames",
        &["ToyRoot", "ToySpine", "ToyHand"],
    ));
    set_ok_payload.extend_from_slice(&push_obj_array_tag(&mut pb, "Sequences", &valid_refs));
    set_ok_payload.extend_from_slice(&pb.fname("None", 0));
    let mut set_ok_exp = Export::new(cls_set, "ParallelValidSet", set_ok_payload);
    set_ok_exp.outer = group_ref;
    pb.add_export_with(set_ok_exp);

    // Mixed-error AnimSet (valid + trunc + trail) must deterministically return the first error (exp_trunc).
    let mixed_set_refs = [
        exp_a as i32,
        exp_b as i32,
        exp_trunc as i32,
        exp_c as i32,
        exp_trail as i32,
    ];
    let mut set_err_payload = vec![0u8; ANIM_PROPERTY_OFFSET];
    set_err_payload.extend_from_slice(&push_name_array_tag(
        &mut pb,
        "TrackBoneNames",
        &["ToyRoot", "ToySpine", "ToyHand"],
    ));
    set_err_payload.extend_from_slice(&push_obj_array_tag(&mut pb, "Sequences", &mixed_set_refs));
    set_err_payload.extend_from_slice(&pb.fname("None", 0));
    let mut set_err_exp = Export::new(cls_set, "ParallelErrSet", set_err_payload);
    set_err_exp.outer = group_ref;
    pb.add_export_with(set_err_exp);

    let pkg = Package::from_decoded(std::path::PathBuf::new(), "BatchPkg".into(), pb.build())
        .expect("valid batch synthetic package");

    // 1. Empty batch
    assert!(decode_anim_sequences_parallel(&pkg, &[], &bones).is_empty());

    // 2. Below parallel threshold (< 4): sequential path
    let small_batch = [exp_a, exp_wrong_cls, exp_c];
    assert!(small_batch.len() < PARALLEL_ANIM_DECODE_MIN_EXPORTS);
    let small_par = decode_anim_sequences_parallel(&pkg, &small_batch, &bones);
    assert_eq!(small_par.len(), small_batch.len());
    for (&exp_idx, par_res) in small_batch.iter().zip(&small_par) {
        let seq_res = decode_anim_sequence(&pkg, exp_idx, &bones);
        assert_anim_result_bit_identical(par_res, &seq_res);
    }

    // 3. Above parallel threshold (>= 4): mixed valid, invalid, out-of-range, zero, and duplicate indices
    let large_batch = [
        exp_a,
        exp_wrong_cls,
        exp_c,
        0,
        exp_b,
        exp_trunc,
        exp_d,
        exp_e,
        999,
        exp_f,
        exp_trail,
        exp_g,
        exp_delta,
        exp_h,
        exp_c, // duplicate export index in same batch
        exp_a,
    ];
    assert!(large_batch.len() >= PARALLEL_ANIM_DECODE_MIN_EXPORTS);
    let par_results = decode_anim_sequences_parallel(&pkg, &large_batch, &bones);
    assert_eq!(par_results.len(), large_batch.len());
    let mut ok_count = 0usize;
    let mut err_count = 0usize;
    for (&exp_idx, par_res) in large_batch.iter().zip(&par_results) {
        let seq_res = decode_anim_sequence(&pkg, exp_idx, &bones);
        assert_anim_result_bit_identical(par_res, &seq_res);
        if par_res.is_ok() {
            ok_count += 1;
        } else {
            err_count += 1;
        }
    }
    assert_eq!(ok_count, 10);
    assert_eq!(err_count, 6);

    // 4. load_anim_set exercises parallel decoding for 8 valid sequences and preserves exact order & bits.
    let anim_set = load_anim_set(&pkg, "ToyBatchGroup.ParallelValidSet")
        .expect("parallel load_anim_set succeeds");
    assert_eq!(anim_set.sequences.len(), 8);
    for (seq, &exp_ref) in anim_set.sequences.iter().zip(&valid_refs) {
        let expected = decode_anim_sequence(&pkg, exp_ref as usize, &bones).unwrap();
        assert_anim_seq_bit_identical(seq, &expected);
    }

    // 5. load_anim_set with multiple bad exports deterministically surfaces the first failing export's error.
    let err = load_anim_set(&pkg, "ToyBatchGroup.ParallelErrSet").unwrap_err();
    let expected_err = decode_anim_sequence(&pkg, exp_trunc, &bones).unwrap_err();
    assert_eq!(err, expected_err);
}

#[test]
fn strict_anim_track_bounds_checks_reject_truncated_and_corrupt_tracks() {
    let bones = vec!["ToyRoot".to_string()];

    // 1. Huge claimed key count on tiny stream must fail with TruncatedStream BEFORE allocation.
    for (trans_fmt, rot_fmt, offsets) in [
        ("ACF_Float96NoW", "ACF_Identity", [0, MAX_ANIM_FRAMES as i32, -1, 0]),
        ("ACF_Fixed48NoW", "ACF_Identity", [0, MAX_ANIM_FRAMES as i32, -1, 0]),
        ("ACF_IntervalFixed32NoW", "ACF_Identity", [0, MAX_ANIM_FRAMES as i32, -1, 0]),
        ("ACF_Identity", "ACF_Float96NoW", [-1, 0, 0, MAX_ANIM_FRAMES as i32]),
        ("ACF_Identity", "ACF_Fixed48NoW", [-1, 0, 0, MAX_ANIM_FRAMES as i32]),
        ("ACF_Identity", "ACF_Fixed32NoW", [-1, 0, 0, MAX_ANIM_FRAMES as i32]),
        ("ACF_Identity", "ACF_Float32NoW", [-1, 0, 0, MAX_ANIM_FRAMES as i32]),
        ("ACF_Identity", "ACF_PolarEncoded32", [-1, 0, 0, MAX_ANIM_FRAMES as i32]),
        ("ACF_Identity", "ACF_PolarEncoded48", [-1, 0, 0, MAX_ANIM_FRAMES as i32]),
    ] {
        let pkg = build_single_seq_pkg(&SyntheticSeqSpec {
            seq_name: "HugeClaim",
            num_frames: 4,
            seq_len: 0.2,
            rate_scale: None,
            key_encoding: Some("AKF_ConstantKeyLerp"),
            trans_fmt: Some(trans_fmt),
            rot_fmt: Some(rot_fmt),
            offsets: &offsets,
            raw_tracks_bytes: &[],
            raw_track_count: 0,
            stream: &[0u8; 24],
            trailing_bytes: &[],
        });
        assert!(
            matches!(
                decode_anim_sequence(&pkg, 1, &bones),
                Err(AnimSeqError::TruncatedStream { .. })
            ),
            "expected TruncatedStream for ({trans_fmt}, {rot_fmt})"
        );
    }

    // 2. Identity track with VariableKeyLerp time table on empty stream must reject TruncatedStream.
    let pkg_id_tt = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "IdentMissingTT",
        num_frames: 10,
        seq_len: 0.5,
        rate_scale: None,
        key_encoding: Some("AKF_VariableKeyLerp"),
        trans_fmt: Some("ACF_Identity"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &[0, 5, -1, 0],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &[],
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_id_tt, 1, &bones),
        Err(AnimSeqError::TruncatedStream { .. })
    ));

    // 3. Non-finite float inside compressed Float96NoW track is strictly refused.
    let mut nan_stream = Vec::new();
    for f in [1.0f32, f32::NAN, 0.0] {
        nan_stream.extend_from_slice(&f.to_le_bytes());
    }
    let pkg_nan = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "NanTrans",
        num_frames: 2,
        seq_len: 0.1,
        rate_scale: None,
        key_encoding: Some("AKF_ConstantKeyLerp"),
        trans_fmt: Some("ACF_Float96NoW"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &[0, 1, -1, 0],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &nan_stream,
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_nan, 1, &bones),
        Err(AnimSeqError::InvalidMetadata(_))
    ));

    // 4. Non-monotonic time table and out-of-range key time are strictly refused.
    let mut bad_tt = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 1.0, 2.0, 3.0] {
        bad_tt.extend_from_slice(&f.to_le_bytes());
    }
    bad_tt.extend_from_slice(&[3u8, 1u8, 0, 0]); // non-monotonic: 3 then 1
    let pkg_non_mono = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "NonMonoTT",
        num_frames: 5,
        seq_len: 0.25,
        rate_scale: None,
        key_encoding: Some("AKF_VariableKeyLerp"),
        trans_fmt: Some("ACF_None"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &[0, 2, -1, 0],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &bad_tt,
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_non_mono, 1, &bones),
        Err(AnimSeqError::MalformedTrackData { track: 0, .. })
    ));

    let mut oob_tt = bad_tt.clone();
    oob_tt[24] = 0;
    oob_tt[25] = 5; // >= frame_count (5)
    let pkg_oob_tt = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "OobTT",
        num_frames: 5,
        seq_len: 0.25,
        rate_scale: None,
        key_encoding: Some("AKF_VariableKeyLerp"),
        trans_fmt: Some("ACF_None"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &[0, 2, -1, 0],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &oob_tt,
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_oob_tt, 1, &bones),
        Err(AnimSeqError::MalformedTrackData { track: 0, .. })
    ));

    // 5. Unconsumed trailing bytes inside CompressedByteStream are refused.
    let mut leftover_stream = Vec::new();
    for f in [0.0f32, 0.0, 0.0] {
        leftover_stream.extend_from_slice(&f.to_le_bytes());
    }
    leftover_stream.extend_from_slice(&[0u8; 4]);
    let pkg_leftover = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "StreamLeftover",
        num_frames: 2,
        seq_len: 0.1,
        rate_scale: None,
        key_encoding: Some("AKF_ConstantKeyLerp"),
        trans_fmt: Some("ACF_None"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &[0, 1, -1, 0],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &leftover_stream,
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_leftover, 1, &bones),
        Err(AnimSeqError::TrailingBytes { leftover: 4, .. })
    ));

    // 6. Per-track partial-mask truncation (mask = 0b101 -> 8B/key, stream only has 6B after header).
    let mut pt_trunc = Vec::new();
    let hdr_pt: u32 = (1u32 << 28) | (0b101u32 << 24) | 2;
    pt_trunc.extend_from_slice(&hdr_pt.to_le_bytes());
    pt_trunc.extend_from_slice(&[0u8; 6]);
    let pkg_pt_trunc = build_single_seq_pkg(&SyntheticSeqSpec {
        seq_name: "PerTrackPartialTrunc",
        num_frames: 3,
        seq_len: 0.15,
        rate_scale: None,
        key_encoding: Some("AKF_PerTrackCompression"),
        trans_fmt: Some("ACF_Identity"),
        rot_fmt: Some("ACF_Identity"),
        offsets: &[0, -1],
        raw_tracks_bytes: &[],
        raw_track_count: 0,
        stream: &pt_trunc,
        trailing_bytes: &[],
    });
    assert!(matches!(
        decode_anim_sequence(&pkg_pt_trunc, 1, &bones),
        Err(AnimSeqError::TruncatedStream { .. })
    ));
}
