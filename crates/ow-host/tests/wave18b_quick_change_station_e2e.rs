//! Wave 18B #3 E2E verification suite for the In-Game Quick-Change Station UI/Session Controller
//! in `ow_host::char_select_movie` (Liar's Berg & Sanctuary Quick-Change stations).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). All host-side Quick-Change UI/respec rules are
//! labeled `UNVERIFIED` until confirmed in a live `Borderlands2.exe` session.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ow_assets::skeletal_lods::{PlayerSkinPaintParams, PlayerSkinZoneRamp};
use ow_assets::texture::{GpuTexture, TextureAsset, read_texture, read_texture_for_gpu};
use ow_host::char_select_movie::{
    CharacterSelectEntry, CustomizationOption, MAX_CHARACTER_NAME_CHARS, QuickChangeSession,
    QuickChangeStatus, QuickChangeTab, compute_skill_respec_cost, sanitize_quick_change_name,
};
use ow_host::pause_movie::VaultHunterClass;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};
use ow_save::model::PlayerSaveGame;

fn assert_send_sync<T: Send + Sync>() {}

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
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let half = w / 2;
    for y in 0..h {
        for x in 0..w {
            let off = ((y * w + x) * 4) as usize;
            if x < half {
                bgra[off] = 0;
                bgra[off + 1] = 128;
                bgra[off + 2] = 128;
                bgra[off + 3] = 255;
            } else {
                // Zone A full weight (red channel).
                bgra[off] = 0;
                bgra[off + 1] = 0;
                bgra[off + 2] = 255;
                bgra[off + 3] = 255;
            }
        }
    }
    let pkg = build_synth_texture_pkg("PF_A8R8G8B8", "SynthQCMask", w, h, &bgra);
    read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).expect("read synth mask")
}

fn synth_bc1_gray_gpu(w: u32, h: u32) -> GpuTexture {
    let blocks = (w.div_ceil(4) * h.div_ceil(4)) as usize;
    let c0: u16 = 0x8410;
    let c1: u16 = 0x8410;
    let mut data = Vec::with_capacity(blocks * 8);
    for _ in 0..blocks {
        data.extend_from_slice(&c0.to_le_bytes());
        data.extend_from_slice(&c1.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
    }
    let pkg = build_synth_texture_pkg("PF_DXT1", "SynthQCBodyBc1", w, h, &data);
    read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).expect("read synth bc1")
}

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
    let pkg = build_synth_texture_pkg("PF_DXT5", "SynthQCSkinBc3", w, h, &data);
    read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).expect("read synth bc3")
}

fn synth_entry_with_cosmetics() -> CharacterSelectEntry {
    CharacterSelectEntry {
        class: VaultHunterClass::Siren,
        character_name: "SynthMaya".to_string(),
        class_name: "Siren".to_string(),
        action_skill_description: "Synth Phaselock".to_string(),
        combat_style_description: "Synth Elemental".to_string(),
        portrait_swf_url: "/ package/UI_CharacterPortraits/Siren".to_string(),
        heads: vec![
            CustomizationOption {
                display_name: "Default Head".to_string(),
                package_path: Some(PathBuf::from("CD_Siren_Head_Default_SF.upk")),
                is_default: true,
            },
            CustomizationOption {
                display_name: "Synth Head Beta".to_string(),
                package_path: Some(PathBuf::from("CD_Siren_Head_Beta_SF.upk")),
                is_default: false,
            },
            CustomizationOption {
                display_name: "Synth Head Gamma".to_string(),
                package_path: Some(PathBuf::from("CD_Siren_Head_Gamma_SF.upk")),
                is_default: false,
            },
            CustomizationOption {
                display_name: "Synth Head Delta".to_string(),
                package_path: Some(PathBuf::from("CD_Siren_Head_Delta_SF.upk")),
                is_default: false,
            },
        ],
        skins: vec![
            CustomizationOption {
                display_name: "Default Skin".to_string(),
                package_path: Some(PathBuf::from("CD_Siren_Skin_Default_SF.upk")),
                is_default: true,
            },
            CustomizationOption {
                display_name: "Synth Skin Ember".to_string(),
                package_path: Some(PathBuf::from("CD_Siren_Skin_Ember_SF.upk")),
                is_default: false,
            },
            CustomizationOption {
                display_name: "Synth Skin Frost".to_string(),
                package_path: Some(PathBuf::from("CD_Siren_Skin_Frost_SF.upk")),
                is_default: false,
            },
        ],
    }
}

#[test]
fn quick_change_types_are_send_and_sync() {
    assert_send_sync::<QuickChangeSession>();
    assert_send_sync::<QuickChangeTab>();
    assert_send_sync::<QuickChangeStatus>();
}

#[test]
fn tab_cycling_wraps_across_all_four_tabs() {
    let mut session = QuickChangeSession::synthetic_default("Sanctuary Quick-Change");
    assert_eq!(session.active_tab, QuickChangeTab::Head);
    session.cycle_tab(1);
    assert_eq!(session.active_tab, QuickChangeTab::Skin);
    session.cycle_tab(1);
    assert_eq!(session.active_tab, QuickChangeTab::Rename);
    session.cycle_tab(1);
    assert_eq!(session.active_tab, QuickChangeTab::RespecSkills);
    session.cycle_tab(1);
    assert_eq!(session.active_tab, QuickChangeTab::Head);
    session.cycle_tab(-1);
    assert_eq!(session.active_tab, QuickChangeTab::RespecSkills);
    assert_eq!(QuickChangeTab::ALL.len(), 4);
    for (i, tab) in QuickChangeTab::ALL.iter().enumerate() {
        assert_eq!(tab.index(), i);
        assert_eq!(QuickChangeTab::from_index(i), *tab);
        assert!(!tab.label().is_empty());
    }
}

#[test]
fn head_skin_preview_revert_on_cancel_vs_commit_on_apply() {
    let entry = synth_entry_with_cosmetics();
    let mut cancel_session =
        QuickChangeSession::from_entry("Liar's Berg", entry.clone(), "SynthMaya", 0, 0, 5_000, 5, 2);
    assert_eq!(cancel_session.status, QuickChangeStatus::Open);
    assert!(!cancel_session.has_pending_changes());

    assert!(cancel_session.cycle_head(2));
    assert!(cancel_session.cycle_skin(1));
    cancel_session.set_draft_name("TempPreview");
    assert!(cancel_session.has_pending_changes());
    assert_eq!(cancel_session.preview_head_index, 2);
    assert_eq!(cancel_session.preview_skin_index, 1);
    assert_eq!(
        cancel_session.preview_head().map(|o| o.display_name.as_str()),
        Some("Synth Head Gamma")
    );
    assert_eq!(
        cancel_session.preview_skin().map(|o| o.display_name.as_str()),
        Some("Synth Skin Ember")
    );

    cancel_session.cancel();
    assert_eq!(cancel_session.status, QuickChangeStatus::Cancelled);
    assert_eq!(cancel_session.preview_head_index, 0);
    assert_eq!(cancel_session.preview_skin_index, 0);
    assert_eq!(cancel_session.draft_name, "SynthMaya");
    assert_eq!(cancel_session.committed_head_index, 0);
    assert_eq!(cancel_session.committed_skin_index, 0);
    assert_eq!(cancel_session.committed_name, "SynthMaya");
    assert!(!cancel_session.has_pending_changes());
    // Edits after cancel are ignored.
    assert!(!cancel_session.cycle_head(1));
    assert!(!cancel_session.cycle_skin(1));

    // Now test commit-on-apply path and PlayerSaveGame persistence.
    let mut apply_session =
        QuickChangeSession::from_entry("Sanctuary", entry, "SynthMaya", 0, 0, 2_500, 8, 1);
    assert!(apply_session.select_head(3));
    assert!(apply_session.select_skin(2));
    apply_session.set_draft_name("CrimsonSiren");
    assert!(apply_session.has_pending_changes());

    let result = apply_session.apply();
    assert!(result.changed);
    assert_eq!(result.class, VaultHunterClass::Siren);
    assert_eq!(result.head_index, 3);
    assert_eq!(result.skin_index, 2);
    assert_eq!(result.head_name, "Synth Head Delta");
    assert_eq!(result.skin_name, "Synth Skin Frost");
    assert_eq!(result.player_name, "CrimsonSiren");
    assert_eq!(apply_session.status, QuickChangeStatus::Applied);
    assert!(!apply_session.has_pending_changes());

    let mut save = PlayerSaveGame::default();
    apply_session.apply_to_save(&mut save);
    assert_eq!(save.character.character_name, "CrimsonSiren");
    assert_eq!(save.character.head_customization, "Synth Head Delta");
    assert_eq!(save.character.skin_customization, "Synth Skin Frost");
    assert_eq!(save.wallet.money, 2_500);
}

#[test]
fn live_skin_paint_preview_repaints_bc1_and_bc3_textures() {
    let session = QuickChangeSession::synthetic_default("Sanctuary");
    let mask = synth_mask_texture(16, 16);
    let paint = PlayerSkinPaintParams::new(
        PlayerSkinZoneRamp::new([0.25, 0.0, 0.0], [0.95, 0.15, 0.1], [1.0, 0.5, 0.3]),
        PlayerSkinZoneRamp::new([1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 1.0]),
        PlayerSkinZoneRamp::new([1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 1.0]),
        1.0,
        1.0,
    );

    for (label, tex) in [
        ("BC1", synth_bc1_gray_gpu(16, 16)),
        ("BC3", synth_bc3_gray_gpu(16, 16)),
    ] {
        let mut diffuse = Some(tex);
        let painted = session.apply_live_skin_preview(&mut diffuse, &mask, &paint);
        assert!(painted, "{label} repaint must succeed");
        match diffuse {
            Some(GpuTexture::Rgba(rgba)) => {
                assert!(!rgba.mips.is_empty(), "{label} RGBA mip missing");
                let px = &rgba.mips[0].rgba;
                assert!(
                    px.chunks_exact(4).any(|p| p[0] > p[2].saturating_add(20)),
                    "{label} painted texture should reflect red-tinted zone_a ramp"
                );
            }
            other => panic!("expected Rgba after {label} repaint, got {other:?}"),
        }
    }
}

#[test]
fn utf8_character_rename_caps_at_15_scalars_strips_controls_and_falls_back_on_blank() {
    let mut session = QuickChangeSession::synthetic_default("Sanctuary");

    // Multi-byte UTF-8: accented, CJK, and emoji scalars (> 15 bytes, exactly 15+ scalars).
    let long_utf8 = "Mäyä\u{0007}日本語🎮🔥✨🚀🌟💫⭐🎯 extra";
    session.set_draft_name(long_utf8);
    assert_eq!(session.draft_name.chars().count(), MAX_CHARACTER_NAME_CHARS);
    assert!(!session.draft_name.chars().any(|c| c.is_control()));
    assert!(!session.push_name_char('X'), "must reject 16th Unicode scalar");
    assert!(session.backspace_name());
    assert_eq!(session.draft_name.chars().count(), MAX_CHARACTER_NAME_CHARS - 1);
    assert!(!session.push_name_char('\n'), "must reject control char");
    assert!(session.push_name_char('é'));
    assert_eq!(session.draft_name.chars().count(), MAX_CHARACTER_NAME_CHARS);

    // Direct apply preserves the 15-scalar UTF-8 name without byte-boundary slicing.
    let res = session.apply();
    assert_eq!(res.player_name.chars().count(), MAX_CHARACTER_NAME_CHARS);

    // Blank / whitespace-only / control-only names fall back cleanly to previous committed name.
    assert_eq!(sanitize_quick_change_name("", "Maya"), "Maya");
    assert_eq!(sanitize_quick_change_name("   \t\r\n  ", "Maya"), "Maya");
    assert_eq!(sanitize_quick_change_name("\x00\x07\x1b", "Maya"), "Maya");
    assert_eq!(sanitize_quick_change_name("   ", "   "), "Vault Hunter");

    let mut blank_session = QuickChangeSession::synthetic_default("Liar's Berg");
    blank_session.set_draft_name("   \t\x07  ");
    let blank_res = blank_session.apply();
    assert_eq!(blank_res.player_name, "SynthMaya");
    assert!(!blank_res.changed);
}

#[test]
fn skill_respec_seven_percent_math_and_overflow_safety() {
    // Pure fee formula checks (UNVERIFIED 7% rule).
    assert_eq!(compute_skill_respec_cost(0, 10), 0);
    assert_eq!(compute_skill_respec_cost(10_000, 0), 0);
    assert_eq!(compute_skill_respec_cost(0, 0), 0);
    assert_eq!(compute_skill_respec_cost(1, 5), 0);
    assert_eq!(compute_skill_respec_cost(99, 5), 6);
    assert_eq!(compute_skill_respec_cost(100, 1), 7);
    assert_eq!(compute_skill_respec_cost(10_000, 12), 700);
    assert_eq!(
        compute_skill_respec_cost(u32::MAX, 50),
        ((u64::from(u32::MAX) * 7) / 100) as u32
    );

    // Session execution: refunds spent points, deducts 7% cash, guards double respec.
    let mut session = QuickChangeSession::synthetic_default("Sanctuary");
    assert_eq!(session.cash, 10_000);
    assert_eq!(session.spent_skill_points, 12);
    assert_eq!(session.available_skill_points, 3);
    assert_eq!(session.preview_respec_cost(), 700);

    let first = session.execute_skill_respec();
    assert!(first.applied);
    assert_eq!(first.cost, 700);
    assert_eq!(first.new_cash, 9_300);
    assert_eq!(first.refunded_points, 12);
    assert_eq!(first.new_available_points, 15);
    assert_eq!(session.spent_skill_points, 0);
    assert_eq!(session.available_skill_points, 15);
    assert_eq!(session.total_respecs_performed, 1);

    // Second respec with 0 spent points is a free no-op.
    let second = session.execute_skill_respec();
    assert!(!second.applied);
    assert_eq!(second.cost, 0);
    assert_eq!(second.refunded_points, 0);
    assert_eq!(session.cash, 9_300);
    assert_eq!(session.total_respecs_performed, 1);

    // Cancelling cosmetic previews after respec preserves the committed respec transaction.
    session.cycle_head(1);
    session.cancel();
    assert_eq!(session.preview_head_index, 0);
    assert_eq!(session.cash, 9_300);
    assert_eq!(session.spent_skill_points, 0);
    assert_eq!(session.available_skill_points, 15);
}

#[test]
fn unlocked_cosmetics_filter_restricts_selection_and_snaps_locked_indices() {
    let entry = synth_entry_with_cosmetics();
    let mut session = QuickChangeSession::from_entry(
        "Sanctuary",
        entry,
        "SynthMaya",
        2, // Gamma (will become locked!)
        2, // Frost (will become locked!)
        1_000,
        5,
        0,
    );

    // No filter installed -> all heads & skins selectable.
    assert_eq!(session.selectable_heads().len(), 4);
    assert_eq!(session.selectable_skins().len(), 3);

    // Install unlocked filter matching one head by package stem (case-insensitive) and one skin
    // by display name. Default options MUST stay unlocked automatically.
    let mut heads = BTreeSet::new();
    heads.insert("cd_siren_head_delta_sf".to_string());
    let mut skins = BTreeSet::new();
    skins.insert("synth skin ember".to_string());
    session.set_unlocked_cosmetics(Some(heads), Some(skins));

    let selectable_heads: Vec<usize> = session.selectable_heads().into_iter().map(|(i, _)| i).collect();
    let selectable_skins: Vec<usize> = session.selectable_skins().into_iter().map(|(i, _)| i).collect();
    assert_eq!(selectable_heads, vec![0, 3]);
    assert_eq!(selectable_skins, vec![0, 1]);

    // Previously locked committed/preview indices snapped back to Default (0).
    assert_eq!(session.committed_head_index, 0);
    assert_eq!(session.preview_head_index, 0);
    assert_eq!(session.committed_skin_index, 0);
    assert_eq!(session.preview_skin_index, 0);

    // Locked options cannot be selected directly.
    assert!(!session.select_head(1));
    assert!(!session.select_head(2));
    assert!(!session.select_skin(2));

    // Cycling skips locked indices cleanly.
    assert!(session.cycle_head(1));
    assert_eq!(session.preview_head_index, 3);
    assert!(session.cycle_head(1));
    assert_eq!(session.preview_head_index, 0);
    assert!(session.cycle_skin(1));
    assert_eq!(session.preview_skin_index, 1);
    assert!(session.cycle_skin(1));
    assert_eq!(session.preview_skin_index, 0);
}
