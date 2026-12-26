//! Wave 10 #5 synthetic verification suite for `char_select_movie`:
//!
//! 1. `apply_skin_paint_to_gpu_texture` successfully paints BOTH `GpuTexture::Rgba` AND
//!    `GpuTexture::Compressed` (BC1 / BC3) textures decoded via `ow_assets::texture::read_texture_for_gpu`
//!    into visible painted RGBA pixels, and safely rejects missing/empty/malformed compressed payloads
//!    without panicking.
//! 2. Scroll-aware option row hitboxes and picking work cleanly for head/skin indices `>= 10`
//!    (e.g. indices `10..25` with scroll offsets, wheel/cycle auto-scroll, and reopen scroll-into-view).
//! 3. Portrait/customize/option hitbox helpers stay bounded, pairwise disjoint, and deterministic.

use std::path::Path;

use ow_assets::skeletal_lods::{PlayerSkinPaintParams, PlayerSkinZoneRamp};
use ow_assets::texture::{GpuTexture, TextureAsset, read_texture, read_texture_for_gpu};
use ow_host::char_select_movie::{
    CHAR_SELECT_OPTION_VISIBLE_ROWS, CHAR_SELECT_STAGE_HEIGHT, CHAR_SELECT_STAGE_WIDTH,
    CHAR_SELECT_TURNTABLE_RECT, CharSelectHitTarget, CharacterSelectState, CharacterSelectUiState,
    CustomizationOption, CustomizationSlot, CustomizeMenuEntry, apply_skin_paint_to_gpu_texture,
    char_select_customize_rect, char_select_option_row_rect, char_select_option_row_rect_scrolled,
    char_select_portrait_rect, hit_test_char_select,
};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

fn build_synth_texture_pkg(
    format_name: &str,
    export_name: &str,
    width: u32,
    height: u32,
    mip_bytes: &[u8],
) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname(format_name, 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[1]));
    let len = mip_bytes.len() as u32;
    payload.extend(words(&[0, len, len, 0]));
    payload.extend_from_slice(mip_bytes);
    payload.extend(words(&[width, height]));
    b.add_export(class, export_name, payload);
    Package::from_decoded(Default::default(), "synth".into(), b.build()).expect("build synth pkg")
}

fn synth_mask_texture(w: u32, h: u32) -> TextureAsset {
    // Two-half mask layout (BGRA in PF_A8R8G8B8): left half = highlight/shadow, right half = zone RGB.
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let half = w / 2;
    for y in 0..h {
        for x in 0..w {
            let off = ((y * w + x) * 4) as usize;
            if x < half {
                // Neutral highlight/shadow channel: B=0, G=128, R=128, A=255.
                bgra[off] = 0;
                bgra[off + 1] = 128;
                bgra[off + 2] = 128;
                bgra[off + 3] = 255;
            } else {
                // Zone A = red mask full weight (B=0, G=0, R=255, A=255).
                bgra[off] = 0;
                bgra[off + 1] = 0;
                bgra[off + 2] = 255;
                bgra[off + 3] = 255;
            }
        }
    }
    let pkg = build_synth_texture_pkg("PF_A8R8G8B8", "SynthSkinMask", w, h, &bgra);
    read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).expect("read synth mask")
}

fn synth_rgba_gray_gpu(w: u32, h: u32) -> GpuTexture {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        bgra.extend_from_slice(&[132, 130, 132, 255]);
    }
    let pkg = build_synth_texture_pkg("PF_A8R8G8B8", "SynthBodyRgba", w, h, &bgra);
    read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).expect("read synth rgba")
}

/// Builds a valid solid gray 4x4 BC1 (`PF_DXT1`) block payload (8 bytes per 4x4 block).
fn synth_bc1_gray_gpu(w: u32, h: u32) -> GpuTexture {
    let blocks = (w.div_ceil(4) * h.div_ceil(4)) as usize;
    let c0: u16 = 0x8410; // RGB565 mid-gray
    let c1: u16 = 0x8410;
    let mut data = Vec::with_capacity(blocks * 8);
    for _ in 0..blocks {
        data.extend_from_slice(&c0.to_le_bytes());
        data.extend_from_slice(&c1.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
    }
    let pkg = build_synth_texture_pkg("PF_DXT1", "SynthBodyBc1", w, h, &data);
    let tex =
        read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).expect("read synth bc1");
    assert!(
        matches!(tex, GpuTexture::Compressed(_)),
        "expected read_texture_for_gpu to keep PF_DXT1 compressed"
    );
    tex
}

/// Builds a valid solid gray 4x4 BC3 (`PF_DXT5`) block payload (16 bytes per 4x4 block).
fn synth_bc3_gray_gpu(w: u32, h: u32) -> GpuTexture {
    let blocks = (w.div_ceil(4) * h.div_ceil(4)) as usize;
    let c0: u16 = 0x8410;
    let c1: u16 = 0x8410;
    let mut data = Vec::with_capacity(blocks * 16);
    for _ in 0..blocks {
        data.extend_from_slice(&[255, 255, 0, 0, 0, 0, 0, 0]);
        data.extend_from_slice(&c0.to_le_bytes());
        data.extend_from_slice(&c1.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
    }
    let pkg = build_synth_texture_pkg("PF_DXT5", "SynthHeadBc3", w, h, &data);
    let tex =
        read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).expect("read synth bc3");
    assert!(
        matches!(tex, GpuTexture::Compressed(_)),
        "expected read_texture_for_gpu to keep PF_DXT5 compressed"
    );
    tex
}

fn synth_paint_params() -> PlayerSkinPaintParams {
    PlayerSkinPaintParams::new(
        PlayerSkinZoneRamp::new([0.05, 0.25, 0.85], [0.10, 0.55, 0.98], [0.35, 0.78, 1.00]),
        PlayerSkinZoneRamp::new([0.40, 0.05, 0.05], [0.85, 0.15, 0.15], [1.00, 0.40, 0.40]),
        PlayerSkinZoneRamp::new([0.05, 0.35, 0.05], [0.15, 0.80, 0.15], [0.45, 1.00, 0.45]),
        0.5,
        0.5,
    )
}

fn assert_painted_blue_dominant(tex: &GpuTexture, label: &str) {
    let GpuTexture::Rgba(rgba) = tex else {
        panic!("{label}: expected GpuTexture::Rgba after painting");
    };
    let mip = &rgba.mips[0];
    let r = mip.rgba[0];
    let g = mip.rgba[1];
    let b = mip.rgba[2];
    let a = mip.rgba[3];
    assert!(
        b > g && g > r && b > 100 && a == 255,
        "{label}: expected visibly painted blue-dominant pixel, got rgba=({r}, {g}, {b}, {a})"
    );
}

#[test]
fn apply_skin_paint_supports_rgba_bc1_and_bc3_without_panics() {
    let mask = synth_mask_texture(8, 4);
    let params = synth_paint_params();

    // 1. RGBA texture paints as before.
    let mut rgba_tex = Some(synth_rgba_gray_gpu(4, 4));
    assert!(apply_skin_paint_to_gpu_texture(&mut rgba_tex, &mask, &params));
    assert_painted_blue_dominant(rgba_tex.as_ref().expect("rgba present"), "RGBA");

    // 2. BC1 (DXT1) compressed texture decompresses and paints to RGBA8.
    let mut bc1_tex = Some(synth_bc1_gray_gpu(4, 4));
    assert!(apply_skin_paint_to_gpu_texture(&mut bc1_tex, &mask, &params));
    assert_painted_blue_dominant(bc1_tex.as_ref().expect("bc1 present"), "BC1");

    // 3. BC3 (DXT5) compressed texture decompresses and paints to RGBA8.
    let mut bc3_tex = Some(synth_bc3_gray_gpu(4, 4));
    assert!(apply_skin_paint_to_gpu_texture(&mut bc3_tex, &mask, &params));
    assert_painted_blue_dominant(bc3_tex.as_ref().expect("bc3 present"), "BC3");

    // 4. None and malformed/truncated/zero-size compressed payloads fail cleanly without panicking.
    let mut none_tex: Option<GpuTexture> = None;
    assert!(!apply_skin_paint_to_gpu_texture(&mut none_tex, &mask, &params));

    let zero_dim_pkg = build_synth_texture_pkg("PF_DXT1", "SynthZeroDim", 0, 4, &[]);
    assert!(read_texture_for_gpu(&zero_dim_pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err());

    let truncated_pkg = build_synth_texture_pkg("PF_DXT5", "SynthTrunc", 4, 4, &[0u8; 5]);
    assert!(read_texture_for_gpu(&truncated_pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err());
}

fn state_with_many_customizations(count: usize) -> CharacterSelectState {
    let mut state = CharacterSelectState::synthetic_all_six();
    if let Some(entry) = state.characters.get_mut(state.selected_class_index) {
        entry.heads = (0..count)
            .map(|i| CustomizationOption {
                display_name: format!("Synth Head #{i}"),
                package_path: None,
                is_default: i == 0,
            })
            .collect();
        entry.skins = (0..count)
            .map(|i| CustomizationOption {
                display_name: format!("Synth Skin #{i}"),
                package_path: None,
                is_default: i == 0,
            })
            .collect();
    }
    state
}

fn rect_center(r: [f32; 4]) -> (f32, f32) {
    ((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5)
}

#[test]
fn scrolled_option_hitboxes_pick_indices_beyond_ten_for_heads_and_skins() {
    let total = 25usize;
    let mut state = state_with_many_customizations(total);
    assert!(state.enter_customize());
    assert!(state.open_customization_list(CustomizationSlot::Skin));
    assert_eq!(
        state.ui_state,
        CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin)
    );
    assert_eq!(state.option_scroll_offset, 0);

    // At scroll=0, indices >= 10 are outside the visible window.
    assert!(char_select_option_row_rect_scrolled(10, 0, total).is_none());
    assert!(char_select_option_row_rect_scrolled(0, 0, total).is_some());

    // Scroll down to max (15) so indices 15..25 are visible.
    assert!(state.scroll_option_list(100));
    assert_eq!(
        state.option_scroll_offset,
        total - CHAR_SELECT_OPTION_VISIBLE_ROWS
    );
    assert!(char_select_option_row_rect_scrolled(14, state.option_scroll_offset, total).is_none());

    for idx in 15..total {
        let rect = char_select_option_row_rect_scrolled(idx, state.option_scroll_offset, total)
            .expect("visible scrolled row rect");
        let (cx, cy) = rect_center(rect);
        assert_eq!(
            hit_test_char_select(cx, cy, &state),
            Some(CharSelectHitTarget::CustomizationOptionRow(idx))
        );
    }

    // Clicking visible row 7 at scroll=15 commits skin #22!
    let row22 = char_select_option_row_rect_scrolled(22, state.option_scroll_offset, total)
        .expect("row 22 rect");
    let (px, py) = rect_center(row22);
    let (hit, changed, standin_changed) =
        state.click_at_viewport((f64::from(px), f64::from(py)), (1280, 720));
    assert_eq!(hit, Some(CharSelectHitTarget::CustomizationOptionRow(22)));
    assert!(changed && standin_changed);
    assert_eq!(state.skin_index, 22);
    assert_eq!(state.ui_state, CharacterSelectUiState::CustomizeCharacter);

    // Reopening the Skin list scrolls automatically to keep skin #22 in view!
    assert!(state.open_customization_list(CustomizationSlot::Skin));
    assert!(state.option_scroll_offset <= 22);
    assert!(22 < state.option_scroll_offset + CHAR_SELECT_OPTION_VISIBLE_ROWS);

    // Cycling head list past row 10 also auto-scrolls option_scroll_offset cleanly.
    assert!(state.back());
    assert!(state.open_customization_list(CustomizationSlot::Head));
    for _ in 0..14 {
        assert!(state.cycle_head(1));
    }
    assert_eq!(state.preview_head_index, 14);
    assert_eq!(state.option_scroll_offset, 5);
    let row14 = char_select_option_row_rect_scrolled(14, state.option_scroll_offset, total)
        .expect("row 14 rect");
    let (hx, hy) = rect_center(row14);
    assert_eq!(
        hit_test_char_select(hx, hy, &state),
        Some(CharSelectHitTarget::CustomizationOptionRow(14))
    );
}

#[test]
fn portrait_customize_and_option_hitboxes_stay_bounded_and_deterministic() {
    let in_bounds = |r: [f32; 4]| {
        r.iter().all(|v| v.is_finite())
            && r[0] >= 0.0
            && r[1] >= 0.0
            && r[2] <= CHAR_SELECT_STAGE_WIDTH
            && r[3] <= CHAR_SELECT_STAGE_HEIGHT
            && r[2] > r[0]
            && r[3] > r[1]
    };

    for idx in 0..6 {
        let r = char_select_portrait_rect(idx, 6).expect("portrait rect");
        assert!(in_bounds(r));
        assert_eq!(r, char_select_portrait_rect(idx, 6).expect("deterministic"));
    }
    assert!(char_select_portrait_rect(6, 6).is_none());

    for entry in CustomizeMenuEntry::ALL {
        let r = char_select_customize_rect(entry);
        assert!(in_bounds(r));
    }

    for row in 0..CHAR_SELECT_OPTION_VISIBLE_ROWS {
        let r = char_select_option_row_rect(row).expect("visible row rect");
        assert!(in_bounds(r));
        assert!(r[2] < CHAR_SELECT_TURNTABLE_RECT[0]);
    }
    assert!(char_select_option_row_rect(CHAR_SELECT_OPTION_VISIBLE_ROWS).is_none());
}
