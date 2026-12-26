//! End-to-end synthetic verification for Wave 13 #3:
//! Differentiated `HitmarkerKind::{Normal, Crit, Shield, Blocked}` reticle hitmarkers and
//! `FloatingDamageCallout::{None, Critical, Resist, Blocked}` floating damage callouts (including
//! suppressing the fake `"1"` numeric glyph on zero-damage `Blocked` and `Resist` hits).
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Status: all palettes, banner layouts, and hitmarker silhouettes exercised here remain
//! **UNVERIFIED** against running `Borderlands2.exe` (`AGENTS.md` Rules 4 & 7).
//! Synthetic fixtures only (`AGENTS.md` Rule 9).

use ow_core::units::Rotator;
use ow_host::frame::{Mat4, perspective_reverse_z_infinite, view_matrix};
use ow_host::overlay::{
    FloatingDamageCallout, FloatingDamageView, HitmarkerKind, HitmarkerOverlayState,
    MAX_FLOATING_DAMAGE_RECTS_PER_EVENT, MAX_FLOATING_DAMAGE_TOTAL_RECTS, MAX_HITMARKER_RECTS,
    OverlayRenderer, Rect, rects_floating_damage_numbers, rects_hitmarker, rects_hitmarker_with_kind,
};

fn synthetic_vp() -> Mat4 {
    let p = perspective_reverse_z_infinite(43.0, 16.0 / 9.0, 10.0).expect("valid perspective");
    p.mul(&view_matrix([0.0; 3], Rotator::default()).expect("valid view"))
}

fn assert_valid_bounds(label: &str, width: u32, height: u32, rects: &[Rect]) {
    let (w, h) = (width as f32, height as f32);
    for r in rects {
        assert!(
            r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite(),
            "{label}: non-finite rect coordinate in {r:?}"
        );
        assert!(
            r.x0 >= -0.01 && r.y0 >= -0.01 && r.x1 <= w + 0.01 && r.y1 <= h + 0.01,
            "{label}: rect out of viewport ({width}x{height}): {r:?}"
        );
        assert!(r.x1 >= r.x0 && r.y1 >= r.y0, "{label}: inverted rect {r:?}");
    }
}

#[test]
fn hitmarker_kinds_emit_distinct_bounded_colors_and_geometry() {
    let base = HitmarkerOverlayState {
        alpha: 1.0,
        is_crit: false,
        is_kill: false,
        element_rgb: None,
    };
    let crit_state = HitmarkerOverlayState {
        alpha: 1.0,
        is_crit: true,
        is_kill: false,
        element_rgb: None,
    };

    let normal = rects_hitmarker_with_kind(1280, 720, &base, HitmarkerKind::Normal);
    let crit = rects_hitmarker_with_kind(1280, 720, &crit_state, HitmarkerKind::Crit);
    let shield = rects_hitmarker_with_kind(1280, 720, &base, HitmarkerKind::Shield);
    let blocked = rects_hitmarker_with_kind(1280, 720, &base, HitmarkerKind::Blocked);

    for (label, rs) in [
        ("Normal", &normal),
        ("Crit", &crit),
        ("Shield", &shield),
        ("Blocked", &blocked),
    ] {
        assert!(!rs.is_empty(), "{label} hitmarker must emit rects");
        assert!(
            rs.len() <= MAX_HITMARKER_RECTS,
            "{label} hitmarker exceeded MAX_HITMARKER_RECTS ({} > {MAX_HITMARKER_RECTS})",
            rs.len()
        );
        assert_valid_bounds(label, 1280, 720, rs);
    }

    // Backwards-compatible entry points match explicit Normal/Crit kinds.
    assert_eq!(rects_hitmarker(1280, 720, &base), normal);
    assert_eq!(rects_hitmarker(1280, 720, &crit_state), crit);
    assert_eq!(base.default_kind(), HitmarkerKind::Normal);
    assert_eq!(crit_state.default_kind(), HitmarkerKind::Crit);

    // Distinct palettes across all 4 variants.
    assert!(normal.iter().any(|r| r.srgb[0] >= 240 && r.srgb[1] >= 240 && r.srgb[2] >= 245));
    assert!(crit.iter().any(|r| r.srgb[0] >= 230 && r.srgb[1] <= 60 && r.srgb[2] <= 60));
    assert!(
        shield
            .iter()
            .any(|r| r.srgb[2] >= 240 && r.srgb[1] >= 190 && r.srgb[0] <= 100),
        "Shield hitmarker must include electric cyan/blue ticks"
    );
    assert!(
        shield
            .iter()
            .any(|r| r.srgb[2] >= 240 && r.srgb[1] >= 230 && r.srgb[0] >= 160 && r.srgb[0] <= 195),
        "Shield hitmarker must include bright cyan-white chevron wings"
    );
    assert!(
        blocked
            .iter()
            .any(|r| r.srgb[0] == 156 && r.srgb[1] == 166 && r.srgb[2] == 178),
        "Blocked hitmarker must include metallic grey/steel deflect bars"
    );
    assert!(
        blocked
            .iter()
            .any(|r| r.srgb[0] == 210 && r.srgb[1] == 218 && r.srgb[2] == 226),
        "Blocked hitmarker must include bright steel highlight edge"
    );

    // All 4 outputs are pairwise distinct.
    assert_ne!(normal, crit);
    assert_ne!(normal, shield);
    assert_ne!(normal, blocked);
    assert_ne!(crit, shield);
    assert_ne!(crit, blocked);
    assert_ne!(shield, blocked);

    // Shield + kill stays bounded and emits kill outer accent; Blocked ignores is_kill.
    let kill_state = HitmarkerOverlayState {
        alpha: 1.0,
        is_crit: false,
        is_kill: true,
        element_rgb: None,
    };
    let shield_kill = rects_hitmarker_with_kind(1280, 720, &kill_state, HitmarkerKind::Shield);
    assert!(shield_kill.len() > shield.len());
    assert!(shield_kill.len() <= MAX_HITMARKER_RECTS);
    assert_valid_bounds("ShieldKill", 1280, 720, &shield_kill);

    let blocked_kill = rects_hitmarker_with_kind(1280, 720, &kill_state, HitmarkerKind::Blocked);
    assert_eq!(blocked_kill, blocked, "Blocked hitmarker must suppress kill accent ticks");

    // OverlayRenderer convenience method matches standalone function.
    let mut renderer = OverlayRenderer::with_capacity(256);
    renderer.push_hitmarker_with_kind((1280, 720), &base, HitmarkerKind::Shield);
    assert_eq!(renderer.rects(), shield.as_slice());

    // Non-finite / non-positive alpha and zero viewport produce empty output.
    for bad_alpha in [0.0, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let s = HitmarkerOverlayState {
            alpha: bad_alpha,
            is_crit: false,
            is_kill: false,
            element_rgb: None,
        };
        assert!(rects_hitmarker_with_kind(1280, 720, &s, HitmarkerKind::Shield).is_empty());
        assert!(rects_hitmarker_with_kind(1280, 720, &s, HitmarkerKind::Blocked).is_empty());
    }
    assert!(rects_hitmarker_with_kind(0, 720, &base, HitmarkerKind::Shield).is_empty());
    assert!(rects_hitmarker_with_kind(1280, 0, &base, HitmarkerKind::Blocked).is_empty());
}

#[test]
fn floating_damage_callouts_emit_distinct_banners_and_suppress_zero_damage_one() {
    let vp = synthetic_vp();
    let dmg_color = [250, 240, 120, 255];

    let crit = FloatingDamageView::new_with_callout(
        [800.0, 0.0, 0.0],
        125.0,
        [255, 224, 72, 255],
        FloatingDamageCallout::Critical,
        false,
        0.1,
    );
    let resist_zero = FloatingDamageView::new_with_callout(
        [800.0, 0.0, 0.0],
        0.0,
        dmg_color,
        FloatingDamageCallout::Resist,
        false,
        0.1,
    );
    let resist_partial = FloatingDamageView::new_with_callout(
        [800.0, 0.0, 0.0],
        17.0,
        dmg_color,
        FloatingDamageCallout::Resist,
        false,
        0.1,
    );
    let blocked_zero = FloatingDamageView::new_with_callout(
        [800.0, 0.0, 0.0],
        0.0,
        dmg_color,
        FloatingDamageCallout::Blocked,
        false,
        0.1,
    );
    let blocked_partial = FloatingDamageView::new_with_callout(
        [800.0, 0.0, 0.0],
        4.0,
        dmg_color,
        FloatingDamageCallout::Blocked,
        false,
        0.1,
    );

    let r_crit = rects_floating_damage_numbers(1280, 720, &vp, &[crit]);
    let r_resist_zero = rects_floating_damage_numbers(1280, 720, &vp, &[resist_zero]);
    let r_resist_partial = rects_floating_damage_numbers(1280, 720, &vp, &[resist_partial]);
    let r_blocked_zero = rects_floating_damage_numbers(1280, 720, &vp, &[blocked_zero]);
    let r_blocked_partial = rects_floating_damage_numbers(1280, 720, &vp, &[blocked_partial]);

    for (label, rs) in [
        ("Critical", &r_crit),
        ("ResistZero", &r_resist_zero),
        ("ResistPartial", &r_resist_partial),
        ("BlockedZero", &r_blocked_zero),
        ("BlockedPartial", &r_blocked_partial),
    ] {
        assert!(!rs.is_empty(), "{label} must emit rects");
        assert!(
            rs.len() <= MAX_FLOATING_DAMAGE_RECTS_PER_EVENT,
            "{label} exceeded per-event rect cap ({} > {MAX_FLOATING_DAMAGE_RECTS_PER_EVENT})",
            rs.len()
        );
        assert_valid_bounds(label, 1280, 720, rs);
    }

    // Distinct callout banner fill colors for Critical, Resist, and Blocked.
    assert!(r_crit.iter().any(|r| r.srgb[0] == 184 && r.srgb[1] == 24 && r.srgb[2] == 24));
    assert!(r_resist_zero.iter().any(|r| r.srgb[0] == 44 && r.srgb[1] == 58 && r.srgb[2] == 78));
    assert!(r_blocked_zero.iter().any(|r| r.srgb[0] == 52 && r.srgb[1] == 56 && r.srgb[2] == 64));

    // Zero-damage Blocked and Resist must suppress the fake "1" numeric glyph (no rects in dmg_color).
    assert!(
        !r_blocked_zero.iter().any(|r| r.srgb == dmg_color),
        "zero-damage Blocked must not emit numeric damage glyphs in dmg_color"
    );
    assert!(
        !r_resist_zero.iter().any(|r| r.srgb == dmg_color),
        "zero-damage Resist must not emit numeric damage glyphs in dmg_color"
    );

    // Positive partial Resist / Blocked MUST still render numeric damage glyphs in dmg_color.
    assert!(
        r_resist_partial.iter().any(|r| r.srgb == dmg_color),
        "positive partial Resist must still emit numeric damage glyphs"
    );
    assert!(
        r_blocked_partial.iter().any(|r| r.srgb == dmg_color),
        "positive partial Blocked must still emit numeric damage glyphs"
    );
    assert!(r_resist_partial.len() > r_resist_zero.len());
    assert!(r_blocked_partial.len() > r_blocked_zero.len());

    // Backwards-compatible `new(..., is_critical = true, ...)` resolves to Critical callout.
    let legacy_crit =
        FloatingDamageView::new([800.0, 0.0, 0.0], 125.0, [255, 224, 72, 255], true, false, 0.1);
    assert_eq!(legacy_crit.effective_callout(), FloatingDamageCallout::Critical);
    assert_eq!(rects_floating_damage_numbers(1280, 720, &vp, &[legacy_crit]), r_crit);
}

#[test]
fn floating_damage_rejects_nan_inf_negative_and_bounds_huge_values() {
    let vp = synthetic_vp();
    let white = [255, 255, 255, 255];

    let invalid = [
        FloatingDamageView::new_with_callout(
            [800.0, 0.0, 0.0],
            f32::NAN,
            white,
            FloatingDamageCallout::Blocked,
            false,
            0.1,
        ),
        FloatingDamageView::new_with_callout(
            [800.0, 0.0, 0.0],
            f32::INFINITY,
            white,
            FloatingDamageCallout::Resist,
            false,
            0.1,
        ),
        FloatingDamageView::new_with_callout(
            [800.0, 0.0, 0.0],
            f32::NEG_INFINITY,
            white,
            FloatingDamageCallout::Critical,
            false,
            0.1,
        ),
        FloatingDamageView::new_with_callout(
            [800.0, 0.0, 0.0],
            -12.5,
            white,
            FloatingDamageCallout::None,
            false,
            0.1,
        ),
        FloatingDamageView::new_with_callout(
            [800.0, 0.0, 0.0],
            -0.01,
            white,
            FloatingDamageCallout::Blocked,
            false,
            0.1,
        ),
        FloatingDamageView::new_with_callout(
            [f32::NAN, 0.0, 0.0],
            50.0,
            white,
            FloatingDamageCallout::Resist,
            false,
            0.1,
        ),
    ];
    assert!(
        rects_floating_damage_numbers(1280, 720, &vp, &invalid).is_empty(),
        "NaN/Inf/negative floating damage events must be rejected"
    );

    // Huge finite damage saturates cleanly within per-event and total rect budgets.
    let huge = vec![
        FloatingDamageView::new_with_callout(
            [800.0, 0.0, 0.0],
            1.0e30,
            white,
            FloatingDamageCallout::Critical,
            false,
            0.1,
        );
        80
    ];
    let out = rects_floating_damage_numbers(1280, 720, &vp, &huge);
    assert!(!out.is_empty());
    assert!(out.len() <= MAX_FLOATING_DAMAGE_TOTAL_RECTS);
    assert_valid_bounds("HugeBatch", 1280, 720, &out);
}
