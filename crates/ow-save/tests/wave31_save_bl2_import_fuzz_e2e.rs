//! Wave 31B synthetic fuzz & boundary E2E test suite for `ow-save` (`bl2_sav`, `.owsv`, `.owpf`).
//! AI-assisted (Antigravity / swarm worker w31-ow-save-defs).
//!
//! 100% synthetic fixtures (`AGENTS.md` Rules 1 & 9): zero real save data, zero Gearbox payloads,
//! zero external dependencies. Exercises malformed, truncated, oversized, and mutated inputs across
//! SHA-1, LZO1X, WSG v2, binary Huffman, protobuf, `OWSV` v1, and `OWPF` v1 decoders, plus
//! Lv1–Lv80 Maya `.sav` -> `PlayerSaveGame` -> `.owsv` round-trips.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use ow_save::bl2_sav::{
    CharacterClass, MAX_HUFFMAN_DEPTH, MAX_HUFFMAN_NODES, MAX_PROTO_FIELDS,
    MAX_SAV_DECOMPRESSED_BYTES, SavImportError, WSG_MAGIC, WSG_VERSION, parse_bl2_sav_bytes, sha1,
};
use ow_save::model::{
    HOST_SESSION_MAGIC, HOST_SESSION_VERSION, MAX_LEVEL, MAX_SESSION_BYTES, MIN_LEVEL,
    PlayerSaveGame, SaveError, crc32_ieee, decode_host_session,
};
use ow_save::profile::{
    MAX_PROFILE_BYTES, PROFILE_MAGIC, PROFILE_VERSION, PlayerProfile, decode_profile,
    encode_profile, reconcile_profile_and_save,
};

// -------------------------------------------------------------------------------------------------
// Synthetic Encoding Helpers (clean-room, zero external crates)
// -------------------------------------------------------------------------------------------------

struct BitWriter {
    out: Vec<u8>,
    cur: u8,
    bits_used: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            cur: 0,
            bits_used: 0,
        }
    }

    fn push_bit(&mut self, bit: bool) {
        self.cur = (self.cur << 1) | u8::from(bit);
        self.bits_used += 1;
        if self.bits_used == 8 {
            self.out.push(self.cur);
            self.cur = 0;
            self.bits_used = 0;
        }
    }

    fn push_u8(&mut self, byte: u8) {
        for shift in (0..8).rev() {
            self.push_bit(((byte >> shift) & 1) != 0);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits_used > 0 {
            self.cur <<= 8 - self.bits_used;
            self.out.push(self.cur);
        }
        self.out
    }
}

#[derive(Debug, Clone)]
enum EncNode {
    Leaf(u8),
    Internal(Box<EncNode>, Box<EncNode>),
}

fn build_huffman_tree(data: &[u8]) -> EncNode {
    let mut freq = [0usize; 256];
    for &b in data {
        freq[usize::from(b)] += 1;
    }

    let mut nodes: Vec<EncNode> = Vec::new();
    let mut heap: BinaryHeap<Reverse<(usize, usize)>> = BinaryHeap::new();
    for (byte, &count) in freq.iter().enumerate() {
        if count > 0 {
            let id = nodes.len();
            nodes.push(EncNode::Leaf(byte as u8));
            heap.push(Reverse((count, id)));
        }
    }
    if heap.is_empty() {
        return EncNode::Leaf(0);
    }
    while heap.len() > 1 {
        let Some(Reverse((f_a, id_a))) = heap.pop() else {
            break;
        };
        let Some(Reverse((f_b, id_b))) = heap.pop() else {
            break;
        };
        let left = nodes[id_a].clone();
        let right = nodes[id_b].clone();
        let id = nodes.len();
        nodes.push(EncNode::Internal(Box::new(left), Box::new(right)));
        heap.push(Reverse((f_a + f_b, id)));
    }
    if let Some(Reverse((_, root_id))) = heap.pop() {
        nodes[root_id].clone()
    } else {
        EncNode::Leaf(0)
    }
}

fn serialize_huffman_tree(node: &EncNode, writer: &mut BitWriter) {
    match node {
        EncNode::Leaf(byte) => {
            writer.push_bit(true);
            writer.push_u8(*byte);
        }
        EncNode::Internal(left, right) => {
            writer.push_bit(false);
            serialize_huffman_tree(left, writer);
            serialize_huffman_tree(right, writer);
        }
    }
}

fn build_code_table(node: &EncNode, prefix: &mut Vec<bool>, table: &mut [Vec<bool>; 256]) {
    match node {
        EncNode::Leaf(byte) => {
            table[usize::from(*byte)] = prefix.clone();
        }
        EncNode::Internal(left, right) => {
            prefix.push(false);
            build_code_table(left, prefix, table);
            prefix.pop();
            prefix.push(true);
            build_code_table(right, prefix, table);
            prefix.pop();
        }
    }
}

fn encode_huffman(payload: &[u8]) -> Vec<u8> {
    if payload.is_empty() {
        return Vec::new();
    }
    let tree = build_huffman_tree(payload);
    let mut writer = BitWriter::new();
    serialize_huffman_tree(&tree, &mut writer);
    let mut table: [Vec<bool>; 256] = std::array::from_fn(|_| Vec::new());
    let mut prefix = Vec::new();
    build_code_table(&tree, &mut prefix, &mut table);
    for &b in payload {
        for &bit in &table[usize::from(b)] {
            writer.push_bit(bit);
        }
    }
    writer.finish()
}

fn encode_lzo1x_literal_stream(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    if data.is_empty() {
        // Immediate EOS.
    } else if data.len() <= 238 {
        out.push((17 + data.len()) as u8);
        out.extend_from_slice(data);
    } else {
        let rest = data.len() - 19;
        out.push(0x00);
        out.extend(std::iter::repeat_n(0u8, rest / 255));
        out.push((rest % 255) as u8 + 1);
        out.extend_from_slice(data);
    }
    out.extend_from_slice(&[0x11, 0x00, 0x00]);
    out
}

fn wrap_sha1(body: &[u8]) -> Vec<u8> {
    let digest = sha1(body);
    let mut out = Vec::with_capacity(20 + body.len());
    out.extend_from_slice(&digest);
    out.extend_from_slice(body);
    out
}

fn build_wsg_body(
    protobuf_payload: &[u8],
    big_endian: bool,
    with_inner_prefix: bool,
    compress_lzo: bool,
) -> Vec<u8> {
    let huff = encode_huffman(protobuf_payload);
    let crc = crc32_ieee(protobuf_payload);
    let len = protobuf_payload.len() as u32;

    let mut wsg = Vec::with_capacity(15 + huff.len());
    wsg.extend_from_slice(&WSG_MAGIC);
    if big_endian {
        wsg.extend_from_slice(&WSG_VERSION.to_be_bytes());
        wsg.extend_from_slice(&crc.to_be_bytes());
        wsg.extend_from_slice(&len.to_be_bytes());
    } else {
        wsg.extend_from_slice(&WSG_VERSION.to_le_bytes());
        wsg.extend_from_slice(&crc.to_le_bytes());
        wsg.extend_from_slice(&len.to_le_bytes());
    }
    wsg.extend_from_slice(&huff);

    let inner = if with_inner_prefix {
        let mut prefixed = Vec::with_capacity(4 + wsg.len());
        prefixed.extend_from_slice(&(wsg.len() as u32).to_be_bytes());
        prefixed.extend_from_slice(&wsg);
        prefixed
    } else {
        wsg
    };

    if compress_lzo {
        let lzo = encode_lzo1x_literal_stream(&inner);
        let mut body = Vec::with_capacity(4 + lzo.len());
        body.extend_from_slice(&(inner.len() as u32).to_be_bytes());
        body.extend_from_slice(&lzo);
        body
    } else {
        inner
    }
}

fn wrap_wsg_sav(
    protobuf_payload: &[u8],
    big_endian: bool,
    with_inner_prefix: bool,
    compress_lzo: bool,
) -> Vec<u8> {
    wrap_sha1(&build_wsg_body(
        protobuf_payload,
        big_endian,
        with_inner_prefix,
        compress_lzo,
    ))
}

fn wrap_raw_wsg_with_huffman(
    huff_bytes: &[u8],
    declared_len: u32,
    declared_crc: u32,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(15 + huff_bytes.len());
    body.extend_from_slice(&WSG_MAGIC);
    body.extend_from_slice(&WSG_VERSION.to_le_bytes());
    body.extend_from_slice(&declared_crc.to_le_bytes());
    body.extend_from_slice(&declared_len.to_le_bytes());
    body.extend_from_slice(huff_bytes);
    wrap_sha1(&body)
}

fn pb_varint(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn pb_tag(out: &mut Vec<u8>, field_num: u32, wire_type: u8) {
    pb_varint(out, (u64::from(field_num) << 3) | u64::from(wire_type));
}

fn pb_field_varint(out: &mut Vec<u8>, field_num: u32, val: u64) {
    pb_tag(out, field_num, 0);
    pb_varint(out, val);
}

fn pb_field_bytes(out: &mut Vec<u8>, field_num: u32, bytes: &[u8]) {
    pb_tag(out, field_num, 2);
    pb_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn pb_field_str(out: &mut Vec<u8>, field_num: u32, s: &str) {
    pb_field_bytes(out, field_num, s.as_bytes());
}

fn pb_field_f32(out: &mut Vec<u8>, field_num: u32, val: f32) {
    pb_tag(out, field_num, 5);
    out.extend_from_slice(&val.to_le_bytes());
}

fn build_synthetic_maya_proto(level: u32, name: &str, teleporter: &str) -> Vec<u8> {
    let mut pb = Vec::new();
    pb_field_str(&mut pb, 1, "GD_Siren.Character.CharClass_Siren");
    pb_field_varint(&mut pb, 2, u64::from(level));
    pb_field_varint(&mut pb, 3, u64::from(level.saturating_mul(1000)));
    pb_field_varint(&mut pb, 4, u64::from(level.saturating_sub(1)));
    pb_field_varint(&mut pb, 6, 4_200); // money
    pb_field_varint(&mut pb, 6, 42); // eridium
    pb_field_varint(&mut pb, 7, if level >= 50 { 2 } else { 0 });

    // Skill entry (field 8).
    let mut skill = Vec::new();
    pb_field_str(&mut skill, 1, "GD_Siren_Skills.Motion.Suspension");
    pb_field_varint(&mut skill, 2, u64::from(level.min(5)));
    pb_field_bytes(&mut pb, 8, &skill);

    // Resource/ammo pool (field 13).
    let mut res = Vec::new();
    pb_field_str(&mut res, 1, "D_Resources.AmmoResources.Ammo_Sniper_Rifle");
    pb_field_str(&mut res, 2, "D_ResourcePools.AmmoPools.Ammo_Sniper_Rifle_Pool");
    pb_field_f32(&mut res, 3, 72.0);
    pb_field_varint(&mut res, 4, 2);
    pb_field_bytes(&mut pb, 13, &res);

    // Item (field 15) & Weapon (field 16).
    let mut item = Vec::new();
    pb_field_bytes(&mut item, 1, &[0x11, 0x22, 0x33, 0x44]);
    pb_field_varint(&mut item, 2, 1);
    pb_field_varint(&mut item, 3, 1);
    pb_field_bytes(&mut pb, 15, &item);

    let mut weapon = Vec::new();
    pb_field_bytes(&mut weapon, 1, &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE]);
    pb_field_varint(&mut weapon, 2, 1);
    pb_field_bytes(&mut pb, 16, &weapon);

    // Mission playthrough (field 18).
    let mut mission = Vec::new();
    pb_field_str(&mut mission, 1, "GD_Episode01.M_Ep1_Champion");
    pb_field_varint(&mut mission, 2, 1);
    pb_field_varint(&mut mission, 3, 1);
    let mut pt = Vec::new();
    pb_field_varint(&mut pt, 1, if level >= 50 { 2 } else { 0 });
    pb_field_str(&mut pt, 2, "GD_Episode01.M_Ep1_Champion");
    pb_field_bytes(&mut pt, 3, &mission);
    pb_field_bytes(&mut pb, 18, &pt);

    // UI preferences (field 19.1 = character name).
    let mut ui = Vec::new();
    pb_field_str(&mut ui, 1, name);
    pb_field_bytes(&mut pb, 19, &ui);

    pb_field_varint(&mut pb, 20, 7);
    if !teleporter.is_empty() {
        pb_field_str(&mut pb, 23, teleporter);
    }
    pb_field_str(&mut pb, 24, teleporter);
    pb_field_varint(&mut pb, 29, 3600);
    pb
}

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next_u64() as usize) % bound
        }
    }
}

fn resign_owsv(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(body);
    out.extend_from_slice(&crc32_ieee(body).to_le_bytes());
    out
}

fn resign_owpf(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(body);
    out.extend_from_slice(&crc32_ieee(body).to_le_bytes());
    out
}

// -------------------------------------------------------------------------------------------------
// 1. Truncated Headers & Outer Container Errors
// -------------------------------------------------------------------------------------------------

#[test]
fn bl2_sav_rejects_all_truncated_prefixes_without_panicking() {
    let pb = build_synthetic_maya_proto(12, "Synth_Maya", "Sanctuary");
    let lzo_sav = wrap_wsg_sav(&pb, false, true, true);
    let raw_wsg = wrap_wsg_sav(&pb, false, false, false);
    let prefixed_wsg = wrap_wsg_sav(&pb, false, true, false);

    for (label, sample) in [
        ("lzo", lzo_sav.as_slice()),
        ("raw_wsg", raw_wsg.as_slice()),
        ("prefixed_wsg", prefixed_wsg.as_slice()),
    ] {
        for len in 0..sample.len() {
            let res = parse_bl2_sav_bytes(&sample[..len]);
            assert!(
                res.is_err(),
                "{label} prefix of length {len}/{} must return Err",
                sample.len()
            );
        }
    }
}

#[test]
fn bl2_sav_rejects_bad_sha1_magic_version_inner_size_and_crc() {
    let pb = build_synthetic_maya_proto(8, "Synth_Maya", "LiarsBerg");

    // Corrupt SHA-1 digest.
    let mut bad_sha = wrap_wsg_sav(&pb, false, false, false);
    bad_sha[0] ^= 0xFF;
    assert!(matches!(
        parse_bl2_sav_bytes(&bad_sha),
        Err(SavImportError::DigestMismatch { .. })
    ));

    // Invalid WSG magic in raw fallback (valid SHA-1; interpreted as oversized BE32 LZO length).
    let mut bad_magic = build_wsg_body(&pb, false, false, false);
    bad_magic[0] = b'X';
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_sha1(&bad_magic)),
        Err(SavImportError::PayloadTooLarge { .. })
            | Err(SavImportError::LzoDecompress(_))
            | Err(SavImportError::InvalidMagic { .. })
    ));

    // Invalid WSG magic inside LZO-compressed outer body hits InvalidMagic directly.
    let mut bad_inner = build_wsg_body(&pb, false, true, false);
    bad_inner[4] = b'X';
    let bad_inner_lzo = encode_lzo1x_literal_stream(&bad_inner);
    let mut bad_inner_body = Vec::with_capacity(4 + bad_inner_lzo.len());
    bad_inner_body.extend_from_slice(&(bad_inner.len() as u32).to_be_bytes());
    bad_inner_body.extend_from_slice(&bad_inner_lzo);
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_sha1(&bad_inner_body)),
        Err(SavImportError::InvalidMagic { .. })
    ));

    // Unsupported WSG version (valid SHA-1).
    let mut bad_ver = build_wsg_body(&pb, false, false, false);
    bad_ver[3..7].copy_from_slice(&99u32.to_le_bytes());
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_sha1(&bad_ver)),
        Err(SavImportError::UnsupportedVersion {
            found_le: 99,
            found_be: _
        })
    ));

    // Wrong IEEE CRC-32 (valid SHA-1).
    let mut bad_crc = build_wsg_body(&pb, false, false, false);
    bad_crc[7] ^= 0xAA;
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_sha1(&bad_crc)),
        Err(SavImportError::Crc32Mismatch { .. })
    ));

    // Mismatched inner size prefix inside LZO-compressed outer body.
    let mut inner = build_wsg_body(&pb, false, true, false);
    let wrong_len = (inner.len() as u32).saturating_add(7);
    inner[0..4].copy_from_slice(&wrong_len.to_be_bytes());
    let lzo = encode_lzo1x_literal_stream(&inner);
    let mut body = Vec::with_capacity(4 + lzo.len());
    body.extend_from_slice(&(inner.len() as u32).to_be_bytes());
    body.extend_from_slice(&lzo);
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_sha1(&body)),
        Err(SavImportError::InvalidInnerSize { .. })
    ));
}

#[test]
fn bl2_sav_rejects_oversized_outer_and_inner_declarations() {
    // Outer LZO uncompressed size > MAX_SAV_DECOMPRESSED_BYTES.
    let mut body = Vec::new();
    body.extend_from_slice(&((MAX_SAV_DECOMPRESSED_BYTES as u32) + 1).to_be_bytes());
    body.extend_from_slice(&[0x11, 0x00, 0x00]);
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_sha1(&body)),
        Err(SavImportError::PayloadTooLarge { .. })
    ));

    // Inner WSG uncompressed size > MAX_SAV_DECOMPRESSED_BYTES.
    let oversized_wsg = wrap_raw_wsg_with_huffman(
        &[0x80, 0x00],
        (MAX_SAV_DECOMPRESSED_BYTES as u32) + 1,
        0,
    );
    assert!(matches!(
        parse_bl2_sav_bytes(&oversized_wsg),
        Err(SavImportError::PayloadTooLarge { .. })
    ));

    // Outer LZO with u32::MAX.
    let mut max_body = Vec::new();
    max_body.extend_from_slice(&u32::MAX.to_be_bytes());
    max_body.extend_from_slice(&[0x11, 0x00, 0x00]);
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_sha1(&max_body)),
        Err(SavImportError::PayloadTooLarge { .. })
    ));
}

// -------------------------------------------------------------------------------------------------
// 2. Corrupt LZO & Huffman Streams
// -------------------------------------------------------------------------------------------------

#[test]
fn bl2_sav_rejects_malformed_lzo_streams() {
    let cases: &[&[u8]] = &[
        &[],
        &[0x11],
        &[0x12, 0xAA, 0xBB],
        &[0x00, 0x00, 0x00, 0x00, 0x01],
        &[0xFF, 0xFF, 0xFF, 0xFF],
        &[0x20, 0x00, 0x00],
    ];
    for (idx, stream) in cases.iter().enumerate() {
        let mut body = Vec::with_capacity(4 + stream.len());
        body.extend_from_slice(&64u32.to_be_bytes());
        body.extend_from_slice(stream);
        let res = parse_bl2_sav_bytes(&wrap_sha1(&body));
        assert!(
            matches!(res, Err(SavImportError::LzoDecompress(_))),
            "LZO case {idx} expected LzoDecompress error, got {res:?}"
        );
    }
}

#[test]
fn bl2_sav_rejects_malformed_and_pathological_huffman_trees() {
    // 1. Empty Huffman bitstream with non-zero uncompressed length.
    let empty_huff = wrap_raw_wsg_with_huffman(&[], 4, 0);
    assert!(matches!(
        parse_bl2_sav_bytes(&empty_huff),
        Err(SavImportError::HuffmanTruncated { .. })
    ));

    // 2. Depth > MAX_HUFFMAN_DEPTH: chain of all 0-bits (internal nodes only).
    let mut deep = BitWriter::new();
    for _ in 0..=(MAX_HUFFMAN_DEPTH + 4) {
        deep.push_bit(false);
    }
    let deep_sav = wrap_raw_wsg_with_huffman(&deep.finish(), 1, 0);
    assert!(matches!(
        parse_bl2_sav_bytes(&deep_sav),
        Err(SavImportError::HuffmanDepthExceeded { .. })
    ));

    // 3. Node count > MAX_HUFFMAN_NODES: wide balanced tree with 260 leaves (>= 519 nodes).
    fn write_balanced_leaves(writer: &mut BitWriter, leaves: usize) {
        if leaves <= 1 {
            writer.push_bit(true);
            writer.push_u8(0x41);
            return;
        }
        writer.push_bit(false);
        write_balanced_leaves(writer, leaves / 2);
        write_balanced_leaves(writer, leaves - leaves / 2);
    }
    let mut wide = BitWriter::new();
    write_balanced_leaves(&mut wide, (MAX_HUFFMAN_NODES / 2) + 8);
    let wide_sav = wrap_raw_wsg_with_huffman(&wide.finish(), 1, 0);
    assert!(matches!(
        parse_bl2_sav_bytes(&wide_sav),
        Err(SavImportError::HuffmanNodeLimitExceeded { .. })
    ));

    // 4. Truncated leaf literal (tag=1 followed by only 3 bits).
    let mut trunc_leaf = BitWriter::new();
    trunc_leaf.push_bit(true);
    trunc_leaf.push_bit(false);
    trunc_leaf.push_bit(true);
    let trunc_sav = wrap_raw_wsg_with_huffman(&trunc_leaf.finish(), 1, 0);
    assert!(matches!(
        parse_bl2_sav_bytes(&trunc_sav),
        Err(SavImportError::HuffmanTruncated { .. })
    ));

    // 5. Valid 2-leaf tree, truncated symbol bits.
    let mut trunc_sym = BitWriter::new();
    trunc_sym.push_bit(false);
    trunc_sym.push_bit(true);
    trunc_sym.push_u8(0x08);
    trunc_sym.push_bit(true);
    trunc_sym.push_u8(0x01);
    let trunc_sym_sav = wrap_raw_wsg_with_huffman(&trunc_sym.finish(), 20, 0);
    assert!(matches!(
        parse_bl2_sav_bytes(&trunc_sym_sav),
        Err(SavImportError::HuffmanTruncated { .. })
    ));
}

// -------------------------------------------------------------------------------------------------
// 3. Malformed Protobuf & Extreme Varints
// -------------------------------------------------------------------------------------------------

#[test]
fn bl2_sav_rejects_malformed_protobuf_wire_and_varints() {
    // 1. Unterminated varint (11 bytes with MSB set).
    let unterminated = vec![0x10, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80];
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_wsg_sav(&unterminated, false, false, false)),
        Err(SavImportError::Protobuf { .. })
    ));

    // 2. 10th-byte varint overflow (byte_idx == 9, value = 0x02).
    let mut overflow_varint = vec![0x10];
    overflow_varint.extend_from_slice(&[0x80; 9]);
    overflow_varint.push(0x02);
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_wsg_sav(&overflow_varint, false, false, false)),
        Err(SavImportError::Protobuf { .. })
    ));

    // 3. Truncated varint.
    let trunc_varint = vec![0x10, 0x80];
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_wsg_sav(&trunc_varint, false, false, false)),
        Err(SavImportError::Protobuf { .. })
    ));

    // 4. Truncated length-delimited field.
    let trunc_bytes = vec![0x0A, 0x20, b'A', b'B'];
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_wsg_sav(&trunc_bytes, false, false, false)),
        Err(SavImportError::Protobuf { .. })
    ));

    // 5. Length-delimited size = u64::MAX.
    let mut max_len_bytes = vec![0x0A];
    pb_varint(&mut max_len_bytes, u64::MAX);
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_wsg_sav(&max_len_bytes, false, false, false)),
        Err(SavImportError::Protobuf { .. })
    ));

    // 6. Field number 0.
    let field_zero = vec![0x00, 0x01];
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_wsg_sav(&field_zero, false, false, false)),
        Err(SavImportError::Protobuf { .. })
    ));

    // 7. Unsupported wire types (3, 4, 6, 7).
    for wire in [3u8, 4, 6, 7] {
        let mut pb = Vec::new();
        pb_tag(&mut pb, 99, wire);
        assert!(
            matches!(
                parse_bl2_sav_bytes(&wrap_wsg_sav(&pb, false, false, false)),
                Err(SavImportError::Protobuf { .. })
            ),
            "wire type {wire} must be rejected"
        );
    }

    // 8. Invalid UTF-8 in player_class.
    let mut bad_utf8 = Vec::new();
    pb_field_bytes(&mut bad_utf8, 1, &[0xFF, 0xFE, 0xFD]);
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_wsg_sav(&bad_utf8, false, false, false)),
        Err(SavImportError::InvalidUtf8 {
            field: "player_class"
        })
    ));

    // 9. Field budget exhaustion (> MAX_PROTO_FIELDS).
    let mut many_fields = Vec::with_capacity((MAX_PROTO_FIELDS + 2) * 3);
    for _ in 0..=(MAX_PROTO_FIELDS + 1) {
        pb_field_varint(&mut many_fields, 29, 0);
    }
    assert!(matches!(
        parse_bl2_sav_bytes(&wrap_wsg_sav(&many_fields, false, false, false)),
        Err(SavImportError::Protobuf { .. })
    ));
}

#[test]
fn bl2_sav_handles_extreme_varints_control_chars_and_non_finite_floats() {
    let mut pb = Vec::new();
    // Level = u64::MAX (sign-extended -1 -> clamped to 0 -> MIN_LEVEL 1).
    pb_field_varint(&mut pb, 2, u64::MAX);
    // exp_points = u32::MAX + 100 -> clamped to u32::MAX.
    pb_field_varint(&mut pb, 3, u64::from(u32::MAX) + 100);
    // skill points = i64::MIN -> negative -> clamped to 0.
    pb_field_varint(&mut pb, 4, i64::MIN as u64);
    // Currency with mixed negative and huge values.
    pb_field_varint(&mut pb, 6, u64::MAX);
    pb_field_varint(&mut pb, 6, u64::from(u32::MAX) + 50);
    // Control chars inside character name and class.
    pb_field_str(&mut pb, 1, "GD_Siren\0\r\n.CharClass_Siren\0");
    let mut ui = Vec::new();
    pb_field_str(&mut ui, 1, "Synth\tMaya\r\n");
    pb_field_bytes(&mut pb, 19, &ui);
    // Non-finite floats in resource_data.amount (NaN, +Inf, -Inf).
    for f in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0] {
        let mut res = Vec::new();
        pb_field_str(&mut res, 2, "Ammo_Pistol_Pool");
        pb_field_f32(&mut res, 3, f);
        pb_field_bytes(&mut pb, 13, &res);
    }

    let sav = wrap_wsg_sav(&pb, false, true, true);
    let summary = parse_bl2_sav_bytes(&sav).expect("extreme values must clamp cleanly");
    assert_eq!(summary.exp_level, MIN_LEVEL);
    assert_eq!(summary.exp_points, u32::MAX);
    assert_eq!(summary.general_skill_points, 0);
    assert_eq!(summary.money, 0);
    assert_eq!(summary.eridium, u32::MAX);
    assert_eq!(summary.character_class, CharacterClass::Siren);
    assert!(!summary.character_name.chars().any(char::is_control));
    assert!(!summary.player_class.chars().any(char::is_control));
    for r in &summary.resource_data {
        assert_eq!(r.amount, 0.0);
    }

    let save = summary.to_player_save_game();
    let encoded = save.encode_host_session().expect("encode clamped save");
    let decoded = decode_host_session(&encoded).expect("decode clamped save");
    assert_eq!(decoded, save);
}

// -------------------------------------------------------------------------------------------------
// 4. Lv1–Lv80 Maya Round-Trips (LE/BE, LZO/Uncompressed)
// -------------------------------------------------------------------------------------------------

#[test]
fn bl2_sav_maya_lv1_to_lv80_roundtrip_and_clamping() {
    let cases = [
        (0u32, MIN_LEVEL, "Glacial_P", "", "Glacial_P"),
        (1, 1, "Glacial_P", "Station_WindshearWaste", "Glacial_P"),
        (8, 8, "SouthernShelf_P", "LiarsBerg", "SouthernShelf_P"),
        (25, 25, "Ice_P", "ThreeHornsDivide", "Ice_P"),
        (50, 50, "Sanctuary_P", "Sanctuary", "Sanctuary_P"),
        (72, 72, "Sanctuary_P", "Sanctuary", "Sanctuary_P"),
        (80, MAX_LEVEL, "Sanctuary_P", "Sanctuary", "Sanctuary_P"),
        (999, MAX_LEVEL, "Sanctuary_P", "Sanctuary", "Sanctuary_P"),
    ];

    for (i, &(raw_level, expected_level, expected_map, teleporter, _)) in cases.iter().enumerate() {
        let big_endian = (i & 1) == 1;
        let with_prefix = (i & 2) == 2;
        let compress_lzo = (i % 3) != 0;

        let pb = build_synthetic_maya_proto(raw_level, "Synth_Maya", teleporter);
        let sav = wrap_wsg_sav(&pb, big_endian, with_prefix, compress_lzo);
        let summary = parse_bl2_sav_bytes(&sav).expect("parse synthetic Maya sav");

        assert_eq!(summary.character_class, CharacterClass::Siren);
        assert_eq!(summary.exp_level, expected_level);
        assert_eq!(summary.outer_lzo_compressed, compress_lzo);
        assert_eq!(summary.wsg_version, WSG_VERSION);
        assert_eq!(summary.money, 4_200);
        assert_eq!(summary.eridium, 42);
        assert_eq!(summary.skill_data.len(), 1);
        assert_eq!(summary.resource_data.len(), 1);
        assert_eq!(summary.item_count, 1);
        assert_eq!(summary.weapon_count, 1);
        assert_eq!(summary.equipped_weapon_count, 1);

        let save = summary.to_player_save_game();
        assert_eq!(save.character.level, expected_level);
        assert_eq!(save.world.last_map_name, expected_map);

        let encoded = save.encode_host_session().expect("encode owsv");
        let decoded = decode_host_session(&encoded).expect("decode owsv");
        assert_eq!(decoded, save);
    }
}

// -------------------------------------------------------------------------------------------------
// 5. Deterministic Mutation Fuzzing (Zero Panics)
// -------------------------------------------------------------------------------------------------

#[test]
fn deterministic_mutation_fuzz_bl2_sav_owsv_and_owpf_zero_panics() {
    let mut rng = XorShift64(0x5A17_F022_C0DE_BEEFu64);

    // Seed 1: valid BL2 .sav (LZO + WSG v2).
    let pb = build_synthetic_maya_proto(42, "Synth_Maya", "Sanctuary");
    let seed_sav = wrap_wsg_sav(&pb, false, true, true);
    assert!(parse_bl2_sav_bytes(&seed_sav).is_ok());

    for _ in 0..400 {
        let mut buf = seed_sav.clone();
        let flips = 1 + rng.next_usize(4);
        for _ in 0..flips {
            let idx = rng.next_usize(buf.len());
            buf[idx] ^= (1 + rng.next_usize(255)) as u8;
        }
        // Re-sign SHA-1 half the time to reach inner LZO/WSG/Huffman/protobuf paths.
        if (rng.next_u64() & 1) == 0 && buf.len() > 20 {
            let digest = sha1(&buf[20..]);
            buf[..20].copy_from_slice(&digest);
        }
        let _ = parse_bl2_sav_bytes(&buf);
    }

    // Seed 2: valid OWSV v1.
    let mut save = PlayerSaveGame::new(3);
    save.character.character_name = "Synth_Maya".to_owned();
    save.character.level = 50;
    let seed_owsv = save.encode_host_session().expect("encode seed owsv");
    assert!(decode_host_session(&seed_owsv).is_ok());

    for _ in 0..400 {
        let mut buf = seed_owsv.clone();
        let flips = 1 + rng.next_usize(4);
        for _ in 0..flips {
            let idx = rng.next_usize(buf.len());
            buf[idx] ^= (1 + rng.next_usize(255)) as u8;
        }
        if (rng.next_u64() & 1) == 0 && buf.len() > 12 {
            let body_end = buf.len() - 4;
            let crc = crc32_ieee(&buf[..body_end]);
            buf[body_end..].copy_from_slice(&crc.to_le_bytes());
        }
        let _ = decode_host_session(&buf);
    }

    // Seed 3: valid OWPF v1.
    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(10);
    profile.add_badass_rank(500, 2);
    let _ = profile.unlock_cosmetic("Synth_Head_01");
    let seed_owpf = encode_profile(&profile).expect("encode seed owpf");
    assert!(decode_profile(&seed_owpf).is_ok());

    for _ in 0..400 {
        let mut buf = seed_owpf.clone();
        let flips = 1 + rng.next_usize(4);
        for _ in 0..flips {
            let idx = rng.next_usize(buf.len());
            buf[idx] ^= (1 + rng.next_usize(255)) as u8;
        }
        if (rng.next_u64() & 1) == 0 && buf.len() > 12 {
            let body_end = buf.len() - 4;
            let crc = crc32_ieee(&buf[..body_end]);
            buf[body_end..].copy_from_slice(&crc.to_le_bytes());
        }
        let _ = decode_profile(&buf);
    }
}

// -------------------------------------------------------------------------------------------------
// 6. `.owsv` & `.owpf` Boundary Checks
// -------------------------------------------------------------------------------------------------

#[test]
fn owsv_and_owpf_boundary_inputs_fail_cleanly() {
    // OWSV: truncated prefixes.
    let base_save = PlayerSaveGame::new(1);
    let valid_owsv = base_save.encode_host_session().expect("encode owsv");
    for len in 0..valid_owsv.len() {
        assert!(decode_host_session(&valid_owsv[..len]).is_err());
    }

    // OWSV: bad magic, wrong version, bad CRC, trailing byte.
    let mut bad_magic = valid_owsv.clone();
    bad_magic[0] = b'Z';
    assert!(matches!(
        decode_host_session(&bad_magic),
        Err(SaveError::InvalidMagic { .. })
    ));

    let mut bad_ver = valid_owsv.clone();
    bad_ver[4..8].copy_from_slice(&99u32.to_le_bytes());
    let bad_ver = resign_owsv(&bad_ver[..bad_ver.len() - 4]);
    assert!(matches!(
        decode_host_session(&bad_ver),
        Err(SaveError::UnsupportedSchemaVersion { found: 99, .. })
    ));

    let mut bad_crc = valid_owsv.clone();
    let last = bad_crc.len() - 1;
    bad_crc[last] ^= 0x01;
    assert!(matches!(
        decode_host_session(&bad_crc),
        Err(SaveError::ChecksumMismatch { .. })
    ));

    let mut trailing = valid_owsv[..valid_owsv.len() - 4].to_vec();
    trailing.push(0x42);
    assert!(matches!(
        decode_host_session(&resign_owsv(&trailing)),
        Err(SaveError::TrailingBytes { remaining: 1 })
    ));

    // OWSV: oversized buffer.
    let huge_owsv = vec![0u8; MAX_SESSION_BYTES + 1];
    assert!(matches!(
        decode_host_session(&huge_owsv),
        Err(SaveError::PayloadTooLarge { .. })
    ));

    // OWPF: truncated prefixes.
    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(5);
    let valid_owpf = encode_profile(&profile).expect("encode owpf");
    for len in 0..valid_owpf.len() {
        assert!(decode_profile(&valid_owpf[..len]).is_err());
    }

    // OWPF: bad magic, wrong version, bad CRC, invalid bool, trailing byte, oversized buffer.
    let mut p_magic = valid_owpf.clone();
    p_magic[0..4].copy_from_slice(b"NOPE");
    assert!(matches!(
        decode_profile(&p_magic),
        Err(SaveError::InvalidMagic { .. })
    ));

    let mut p_ver_body = Vec::new();
    p_ver_body.extend_from_slice(&PROFILE_MAGIC);
    p_ver_body.extend_from_slice(&(PROFILE_VERSION + 1).to_le_bytes());
    p_ver_body.extend_from_slice(&valid_owpf[8..valid_owpf.len() - 4]);
    assert!(matches!(
        decode_profile(&resign_owpf(&p_ver_body)),
        Err(SaveError::UnsupportedSchemaVersion { .. })
    ));

    let mut p_crc = valid_owpf.clone();
    let plast = p_crc.len() - 1;
    p_crc[plast] ^= 0x55;
    assert!(matches!(
        decode_profile(&p_crc),
        Err(SaveError::ChecksumMismatch { .. })
    ));

    let mut p_bool_body = valid_owpf[..valid_owpf.len() - 4].to_vec();
    // offset: header(8) + golden_keys(2) + badass_rank(8) + tokens(4) = 22
    p_bool_body[22] = 2;
    assert!(matches!(
        decode_profile(&resign_owpf(&p_bool_body)),
        Err(SaveError::InvalidBool {
            field: "profile.badass_bonuses_enabled",
            value: 2
        })
    ));

    let mut p_trail = valid_owpf[..valid_owpf.len() - 4].to_vec();
    p_trail.push(0x99);
    assert!(matches!(
        decode_profile(&resign_owpf(&p_trail)),
        Err(SaveError::TrailingBytes { remaining: 1 })
    ));

    let huge_owpf = vec![0u8; MAX_PROFILE_BYTES + 1];
    assert!(matches!(
        decode_profile(&huge_owpf),
        Err(SaveError::PayloadTooLarge { .. })
    ));

    // Reconcile rejects non-finite Badass stat percentages cleanly without mutating inputs.
    let mut dirty_save = PlayerSaveGame::new(2);
    dirty_save.world.badass_stat_bonuses_pct[0] = f32::NAN;
    let mut clean_profile = PlayerProfile::new();
    clean_profile.add_golden_keys(3);
    assert!(matches!(
        reconcile_profile_and_save(&mut clean_profile, &mut dirty_save),
        Err(SaveError::InvalidFloat {
            field: "world.badass_stat_bonuses_pct[]"
        })
    ));
    assert_eq!(clean_profile.golden_keys, 3);

    // Ensure magic constants are referenced and match wire headers.
    assert_eq!(&valid_owsv[..4], &HOST_SESSION_MAGIC);
    assert_eq!(
        u32::from_le_bytes([valid_owsv[4], valid_owsv[5], valid_owsv[6], valid_owsv[7]]),
        HOST_SESSION_VERSION
    );
    assert_eq!(&valid_owpf[..4], &PROFILE_MAGIC);
}
