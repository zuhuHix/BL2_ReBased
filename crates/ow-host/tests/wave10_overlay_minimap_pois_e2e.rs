//! End-to-end synthetic verification for Wave 10 #7:
//! Fallback minimap First-Hour POI icons (`CatchARide`, `BountyBoard`, `QuickChange`,
//! `LevelTransition`, `MissionTurnIn`, `MissionAvailable`), clamped outward directional edge
//! arrows for off-radar objectives, and multi-kind `±180 uu` elevation carets in `ow_host::overlay`.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Status: all icon geometries, palettes, arrow layouts, and elevation threshold rules exercised
//! here remain **UNVERIFIED** against running `Borderlands2.exe` (`AGENTS.md` Rules 4 & 7).
//! Synthetic fixtures only (`AGENTS.md` Rule 9).

use std::collections::BTreeSet;

use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_host::overlay::{
    MinimapBlip, MinimapBlipKind, MinimapOverlayState, OverlayRenderer, Rect, rects_minimap,
};

const EXPECTED_MAX_MINIMAP_RECTS: usize = 3584;
const ELEV_UP_COLOR: [u8; 4] = [255, 208, 208, 255];
const ELEV_DOWN_COLOR: [u8; 4] = [255, 172, 172, 255];

fn base_state(yaw: f32, blips: Vec<MinimapBlip>) -> MinimapOverlayState {
    MinimapOverlayState {
        visible: true,
        player_pos: [0.0, 0.0, 0.0],
        player_yaw_rad: yaw,
        radar_range_uu: 1000.0,
        area_label: "Synth Sanctuary".to_string(),
        blips,
    }
}

fn blip(pos: [f32; 3], kind: MinimapBlipKind) -> MinimapBlip {
    MinimapBlip {
        world_pos: pos,
        kind,
        host_label: None,
    }
}

fn assert_minimap_invariants(label: &str, width: u32, height: u32, rects: &[Rect]) {
    assert!(!rects.is_empty(), "{label} ({width}x{height}) must emit minimap rects");
    assert!(
        rects.len() <= EXPECTED_MAX_MINIMAP_RECTS,
        "{label} ({width}x{height}) exceeded rect cap: {} > {EXPECTED_MAX_MINIMAP_RECTS}",
        rects.len()
    );
    let bg = rects[0];
    let w = width as f32;
    let h = height as f32;
    for (i, r) in rects.iter().enumerate() {
        assert!(
            r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite(),
            "{label} rect {i} non-finite: {r:?}"
        );
        assert!(
            r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= w && r.y1 <= h,
            "{label} rect {i} out of viewport {width}x{height}: {r:?}"
        );
        assert!(
            r.x1 > r.x0 && r.y1 > r.y0,
            "{label} rect {i} degenerate area: {r:?}"
        );
        if width >= 100 && height >= 100 {
            assert!(
                r.x0 >= bg.x0 - 0.5
                    && r.x1 <= bg.x1 + 0.5
                    && r.y0 >= bg.y0 - 0.5
                    && r.y1 <= bg.y1 + 0.5,
                "{label} rect {i} escaped minimap frame {bg:?}: {r:?}"
            );
        }
    }
}

fn diff_extra_rects(base: &[Rect], with_blip: &[Rect]) -> Vec<Rect> {
    with_blip
        .iter()
        .copied()
        .filter(|r| !base.iter().any(|b| b == r))
        .collect()
}

fn centroid(rects: &[Rect]) -> (f32, f32) {
    assert!(!rects.is_empty(), "centroid requires non-empty rect slice");
    let mut sx = 0.0_f64;
    let mut sy = 0.0_f64;
    for r in rects {
        sx += f64::from(0.5 * (r.x0 + r.x1));
        sy += f64::from(0.5 * (r.y0 + r.y1));
    }
    let n = rects.len() as f64;
    ((sx / n) as f32, (sy / n) as f32)
}

#[test]
fn wave10_all_new_first_hour_poi_kinds_emit_distinct_bounded_geometry() {
    let (w, h) = (1280u32, 720u32);
    let empty = rects_minimap(w, h, &base_state(0.0, Vec::new()));
    assert_minimap_invariants("empty", w, h, &empty);

    let all_kinds = [
        ("Enemy", MinimapBlipKind::Enemy),
        ("FriendlyNpc", MinimapBlipKind::FriendlyNpc),
        ("Vendor", MinimapBlipKind::Vendor),
        ("FastTravel", MinimapBlipKind::FastTravel),
        ("MissionObjective", MinimapBlipKind::MissionObjective),
        ("LootRare", MinimapBlipKind::LootRare),
        ("LootLegendary", MinimapBlipKind::LootLegendary),
        ("TurretOrCompanion", MinimapBlipKind::TurretOrCompanion),
        ("CatchARide", MinimapBlipKind::CatchARide),
        ("BountyBoard", MinimapBlipKind::BountyBoard),
        ("QuickChange", MinimapBlipKind::QuickChange),
        ("LevelTransition", MinimapBlipKind::LevelTransition),
        ("MissionTurnIn", MinimapBlipKind::MissionTurnIn),
        ("MissionAvailable", MinimapBlipKind::MissionAvailable),
    ];

    let mut seen_signatures: BTreeSet<Vec<[u8; 4]>> = BTreeSet::new();
    for (name, kind) in all_kinds {
        let st = base_state(0.0, vec![blip([350.0, 200.0, 0.0], kind)]);
        let mut renderer = OverlayRenderer::new();
        renderer.push_minimap((w, h), &st);
        let rs = renderer.into_rects();
        assert_eq!(rs, rects_minimap(w, h, &st), "{name} renderer/free-fn parity");
        assert_minimap_invariants(name, w, h, &rs);

        let extra = diff_extra_rects(&empty, &rs);
        assert!(
            extra.len() >= 3,
            "{name} must emit visible multi-rect icon geometry, got {}",
            extra.len()
        );
        let mut colors: Vec<[u8; 4]> = extra.iter().map(|r| r.srgb).collect();
        colors.sort_unstable();
        colors.dedup();
        assert!(
            seen_signatures.insert(colors.clone()),
            "{name} collided with another blip kind's color signature: {colors:?}"
        );
    }

    // Verify malformed/NaN/Inf blips produce zero extra geometry and never panic.
    let bad_state = base_state(
        0.0,
        vec![
            blip([f32::NAN, 0.0, 0.0], MinimapBlipKind::CatchARide),
            blip([0.0, f32::INFINITY, 0.0], MinimapBlipKind::BountyBoard),
            blip([0.0, 0.0, f32::NEG_INFINITY], MinimapBlipKind::QuickChange),
            blip([f32::NAN, f32::NAN, 0.0], MinimapBlipKind::MissionTurnIn),
            blip([f32::INFINITY, 50.0, 0.0], MinimapBlipKind::MissionAvailable),
            blip([50.0, f32::NEG_INFINITY, 0.0], MinimapBlipKind::LevelTransition),
        ],
    );
    let bad_rs = rects_minimap(w, h, &bad_state);
    assert_eq!(bad_rs, empty, "all malformed NaN/Inf POI blips must be skipped cleanly");

    // Tiny/narrow viewports never panic and stay bounded.
    for (tw, th) in [(1, 1), (16, 16), (32, 720), (1280, 32)] {
        let st = base_state(
            0.35,
            vec![
                blip([500.0, 0.0, 260.0], MinimapBlipKind::CatchARide),
                blip([9000.0, 9000.0, 0.0], MinimapBlipKind::MissionTurnIn),
                blip([-9000.0, 0.0, -300.0], MinimapBlipKind::MissionAvailable),
            ],
        );
        let rs = rects_minimap(tw, th, &st);
        assert_minimap_invariants("tiny", tw, th, &rs);
    }
}

#[test]
fn wave10_clamped_off_radar_objectives_emit_outward_directional_edge_arrows() {
    let (w, h) = (1280u32, 720u32);
    let empty = rects_minimap(w, h, &base_state(0.0, Vec::new()));
    let bg = empty[0];
    let cx = 0.5 * (bg.x0 + bg.x1);
    let cy = 0.5 * (bg.y0 + bg.y1);

    let directions = [
        ("N", [1.0_f32, 0.0]),
        ("E", [0.0, 1.0]),
        ("S", [-1.0, 0.0]),
        ("W", [0.0, -1.0]),
        ("NE", [1.0, 1.0]),
        ("SE", [-1.0, 1.0]),
        ("SW", [-1.0, -1.0]),
        ("NW", [1.0, -1.0]),
    ];

    for kind in [
        MinimapBlipKind::MissionObjective,
        MinimapBlipKind::MissionTurnIn,
        MinimapBlipKind::MissionAvailable,
        MinimapBlipKind::LevelTransition,
    ] {
        for (dir_name, [wx, wy]) in directions {
            let norm = sqrt_f64(f64::from(wx * wx + wy * wy)) as f32;
            let ux = wx / norm;
            let uy = wy / norm;

            // Exactly on the rim (dist == 1.0): NOT clamped -> no outward arrow.
            let rim_rs = rects_minimap(
                w,
                h,
                &base_state(0.0, vec![blip([ux * 1000.0, uy * 1000.0, 0.0], kind)]),
            );
            // Far beyond radar range (dist == 10.0): clamped -> outward directional chevron added.
            let far_rs = rects_minimap(
                w,
                h,
                &base_state(0.0, vec![blip([ux * 10_000.0, uy * 10_000.0, 0.0], kind)]),
            );
            assert_minimap_invariants(dir_name, w, h, &rim_rs);
            assert_minimap_invariants(dir_name, w, h, &far_rs);

            let arrow_rects = diff_extra_rects(&rim_rs, &far_rs);
            assert!(
                arrow_rects.len() >= 5,
                "{kind:?} heading {dir_name}: expected outward edge arrow rects, got {}",
                arrow_rects.len()
            );

            // Screen-space outward unit vector for yaw=0: screen_x = +world_y, screen_y = -world_x.
            let screen_dx = uy;
            let screen_dy = -ux;

            let (rim_x, rim_y) = centroid(&diff_extra_rects(&empty, &rim_rs));
            let (arr_x, arr_y) = centroid(&arrow_rects);

            let dot_outward = (arr_x - rim_x) * screen_dx + (arr_y - rim_y) * screen_dy;
            assert!(
                dot_outward > 4.0,
                "{kind:?} heading {dir_name}: arrow centroid ({arr_x}, {arr_y}) must lie strictly outward from rim icon ({rim_x}, {rim_y}), dot={dot_outward}"
            );

            // Verify arrow stays radially aligned with the target direction from minimap center.
            let vx = arr_x - cx;
            let vy = arr_y - cy;
            let vlen = sqrt_f64(f64::from(vx * vx + vy * vy)) as f32;
            let align = (vx / vlen) * screen_dx + (vy / vlen) * screen_dy;
            assert!(
                align > 0.96,
                "{kind:?} heading {dir_name}: arrow misaligned with target vector (cos={align})"
            );
        }
    }
}

#[test]
fn wave10_multi_kind_elevation_carets_respect_180_uu_threshold() {
    let (w, h) = (1280u32, 720u32);
    let kinds = [
        ("Enemy", MinimapBlipKind::Enemy),
        ("FriendlyNpc", MinimapBlipKind::FriendlyNpc),
        ("FastTravel", MinimapBlipKind::FastTravel),
        ("MissionObjective", MinimapBlipKind::MissionObjective),
        ("MissionTurnIn", MinimapBlipKind::MissionTurnIn),
        ("MissionAvailable", MinimapBlipKind::MissionAvailable),
        ("CatchARide", MinimapBlipKind::CatchARide),
    ];

    for (name, kind) in kinds {
        // Exactly at and inside ±180 uu threshold -> NO caret.
        for level_dz in [0.0_f32, 120.0, -120.0, 180.0, -180.0] {
            let rs = rects_minimap(w, h, &base_state(0.0, vec![blip([450.0, 0.0, level_dz], kind)]));
            assert!(
                !rs.iter().any(|r| r.srgb == ELEV_UP_COLOR || r.srgb == ELEV_DOWN_COLOR),
                "{name} at dz={level_dz} must NOT show an elevation caret"
            );
        }

        // Above +180 uu -> UP caret strictly above icon centroid.
        let flat_rs = rects_minimap(w, h, &base_state(0.0, vec![blip([450.0, 0.0, 0.0], kind)]));
        let empty = rects_minimap(w, h, &base_state(0.0, Vec::new()));
        let (_, icon_y) = centroid(&diff_extra_rects(&empty, &flat_rs));

        let hi_rs = rects_minimap(w, h, &base_state(0.0, vec![blip([450.0, 0.0, 260.0], kind)]));
        let up_rects: Vec<Rect> = hi_rs.iter().copied().filter(|r| r.srgb == ELEV_UP_COLOR).collect();
        assert_eq!(up_rects.len(), 3, "{name} at dz=+260 must render 3-rect up caret");
        assert!(!hi_rs.iter().any(|r| r.srgb == ELEV_DOWN_COLOR));
        let (_, up_y) = centroid(&up_rects);
        assert!(up_y < icon_y, "{name} up caret ({up_y}) must sit above icon ({icon_y})");

        // Below -180 uu -> DOWN caret strictly below icon centroid.
        let lo_rs = rects_minimap(w, h, &base_state(0.0, vec![blip([450.0, 0.0, -260.0], kind)]));
        let dn_rects: Vec<Rect> = lo_rs.iter().copied().filter(|r| r.srgb == ELEV_DOWN_COLOR).collect();
        assert_eq!(dn_rects.len(), 3, "{name} at dz=-260 must render 3-rect down caret");
        assert!(!lo_rs.iter().any(|r| r.srgb == ELEV_UP_COLOR));
        let (_, dn_y) = centroid(&dn_rects);
        assert!(dn_y > icon_y, "{name} down caret ({dn_y}) must sit below icon ({icon_y})");
    }
}

#[test]
fn wave10_minimap_rect_count_strictly_bounded_under_blip_flood() {
    let mut blips = Vec::with_capacity(512);
    for i in 0..512 {
        let ang = (i as f64) * 0.17;
        let dz = if i % 2 == 0 { 400.0 } else { -400.0 };
        let kind = match i % 4 {
            0 => MinimapBlipKind::MissionTurnIn,
            1 => MinimapBlipKind::MissionAvailable,
            2 => MinimapBlipKind::LevelTransition,
            _ => MinimapBlipKind::MissionObjective,
        };
        blips.push(blip(
            [(cos_f64(ang) as f32) * 15_000.0, (sin_f64(ang) as f32) * 15_000.0, dz],
            kind,
        ));
    }

    let rs = rects_minimap(1280, 720, &base_state(0.25, blips));
    assert_minimap_invariants("flood", 1280, 720, &rs);
}
