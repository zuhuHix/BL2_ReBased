//! Synthetic unit tests and installed-game verification test for [`crate::swf_movie`].
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All unit tests use invented synthetic data only
//! (AGENTS.md rule 9).

use super::*;
use ow_package::testkit::{PackageBuilder, words};
use std::path::PathBuf;

// ------------------------------------------------------------------------------------------------ Synthetic builders

fn make_tag(code: u16, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    write_tag(&mut out, code, body);
    out
}

fn make_swf(magic: &[u8; 3], version: u8, tags: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x00); // 1-byte empty RECT (nbits = 0)
    body.extend_from_slice(&0x1800u16.to_le_bytes()); // 24.0 fps
    body.extend_from_slice(&1u16.to_le_bytes()); // 1 frame
    for t in tags {
        body.extend_from_slice(t);
    }
    body.extend_from_slice(&make_tag(TAG_END, &[]));

    let uncompressed_len = (8 + body.len()) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(magic);
    out.push(version);
    out.extend_from_slice(&uncompressed_len.to_le_bytes());
    if magic == b"CWS" || magic == b"CFX" {
        out.extend_from_slice(&zlib_compress_stored(&body));
    } else {
        out.extend_from_slice(&body);
    }
    out
}

fn encode_ui15(val: u16) -> Vec<u8> {
    if val < 128 {
        vec![(val << 1) as u8]
    } else {
        let w = (val << 1) | 1;
        w.to_le_bytes().to_vec()
    }
}

fn encode_si15(val: i32) -> Vec<u8> {
    if (-64..64).contains(&val) {
        let u = (val & 0x7F) as u8;
        vec![u << 1]
    } else {
        let u = ((val & 0x7FFF) as u16) << 1 | 1;
        u.to_le_bytes().to_vec()
    }
}

fn encode_edge_hline_12(dx: i32) -> Vec<u8> {
    let word: u32 = ((dx & 0xFFF) as u32) << 4; // kind 0
    (word as u16).to_le_bytes().to_vec()
}

fn encode_edge_vline_12(dy: i32) -> Vec<u8> {
    let word: u32 = (((dy & 0xFFF) as u32) << 4) | 2; // kind 2
    (word as u16).to_le_bytes().to_vec()
}

fn encode_edge_line_6(dx: i32, dy: i32) -> Vec<u8> {
    let word: u32 = (((dy & 0x3F) as u32) << 10) | (((dx & 0x3F) as u32) << 4) | 4; // kind 4
    (word as u16).to_le_bytes().to_vec()
}

fn encode_edge_curve_5(cx: i32, cy: i32, ax: i32, ay: i32) -> Vec<u8> {
    let word: u32 = (((ay & 0x1F) as u32) << 19)
        | (((ax & 0x1F) as u32) << 14)
        | (((cy & 0x1F) as u32) << 9)
        | (((cx & 0x1F) as u32) << 4)
        | 8; // kind 8
    word.to_le_bytes()[..3].to_vec()
}

fn make_external_image2(
    raw_id: [u8; 4],
    width: u16,
    height: u16,
    export_name: &str,
    file_name: &str,
) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&raw_id);
    b.extend_from_slice(&13u16.to_le_bytes());
    b.extend_from_slice(&width.to_le_bytes());
    b.extend_from_slice(&height.to_le_bytes());
    b.push(export_name.len() as u8);
    b.extend_from_slice(export_name.as_bytes());
    b.push(file_name.len() as u8);
    b.extend_from_slice(file_name.as_bytes());
    b
}

fn make_sub_image(character: u16, atlas: u16, x1: u16, y1: u16, x2: u16, y2: u16) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [character, atlas, x1, y1, x2, y2] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

fn make_edit_text(id: u16, initial_text: &str) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&id.to_le_bytes());
    b.push(0x00); // empty 1-byte RECT (nbits = 0)
    b.push(0x80); // flags byte 0: HasText = 1
    b.push(0x00); // flags byte 1
    b.push(0x00); // empty VariableName NUL
    b.extend_from_slice(initial_text.as_bytes());
    b.push(0x00);
    b
}

fn action(op: u8, payload: Option<&[u8]>) -> Vec<u8> {
    let mut out = vec![op];
    if let Some(p) = payload {
        out.extend_from_slice(&(p.len() as u16).to_le_bytes());
        out.extend_from_slice(p);
    }
    out
}

fn push_string_action(s: &str) -> Vec<u8> {
    let mut p = Vec::with_capacity(s.len() + 2);
    p.push(0);
    p.extend_from_slice(s.as_bytes());
    p.push(0);
    action(0x96, Some(&p))
}

fn constant_pool_action(strings: &[&str]) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&(strings.len() as u16).to_le_bytes());
    for s in strings {
        p.extend_from_slice(s.as_bytes());
        p.push(0);
    }
    action(0x88, Some(&p))
}

fn jump_action(op: u8, offset: i16) -> Vec<u8> {
    action(op, Some(&offset.to_le_bytes()))
}

// ------------------------------------------------------------------------------------------------ Unit tests

#[test]
fn compacted_font_decodes_lines_curves_shared_kerning_aliases_and_skips_bit0() {
    let font_name = "TestFont";
    let header_len = font_name.len() + 1 + 18; // bytes after byte 2

    // Build glyph data block:
    // 1. Shared edge list at relative offset `shared_off` (from byte 2):
    //    ui15(count=2 << 2) + hline(10) + vline(10)
    let mut glyph_data = Vec::new();
    let shared_off = (header_len + glyph_data.len()) as u16;
    glyph_data.extend_from_slice(&encode_ui15(2 << 2));
    glyph_data.extend_from_slice(&encode_edge_hline_12(10));
    glyph_data.extend_from_slice(&encode_edge_vline_12(10));

    // 2. Glyph 'A' (code 65): bounds (0, -20, 15, 0), 1 contour with direct line + curve
    let glyph_a_off = (header_len + glyph_data.len()) as u32;
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_si15(-20));
    glyph_data.extend_from_slice(&encode_si15(15));
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_ui15(1)); // 1 contour
    glyph_data.extend_from_slice(&encode_si15(0)); // move x
    glyph_data.extend_from_slice(&encode_si15(0)); // move y
    glyph_data.extend_from_slice(&encode_ui15(2 << 2)); // 2 direct edges
    glyph_data.extend_from_slice(&encode_edge_line_6(10, -10));
    glyph_data.extend_from_slice(&encode_edge_curve_5(5, 2, -15, 8));

    // 3. Glyph 'B' (code 66): uses shared edge list (bit 1 set, offset = shared_off)
    let glyph_b_off = (header_len + glyph_data.len()) as u32;
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_si15(-10));
    glyph_data.extend_from_slice(&encode_si15(10));
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_ui15(1));
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_ui15((shared_off << 2) | 2));

    // 4. Glyph U+010C (code 0x010C): unsupported bit 0 set -> emitted empty + recorded in skipped
    let glyph_bad_off = (header_len + glyph_data.len()) as u32;
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_si15(-10));
    glyph_data.extend_from_slice(&encode_si15(10));
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_ui15(1));
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_si15(0));
    glyph_data.extend_from_slice(&encode_ui15(1)); // bit 0 unsupported!

    let mut tag = Vec::new();
    tag.extend_from_slice(&7u16.to_le_bytes()); // font_id = 7
    tag.extend_from_slice(font_name.as_bytes());
    tag.push(0);
    tag.extend_from_slice(&0u16.to_le_bytes()); // flags
    tag.extend_from_slice(&256u16.to_le_bytes()); // nominal
    tag.extend_from_slice(&200u16.to_le_bytes()); // ascent
    tag.extend_from_slice(&50u16.to_le_bytes()); // descent
    tag.extend_from_slice(&(-10i16).to_le_bytes()); // leading
    tag.extend_from_slice(&3u32.to_le_bytes()); // 3 glyphs
    tag.extend_from_slice(&(glyph_data.len() as u32).to_le_bytes());
    tag.extend_from_slice(&glyph_data);

    // Glyph table (intentionally unsorted to test sorting by code)
    for (code, adv, off) in [
        (66u16, 120u16, glyph_b_off),
        (0x010Cu16, 100u16, glyph_bad_off),
        (65u16, 150u16, glyph_a_off),
    ] {
        tag.extend_from_slice(&code.to_le_bytes());
        tag.extend_from_slice(&adv.to_le_bytes());
        tag.extend_from_slice(&off.to_le_bytes());
    }
    // Kerning prefix (2 bytes) + 2 records: (65, 66, -5) valid, (65, 999, 3) filtered out
    tag.extend_from_slice(&[0x02, 0x00]);
    tag.extend_from_slice(&65u16.to_le_bytes());
    tag.extend_from_slice(&66u16.to_le_bytes());
    tag.extend_from_slice(&(-5i16).to_le_bytes());
    tag.extend_from_slice(&65u16.to_le_bytes());
    tag.extend_from_slice(&999u16.to_le_bytes());
    tag.extend_from_slice(&3i16.to_le_bytes());

    // Sample DefineEditText declaring "$SynthFont = TestFont"
    let sample_text = make_edit_text(2, "<p>$SynthFont&nbsp;=&nbsp;TestFont</p>");
    let cfx = make_swf(
        b"CFX",
        8,
        &[
            make_tag(TAG_COMPACTED_FONT, &tag),
            make_tag(TAG_EDIT_TEXT, &sample_text),
            make_tag(1000, &[1, 2, 3, 4]), // Scaleform private ExporterInfo -> dropped
        ],
    );

    let empty_tex = BTreeMap::new();
    let converted = convert_gfx_to_swf(
        &cfx,
        &ConvertOptions {
            textures: &empty_tex,
            localization: None,
            font_libraries: None,
        },
    )
    .expect("compacted font conversion must succeed");

    assert_eq!(&converted.bytes[0..3], b"FWS");
    assert_eq!(converted.report.fonts.len(), 1);
    let fr = &converted.report.fonts[0];
    assert_eq!(fr.font_id, 7);
    assert_eq!(fr.name, "TestFont");
    assert_eq!(fr.glyph_count, 3);
    assert_eq!(fr.skipped_glyphs, vec![0x010C]);
    assert_eq!(fr.exported_aliases, vec!["$SynthFont".to_string()]);
    assert_eq!(converted.report.dropped_scaleform_tags.get(&1000), Some(&1));

    // Verify DefineFont3 was exported under "$SynthFont" and holds 3 glyphs + 1 kerning pair.
    let exported = extract_exported_fonts(&converted.bytes).expect("extract_exported_fonts");
    let font3 = exported.get("$SynthFont").expect("alias export present");
    assert_eq!(u16::from_le_bytes([font3[0], font3[1]]), 7);
    assert_eq!(font3[2], 0x8C); // HasLayout | WideOffsets | WideCodes
    let name_len = usize::from(font3[4]);
    assert_eq!(&font3[5..5 + name_len], b"TestFont");
    let num_glyphs = u16::from_le_bytes([font3[5 + name_len], font3[6 + name_len]]);
    assert_eq!(num_glyphs, 3);
    // Tail ends with 1 kerning record (2 + 6 bytes): (65, 66, -5 * 80 = -400).
    let tail = &font3[font3.len() - 8..];
    assert_eq!(u16::from_le_bytes([tail[0], tail[1]]), 1);
    assert_eq!(u16::from_le_bytes([tail[2], tail[3]]), 65);
    assert_eq!(u16::from_le_bytes([tail[4], tail[5]]), 66);
    assert_eq!(i16::from_le_bytes([tail[6], tail[7]]), -400);
}

#[test]
fn external_images_packed_atlas_and_sub_images_premultiply_argb() {
    // 4x4 atlas texture with distinct pixels so we can verify exact crop + premultiplied ARGB.
    let mut atlas_rgba = vec![0u8; 4 * 4 * 4];
    // Pixel (1, 2): RGBA = (255, 128, 64, 128) -> premul ARGB = (128, 128, 64, 32)
    let p = (2 * 4 + 1) * 4;
    atlas_rgba[p..p + 4].copy_from_slice(&[255, 128, 64, 128]);
    // Pixel (2, 2): RGBA = (100, 200, 50, 255) -> premul ARGB = (255, 100, 200, 50)
    let p2 = (2 * 4 + 2) * 4;
    atlas_rgba[p2..p2 + 4].copy_from_slice(&[100, 200, 50, 255]);

    let mut textures = BTreeMap::new();
    textures.insert(
        "atlas0".to_string(),
        RgbaImage::new(4, 4, atlas_rgba).unwrap(),
    );

    // 1. Packed atlas index 1 (`01 00 09 00`), mixed-case filename `Atlas0.tga`
    let atlas_tag = make_external_image2([1, 0, 9, 0], 4, 4, "Atlas0", "Atlas0.tga");
    // 2. DefineSubImage character 42 cropping (1, 2)..(3, 3) (2x1 pixels) from atlas 1
    let sub_tag = make_sub_image(42, 1, 1, 2, 3, 3);
    // 3. Missing external image character 99 -> transparent 2x2 fallback
    let missing_tag = make_external_image2([99, 0, 0, 0], 2, 2, "weaptex1 -nopack", "weaptex1 -nopack.tga");

    let gfx = make_swf(
        b"GFX",
        9,
        &[
            make_tag(TAG_EXTERNAL_IMAGE2, &atlas_tag),
            make_tag(TAG_SUB_IMAGE, &sub_tag),
            make_tag(TAG_EXTERNAL_IMAGE2, &missing_tag),
        ],
    );

    let converted = convert_gfx_to_swf(
        &gfx,
        &ConvertOptions {
            textures: &textures,
            localization: None,
            font_libraries: None,
        },
    )
    .expect("atlas + subimage conversion must succeed");

    assert_eq!(converted.report.external_images.len(), 2);
    assert!(converted.report.external_images[0].is_atlas);
    assert_eq!(converted.report.external_images[0].atlas_index, Some(1));
    assert!(converted.report.external_images[0].found);
    assert!(!converted.report.external_images[1].is_atlas);
    assert!(!converted.report.external_images[1].found);
    assert_eq!(converted.report.sub_images, 1);

    let (_v, body, hdr_end) = unpack_movie_body(&converted.bytes).unwrap();
    let tags = read_tags(&body, hdr_end, body.len()).unwrap();
    let lossless: Vec<&[u8]> = tags
        .iter()
        .filter(|(c, _)| *c == TAG_BITS_LOSSLESS2)
        .map(|(_, b)| *b)
        .collect();
    assert_eq!(lossless.len(), 2);

    // Check sub-image 42: 2x1 premultiplied ARGB
    let sub_body = lossless[0];
    assert_eq!(u16::from_le_bytes([sub_body[0], sub_body[1]]), 42);
    assert_eq!(sub_body[2], 5);
    assert_eq!(u16::from_le_bytes([sub_body[3], sub_body[4]]), 2);
    assert_eq!(u16::from_le_bytes([sub_body[5], sub_body[6]]), 1);
    let sub_pixels = zlib_decompress(&sub_body[7..], 1024).unwrap();
    assert_eq!(sub_pixels, vec![128, 128, 64, 32, 255, 100, 200, 50]);

    // Check missing placeholder 99: 2x2 all zeros
    let miss_body = lossless[1];
    assert_eq!(u16::from_le_bytes([miss_body[0], miss_body[1]]), 99);
    let miss_pixels = zlib_decompress(&miss_body[7..], 1024).unwrap();
    assert_eq!(miss_pixels, vec![0u8; 2 * 2 * 4]);
}

#[test]
fn import_url_normalization_and_font_only_inlining() {
    // Build a tiny converted font library exporting "$Body" as character 7.
    let mut font_body = Vec::new();
    font_body.extend_from_slice(&7u16.to_le_bytes());
    font_body.extend_from_slice(b"SYNTH_FONT3_PAYLOAD");
    let lib_swf = make_swf(
        b"FWS",
        9,
        &[
            make_tag(TAG_DEFINE_FONT3, &font_body),
            make_tag(TAG_EXPORT_ASSETS, &encode_export_assets(&[(7, "$Body")])),
        ],
    );
    let exported = extract_exported_fonts(&lib_swf).unwrap();
    let mut font_libs = BTreeMap::new();
    font_libs.insert(FONT_LIBRARY_NAME.to_string(), exported);

    // 1. Font-only import using backslashes + uppercase filename (`..\GFXFONTLIB.SWF`) -> inlined!
    let mut imp_font = b"..\\GFXFONTLIB.SWF\0".to_vec();
    imp_font.extend_from_slice(&[1, 0]); // ImportAssets2 reserved
    imp_font.extend_from_slice(&1u16.to_le_bytes());
    imp_font.extend_from_slice(&23u16.to_le_bytes());
    imp_font.extend_from_slice(b"$Body\0");

    // 2. Import referencing a missing font (`$Head`) -> kept, backslash normalized to `/`.
    let mut imp_missing = b"..\\gfxfontlib.swf\0".to_vec();
    imp_missing.extend_from_slice(&[1, 0]);
    imp_missing.extend_from_slice(&1u16.to_le_bytes());
    imp_missing.extend_from_slice(&55u16.to_le_bytes());
    imp_missing.extend_from_slice(b"$Head\0");

    // 3. Non-font library import with backslashes -> kept, normalized to `/`.
    let mut imp_shared = b"..\\Shared\\Comp.swf\0".to_vec();
    imp_shared.extend_from_slice(&[1, 0]);
    imp_shared.extend_from_slice(&1u16.to_le_bytes());
    imp_shared.extend_from_slice(&88u16.to_le_bytes());
    imp_shared.extend_from_slice(b"value clip\0");

    let movie = make_swf(
        b"GFX",
        9,
        &[
            make_tag(TAG_IMPORT_ASSETS2, &imp_font),
            make_tag(TAG_IMPORT_ASSETS2, &imp_missing),
            make_tag(TAG_IMPORT_ASSETS2, &imp_shared),
        ],
    );

    let empty_tex = BTreeMap::new();
    let converted = convert_gfx_to_swf(
        &movie,
        &ConvertOptions {
            textures: &empty_tex,
            localization: None,
            font_libraries: Some(&font_libs),
        },
    )
    .unwrap();

    assert_eq!(converted.report.inlined_fonts.len(), 1);
    assert_eq!(converted.report.inlined_fonts[0].character_id, 23);
    assert_eq!(converted.report.inlined_fonts[0].name, "$Body");
    assert_eq!(converted.report.inlined_fonts[0].from_url, "../GFXFONTLIB.SWF");

    let (_v, body, hdr_end) = unpack_movie_body(&converted.bytes).unwrap();
    let tags = read_tags(&body, hdr_end, body.len()).unwrap();
    // Expect: DefineFont3 (rebound id 23), ExportAssets (23 -> "$Body"), ImportAssets2 ($Head), ImportAssets2 (Comp.swf), End
    assert_eq!(tags[0].0, TAG_DEFINE_FONT3);
    assert_eq!(u16::from_le_bytes([tags[0].1[0], tags[0].1[1]]), 23);
    assert_eq!(&tags[0].1[2..], b"SYNTH_FONT3_PAYLOAD");
    assert_eq!(tags[1].0, TAG_EXPORT_ASSETS);
    let (_, ex_items) = parse_assets_tag(TAG_EXPORT_ASSETS, tags[1].1).unwrap();
    assert_eq!(ex_items, vec![(23, "$Body".to_string())]);
    assert_eq!(tags[2].0, TAG_IMPORT_ASSETS2);
    let (u2, _) = parse_assets_tag(TAG_IMPORT_ASSETS2, tags[2].1).unwrap();
    assert_eq!(u2.as_deref(), Some("../gfxfontlib.swf"));
    assert_eq!(tags[3].0, TAG_IMPORT_ASSETS2);
    let (u3, _) = parse_assets_tag(TAG_IMPORT_ASSETS2, tags[3].1).unwrap();
    assert_eq!(u3.as_deref(), Some("../Shared/Comp.swf"));
}

#[test]
fn localization_loads_utf16_latin1_patched_overrides_and_rewrites_edit_text_and_actions() {
    let dir = std::env::temp_dir().join(format!("ow-swf-loc-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Base Latin-1 .int file
    std::fs::write(
        dir.join("SynthMenu.int"),
        b"[HUD]\r\nLevelLabel=\"OLD\"\r\nKeepKey=KEPT\r\n;comment=ignored\r\n",
    )
    .unwrap();

    // Patched UTF-16LE .int file overriding LevelLabel
    let mut utf16 = vec![0xFFu8, 0xFE];
    for ch in "[HUD]\r\nLevelLabel=\"LONGER LEVEL\"\r\n".encode_utf16() {
        utf16.extend_from_slice(&ch.to_le_bytes());
    }
    std::fs::write(dir.join("PatchedSynthMenu.int"), &utf16).unwrap();

    let table = load_localization(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(
        table.get("synthmenu.hud.levellabel").map(String::as_str),
        Some("LONGER LEVEL")
    );
    assert_eq!(
        table.get("synthmenu.hud.keepkey").map(String::as_str),
        Some("KEPT")
    );

    // Test DefineEditText + DoAction (ConstantPool + forward jump + Try) + misaligned branch skip
    let edit = make_edit_text(5, "A $SynthMenu.HUD.KeepKey B");

    let cp = constant_pool_action(&["$SynthMenu.HUD.LevelLabel", "$SynthMenu.HUD.Missing"]);
    let pop = action(0x17, None);
    let stop = action(0x07, None);
    let jump_over_cp = jump_action(0x99, (cp.len() + pop.len()) as i16);
    let mut good_actions = Vec::new();
    good_actions.extend_from_slice(&jump_over_cp);
    good_actions.extend_from_slice(&cp);
    good_actions.extend_from_slice(&pop);
    good_actions.extend_from_slice(&stop);
    good_actions.push(0); // ActionEnd

    // Misaligned jump landing mid-instruction -> skipped cleanly
    let mut bad_actions = Vec::new();
    bad_actions.extend_from_slice(&push_string_action("$SynthMenu.HUD.LevelLabel"));
    bad_actions.extend_from_slice(&jump_action(0x99, -4));
    bad_actions.extend_from_slice(&stop);
    bad_actions.push(0);

    let gfx = make_swf(
        b"GFX",
        9,
        &[
            make_tag(TAG_EDIT_TEXT, &edit),
            make_tag(TAG_DO_ACTION, &good_actions),
            make_tag(TAG_DO_ACTION, &bad_actions),
        ],
    );

    let empty_tex = BTreeMap::new();
    let converted = convert_gfx_to_swf(
        &gfx,
        &ConvertOptions {
            textures: &empty_tex,
            localization: Some(&table),
            font_libraries: None,
        },
    )
    .unwrap();

    assert_eq!(converted.report.localization.translated, 2); // KeepKey + LevelLabel
    assert_eq!(converted.report.localization.untranslated, 1); // Missing
    assert_eq!(converted.report.localization.script_skipped, 1); // bad_actions

    let (_v, body, hdr_end) = unpack_movie_body(&converted.bytes).unwrap();
    let tags = read_tags(&body, hdr_end, body.len()).unwrap();
    assert!(tags[0].1.windows(b"A KEPT B".len()).any(|w| w == b"A KEPT B"));
    // Verify good_actions forward jump offset was shortened to match "LONGER LEVEL" vs "$SynthMenu.HUD.LevelLabel".
    let growth = "LONGER LEVEL".len() as isize - "$SynthMenu.HUD.LevelLabel".len() as isize;
    let new_jump_off = i16::from_le_bytes([tags[1].1[3], tags[1].1[4]]);
    assert_eq!(isize::from(new_jump_off), (cp.len() + pop.len()) as isize + growth);
    // Verify bad_actions was left byte-identical.
    assert_eq!(tags[2].1, bad_actions.as_slice());
}

#[test]
fn extract_swf_movie_decodes_synthetic_package_and_sibling_texture() {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_cls = b.add_import("Core", "Class", 0, "Package");
    let swf_cls = b.add_import("GFxUI", "Class", 0, "SwfMovie");
    let tex_cls = b.add_import("Engine", "Class", 0, "Texture2D");

    let group = b.add_export(pkg_cls, "UI_Test", Vec::new());

    // Build a 1x1 PF_A8R8G8B8 Texture2D sibling export `UI_Test.Icon_I1`
    let mut tex_payload = words(&[0]);
    let fmt_detail = b.fname("EPixelFormat", 0);
    let fmt_val = b.fname("PF_A8R8G8B8", 0);
    tex_payload.extend(b.tag_detail("Format", "ByteProperty", &fmt_detail, &fmt_val));
    tex_payload.extend(b.none());
    tex_payload.extend([0u8; 16]); // native header
    tex_payload.extend(words(&[1])); // 1 mip
    tex_payload.extend(words(&[0, 4, 4, 0])); // inline uncompressed 4-byte mip
    tex_payload.extend([10u8, 20, 30, 255]); // BGRA -> RGBA (30, 20, 10, 255)
    tex_payload.extend(words(&[1, 1])); // 1x1
    let tex_export = b.add_export(tex_cls, "Icon_I1", tex_payload);
    b.set_outer(tex_export, group);

    // Build SwfMovie export `UI_Test.Movie` referencing `Icon_I1`
    let ext = make_external_image2([1, 0, 0, 0], 1, 1, "", "Icon_I1.tga");
    let raw_gfx = make_swf(b"CFX", 9, &[make_tag(TAG_EXTERNAL_IMAGE2, &ext)]);

    let mut swf_payload = words(&[0]);
    let mut raw_arr = (raw_gfx.len() as u32).to_le_bytes().to_vec();
    raw_arr.extend_from_slice(&raw_gfx);
    swf_payload.extend(b.tag("RawData", "ArrayProperty", &raw_arr));
    let mut refs_arr = 1u32.to_le_bytes().to_vec();
    refs_arr.extend_from_slice(&tex_export.to_le_bytes());
    swf_payload.extend(b.tag("References", "ArrayProperty", &refs_arr));
    swf_payload.extend(b.none());
    let movie_export = b.add_export(swf_cls, "Movie", swf_payload);
    b.set_outer(movie_export, group);

    let pkg = Package::from_decoded(PathBuf::new(), "TestPkg".to_string(), b.build()).unwrap();

    assert_eq!(find_swf_movie(&pkg, "UI_Test.Movie").unwrap(), Some(movie_export));
    assert_eq!(find_swf_movie(&pkg, "UI_Test.Missing").unwrap(), None);
    assert!(matches!(
        extract_swf_movie(&pkg, tex_export),
        Err(SwfMovieError::NotSwfMovie(_))
    ));

    let converted = convert_package_movie(&pkg, "UI_Test.Movie", Path::new("."), None, None).unwrap();
    assert_eq!(&converted.bytes[0..3], b"FWS");
    assert_eq!(converted.report.external_images.len(), 1);
    assert!(converted.report.external_images[0].found);

    // Verify decoded pixel became premultiplied ARGB (255, 30, 20, 10)
    let (_v, body, hdr_end) = unpack_movie_body(&converted.bytes).unwrap();
    let tags = read_tags(&body, hdr_end, body.len()).unwrap();
    let pixels = zlib_decompress(&tags[0].1[7..], 64).unwrap();
    assert_eq!(pixels, vec![255, 30, 20, 10]);
}

#[test]
fn corrupt_truncated_and_bad_inputs_return_errors_without_panicking() {
    let empty_tex = BTreeMap::new();
    let opts = ConvertOptions {
        textures: &empty_tex,
        localization: None,
        font_libraries: None,
    };

    // Too short, bad magic, version 0, truncated body, bad zlib
    assert!(matches!(convert_gfx_to_swf(b"", &opts), Err(SwfMovieError::InvalidHeader(_))));
    assert!(matches!(convert_gfx_to_swf(b"BAD\x09\x20\x00\x00\x00", &opts), Err(SwfMovieError::InvalidHeader(_))));
    assert!(matches!(convert_gfx_to_swf(b"GFX\x00\x20\x00\x00\x00\x00\x00\x00\x00", &opts), Err(SwfMovieError::InvalidHeader(_))));
    assert!(matches!(convert_gfx_to_swf(b"GFX\x09\x40\x00\x00\x00\x00\x00\x00\x00", &opts), Err(SwfMovieError::InvalidHeader(_))));
    assert!(matches!(convert_gfx_to_swf(b"CFX\x09\x20\x00\x00\x00\x00\x00\x00\x00\x00\x00", &opts), Err(SwfMovieError::Zlib(_))));

    // Bad Adler-32 checksum in zlib stream
    let mut bad_z = zlib_compress_stored(b"hello world");
    let last = bad_z.len() - 1;
    bad_z[last] ^= 0xFF;
    assert!(matches!(zlib_decompress(&bad_z, 1024), Err(SwfMovieError::Zlib(_))));

    // DefineSubImage referencing unknown atlas -> UnknownAtlas
    let sub = make_sub_image(10, 7, 0, 0, 4, 4);
    let gfx = make_swf(b"GFX", 9, &[make_tag(TAG_SUB_IMAGE, &sub)]);
    assert_eq!(
        convert_gfx_to_swf(&gfx, &opts),
        Err(SwfMovieError::UnknownAtlas { character: 10, atlas: 7 })
    );

    // DefineSubImage with inverted rect -> InvalidSubImageRect
    let atlas = make_external_image2([0, 0, 9, 0], 4, 4, "a", "a.tga");
    let bad_sub = make_sub_image(11, 0, 4, 0, 2, 4);
    let gfx2 = make_swf(
        b"GFX",
        9,
        &[make_tag(TAG_EXTERNAL_IMAGE2, &atlas), make_tag(TAG_SUB_IMAGE, &bad_sub)],
    );
    assert_eq!(
        convert_gfx_to_swf(&gfx2, &opts),
        Err(SwfMovieError::InvalidSubImageRect {
            character: 11,
            x1: 4,
            y1: 0,
            x2: 2,
            y2: 4,
        })
    );

    // Truncated DefineCompactedFont -> MalformedCompactedFont
    let gfx3 = make_swf(b"GFX", 9, &[make_tag(TAG_COMPACTED_FONT, &[1, 0, b'A', 0, 1, 2])]);
    assert!(matches!(
        convert_gfx_to_swf(&gfx3, &opts),
        Err(SwfMovieError::MalformedCompactedFont(_))
    ));
}

#[test]
fn zlib_decompress_handles_stored_fixed_and_dynamic_huffman_blocks() {
    // 1. Stored block round-trip (empty + multi-block > 65535 bytes)
    let empty_z = zlib_compress_stored(&[]);
    assert_eq!(zlib_decompress(&empty_z, 64).unwrap(), Vec::<u8>::new());
    let big: Vec<u8> = (0..70_000usize).map(|i| (i % 251) as u8).collect();
    let big_z = zlib_compress_stored(&big);
    assert_eq!(zlib_decompress(&big_z, 80_000).unwrap(), big);
    // Size limit enforcement
    assert!(matches!(zlib_decompress(&big_z, 1024), Err(SwfMovieError::Zlib(_))));

    // 2. Fixed Huffman (btype=1) RFC 1951 stream
    let fixed_z: &[u8] = &[
        120, 156, 243, 47, 72, 205, 11, 207, 204, 201, 201, 47, 87, 40, 174, 204, 43, 201, 72, 45,
        201, 76, 86, 72, 203, 172, 72, 77, 81, 200, 40, 77, 75, 203, 77, 204, 83, 40, 73, 45, 46,
        81, 40, 46, 41, 202, 204, 75, 87, 40, 74, 45, 72, 77, 44, 1, 74, 98, 48, 20, 1, 46, 249,
        28, 55,
    ];
    assert_eq!(
        zlib_decompress(fixed_z, 1024).unwrap(),
        b"OpenWillow synthetic fixed huffman test string repeated repeated repeated!"
    );

    // 3. Dynamic Huffman (btype=2) RFC 1951 stream: b"ABRACADABRA!".repeat(220)
    let dynamic_z: &[u8] = &[
        120, 218, 237, 198, 65, 1, 0, 16, 0, 0, 177, 44, 162, 28, 18, 232, 31, 134, 10, 254,
        123, 109, 205, 211, 106, 247, 24, 185, 187, 187, 187, 187, 127, 254, 2, 242, 110, 166, 43,
    ];
    assert_eq!((dynamic_z[2] >> 1) & 3, 2);
    let expected = b"ABRACADABRA!".repeat(220);
    assert_eq!(zlib_decompress(dynamic_z, 4096).unwrap(), expected);
}

#[test]
fn sprite_do_init_action_and_complex_avm1_localization_remeasure_offsets() {
    let mut table = BTreeMap::new();
    table.insert("f.s.k".to_string(), "LONGER TRANSLATED VALUE".to_string());
    let token = "$F.S.K";
    let growth = ("LONGER TRANSLATED VALUE".len() - token.len()) as isize;

    // 1. Backward If (0x9D) inside a DefineSprite DoAction
    let head = action(0x07, None);
    let mid = [push_string_action(token), action(0x17, None)].concat();
    let back_off = -((head.len() + mid.len() + 5) as i16);
    let loop_code = [head, mid, jump_action(0x9D, back_off), vec![0]].concat();
    let mut sprite_body = Vec::new();
    sprite_body.extend_from_slice(&12u16.to_le_bytes()); // sprite id
    sprite_body.extend_from_slice(&1u16.to_le_bytes()); // frame count
    sprite_body.extend_from_slice(&make_tag(TAG_DO_ACTION, &loop_code));
    sprite_body.extend_from_slice(&make_tag(TAG_END, &[]));

    // 2. DefineFunction (0x9B) + Try (0x8F) inside a DoInitAction (prefix sprite_id=12)
    let fn_body = [push_string_action(token), action(0x3E, None)].concat();
    let mut fn_hdr = b"f\0".to_vec();
    fn_hdr.extend_from_slice(&0u16.to_le_bytes());
    fn_hdr.extend_from_slice(&(fn_body.len() as u16).to_le_bytes());
    let fn_code = [action(0x9B, Some(&fn_hdr)), fn_body.clone()].concat();

    let try_block = [push_string_action(token), action(0x17, None)].concat();
    let catch_block = action(0x17, None);
    let mut try_hdr = vec![0u8];
    try_hdr.extend_from_slice(&(try_block.len() as u16).to_le_bytes());
    try_hdr.extend_from_slice(&(catch_block.len() as u16).to_le_bytes());
    try_hdr.extend_from_slice(&0u16.to_le_bytes());
    try_hdr.extend_from_slice(b"e\0");
    let try_code = [action(0x8F, Some(&try_hdr)), try_block.clone(), catch_block].concat();

    let mut init_body = 12u16.to_le_bytes().to_vec();
    init_body.extend_from_slice(&fn_code);
    init_body.extend_from_slice(&try_code);
    init_body.push(0);

    let gfx = make_swf(
        b"GFX",
        9,
        &[
            make_tag(TAG_DEFINE_SPRITE, &sprite_body),
            make_tag(TAG_DO_INIT_ACTION, &init_body),
        ],
    );

    let empty_tex = BTreeMap::new();
    let converted = convert_gfx_to_swf(
        &gfx,
        &ConvertOptions {
            textures: &empty_tex,
            localization: Some(&table),
            font_libraries: None,
        },
    )
    .unwrap();

    assert_eq!(converted.report.localization.translated, 3);
    assert_eq!(converted.report.localization.script_skipped, 0);

    let (_v, body, hdr_end) = unpack_movie_body(&converted.bytes).unwrap();
    let tags = read_tags(&body, hdr_end, body.len()).unwrap();
    // Check sprite inner DoAction backward If lands at offset 0.
    let inner = read_tags(tags[0].1, 4, tags[0].1.len()).unwrap();
    let sprite_actions = inner[0].1;
    let if_pos = sprite_actions.len() - 6; // 5-byte If + trailing 0
    let new_back = i16::from_le_bytes([sprite_actions[if_pos + 3], sprite_actions[if_pos + 4]]);
    assert_eq!(if_pos as isize + 5 + isize::from(new_back), 0);

    // Check DoInitAction kept sprite_id=12 and grew both DefineFunction and Try sizes by `growth`.
    let init = tags[1].1;
    assert_eq!(u16::from_le_bytes([init[0], init[1]]), 12);
    let fn_size_at = 2 + 3 + fn_hdr.len() - 2;
    let new_fn_size = u16::from_le_bytes([init[fn_size_at], init[fn_size_at + 1]]);
    assert_eq!(new_fn_size as isize, fn_body.len() as isize + growth);
    let try_start = 2 + 3 + fn_hdr.len() + (fn_body.len() as isize + growth) as usize;
    let new_try_size = u16::from_le_bytes([init[try_start + 4], init[try_start + 5]]);
    assert_eq!(new_try_size as isize, try_block.len() as isize + growth);
}

#[test]
fn hud_bundle_resolve_asset_handles_relative_and_package_urls() {
    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert("gfxfontlib.swf".to_string(), b"FWS_FONT".to_vec());
    virtual_assets.insert(
        "/ package/UI_HUD_AAIcons/AA-Siren".to_string(),
        b"FWS_SIREN".to_vec(),
    );
    let bundle = HudSwfBundle {
        hud_swf: b"FWS_HUD".to_vec(),
        virtual_assets,
        reports: Vec::new(),
    };
    assert_eq!(bundle.resolve_asset("../gfxfontlib.swf"), Some(&b"FWS_FONT"[..]));
    assert_eq!(bundle.resolve_asset("..\\GFXFONTLIB.SWF"), Some(&b"FWS_FONT"[..]));
    assert_eq!(
        bundle.resolve_asset("/ package/UI_HUD_AAIcons/AA-Siren"),
        Some(&b"FWS_SIREN"[..])
    );
    assert_eq!(bundle.resolve_asset("nonexistent.swf"), None);
}

fn make_fws_with_frames(frames: u16, tags: &[Vec<u8>], append_end: bool) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x08); // RECT with 1-bit coords (matches tests/prepare_inventory_movie_test.py)
    body.push(0x00);
    body.extend_from_slice(&0x1800u16.to_le_bytes()); // 24.0 fps
    body.extend_from_slice(&frames.to_le_bytes());
    for t in tags {
        body.extend_from_slice(t);
    }
    if append_end {
        body.extend_from_slice(&make_tag(TAG_END, &[]));
    }
    let total_len = (8 + body.len()) as u32;
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"FWS\x09");
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&body);
    out
}

#[test]
fn defer_library_imports_moves_imports_before_end_preserves_length_and_is_idempotent() {
    let imp2 = make_tag(TAG_IMPORT_ASSETS2, b"../Shared/One.swf\0\x01\x00\x00\x00");
    let imp1 = make_tag(TAG_IMPORT_ASSETS, b"../Shared/Two.swf\0\x00\x00");
    // Also exercise a long-header tag (>= 63 bytes body) to confirm exact byte preservation.
    let long_body = vec![0xABu8; 80];
    let define = make_tag(TAG_DEFINE_SPRITE, &long_body);
    let export = make_tag(TAG_EXPORT_ASSETS, &encode_export_assets(&[(1, "ItemCard")]));

    let raw = make_fws_with_frames(
        1,
        &[imp2.clone(), define.clone(), imp1.clone(), export.clone()],
        true,
    );
    let expected = make_fws_with_frames(1, &[define, export, imp2, imp1], true);

    let (deferred, count) = defer_library_imports(&raw).expect("defer_library_imports");
    assert_eq!(count, 2);
    assert_eq!(deferred.len(), raw.len());
    assert_eq!(deferred, expected);

    // Calling defer_library_imports a second time is idempotent.
    let (again, count2) = defer_library_imports(&deferred).expect("idempotent defer");
    assert_eq!(count2, 2);
    assert_eq!(again, deferred);
    assert_eq!(
        list_swf_import_urls(&deferred).expect("list_swf_import_urls"),
        vec!["../Shared/One.swf".to_string(), "../Shared/Two.swf".to_string()]
    );
}

#[test]
fn defer_library_imports_rejects_multiframe_non_fws_and_malformed_inputs() {
    let sprite = make_tag(TAG_DEFINE_SPRITE, b"abc");

    // 1. Multi-frame movie (frame_count = 2) and zero-frame movie (frame_count = 0)
    assert_eq!(
        defer_library_imports(&make_fws_with_frames(2, &[], true)),
        Err(SwfMovieError::UnsupportedFrameCount {
            expected: 1,
            actual: 2,
        })
    );
    assert_eq!(
        defer_library_imports(&make_fws_with_frames(0, &[], true)),
        Err(SwfMovieError::UnsupportedFrameCount {
            expected: 1,
            actual: 0,
        })
    );

    // 2. Non-FWS magic (compressed CWS / Scaleform GFX / empty) and header length mismatch
    assert!(matches!(
        defer_library_imports(b""),
        Err(SwfMovieError::InvalidHeader(_))
    ));
    assert!(matches!(
        defer_library_imports(&make_swf(b"CWS", 9, &[])),
        Err(SwfMovieError::InvalidHeader(_))
    ));
    assert!(matches!(
        defer_library_imports(&make_swf(b"GFX", 9, &[])),
        Err(SwfMovieError::InvalidHeader(_))
    ));
    let mut bad_len = make_fws_with_frames(1, &[], true);
    bad_len[4] = bad_len[4].wrapping_add(1);
    assert!(matches!(
        defer_library_imports(&bad_len),
        Err(SwfMovieError::InvalidHeader(_))
    ));

    // 3. Truncated movie header (large RECT nbits claiming more bytes than present)
    let mut trunc_hdr = vec![b'F', b'W', b'S', 9, 13, 0, 0, 0, 0xF8, 0, 0, 0, 0];
    let trunc_len = trunc_hdr.len() as u32;
    trunc_hdr[4..8].copy_from_slice(&trunc_len.to_le_bytes());
    assert!(matches!(
        defer_library_imports(&trunc_hdr),
        Err(SwfMovieError::InvalidHeader(_))
    ));

    // 4. Missing End tag
    assert!(matches!(
        defer_library_imports(&make_fws_with_frames(1, &[sprite], false)),
        Err(SwfMovieError::MalformedTag {
            tag_code: TAG_END,
            ..
        })
    ));

    // 5. Truncated 2-byte tag header (1 dangling byte)
    assert!(matches!(
        defer_library_imports(&make_fws_with_frames(1, &[vec![0xAA]], false)),
        Err(SwfMovieError::MalformedTag { .. })
    ));

    // 6. Truncated short tag body (claims 10 bytes, only 1 byte follows)
    let mut trunc_body = ((TAG_DEFINE_SPRITE << 6) | 10).to_le_bytes().to_vec();
    trunc_body.push(b'a');
    assert!(matches!(
        defer_library_imports(&make_fws_with_frames(1, &[trunc_body], false)),
        Err(SwfMovieError::MalformedTag {
            tag_code: TAG_DEFINE_SPRITE,
            ..
        })
    ));

    // 7. Truncated long tag header (short_len == 63, only 1 byte follows)
    let mut trunc_long = ((TAG_DEFINE_SPRITE << 6) | 0x3F).to_le_bytes().to_vec();
    trunc_long.push(b'a');
    assert!(matches!(
        defer_library_imports(&make_fws_with_frames(1, &[trunc_long], false)),
        Err(SwfMovieError::MalformedTag {
            tag_code: TAG_DEFINE_SPRITE,
            ..
        })
    ));

    // 8. Non-empty End tag and trailing bytes after End tag
    let bad_end = make_tag(TAG_END, &[0x01]);
    assert!(matches!(
        defer_library_imports(&make_fws_with_frames(1, &[bad_end], false)),
        Err(SwfMovieError::MalformedTag {
            tag_code: TAG_END,
            ..
        })
    ));
    let mut trailing = make_tag(TAG_END, &[]);
    trailing.extend_from_slice(b"extra");
    assert!(matches!(
        defer_library_imports(&make_fws_with_frames(1, &[trailing], false)),
        Err(SwfMovieError::MalformedTag {
            tag_code: TAG_END,
            ..
        })
    ));
}

#[test]
fn status_menu_bundle_resolve_asset_handles_relative_backslash_and_case() {
    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert("gfxfontlib.swf".to_string(), b"FWS_FONT".to_vec());
    virtual_assets.insert(
        "SharedWillowInventory/SharedWillowInventory.swf".to_string(),
        b"FWS_INV".to_vec(),
    );
    let bundle = StatusMenuSwfBundle {
        status_menu_swf: b"FWS_STATUS".to_vec(),
        virtual_assets,
        movies: Vec::new(),
        deferred_inventory_imports: 3,
    };
    assert_eq!(
        bundle.resolve_asset("../SharedWillowInventory/SharedWillowInventory.swf"),
        Some(&b"FWS_INV"[..])
    );
    assert_eq!(
        bundle.resolve_asset("..\\SharedWillowInventory\\SharedWillowInventory.swf"),
        Some(&b"FWS_INV"[..])
    );
    assert_eq!(
        bundle.resolve_asset("SharedWillowInventory/SharedWillowInventory.swf"),
        Some(&b"FWS_INV"[..])
    );
    assert_eq!(bundle.resolve_asset("..\\GFXFONTLIB.SWF"), Some(&b"FWS_FONT"[..]));
    assert_eq!(bundle.resolve_asset("missing.swf"), None);
}

#[test]
#[ignore = "needs installed Borderlands 2 packages (C:\\Program Files (x86)\\Steam\\steamapps\\common\\Borderlands 2 or OPENWILLOW_BL2)"]
fn installed_bl2_convert_hud_bundle_converts_all_five_movies() {
    let install_root = std::env::var_os("OPENWILLOW_BL2")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
    let cooked = install::cooked_or_join(&install_root).expect("resolve CookedPCConsole");
    assert!(
        cooked.is_dir(),
        "installed BL2 CookedPCConsole not found at {}",
        cooked.display()
    );

    let bundle = convert_hud_bundle(&cooked, None).expect("convert_hud_bundle must succeed on BL2");
    assert_eq!(bundle.reports.len(), 5, "expected all 5 HUD movies");
    assert_eq!(&bundle.hud_swf[0..3], b"FWS");

    for key in [
        "UI_HUD/HUD.swf",
        "gfxfontlib.swf",
        "UI_HUD/gfxfontlib.swf",
        "SharedWillowComponents/SharedWillowComponents.swf",
        "SharedComponents/ConsoleComponents.swf",
        "UI_HUD_AAIcons/AA-Siren.swf",
        "/ package/UI_HUD_AAIcons/AA-Siren",
    ] {
        let bytes = bundle
            .virtual_assets
            .get(key)
            .unwrap_or_else(|| panic!("missing virtual_assets entry {key}"));
        assert_eq!(&bytes[0..3], b"FWS", "{key} must be FWS");
        let declared = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        assert_eq!(declared, bytes.len(), "{key} header length mismatch");
        // Verify zero remaining Scaleform private tags (>= 1000) in every converted SWF.
        let (_v, body, hdr_end) = unpack_movie_body(bytes).unwrap();
        let tags = read_tags(&body, hdr_end, body.len()).unwrap();
        assert!(
            tags.iter().all(|(c, _)| *c < 1000),
            "{key} still contains Scaleform private tags"
        );
    }

    for summary in &bundle.reports {
        let r = &summary.report;
        let found_imgs = r.external_images.iter().filter(|i| i.found).count();
        let atlases = r.external_images.iter().filter(|i| i.is_atlas).count();
        let total_glyphs: usize = r.fonts.iter().map(|f| f.glyph_count).sum();
        let skipped_glyphs: usize = r.fonts.iter().map(|f| f.skipped_glyphs.len()).sum();
        println!(
            "{} ({} from {}): {} bytes, ver={}, ext_images={} (found={}, atlases={}), sub_images={}, fonts={} (glyphs={}, skipped={}), inlined_fonts={}, loc=(translated={}, untranslated={}, skipped={}), dropped={:?}",
            summary.virtual_path,
            summary.export_path,
            summary.source_package,
            r.output_bytes,
            r.swf_version,
            r.external_images.len(),
            found_imgs,
            atlases,
            r.sub_images,
            r.fonts.len(),
            total_glyphs,
            skipped_glyphs,
            r.inlined_fonts.len(),
            r.localization.translated,
            r.localization.untranslated,
            r.localization.script_skipped,
            r.dropped_scaleform_tags,
        );
    }

    // Sanity-check key observed BL2 HUD counts:
    let fonts_r = &bundle.reports[0].report;
    assert_eq!(fonts_r.fonts.len(), 3);
    assert_eq!(fonts_r.fonts[0].glyph_count, 293);
    assert_eq!(fonts_r.fonts[0].skipped_glyphs.len(), 28);
    assert_eq!(fonts_r.fonts[1].glyph_count, 232);
    assert_eq!(fonts_r.fonts[1].skipped_glyphs.len(), 10);
    assert_eq!(fonts_r.fonts[2].glyph_count, 40);
    assert_eq!(fonts_r.fonts[2].skipped_glyphs.len(), 0);

    let shared_willow_r = &bundle.reports[1].report;
    assert_eq!(shared_willow_r.sub_images, 65);
    assert_eq!(shared_willow_r.inlined_fonts.len(), 2);
    assert!(shared_willow_r.external_images.iter().all(|i| i.found));

    let console_r = &bundle.reports[2].report;
    assert_eq!(console_r.sub_images, 33);
    assert!(console_r.external_images.iter().all(|i| i.found));

    let hud_r = &bundle.reports[3].report;
    assert_eq!(hud_r.sub_images, 164);
    assert_eq!(hud_r.fonts.len(), 1);
    assert_eq!(hud_r.inlined_fonts.len(), 5);
    assert_eq!(hud_r.localization.translated, 40);
    assert_eq!(hud_r.localization.script_skipped, 0);

    let aa_siren_r = &bundle.reports[4].report;
    assert_eq!(aa_siren_r.external_images.len(), 1);
    assert!(aa_siren_r.external_images[0].found);
}

#[test]
#[ignore = "needs installed Borderlands 2 packages (OW_BL2_ROOT, OPENWILLOW_BL2, or C:\\Program Files (x86)\\Steam\\steamapps\\common\\Borderlands 2)"]
fn convert_status_menu_bundle_real_install() {
    let install_root = std::env::var_os("OW_BL2_ROOT")
        .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let cooked = install::cooked_or_join(&install_root).expect("resolve CookedPCConsole");
    assert!(
        cooked.is_dir(),
        "installed BL2 CookedPCConsole not found at {}",
        cooked.display()
    );

    let bundle =
        convert_status_menu_bundle(&cooked).expect("convert_status_menu_bundle must succeed on BL2");
    assert_eq!(&bundle.status_menu_swf[0..3], b"FWS");
    assert!(
        bundle.deferred_inventory_imports > 0,
        "expected SharedWillowInventory.swf to have deferred_inventory_imports > 0"
    );

    println!(
        "StatusMenuSwfBundle: {} movies, {} virtual_assets entries, deferred_inventory_imports={}",
        bundle.movies.len(),
        bundle.virtual_assets.len(),
        bundle.deferred_inventory_imports,
    );

    for (key, bytes) in &bundle.virtual_assets {
        assert_eq!(&bytes[0..3], b"FWS", "{key} must be FWS");
        let declared = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        assert_eq!(declared, bytes.len(), "{key} header length mismatch");
        assert!(
            !key.starts_with("../") && !key.starts_with("..\\"),
            "virtual_assets key {key:?} must stay inside virtual root"
        );
        let (_v, body, hdr_end) = unpack_movie_body(bytes).unwrap();
        let tags = read_tags(&body, hdr_end, body.len()).unwrap();
        assert!(
            tags.iter().all(|(c, _)| *c < 1000),
            "{key} still contains Scaleform private tags"
        );
    }

    for meta in &bundle.movies {
        let r = &meta.report;
        let found_imgs = r.external_images.iter().filter(|i| i.found).count();
        let atlases = r.external_images.iter().filter(|i| i.is_atlas).count();
        let total_glyphs: usize = r.fonts.iter().map(|f| f.glyph_count).sum();
        let skipped_glyphs: usize = r.fonts.iter().map(|f| f.skipped_glyphs.len()).sum();
        let swf_bytes = bundle
            .virtual_assets
            .get(&meta.virtual_path)
            .unwrap_or_else(|| panic!("missing virtual_assets entry {}", meta.virtual_path));
        let import_urls = list_swf_import_urls(swf_bytes).expect("list_swf_import_urls");
        println!(
            "{} ({} from {}): {} bytes, ver={}, ext_images={} (found={}, atlases={}), sub_images={}, fonts={} (glyphs={}, skipped={}), inlined_fonts={}, loc=(translated={}, untranslated={}, skipped={}), dropped={:?}, imports={:?}",
            meta.virtual_path,
            meta.export_path,
            meta.source_package,
            swf_bytes.len(),
            r.swf_version,
            r.external_images.len(),
            found_imgs,
            atlases,
            r.sub_images,
            r.fonts.len(),
            total_glyphs,
            skipped_glyphs,
            r.inlined_fonts.len(),
            r.localization.translated,
            r.localization.untranslated,
            r.localization.script_skipped,
            r.dropped_scaleform_tags,
            import_urls,
        );

        // Every ImportAssets / ImportAssets2 URL must have normalized forward slashes and resolve
        // both via `bundle.resolve_asset` and relative to `meta.virtual_path`'s directory.
        let base_dir: Vec<&str> = meta
            .virtual_path
            .rsplit_once('/')
            .map(|(dir, _)| dir.split('/').collect())
            .unwrap_or_default();
        for url in &import_urls {
            assert!(
                !url.contains('\\'),
                "unnormalized backslash in import URL {url:?} of {}",
                meta.virtual_path
            );
            assert!(
                bundle.resolve_asset(url).is_some(),
                "import URL {url:?} from {} did not resolve via bundle.resolve_asset",
                meta.virtual_path
            );
            let mut stack = base_dir.clone();
            for seg in url.split('/') {
                if seg.is_empty() || seg == "." {
                    continue;
                }
                if seg == ".." {
                    assert!(
                        stack.pop().is_some(),
                        "import URL {url:?} from {} escapes virtual root",
                        meta.virtual_path
                    );
                } else {
                    stack.push(seg);
                }
            }
            let resolved = stack.join("/");
            let matched = bundle
                .virtual_assets
                .keys()
                .any(|k| k.eq_ignore_ascii_case(&resolved));
            assert!(
                matched,
                "import URL {url:?} from {} resolved to {resolved:?}, which is missing from virtual_assets ({:?})",
                meta.virtual_path,
                bundle.virtual_assets.keys().collect::<Vec<_>>()
            );
            println!("  -> resolved import {url:?} => {resolved:?} (OK)");
        }
    }

    // Verify SharedWillowInventory.swf's ImportAssets(2) tags sit immediately before End.
    let inv_bytes = bundle
        .virtual_assets
        .get("SharedWillowInventory/SharedWillowInventory.swf")
        .expect("SharedWillowInventory.swf present");
    let (_v, inv_body, inv_hdr_end) = unpack_movie_body(inv_bytes).unwrap();
    let inv_tags = read_tags(&inv_body, inv_hdr_end, inv_body.len()).unwrap();
    assert_eq!(inv_tags.last().map(|(c, _)| *c), Some(TAG_END));
    let before_end = &inv_tags[..inv_tags.len() - 1];
    let trailing_imports = before_end
        .iter()
        .rev()
        .take_while(|(c, _)| *c == TAG_IMPORT_ASSETS || *c == TAG_IMPORT_ASSETS2)
        .count();
    let total_imports = before_end
        .iter()
        .filter(|(c, _)| *c == TAG_IMPORT_ASSETS || *c == TAG_IMPORT_ASSETS2)
        .count();
    assert_eq!(trailing_imports, bundle.deferred_inventory_imports);
    assert_eq!(total_imports, bundle.deferred_inventory_imports);

    // Sanity-check observed BL2 StatusMenu + SharedWillowInventory counts:
    assert_eq!(bundle.movies.len(), 5);
    assert_eq!(bundle.virtual_assets.len(), 9);
    assert_eq!(bundle.deferred_inventory_imports, 3);

    let inv_r = &bundle.movies[3].report;
    assert_eq!(inv_r.external_images.len(), 3);
    assert!(inv_r.external_images.iter().all(|i| i.found));
    assert_eq!(inv_r.sub_images, 26);
    assert_eq!(inv_r.inlined_fonts.len(), 2);
    assert_eq!(inv_r.localization.translated, 4);
    assert_eq!(inv_r.localization.script_skipped, 0);

    let status_r = &bundle.movies[4].report;
    assert_eq!(status_r.external_images.len(), 54);
    assert_eq!(status_r.external_images.iter().filter(|i| i.found).count(), 2);
    assert!(
        status_r
            .external_images
            .iter()
            .filter(|i| !i.found)
            .all(|i| i.export_name.contains("-nopack")),
        "every unfound StatusMenu external image must be a runtime -nopack slot"
    );
    assert_eq!(status_r.sub_images, 48);
    assert_eq!(status_r.fonts.len(), 1);
    assert_eq!(status_r.fonts[0].glyph_count, 65);
    assert_eq!(status_r.fonts[0].skipped_glyphs.len(), 0);
    assert_eq!(status_r.inlined_fonts.len(), 2);
    assert_eq!(status_r.localization.translated, 30);
    assert_eq!(status_r.localization.script_skipped, 0);
}

// ------------------------------------------------------------------------------------------------ Cache & parallel parity tests (W4-5)

fn build_synthetic_single_texture_swf_pkg(
    pkg_name: &str,
    bgra_pixel: [u8; 4],
    swf_version: u8,
) -> (Package, i32) {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_cls = b.add_import("Core", "Class", 0, "Package");
    let swf_cls = b.add_import("GFxUI", "Class", 0, "SwfMovie");
    let tex_cls = b.add_import("Engine", "Class", 0, "Texture2D");

    let group = b.add_export(pkg_cls, "UI_Cache", Vec::new());

    let mut tex_payload = words(&[0]);
    let fmt_detail = b.fname("EPixelFormat", 0);
    let fmt_val = b.fname("PF_A8R8G8B8", 0);
    tex_payload.extend(b.tag_detail("Format", "ByteProperty", &fmt_detail, &fmt_val));
    tex_payload.extend(b.none());
    tex_payload.extend([0u8; 16]);
    tex_payload.extend(words(&[1]));
    tex_payload.extend(words(&[0, 4, 4, 0]));
    tex_payload.extend(bgra_pixel);
    tex_payload.extend(words(&[1, 1]));
    let tex_export = b.add_export(tex_cls, "Tex_A", tex_payload);
    b.set_outer(tex_export, group);

    let ext = make_external_image2([1, 0, 0, 0], 1, 1, "", "Tex_A.tga");
    let raw_gfx = make_swf(b"CFX", swf_version, &[make_tag(TAG_EXTERNAL_IMAGE2, &ext)]);

    let mut swf_payload = words(&[0]);
    let mut raw_arr = (raw_gfx.len() as u32).to_le_bytes().to_vec();
    raw_arr.extend_from_slice(&raw_gfx);
    swf_payload.extend(b.tag("RawData", "ArrayProperty", &raw_arr));
    let mut refs_arr = 1u32.to_le_bytes().to_vec();
    refs_arr.extend_from_slice(&tex_export.to_le_bytes());
    swf_payload.extend(b.tag("References", "ArrayProperty", &refs_arr));
    swf_payload.extend(b.none());
    let movie_export = b.add_export(swf_cls, "Movie", swf_payload);
    b.set_outer(movie_export, group);

    let pkg = Package::from_decoded(PathBuf::new(), pkg_name.to_string(), b.build()).unwrap();
    (pkg, movie_export)
}

static SWF_CACHE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn repeated_extraction_and_conversion_hit_cache_and_stay_byte_identical_across_distinct_packages() {
    let _guard = SWF_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    clear_swf_extraction_cache();

    let (pkg_a, movie_a) = build_synthetic_single_texture_swf_pkg("SameName", [10, 20, 30, 255], 9);

    let arc1 = extract_swf_movie_cached(&pkg_a, movie_a).expect("first cached extract");
    let arc2 = extract_swf_movie_cached(&pkg_a, movie_a).expect("second cached extract");
    assert!(Arc::ptr_eq(&arc1, &arc2), "repeat extraction must hit cache and share Arc");
    let owned = extract_swf_movie(&pkg_a, movie_a).expect("owned extract");
    assert_eq!(owned, *arc1);
    let (ext_entries, ext_bytes, ext_computes) = extracted_swf_cache().snapshot_stats();
    assert!(ext_entries >= 1);
    assert!(ext_bytes > 0);
    assert!(ext_computes >= 1);

    let conv1 = convert_package_movie(&pkg_a, "UI_Cache.Movie", Path::new("."), None, None)
        .expect("first convert");
    let conv2 = convert_package_movie(&pkg_a, "UI_Cache.Movie", Path::new("."), None, None)
        .expect("second convert");
    assert_eq!(conv1, conv2, "repeated conversion must return byte-identical SWF + report");
    let (conv_entries, conv_bytes, conv_computes) = converted_swf_cache().snapshot_stats();
    assert!(conv_entries >= 1);
    assert!(conv_bytes > 0);
    assert!(conv_computes >= 1);

    // Distinct package with identical source (empty), name, export path, export index, and lengths,
    // differing only in a single texture pixel byte -> must NEVER collide with `pkg_a`.
    let (pkg_b, movie_b) = build_synthetic_single_texture_swf_pkg("SameName", [40, 50, 60, 255], 9);
    assert_eq!(movie_a, movie_b);
    assert_eq!(pkg_a.data.len(), pkg_b.data.len());
    let conv_b = convert_package_movie(&pkg_b, "UI_Cache.Movie", Path::new("."), None, None)
        .expect("distinct texture pkg_b convert");
    assert_ne!(conv1.bytes, conv_b.bytes, "distinct texture bytes must not collide in cache");
    let (_v, body_b, hdr_end_b) = unpack_movie_body(&conv_b.bytes).unwrap();
    let tags_b = read_tags(&body_b, hdr_end_b, body_b.len()).unwrap();
    let pixels_b = zlib_decompress(&tags_b[0].1[7..], 64).unwrap();
    assert_eq!(pixels_b, vec![255, 60, 50, 40]);

    // Distinct package differing only in SWF version byte inside `RawData` -> must NEVER collide.
    let (pkg_c, movie_c) = build_synthetic_single_texture_swf_pkg("SameName", [10, 20, 30, 255], 8);
    assert_eq!(movie_a, movie_c);
    assert_eq!(pkg_a.data.len(), pkg_c.data.len());
    let arc_c = extract_swf_movie_cached(&pkg_c, movie_c).expect("distinct raw_data extract");
    assert!(!Arc::ptr_eq(&arc1, &arc_c));
    assert_eq!(arc_c.raw_data[3], 8);
    let conv_c = convert_package_movie(&pkg_c, "UI_Cache.Movie", Path::new("."), None, None)
        .expect("distinct raw_data convert");
    assert_eq!(conv_c.report.swf_version, 8);
    assert_ne!(conv_c.bytes, conv1.bytes);

    // Clearing caches evicts `pkg_a` so re-extraction allocates a fresh Arc with byte-identical output.
    clear_swf_extraction_cache();
    let arc_post = extract_swf_movie_cached(&pkg_a, movie_a).expect("post-clear extract");
    assert!(!Arc::ptr_eq(&arc1, &arc_post), "clear_swf_extraction_cache must evict prior Arc");
    assert_eq!(*arc_post, *arc1);
    let conv_again = convert_package_movie(&pkg_a, "UI_Cache.Movie", Path::new("."), None, None)
        .expect("post-clear convert");
    assert_eq!(conv_again, conv1);
}

#[test]
fn bounded_cache_eviction_caps_entries_and_bytes_and_concurrent_lookups_coalesce() {
    let local_cache: BoundedBTreeCache<u32, Vec<u8>> = BoundedBTreeCache::new(3, 100);
    for k in 0..5u32 {
        let val = local_cache
            .get_or_try_insert_with(k, || Ok::<_, ()>((vec![k as u8; 30], 30)))
            .expect("insert");
        assert_eq!(val.len(), 30);
    }
    let (entries, total_bytes, computes) = local_cache.snapshot_stats();
    assert_eq!(entries, 3, "entry cap must stay strictly bounded");
    assert_eq!(total_bytes, 90, "byte cap must stay strictly bounded");
    assert_eq!(computes, 5);
    assert!(local_cache.get(&0).is_none(), "oldest key 0 must have been evicted");
    assert!(local_cache.get(&1).is_none(), "second oldest key 1 must have been evicted");
    assert!(local_cache.get(&2).is_some());
    assert!(local_cache.get(&3).is_some());
    assert!(local_cache.get(&4).is_some());

    // Oversized item (> max_bytes) returns cleanly without exceeding budget or evicting cache.
    let huge = local_cache
        .get_or_try_insert_with(99, || Ok::<_, ()>((vec![0xAB; 150], 150)))
        .expect("oversized item");
    assert_eq!(huge.len(), 150);
    let (entries2, total_bytes2, _) = local_cache.snapshot_stats();
    assert_eq!(entries2, 3);
    assert_eq!(total_bytes2, 90);
    assert!(local_cache.get(&99).is_none());

    // Concurrent extraction & conversion across 6 threads returns identical bytes and caches once.
    let _guard = SWF_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    clear_swf_extraction_cache();
    let (pkg, movie_idx) = build_synthetic_single_texture_swf_pkg("ConcurrentPkg", [9, 88, 177, 200], 9);
    let pkg_ref = &pkg;
    let results: Vec<(Arc<ExtractedSwfMovie>, ConvertedSwf)> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..6 {
            handles.push(scope.spawn(move || {
                let ext = extract_swf_movie_cached(pkg_ref, movie_idx).expect("concurrent extract");
                let conv = convert_package_movie(pkg_ref, "UI_Cache.Movie", Path::new("."), None, None)
                    .expect("concurrent convert");
                (ext, conv)
            }));
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (ext, conv) in &results[1..] {
        assert!(
            Arc::ptr_eq(&results[0].0, ext),
            "concurrent extraction must coalesce onto a single cached Arc"
        );
        assert_eq!(ext.as_ref(), results[0].0.as_ref());
        assert_eq!(conv, &results[0].1);
    }
    // Isolated concurrent coalescing counter check (immune to unrelated parallel crate tests).
    let isolated_cache: BoundedBTreeCache<u32, Vec<u8>> = BoundedBTreeCache::new(8, 1024);
    let iso_ref = &isolated_cache;
    let iso_results: Vec<Arc<Vec<u8>>> = std::thread::scope(|scope| {
        let mut hs = Vec::new();
        for _ in 0..6 {
            hs.push(scope.spawn(move || {
                iso_ref
                    .get_or_try_insert_with(7, || Ok::<_, ()>((vec![0x5Au8; 16], 16)))
                    .expect("isolated insert")
            }));
        }
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for r in &iso_results[1..] {
        assert!(Arc::ptr_eq(&iso_results[0], r));
    }
    let (_, _, iso_computes) = isolated_cache.snapshot_stats();
    assert_eq!(iso_computes, 1, "isolated concurrent lookup must coalesce to 1 compute");
}

#[test]
fn multi_image_parallel_conversion_is_bit_identical_to_sequential() {
    // Verify analytical zero-byte Adler-32 matches full byte scan across block & modulo boundaries.
    for n in [0usize, 1, 4, 1000, 65_520, 65_521, 65_522, 65_535, 65_536, 131_072] {
        let zeros = vec![0u8; n];
        assert_eq!(adler32_zeros(n), adler32(&zeros), "adler32_zeros mismatch for n={n}");
    }

    // Build two atlases (one exact-size 32x32, one 16x16 declared 20x20 to test crop) plus a
    // large 160x160 (>65,535 bytes -> multi-block DEFLATE) standalone texture.
    let make_pattern = |w: u32, h: u32, seed: u8| -> RgbaImage {
        let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for y in 0..h {
            for x in 0..w {
                let r = ((x * 7 + y * 13 + u32::from(seed)) & 0xFF) as u8;
                let g = ((x * 11 + y * 5 + u32::from(seed) * 3) & 0xFF) as u8;
                let b = ((x * 3 + y * 17 + u32::from(seed) * 5) & 0xFF) as u8;
                let a = match (x + y + u32::from(seed)) % 4 {
                    0 => 0,
                    1 => 255,
                    2 => 128,
                    _ => ((x * 19 + y * 23) & 0xFF) as u8,
                };
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }
        RgbaImage::new(w, h, rgba).unwrap()
    };

    let mut textures = BTreeMap::new();
    textures.insert("atlas_main".to_string(), make_pattern(32, 32, 1));
    textures.insert("atlas_small".to_string(), make_pattern(16, 16, 2));
    textures.insert("standalone_big".to_string(), make_pattern(160, 160, 3));
    textures.insert("standalone_tiny".to_string(), make_pattern(8, 8, 4));

    let mut sprite_body = Vec::new();
    sprite_body.extend_from_slice(&500u16.to_le_bytes());
    sprite_body.extend_from_slice(&1u16.to_le_bytes());
    sprite_body.extend_from_slice(&make_tag(TAG_END, &[]));

    let mut tags = vec![
        make_tag(
            TAG_EXTERNAL_IMAGE2,
            &make_external_image2([1, 0, 9, 0], 32, 32, "AtlasMain", "Atlas_Main.tga"),
        ),
        make_tag(
            TAG_EXTERNAL_IMAGE2,
            &make_external_image2([2, 0, 9, 0], 20, 20, "AtlasSmall", "Atlas_Small.tga"),
        ),
        // 4 standalone external images (2 found incl. multi-block >65535B, 2 missing incl. multi-block zeros)
        make_tag(
            TAG_EXTERNAL_IMAGE2,
            &make_external_image2([10, 0, 0, 0], 160, 160, "", "Standalone_Big.tga"),
        ),
        make_tag(
            TAG_EXTERNAL_IMAGE2,
            &make_external_image2([11, 0, 0, 0], 8, 8, "", "Standalone_Tiny.tga"),
        ),
        make_tag(
            TAG_EXTERNAL_IMAGE2,
            &make_external_image2([12, 0, 0, 0], 160, 160, "missing_big -nopack", "missing_big.tga"),
        ),
        make_tag(
            TAG_EXTERNAL_IMAGE2,
            &make_external_image2([13, 0, 0, 0], 6, 6, "missing_small -nopack", "missing_small.tga"),
        ),
        // Interleaved DefineSprite without atlases must keep parallel batching active across it.
        make_tag(TAG_DEFINE_SPRITE, &sprite_body),
    ];

    // 10 sub-image crops across both atlases, including partial out-of-bounds crops.
    let sub_rects: [(u16, u16, u16, u16, u16, u16); 10] = [
        (100, 1, 0, 0, 8, 8),
        (101, 1, 8, 0, 24, 16),
        (102, 1, 16, 16, 32, 32),
        (103, 1, 24, 24, 36, 36), // partially out of bounds of 32x32 atlas
        (104, 1, 32, 32, 36, 36), // completely out of bounds of 32x32 atlas
        (105, 2, 0, 0, 12, 12),
        (106, 2, 10, 10, 20, 20), // crosses 16x16 source -> padded 20x20 atlas
        (107, 1, 3, 5, 19, 27),
        (108, 2, 1, 2, 9, 15),
        (109, 1, 0, 0, 32, 32),
    ];
    for (ch, atlas, x1, y1, x2, y2) in sub_rects {
        tags.push(make_tag(TAG_SUB_IMAGE, &make_sub_image(ch, atlas, x1, y1, x2, y2)));
    }

    let cfx = make_swf(b"CFX", 9, &tags);
    let opts = ConvertOptions {
        textures: &textures,
        localization: None,
        font_libraries: None,
    };

    let seq = convert_gfx_to_swf_internal(&cfx, &opts, Some(1)).expect("sequential convert");
    let par4 = convert_gfx_to_swf_internal(&cfx, &opts, Some(4)).expect("parallel(4) convert");
    let par_default = convert_gfx_to_swf(&cfx, &opts).expect("default convert");

    assert_eq!(par4, seq, "parallel(4) multi-image conversion must be bit-identical to sequential");
    assert_eq!(par_default, seq, "default multi-image conversion must be bit-identical to sequential");
    assert_eq!(seq.report.external_images.len(), 6);
    assert_eq!(seq.report.sub_images, 10);
}

#[test]
fn parallel_multi_texture_package_decode_is_bit_identical_to_sequential() {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_cls = b.add_import("Core", "Class", 0, "Package");
    let swf_cls = b.add_import("GFxUI", "Class", 0, "SwfMovie");
    let tex_cls = b.add_import("Engine", "Class", 0, "Texture2D");
    let group = b.add_export(pkg_cls, "UI_MultiTex", Vec::new());

    let mut tex_exports = Vec::new();
    // 4 PF_A8R8G8B8 textures + 1 PF_G8 texture + 1 multi-mip PF_DXT5 texture (6 textures total >= 4).
    for i in 0..4u8 {
        let mut p = words(&[0]);
        let fd = b.fname("EPixelFormat", 0);
        let fv = b.fname("PF_A8R8G8B8", 0);
        p.extend(b.tag_detail("Format", "ByteProperty", &fd, &fv));
        p.extend(b.none());
        p.extend([0u8; 16]);
        p.extend(words(&[1]));
        p.extend(words(&[0, 16, 16, 0]));
        for px in 0..4u8 {
            p.extend([i * 20 + px, i * 30 + px, i * 40 + px, 255]);
        }
        p.extend(words(&[2, 2]));
        let idx = b.add_export(tex_cls, &format!("Tex_Argb_{i}"), p);
        b.set_outer(idx, group);
        tex_exports.push(idx);
    }

    // PF_G8 2x2 texture
    {
        let mut p = words(&[0]);
        let fd = b.fname("EPixelFormat", 0);
        let fv = b.fname("PF_G8", 0);
        p.extend(b.tag_detail("Format", "ByteProperty", &fd, &fv));
        p.extend(b.none());
        p.extend([0u8; 16]);
        p.extend(words(&[1]));
        p.extend(words(&[0, 4, 4, 0]));
        p.extend([10u8, 80, 160, 240]);
        p.extend(words(&[2, 2]));
        let idx = b.add_export(tex_cls, "Tex_Gray", p);
        b.set_outer(idx, group);
        tex_exports.push(idx);
    }

    // Multi-mip PF_DXT5 4x4 (mip 0: 16 bytes) + 2x2 (mip 1: 16 bytes)
    {
        let mut p = words(&[0]);
        let fd = b.fname("EPixelFormat", 0);
        let fv = b.fname("PF_DXT5", 0);
        p.extend(b.tag_detail("Format", "ByteProperty", &fd, &fv));
        p.extend(b.none());
        p.extend([0u8; 16]);
        p.extend(words(&[2])); // 2 mips
        // Mip 0: 4x4 DXT5 (1 block = 16 bytes)
        p.extend(words(&[0, 16, 16, 0]));
        p.extend([200u8, 50, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0x1F, 0xF8, 0x00, 0x07, 0xAA, 0x55, 0xCC, 0x33]);
        p.extend(words(&[4, 4]));
        // Mip 1: 2x2 DXT5 (1 block = 16 bytes, validated but skipped for CPU RGBA decode)
        p.extend(words(&[0, 16, 16, 0]));
        p.extend([255u8; 16]);
        p.extend(words(&[2, 2]));
        let idx = b.add_export(tex_cls, "Tex_Dxt5", p);
        b.set_outer(idx, group);
        tex_exports.push(idx);
    }

    let raw_gfx = make_swf(b"GFX", 9, &[]);
    let mut swf_payload = words(&[0]);
    let mut raw_arr = (raw_gfx.len() as u32).to_le_bytes().to_vec();
    raw_arr.extend_from_slice(&raw_gfx);
    swf_payload.extend(b.tag("RawData", "ArrayProperty", &raw_arr));
    let mut refs_arr = (tex_exports.len() as u32).to_le_bytes().to_vec();
    for &t in &tex_exports {
        refs_arr.extend_from_slice(&t.to_le_bytes());
    }
    swf_payload.extend(b.tag("References", "ArrayProperty", &refs_arr));
    swf_payload.extend(b.none());
    let movie_idx = b.add_export(swf_cls, "MultiMovie", swf_payload);
    b.set_outer(movie_idx, group);

    let pkg = Package::from_decoded(PathBuf::new(), "MultiTexPkg".to_string(), b.build()).unwrap();
    let movie = extract_swf_movie(&pkg, movie_idx).expect("extract MultiMovie");
    assert_eq!(movie.texture_exports.len(), 6);

    let seq = extract_swf_texture_exports(&pkg, &movie.texture_exports, Path::new("."), Some(1))
        .expect("sequential texture decode");
    let par = extract_swf_texture_exports(&pkg, &movie.texture_exports, Path::new("."), Some(4))
        .expect("parallel(4) texture decode");
    let default_tex = extract_swf_movie_textures(&pkg, &movie, Path::new("."))
        .expect("default texture decode");

    assert_eq!(par, seq, "parallel texture decode must be bit-identical to sequential");
    assert_eq!(default_tex, seq);
    assert_eq!(seq.len(), 6);
    // Cross-check mip 0 of PF_DXT5 against full `crate::texture::read_texture`.
    let dxt5_full = crate::texture::read_texture(
        &pkg,
        tex_exports[5],
        SWF_MOVIE_PROPERTY_OFFSET,
        &NoArrayTypes,
        Path::new("."),
    )
    .expect("read_texture DXT5");
    assert_eq!(seq["tex_dxt5"].rgba, dxt5_full.mips[0].rgba);
}

#[test]
fn strict_bounds_and_corruption_checks_preserved_in_parallel_and_cached_paths() {
    let _guard = SWF_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    clear_swf_extraction_cache();
    let empty_tex = BTreeMap::new();
    let opts = ConvertOptions {
        textures: &empty_tex,
        localization: None,
        font_libraries: None,
    };

    // 1. With >= 4 image tags (activating parallel batch planner), a malformed DefineCompactedFont
    //    BEFORE an InvalidSubImageRect must still fail with MalformedCompactedFont (exact order).
    let atlas = make_tag(
        TAG_EXTERNAL_IMAGE2,
        &make_external_image2([1, 0, 9, 0], 8, 8, "a", "a.tga"),
    );
    let good_sub_1 = make_tag(TAG_SUB_IMAGE, &make_sub_image(20, 1, 0, 0, 4, 4));
    let good_sub_2 = make_tag(TAG_SUB_IMAGE, &make_sub_image(21, 1, 4, 0, 8, 4));
    let good_sub_3 = make_tag(TAG_SUB_IMAGE, &make_sub_image(22, 1, 0, 4, 4, 8));
    let good_sub_4 = make_tag(TAG_SUB_IMAGE, &make_sub_image(23, 1, 4, 4, 8, 8));
    let bad_font = make_tag(TAG_COMPACTED_FONT, &[1, 0, b'F', 0, 1]);
    let bad_sub = make_tag(TAG_SUB_IMAGE, &make_sub_image(24, 1, 6, 0, 2, 4));

    let gfx_font_before_sub = make_swf(
        b"GFX",
        9,
        &[
            atlas.clone(),
            good_sub_1.clone(),
            good_sub_2.clone(),
            good_sub_3.clone(),
            good_sub_4.clone(),
            bad_font,
            bad_sub.clone(),
        ],
    );
    for workers in [Some(1), Some(4), None] {
        let err = convert_gfx_to_swf_internal(&gfx_font_before_sub, &opts, workers).unwrap_err();
        assert!(
            matches!(err, SwfMovieError::MalformedCompactedFont(_)),
            "workers={workers:?} expected MalformedCompactedFont, got {err:?}"
        );
    }

    // 2. With >= 4 valid images followed by InvalidSubImageRect or UnknownAtlas, both sequential
    //    and parallel(4) fail with the exact same error.
    let gfx_bad_sub = make_swf(
        b"GFX",
        9,
        &[atlas.clone(), good_sub_1, good_sub_2, good_sub_3, good_sub_4, bad_sub],
    );
    let err_seq = convert_gfx_to_swf_internal(&gfx_bad_sub, &opts, Some(1)).unwrap_err();
    let err_par = convert_gfx_to_swf_internal(&gfx_bad_sub, &opts, Some(4)).unwrap_err();
    assert_eq!(err_seq, err_par);
    assert_eq!(
        err_par,
        SwfMovieError::InvalidSubImageRect {
            character: 24,
            x1: 6,
            y1: 0,
            x2: 2,
            y2: 4,
        }
    );

    // 3. Truncated/corrupt DEFLATE streams remain strictly rejected with fast Huffman table.
    // Truncated fixed-Huffman stream (cut off mid-code) -> Err(Zlib).
    let truncated_fixed: &[u8] = &[120, 156, 243, 47, 72, 205, 0, 0, 0, 0];
    assert!(matches!(
        zlib_decompress(truncated_fixed, 1024),
        Err(SwfMovieError::Zlib(_))
    ));
    // Invalid block type 3 -> Err(Zlib).
    let bad_btype3: &[u8] = &[120, 156, 0x07, 0, 0, 0, 1];
    assert!(matches!(
        zlib_decompress(bad_btype3, 1024),
        Err(SwfMovieError::Zlib(_))
    ));
    // Bad LEN/NLEN on stored block -> Err(Zlib).
    let mut bad_stored = zlib_compress_stored(b"abcd");
    bad_stored[5] ^= 0xFF;
    assert!(matches!(
        zlib_decompress(&bad_stored, 1024),
        Err(SwfMovieError::Zlib(_))
    ));

    // 4. Corrupt SwfMovie export (bad magic in RawData) fails cleanly and is NEVER cached.
    let mut pb = PackageBuilder::new_empty();
    pb.names(["None"]);
    let swf_cls = pb.add_import("GFxUI", "Class", 0, "SwfMovie");
    let mut swf_payload = words(&[0]);
    let bad_raw = b"BAD\x09\x10\x00\x00\x00";
    let mut raw_arr = (bad_raw.len() as u32).to_le_bytes().to_vec();
    raw_arr.extend_from_slice(bad_raw);
    swf_payload.extend(pb.tag("RawData", "ArrayProperty", &raw_arr));
    swf_payload.extend(pb.none());
    let bad_idx = pb.add_export(swf_cls, "CorruptMovie", swf_payload);
    let corrupt_pkg = Package::from_decoded(PathBuf::new(), "CorruptPkg".to_string(), pb.build()).unwrap();
    assert!(matches!(
        extract_swf_movie_cached(&corrupt_pkg, bad_idx),
        Err(SwfMovieError::InvalidHeader(_))
    ));
    assert!(matches!(
        extract_swf_movie_cached(&corrupt_pkg, bad_idx),
        Err(SwfMovieError::InvalidHeader(_))
    ));
    // Verify corrupt extraction never enters the cache (on an isolated cache + via exact key absence).
    let err_cache: BoundedBTreeCache<u32, Vec<u8>> = BoundedBTreeCache::new(8, 1024);
    assert!(err_cache.get_or_try_insert_with(1, || Err::<(Vec<u8>, usize), _>("corrupt")).is_err());
    assert!(err_cache.get(&1).is_none());
    let (err_entries, err_bytes, _) = err_cache.snapshot_stats();
    assert_eq!((err_entries, err_bytes), (0, 0), "errors must never populate cache");
}
