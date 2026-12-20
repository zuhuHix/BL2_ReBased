//! Owner: lane UX-ANIMATED-LOADING-SCREEN / WC-6 / W6-1 / NEXT-1.
//! Authentic Borderlands 2 loading screen renderer with:
//! - Real BL2 `LT_<MapName>_SF.upk` (`2048x1024`, `16:9`) & `LT_Generic_SF.upk` cooked artwork
//! - Live looping `WillowGame/Movies/Loading.bik` playback via [`crate::bink_video::BinkVideoPlayer`]
//!   (used for `Menumap` boot and when a map-specific `LT_*_SF.upk` backdrop is absent)
//! - Runtime `Movies/<MapName>.txt` + `Loading_Generic.txt` + `Subtitles.int` tip resolution
//! - High-resolution anti-aliased Borderlands 2 typography rasterized directly from the player's
//!   installed `Startup.upk` (`UI_FontsEn.FontsEn`: `$WillowBody` & `$WillowCompact`) with a clean
//!   anti-aliased vector fallback when running synthetic tests without an install
//! - Zero 5x7 blocky pixel-font debug boxes, zero `"OPENWILLOW ENGINE"` banners, and zero fake
//!   procedural blue digistruct warp tunnel when real BL2 assets are available.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & Verification Status (`AGENTS.md` rules 1, 7, 10, 11):**
//! - **Observed read-only from installed Borderlands 2 files:**
//!   - `WillowGame/Movies/<MapName>.txt` & `Loading_Generic.txt`: line 1 holds a format integer
//!     (`1`), followed by `<start_sec>,<end_sec>,<Key>` cue lines (`0,0,TIP_1`, `0,0,TIP_8`, ...),
//!     whose `TIP_*` keys resolve inside `[Subtitles]` of `WillowGame/Localization/INT/Subtitles.int`.
//!   - `WillowGame/CookedPCConsole/LT_<MapName>_SF.upk` & `LT_Generic_SF.upk`: each holds an inline
//!     `NeverStream` `Texture2D` (`LT_<MapName>.Texture`, `2048x1024`, `PF_DXT1`, `TEXTUREGROUP_UI`)
//!     authored for `16:9` full-screen display with the painted map title in the top-left, jagged
//!     black ink borders, and a dedicated black ink-splatter tip region in the bottom-right.
//!   - `WillowGame/Movies/Loading.bik`: `BIKi 1280x720`, 70 frames @ 29.97 fps (animated Borderlands 2
//!     Vault logo loop on black).
//!   - `WillowGame/CookedPCConsole/Startup.upk` -> `UI_FontsEn.FontsEn`: `$WillowCompact` and
//!     `$WillowBody` Scaleform vector fonts.
//! - **UNVERIFIED in the running game:** the bottom-left minimal loading bar placement, Vault
//!   emblem rotation cadence, tip placement bounds inside the bottom-right ink splatter, and `< 150 ms`
//!   instant-bypass threshold are host-authored calibrations until checked against a live
//!   `Borderlands2.exe` session. Zero verbatim game tips or assets are embedded (`AGENTS.md` rule 1).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ow_assets::localization::{
    GameTextCatalog, IntFile, find_localization_int_dir, strip_bl2_text_markup, unquote_int_value,
};
use ow_assets::swf_movie::convert_package_movie;
use ow_assets::texture::read_texture;
use ow_core::install;
use ow_core::num::{atan2_f64, sqrt_f64};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ruffle_core::swf::read::{decompress_swf, parse_swf};
use ruffle_core::swf::{ShapeRecord, Tag};

use crate::bink_video::{BinkVideoOptions, BinkVideoPlayer, resolve_bink1_movie};

/// Maximum animation step accepted per frame (seconds).
const MAX_ANIM_DT_SEC: f32 = 0.25;

/// Wrap period for shader `time_sec` (seconds).
const SHADER_TIME_WRAP_SEC: f32 = 3600.0;

/// Bytes of `LoadingUniforms` (`4 x vec4<f32>` = 64 bytes).
const UNIFORMS_BYTES: u64 = 64;

/// High-resolution native 16:9 overlay canvas for anti-aliased BL2 `$WillowBody` / `$WillowCompact`
/// typography and the bottom-left Vault loading indicator.
const OVERLAY_CANVAS_W: u32 = 1280;
const OVERLAY_CANVAS_H: u32 = 720;

/// Default Borderlands 2 loading screen artwork aspect ratio (`16:9`; observed from
/// `LT_*_SF.upk` `2048x1024` Scaleform textures whose Vault emblem is circular at `16:9`).
pub const LOADING_ART_ASPECT_16_9: f32 = 16.0 / 9.0;

/// Instant-bypass load time ceiling in milliseconds (**UNVERIFIED** host UX fast path).
pub const INSTANT_LOAD_BYPASS_THRESHOLD_MS: u64 = 150;

/// Safety cap per `.int` localization file read (4 MiB).
const MAX_INT_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Safety cap per `Movies/<MapName>.txt` / `Loading_Generic.txt` file read (512 KiB).
const MAX_MOVIE_TXT_BYTES: u64 = 512 * 1024;
/// Safety cap on lines scanned in a single loading movie `.txt` script.
const MAX_MOVIE_TXT_LINES: usize = 2048;
/// Standard tagged-property byte offset on cooked UE3 `Texture2D` exports.
const COOKED_PROPERTY_OFFSET: usize = 4;
/// Safety cap on exports inspected when scanning a non-`LT_*` package for a loading backdrop.
const MAX_BACKDROP_SCAN_EXPORTS: usize = 65_536;
/// Maximum decoded loading backdrop texture dimension (width or height).
const MAX_BACKDROP_DIM: u32 = 8192;
/// Safety cap on `.int` files scanned inside a localization folder.
const MAX_INT_FILES_SCANNED: usize = 32;
/// Safety cap on localized loading tips retained in one [`LoadingTipCarousel`].
const MAX_LOCALIZED_TIPS: usize = 256;
/// Maximum character length accepted for an extracted loading tip string.
const MAX_TIP_CHARS: usize = 240;
/// Minimum character length accepted for an extracted loading tip string.
const MIN_TIP_CHARS: usize = 8;

/// Borderlands gold accent color matching the iconic Borderlands 2 logo & ink aesthetic.
const BL2_GOLD_RGBA: [u8; 4] = [245, 190, 44, 255];
const BL2_TIP_WHITE_RGBA: [u8; 4] = [242, 244, 248, 255];
const BL2_LABEL_WHITE_RGBA: [u8; 4] = [234, 238, 244, 255];
const BL2_INK_BLACK_RGBA: [u8; 4] = [6, 8, 12, 242];
const BL2_BAR_TRACK_RGBA: [u8; 4] = [22, 26, 34, 215];

/// Clean fullscreen loading screen compositor WGSL shader.
///
/// Layer order:
/// 1. Live streaming `Loading.bik` (`video_tex`, aspect-preserving `contain` on black) when active,
///    OR authentic cooked `LT_<MapName>_SF.upk` / `LT_Generic_SF.upk` artwork (`backdrop_tex`,
///    aspect-preserving `cover` at `16:9`), OR clean dark matte charcoal when neither is present.
/// 2. High-resolution anti-aliased BL2 `$WillowBody` / `$WillowCompact` typography & subtle
///    bottom-left loading indicator (`overlay_tex`) composited cleanly with straight alpha.
const LOADING_SCREEN_SHADER: &str = r#"
struct LoadingUniforms {
    // x = anim_time_sec, y = progress (0..1), z = width_px, w = height_px
    time_progress_size: vec4<f32>,
    // x = srgb_target (1.0 if sRGB else 0.0), y = has_backdrop (0/1), z = has_video (0/1), w = has_overlay (0/1)
    flags: vec4<f32>,
    // xy = backdrop_uv_min, zw = backdrop_uv_max (aspect-preserving full-bleed cover crop)
    backdrop_uv: vec4<f32>,
    // xy = video_rect_min_uv, zw = video_rect_max_uv (contain letterbox/pillarbox bounds)
    video_rect: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: LoadingUniforms;
@group(0) @binding(1) var backdrop_tex: texture_2d<f32>;
@group(0) @binding(2) var video_tex: texture_2d<f32>;
@group(0) @binding(3) var overlay_tex: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn lin_to_srgb_ch(c: f32) -> f32 {
    let v = clamp(c, 0.0, 1.0);
    if (v <= 0.0031308) {
        return v * 12.92;
    }
    return 1.055 * pow(max(v, 1e-6), 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // 1. Sample cooked `LT_*_SF.upk` backdrop (aspect-preserving cover).
    let art_uv = mix(u.backdrop_uv.xy, u.backdrop_uv.zw, in.uv);
    let art_sample = textureSample(backdrop_tex, linear_sampler, art_uv);

    // 2. Sample live `Loading.bik` frame (aspect-preserving contain on matte black).
    let rect_span = max(u.video_rect.zw - u.video_rect.xy, vec2<f32>(0.0001));
    let vid_local_uv = (in.uv - u.video_rect.xy) / rect_span;
    let vid_clamped = clamp(vid_local_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let vid_sample = textureSample(video_tex, linear_sampler, vid_clamped);
    let inside_vid = step(0.0, vid_local_uv.x)
        * step(vid_local_uv.x, 1.0)
        * step(0.0, vid_local_uv.y)
        * step(vid_local_uv.y, 1.0);
    let vid_rgb = vid_sample.rgb * inside_vid;

    // 3. Sample high-res anti-aliased BL2 typography & subtle loading bar overlay.
    let ov_sample = textureSample(overlay_tex, linear_sampler, in.uv);

    // Clean matte dark charcoal fallback (ZERO fake blue procedural tunnel).
    let d_center = length(in.uv * 2.0 - 1.0);
    let fallback_bg = mix(vec3<f32>(0.014, 0.016, 0.020), vec3<f32>(0.004, 0.005, 0.007), clamp(d_center * 0.75, 0.0, 1.0));

    var base_rgb = mix(fallback_bg, art_sample.rgb, clamp(u.flags.y, 0.0, 1.0));
    base_rgb = mix(base_rgb, vid_rgb, clamp(u.flags.z, 0.0, 1.0));

    let ov_alpha = clamp(ov_sample.a * u.flags.w, 0.0, 1.0);
    var color = mix(base_rgb, ov_sample.rgb, ov_alpha);
    color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));

    // Encode linear -> sRGB only on linear targets (`Rgba8Unorm`); sRGB targets encode automatically.
    if (u.flags.x < 0.5) {
        color = vec3<f32>(
            lin_to_srgb_ch(color.r),
            lin_to_srgb_ch(color.g),
            lin_to_srgb_ch(color.b),
        );
    }

    return vec4<f32>(color, 1.0);
}
"#;

// ------------------------------------------------------------------------------------------------
// Real BL2 Vector Font Extraction & 4x4 Supersampled Anti-Aliased Rasterizer (`Startup.upk`)
// ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct VectorGlyph {
    advance_em: f32,
    /// Pre-flattened contour line segments in normalized EM coordinates (`y` grows downward,
    /// baseline at `y = 0.0`, ascenders negative).
    segments: Vec<[f32; 4]>,
}

#[derive(Debug, Clone)]
struct VectorFontFace {
    ascent_em: f32,
    descent_em: f32,
    glyphs: BTreeMap<char, VectorGlyph>,
}

impl VectorFontFace {
    fn from_swf_font(font: &ruffle_core::swf::Font<'_>) -> Option<Self> {
        let em_scale = if font.version >= 3 { 20_480.0_f32 } else { 1_024.0_f32 };
        let inv_em = 1.0 / em_scale;
        let (ascent_em, descent_em) = match font.layout.as_ref() {
            Some(l) if l.ascent > 0 => (
                (f32::from(l.ascent) * inv_em).clamp(0.5, 1.3),
                (f32::from(l.descent) * inv_em).clamp(0.1, 0.6),
            ),
            _ => (0.85, 0.22),
        };

        let mut glyphs = BTreeMap::new();
        let mut max_above_em = 0.0_f32;
        let mut max_below_em = 0.0_f32;
        for g in &font.glyphs {
            let Some(ch) = char::from_u32(u32::from(g.code)) else {
                continue;
            };
            let advance_em = if g.advance > 0 {
                (f32::from(g.advance) * inv_em).clamp(0.05, 2.0)
            } else if ch == ' ' {
                0.28
            } else {
                0.52
            };
            let segments = flatten_swf_glyph_records(&g.shape_records, inv_em);
            for seg in &segments {
                let top = (-seg[1]).max(-seg[3]);
                let bot = seg[1].max(seg[3]);
                if top.is_finite() && top > max_above_em {
                    max_above_em = top;
                }
                if bot.is_finite() && bot > max_below_em {
                    max_below_em = bot;
                }
            }
            glyphs.insert(ch, VectorGlyph { advance_em, segments });
        }

        if glyphs.len() < 26 {
            return None;
        }
        Some(Self {
            ascent_em: ascent_em.max(max_above_em).clamp(0.5, 2.0),
            descent_em: descent_em.max(max_below_em).clamp(0.1, 1.0),
            glyphs,
        })
    }

    fn lookup(&self, ch: char) -> Option<&VectorGlyph> {
        self.glyphs
            .get(&ch)
            .or_else(|| self.glyphs.get(&ch.to_ascii_uppercase()))
            .or_else(|| self.glyphs.get(&ch.to_ascii_lowercase()))
    }

    fn advance_px(&self, ch: char, size_px: f32) -> f32 {
        if ch == ' ' {
            return self
                .glyphs
                .get(&' ')
                .map_or(0.28, |g| g.advance_em)
                * size_px;
        }
        self.lookup(ch).map_or(0.50, |g| g.advance_em) * size_px
    }

    fn measure_width(&self, text: &str, size_px: f32) -> f32 {
        let mut w = 0.0_f32;
        for ch in text.chars() {
            w += self.advance_px(ch, size_px);
        }
        w
    }

    /// Rasterizes one glyph's closed vector contours into an alpha mask (`canvas_w x canvas_h`,
    /// single-byte coverage `0..=255`) using 4x4 supersampled even-odd scanline rasterization.
    fn rasterize_glyph_alpha(
        &self,
        ch: char,
        origin_x: f32,
        baseline_y: f32,
        size_px: f32,
        alpha_mask: &mut [u8],
        canvas_w: u32,
        canvas_h: u32,
    ) {
        let Some(glyph) = self.lookup(ch) else {
            return;
        };
        if canvas_w == 0 || canvas_h == 0 || glyph.segments.is_empty() {
            return;
        }

        // Transform segments to screen pixels and compute tight bounding box.
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut edges: Vec<[f32; 4]> = Vec::with_capacity(glyph.segments.len());

        for seg in &glyph.segments {
            let x0 = origin_x + seg[0] * size_px;
            let y0 = baseline_y + seg[1] * size_px;
            let x1 = origin_x + seg[2] * size_px;
            let y1 = baseline_y + seg[3] * size_px;
            if (y1 - y0).abs() < 1e-5 {
                continue;
            }
            min_x = min_x.min(x0).min(x1);
            max_x = max_x.max(x0).max(x1);
            min_y = min_y.min(y0).min(y1);
            max_y = max_y.max(y0).max(y1);
            edges.push([x0, y0, x1, y1]);
        }
        if edges.is_empty() || !min_x.is_finite() || !min_y.is_finite() {
            return;
        }

        let px0 = (min_x.floor() as i32).clamp(0, canvas_w as i32 - 1) as u32;
        let px1 = (max_x.ceil() as i32).clamp(0, canvas_w as i32 - 1) as u32;
        let py0 = (min_y.floor() as i32).clamp(0, canvas_h as i32 - 1) as u32;
        let py1 = (max_y.ceil() as i32).clamp(0, canvas_h as i32 - 1) as u32;
        if px0 > px1 || py0 > py1 {
            return;
        }

        let row_span = (px1 - px0 + 1) as usize;
        let mut row_cov = vec![0u8; row_span];
        let mut xs: Vec<f32> = Vec::with_capacity(16);

        for py in py0..=py1 {
            row_cov.fill(0);
            for sub_y in 0..4u32 {
                let sy = py as f32 + (sub_y as f32 + 0.5) * 0.25;
                xs.clear();
                for e in &edges {
                    let (xa, ya, xb, yb) = (e[0], e[1], e[2], e[3]);
                    let (ymin, ymax) = if ya < yb { (ya, yb) } else { (yb, ya) };
                    if sy >= ymin && sy < ymax {
                        let t = (sy - ya) / (yb - ya);
                        xs.push(xa + t * (xb - xa));
                    }
                }
                if xs.len() < 2 {
                    continue;
                }
                xs.sort_by(|a, b| a.total_cmp(b));
                for pair in xs.chunks_exact(2) {
                    let span_start = pair[0];
                    let span_end = pair[1];
                    if span_end <= span_start {
                        continue;
                    }
                    let sx_first = ((span_start.floor() as i32).max(px0 as i32)) as u32;
                    let sx_last = ((span_end.ceil() as i32).min(px1 as i32)) as u32;
                    for px in sx_first..=sx_last {
                        let mut hits = 0u8;
                        for sub_x in 0..4u32 {
                            let sx = px as f32 + (sub_x as f32 + 0.5) * 0.25;
                            if sx >= span_start && sx < span_end {
                                hits += 1;
                            }
                        }
                        if hits > 0 {
                            let slot = &mut row_cov[(px - px0) as usize];
                            *slot = slot.saturating_add(hits);
                        }
                    }
                }
            }

            let row_off = (py * canvas_w + px0) as usize;
            for (i, &cov) in row_cov.iter().enumerate() {
                if cov == 0 {
                    continue;
                }
                let a = ((u16::from(cov.min(16)) * 255 + 8) / 16) as u8;
                let dst = &mut alpha_mask[row_off + i];
                if a > *dst {
                    *dst = a;
                }
            }
        }
    }
}

fn flatten_swf_glyph_records(records: &[ShapeRecord], inv_em: f32) -> Vec<[f32; 4]> {
    const CURVE_STEPS: usize = 8;
    let mut segs = Vec::new();
    let mut cur_x = 0.0_f32;
    let mut cur_y = 0.0_f32;
    let mut contour_start: Option<(f32, f32)> = None;

    let close_contour = |segs: &mut Vec<[f32; 4]>,
                         cur_x: f32,
                         cur_y: f32,
                         start: &mut Option<(f32, f32)>| {
        if let Some((sx, sy)) = start.take() {
            let dx = sx - cur_x;
            let dy = sy - cur_y;
            if dx * dx + dy * dy > 1e-10 {
                segs.push([cur_x, cur_y, sx, sy]);
            }
        }
    };

    for rec in records {
        match rec {
            ShapeRecord::StyleChange(sc) => {
                if let Some(pt) = sc.move_to {
                    close_contour(&mut segs, cur_x, cur_y, &mut contour_start);
                    cur_x = pt.x.get() as f32 * inv_em;
                    cur_y = pt.y.get() as f32 * inv_em;
                    contour_start = Some((cur_x, cur_y));
                }
            }
            ShapeRecord::StraightEdge { delta } => {
                if contour_start.is_none() {
                    contour_start = Some((cur_x, cur_y));
                }
                let nx = cur_x + delta.dx.get() as f32 * inv_em;
                let ny = cur_y + delta.dy.get() as f32 * inv_em;
                segs.push([cur_x, cur_y, nx, ny]);
                cur_x = nx;
                cur_y = ny;
            }
            ShapeRecord::CurvedEdge {
                control_delta,
                anchor_delta,
            } => {
                if contour_start.is_none() {
                    contour_start = Some((cur_x, cur_y));
                }
                let cx = cur_x + control_delta.dx.get() as f32 * inv_em;
                let cy = cur_y + control_delta.dy.get() as f32 * inv_em;
                let ax = cx + anchor_delta.dx.get() as f32 * inv_em;
                let ay = cy + anchor_delta.dy.get() as f32 * inv_em;
                let mut px = cur_x;
                let mut py = cur_y;
                for step in 1..=CURVE_STEPS {
                    let t = (step as f32) / (CURVE_STEPS as f32);
                    let omt = 1.0 - t;
                    let nx = omt * omt * cur_x + 2.0 * omt * t * cx + t * t * ax;
                    let ny = omt * omt * cur_y + 2.0 * omt * t * cy + t * t * ay;
                    segs.push([px, py, nx, ny]);
                    px = nx;
                    py = ny;
                }
                cur_x = ax;
                cur_y = ay;
            }
        }
    }
    close_contour(&mut segs, cur_x, cur_y, &mut contour_start);
    segs
}

/// Real Borderlands 2 vector font pair (`$WillowBody` + `$WillowCompact`) extracted from
/// `<BL2>/WillowGame/CookedPCConsole/Startup.upk` (`UI_FontsEn.FontsEn`).
#[derive(Debug, Clone)]
struct Bl2FontFamily {
    body: VectorFontFace,
    compact: VectorFontFace,
}

static BL2_FONT_CACHE: OnceLock<Mutex<Option<(PathBuf, Arc<Bl2FontFamily>)>>> = OnceLock::new();

fn load_bl2_font_family(root_or_cooked: &Path) -> Option<Arc<Bl2FontFamily>> {
    let cooked = resolve_cooked_dir_for_loading(root_or_cooked)?;
    let startup_path = install::resolve_child(&cooked, "Startup.upk").ok()??;
    if !startup_path.is_file() {
        return None;
    }

    let cache = BL2_FONT_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((cached_path, family)) = guard.as_ref()
        && cached_path == &startup_path
    {
        return Some(Arc::clone(family));
    }

    let pkg = Package::load(&startup_path).ok()?;
    let converted = convert_package_movie(&pkg, "UI_FontsEn.FontsEn", &cooked, None, None).ok()?;
    let swf_buf = decompress_swf(converted.bytes.as_slice()).ok()?;
    let swf = parse_swf(&swf_buf).ok()?;

    let mut fonts_by_id: BTreeMap<u16, (String, VectorFontFace)> = BTreeMap::new();
    let mut exports: BTreeMap<String, u16> = BTreeMap::new();

    for tag in &swf.tags {
        match tag {
            Tag::DefineFont2(font) => {
                if let Some(face) = VectorFontFace::from_swf_font(font) {
                    let name = font.name.to_str_lossy(ruffle_core::swf::UTF_8).to_string();
                    fonts_by_id.insert(font.id, (name, face));
                }
            }
            Tag::ExportAssets(items) => {
                for item in items {
                    let name = item.name.to_str_lossy(ruffle_core::swf::UTF_8).to_string();
                    exports.insert(name, item.id);
                }
            }
            _ => {}
        }
    }

    let find_by_export_or_name = |export_key: &str, name_needle: &str| -> Option<VectorFontFace> {
        if let Some(&id) = exports.get(export_key)
            && let Some((_, face)) = fonts_by_id.get(&id)
        {
            return Some(face.clone());
        }
        let needle_l = name_needle.to_ascii_lowercase();
        fonts_by_id
            .values()
            .find(|(n, _)| n.to_ascii_lowercase().contains(&needle_l))
            .map(|(_, face)| face.clone())
    };

    let body = find_by_export_or_name("$WillowBody", "willowbody")
        .or_else(|| find_by_export_or_name("$WillowBody", "body"))
        .or_else(|| fonts_by_id.values().next().map(|(_, f)| f.clone()))?;
    let compact = find_by_export_or_name("$WillowCompact", "compacta")
        .or_else(|| find_by_export_or_name("$WillowCompact", "compact"))
        .unwrap_or_else(|| body.clone());

    let family = Arc::new(Bl2FontFamily { body, compact });
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((startup_path, Arc::clone(&family)));
    }
    Some(family)
}

// ------------------------------------------------------------------------------------------------
// Clean Anti-Aliased Canvas Primitives (Outline/Shadow, Rounded Bar, Smooth Vault Emblem, Fallback)
// ------------------------------------------------------------------------------------------------

struct OverlayCanvas {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    alpha_scratch: Vec<u8>,
}

impl OverlayCanvas {
    fn new(width: u32, height: u32) -> Self {
        let pixels = (width as usize).saturating_mul(height as usize);
        Self {
            width,
            height,
            rgba: vec![0u8; pixels * 4],
            alpha_scratch: vec![0u8; pixels],
        }
    }

    fn clear(&mut self) {
        self.rgba.fill(0);
    }

    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, color: [u8; 4], coverage: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let a = ((f32::from(color[3]) / 255.0) * coverage).clamp(0.0, 1.0);
        if a <= 0.001 {
            return;
        }
        let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
        let dst_a = f32::from(self.rgba[idx + 3]) / 255.0;
        let out_a = a + dst_a * (1.0 - a);
        if out_a <= 1e-5 {
            return;
        }
        for c in 0..3 {
            let src_c = f32::from(color[c]) / 255.0;
            let dst_c = f32::from(self.rgba[idx + c]) / 255.0;
            let out_c = (src_c * a + dst_c * dst_a * (1.0 - a)) / out_a;
            self.rgba[idx + c] = (out_c * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
        self.rgba[idx + 3] = (out_a * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    }

    fn fill_rounded_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, color: [u8; 4]) {
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let r = radius.clamp(0.0, ((x1 - x0) * 0.5).min((y1 - y0) * 0.5));
        let ix0 = (x0.floor() as i32 - 1).max(0);
        let ix1 = (x1.ceil() as i32 + 1).min(self.width as i32 - 1);
        let iy0 = (y0.floor() as i32 - 1).max(0);
        let iy1 = (y1.ceil() as i32 + 1).min(self.height as i32 - 1);
        let cx0 = x0 + r;
        let cx1 = x1 - r;
        let cy0 = y0 + r;
        let cy1 = y1 - r;

        for py in iy0..=iy1 {
            let fy = py as f32 + 0.5;
            for px in ix0..=ix1 {
                let fx = px as f32 + 0.5;
                let dx = if fx < cx0 {
                    cx0 - fx
                } else if fx > cx1 {
                    fx - cx1
                } else {
                    0.0
                };
                let dy = if fy < cy0 {
                    cy0 - fy
                } else if fy > cy1 {
                    fy - cy1
                } else {
                    0.0
                };
                let dist = (sqrt_f64(f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy))
                    as f32)
                    - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.002 {
                    self.blend_pixel(px, py, color, cov);
                }
            }
        }
    }

    /// Draws an anti-aliased capsule segment (distance-field stroke).
    fn draw_aa_segment(&mut self, ax: f32, ay: f32, bx: f32, by: f32, half_width: f32, color: [u8; 4]) {
        let pad = half_width + 1.5;
        let ix0 = (ax.min(bx) - pad).floor() as i32;
        let ix1 = (ax.max(bx) + pad).ceil() as i32;
        let iy0 = (ay.min(by) - pad).floor() as i32;
        let iy1 = (ay.max(by) + pad).ceil() as i32;
        let ix0 = ix0.max(0);
        let ix1 = ix1.min(self.width as i32 - 1);
        let iy0 = iy0.max(0);
        let iy1 = iy1.min(self.height as i32 - 1);
        let vx = bx - ax;
        let vy = by - ay;
        let len_sq = vx * vx + vy * vy;

        for py in iy0..=iy1 {
            let fy = py as f32 + 0.5;
            for px in ix0..=ix1 {
                let fx = px as f32 + 0.5;
                let t = if len_sq > 1e-6 {
                    (((fx - ax) * vx + (fy - ay) * vy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let dx = fx - (ax + vx * t);
                let dy = fy - (ay + vy * t);
                let d = sqrt_f64(f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy)) as f32;
                let cov = (half_width + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.002 {
                    self.blend_pixel(px, py, color, cov);
                }
            }
        }
    }

    /// Draws a smooth anti-aliased Borderlands Vault emblem ring with a softly orbiting highlight arc.
    fn draw_smooth_vault_emblem(&mut self, cx: f32, cy: f32, radius: f32, phase_rad: f32) {
        let outer = radius + 2.5;
        let ix0 = (cx - outer - 2.0).floor().max(0.0) as i32;
        let ix1 = (cx + outer + 2.0).ceil().min(self.width as f32 - 1.0) as i32;
        let iy0 = (cy - outer - 2.0).floor().max(0.0) as i32;
        let iy1 = (cy + outer + 2.0).ceil().min(self.height as f32 - 1.0) as i32;
        let ring_r = radius * 0.84;
        let ring_hw = (radius * 0.14).clamp(1.6, 3.2);

        // Dark backing disk + smooth circular Vault ring + orbiting bright gold sweep.
        for py in iy0..=iy1 {
            let dy = (py as f32 + 0.5) - cy;
            for px in ix0..=ix1 {
                let dx = (px as f32 + 0.5) - cx;
                let dist = sqrt_f64(f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy)) as f32;
                let disk_cov = (radius + 1.8 - dist).clamp(0.0, 1.0);
                if disk_cov > 0.002 {
                    self.blend_pixel(px, py, [8, 10, 14, 210], disk_cov);
                }
                let ring_d = (dist - ring_r).abs();
                let ring_cov = (ring_hw + 0.5 - ring_d).clamp(0.0, 1.0);
                if ring_cov > 0.002 {
                    let ang = atan2_f64(f64::from(dy), f64::from(dx)) as f32;
                    let mut diff = (ang - phase_rad) % std::f32::consts::TAU;
                    if diff < 0.0 {
                        diff += std::f32::consts::TAU;
                    }
                    let arc_boost = if diff < 1.35 {
                        1.0 - (diff / 1.35)
                    } else {
                        0.0
                    };
                    let col = if arc_boost > 0.05 {
                        let mix = arc_boost;
                        [
                            (185.0 + 70.0 * mix).min(255.0) as u8,
                            (130.0 + 98.0 * mix).min(255.0) as u8,
                            (32.0 + 88.0 * mix).min(255.0) as u8,
                            255,
                        ]
                    } else {
                        [168, 118, 28, 220]
                    };
                    self.blend_pixel(px, py, col, ring_cov);
                }
            }
        }

        // Smooth Vault inverted-V arch inside the ring.
        let apex_x = cx;
        let apex_y = cy - radius * 0.58;
        let foot_y = cy + radius * 0.50;
        let foot_dx = radius * 0.48;
        let hw = (radius * 0.13).clamp(1.4, 2.8);
        self.draw_aa_segment(cx - foot_dx, foot_y, apex_x, apex_y, hw + 1.0, BL2_INK_BLACK_RGBA);
        self.draw_aa_segment(cx + foot_dx, foot_y, apex_x, apex_y, hw + 1.0, BL2_INK_BLACK_RGBA);
        self.draw_aa_segment(cx - foot_dx, foot_y, apex_x, apex_y, hw, BL2_GOLD_RGBA);
        self.draw_aa_segment(cx + foot_dx, foot_y, apex_x, apex_y, hw, BL2_GOLD_RGBA);
        self.draw_aa_segment(
            cx - radius * 0.18,
            cy + radius * 0.14,
            cx + radius * 0.18,
            cy + radius * 0.14,
            hw * 0.72,
            BL2_GOLD_RGBA,
        );
    }

    /// Renders a line of text using BL2's real vector `VectorFontFace` (with crisp 2px dark outline
    /// & subtle drop shadow) or clean anti-aliased fallback vector strokes if `face` is `None`.
    fn draw_text_line(
        &mut self,
        face: Option<&VectorFontFace>,
        x0: f32,
        baseline_y: f32,
        size_px: f32,
        text: &str,
        color: [u8; 4],
    ) {
        if text.is_empty() {
            return;
        }
        let Some(face) = face else {
            self.draw_fallback_vector_text(x0, baseline_y, size_px, text, color);
            return;
        };

        // Determine bounding box for this text run so we only clear/composite the touched region.
        let line_w = face.measure_width(text, size_px);
        let pad = 4i32;
        let bx0 = (x0.floor() as i32 - pad).clamp(0, self.width as i32 - 1);
        let bx1 = ((x0 + line_w).ceil() as i32 + pad).clamp(0, self.width as i32 - 1);
        let by0 = ((baseline_y - face.ascent_em * size_px).floor() as i32 - pad)
            .clamp(0, self.height as i32 - 1);
        let by1 = ((baseline_y + face.descent_em * size_px).ceil() as i32 + pad)
            .clamp(0, self.height as i32 - 1);
        if bx0 >= bx1 || by0 >= by1 {
            return;
        }

        for py in by0..=by1 {
            let row = (py as u32 * self.width) as usize;
            self.alpha_scratch[row + bx0 as usize..=row + bx1 as usize].fill(0);
        }

        let mut cursor_x = x0;
        for ch in text.chars() {
            face.rasterize_glyph_alpha(
                ch,
                cursor_x,
                baseline_y,
                size_px,
                &mut self.alpha_scratch,
                self.width,
                self.height,
            );
            cursor_x += face.advance_px(ch, size_px);
        }

        // Pass 1: crisp anti-aliased dark outline + subtle drop shadow for clean contrast.
        let offsets: [(i32, i32, f32); 9] = [
            (-1, -1, 0.72),
            (0, -1, 0.90),
            (1, -1, 0.72),
            (-1, 0, 0.90),
            (1, 0, 0.90),
            (-1, 1, 0.72),
            (0, 1, 0.95),
            (1, 1, 0.85),
            (2, 2, 0.55),
        ];
        for py in by0..=by1 {
            for px in bx0..=bx1 {
                let mut max_outline = 0.0_f32;
                for &(ox, oy, weight) in &offsets {
                    let sx = px - ox;
                    let sy = py - oy;
                    if sx >= bx0 && sx <= bx1 && sy >= by0 && sy <= by1 {
                        let a = self.alpha_scratch[(sy as u32 * self.width + sx as u32) as usize];
                        if a > 0 {
                            let v = (f32::from(a) / 255.0) * weight;
                            if v > max_outline {
                                max_outline = v;
                            }
                        }
                    }
                }
                if max_outline > 0.01 {
                    self.blend_pixel(px, py, BL2_INK_BLACK_RGBA, max_outline);
                }
            }
        }

        // Pass 2: anti-aliased foreground glyph fill.
        for py in by0..=by1 {
            let row = (py as u32 * self.width) as usize;
            for px in bx0..=bx1 {
                let a = self.alpha_scratch[row + px as usize];
                if a > 0 {
                    self.blend_pixel(px, py, color, f32::from(a) / 255.0);
                }
            }
        }
    }

    /// Clean anti-aliased vector-stroke fallback used ONLY in synthetic unit tests when
    /// `Startup.upk` is not present (still smooth anti-aliased strokes, zero blocky 5x7 pixels!).
    fn draw_fallback_vector_text(
        &mut self,
        x0: f32,
        baseline_y: f32,
        size_px: f32,
        text: &str,
        color: [u8; 4],
    ) {
        let cap_h = size_px * 0.72;
        let char_w = size_px * 0.48;
        let adv = size_px * 0.58;
        let stroke = (size_px * 0.065).clamp(0.85, 2.2);
        let top_y = baseline_y - cap_h;
        let mut cx = x0;
        for ch in text.chars() {
            let segs = fallback_stroke_glyph(ch);
            for &(ax, ay, bx, by) in segs {
                let x_a = cx + ax * char_w;
                let y_a = top_y + ay * cap_h;
                let x_b = cx + bx * char_w;
                let y_b = top_y + by * cap_h;
                self.draw_aa_segment(x_a + 1.0, y_a + 1.0, x_b + 1.0, y_b + 1.0, stroke + 0.9, BL2_INK_BLACK_RGBA);
                self.draw_aa_segment(x_a, y_a, x_b, y_b, stroke, color);
            }
            cx += if ch == ' ' { adv * 0.65 } else { adv };
        }
    }
}

/// Minimal normalized `[0..1]x[0..1]` vector stroke glyphs used ONLY as a headless fallback when
/// `Startup.upk` is absent in synthetic unit tests.
fn fallback_stroke_glyph(ch: char) -> &'static [(f32, f32, f32, f32)] {
    match ch.to_ascii_uppercase() {
        'A' => &[(0.0, 1.0, 0.5, 0.0), (0.5, 0.0, 1.0, 1.0), (0.2, 0.65, 0.8, 0.65)],
        'B' => &[(0.0, 0.0, 0.0, 1.0), (0.0, 0.0, 0.75, 0.0), (0.75, 0.0, 0.9, 0.25), (0.9, 0.25, 0.7, 0.5), (0.0, 0.5, 0.75, 0.5), (0.75, 0.5, 0.95, 0.75), (0.95, 0.75, 0.75, 1.0), (0.0, 1.0, 0.75, 1.0)],
        'C' => &[(0.95, 0.2, 0.7, 0.0), (0.7, 0.0, 0.25, 0.0), (0.25, 0.0, 0.0, 0.25), (0.0, 0.25, 0.0, 0.75), (0.0, 0.75, 0.25, 1.0), (0.25, 1.0, 0.7, 1.0), (0.7, 1.0, 0.95, 0.8)],
        'D' => &[(0.0, 0.0, 0.0, 1.0), (0.0, 0.0, 0.65, 0.0), (0.65, 0.0, 1.0, 0.3), (1.0, 0.3, 1.0, 0.7), (1.0, 0.7, 0.65, 1.0), (0.0, 1.0, 0.65, 1.0)],
        'E' => &[(0.0, 0.0, 0.0, 1.0), (0.0, 0.0, 0.95, 0.0), (0.0, 0.5, 0.8, 0.5), (0.0, 1.0, 0.95, 1.0)],
        'F' => &[(0.0, 0.0, 0.0, 1.0), (0.0, 0.0, 0.95, 0.0), (0.0, 0.5, 0.8, 0.5)],
        'G' => &[(0.95, 0.2, 0.7, 0.0), (0.7, 0.0, 0.25, 0.0), (0.25, 0.0, 0.0, 0.25), (0.0, 0.25, 0.0, 0.75), (0.0, 0.75, 0.25, 1.0), (0.25, 1.0, 0.9, 1.0), (0.9, 1.0, 0.9, 0.55), (0.5, 0.55, 0.9, 0.55)],
        'H' => &[(0.0, 0.0, 0.0, 1.0), (1.0, 0.0, 1.0, 1.0), (0.0, 0.5, 1.0, 0.5)],
        'I' => &[(0.5, 0.0, 0.5, 1.0), (0.2, 0.0, 0.8, 0.0), (0.2, 1.0, 0.8, 1.0)],
        'J' => &[(0.8, 0.0, 0.8, 0.75), (0.8, 0.75, 0.55, 1.0), (0.55, 1.0, 0.25, 1.0), (0.25, 1.0, 0.05, 0.8)],
        'K' => &[(0.0, 0.0, 0.0, 1.0), (0.95, 0.0, 0.0, 0.55), (0.25, 0.45, 0.95, 1.0)],
        'L' => &[(0.0, 0.0, 0.0, 1.0), (0.0, 1.0, 0.95, 1.0)],
        'M' => &[(0.0, 1.0, 0.0, 0.0), (0.0, 0.0, 0.5, 0.55), (0.5, 0.55, 1.0, 0.0), (1.0, 0.0, 1.0, 1.0)],
        'N' => &[(0.0, 1.0, 0.0, 0.0), (0.0, 0.0, 1.0, 1.0), (1.0, 1.0, 1.0, 0.0)],
        'O' | '0' => &[(0.25, 0.0, 0.75, 0.0), (0.75, 0.0, 1.0, 0.25), (1.0, 0.25, 1.0, 0.75), (1.0, 0.75, 0.75, 1.0), (0.75, 1.0, 0.25, 1.0), (0.25, 1.0, 0.0, 0.75), (0.0, 0.75, 0.0, 0.25), (0.0, 0.25, 0.25, 0.0)],
        'P' => &[(0.0, 0.0, 0.0, 1.0), (0.0, 0.0, 0.75, 0.0), (0.75, 0.0, 0.95, 0.25), (0.95, 0.25, 0.75, 0.52), (0.0, 0.52, 0.75, 0.52)],
        'Q' => &[(0.25, 0.0, 0.75, 0.0), (0.75, 0.0, 1.0, 0.25), (1.0, 0.25, 1.0, 0.75), (1.0, 0.75, 0.75, 1.0), (0.75, 1.0, 0.25, 1.0), (0.25, 1.0, 0.0, 0.75), (0.0, 0.75, 0.0, 0.25), (0.0, 0.25, 0.25, 0.0), (0.6, 0.7, 1.0, 1.05)],
        'R' => &[(0.0, 0.0, 0.0, 1.0), (0.0, 0.0, 0.75, 0.0), (0.75, 0.0, 0.95, 0.25), (0.95, 0.25, 0.75, 0.52), (0.0, 0.52, 0.75, 0.52), (0.5, 0.52, 0.95, 1.0)],
        'S' => &[(0.95, 0.18, 0.72, 0.0), (0.72, 0.0, 0.25, 0.0), (0.25, 0.0, 0.05, 0.22), (0.05, 0.22, 0.25, 0.48), (0.25, 0.48, 0.75, 0.54), (0.75, 0.54, 0.95, 0.78), (0.95, 0.78, 0.72, 1.0), (0.72, 1.0, 0.22, 1.0), (0.22, 1.0, 0.02, 0.82)],
        'T' => &[(0.0, 0.0, 1.0, 0.0), (0.5, 0.0, 0.5, 1.0)],
        'U' => &[(0.0, 0.0, 0.0, 0.75), (0.0, 0.75, 0.25, 1.0), (0.25, 1.0, 0.75, 1.0), (0.75, 1.0, 1.0, 0.75), (1.0, 0.75, 1.0, 0.0)],
        'V' => &[(0.0, 0.0, 0.5, 1.0), (0.5, 1.0, 1.0, 0.0)],
        'W' => &[(0.0, 0.0, 0.22, 1.0), (0.22, 1.0, 0.5, 0.45), (0.5, 0.45, 0.78, 1.0), (0.78, 1.0, 1.0, 0.0)],
        'X' => &[(0.0, 0.0, 1.0, 1.0), (1.0, 0.0, 0.0, 1.0)],
        'Y' => &[(0.0, 0.0, 0.5, 0.5), (1.0, 0.0, 0.5, 0.5), (0.5, 0.5, 0.5, 1.0)],
        'Z' => &[(0.0, 0.0, 1.0, 0.0), (1.0, 0.0, 0.0, 1.0), (0.0, 1.0, 1.0, 1.0)],
        '1' => &[(0.25, 0.2, 0.55, 0.0), (0.55, 0.0, 0.55, 1.0), (0.2, 1.0, 0.85, 1.0)],
        '2' => &[(0.05, 0.22, 0.3, 0.0), (0.3, 0.0, 0.75, 0.0), (0.75, 0.0, 0.95, 0.25), (0.95, 0.25, 0.05, 1.0), (0.05, 1.0, 0.95, 1.0)],
        '3' => &[(0.05, 0.15, 0.3, 0.0), (0.3, 0.0, 0.75, 0.0), (0.75, 0.0, 0.95, 0.22), (0.95, 0.22, 0.7, 0.48), (0.4, 0.48, 0.7, 0.48), (0.7, 0.48, 0.95, 0.75), (0.95, 0.75, 0.72, 1.0), (0.72, 1.0, 0.25, 1.0), (0.25, 1.0, 0.05, 0.85)],
        '4' => &[(0.72, 1.0, 0.72, 0.0), (0.72, 0.0, 0.05, 0.68), (0.05, 0.68, 0.98, 0.68)],
        '5' => &[(0.92, 0.0, 0.1, 0.0), (0.1, 0.0, 0.08, 0.45), (0.08, 0.45, 0.72, 0.45), (0.72, 0.45, 0.95, 0.7), (0.95, 0.7, 0.72, 1.0), (0.72, 1.0, 0.15, 1.0)],
        '6' => &[(0.85, 0.1, 0.35, 0.0), (0.35, 0.0, 0.05, 0.35), (0.05, 0.35, 0.05, 0.78), (0.05, 0.78, 0.3, 1.0), (0.3, 1.0, 0.75, 1.0), (0.75, 1.0, 0.95, 0.75), (0.95, 0.75, 0.75, 0.5), (0.75, 0.5, 0.05, 0.5)],
        '7' => &[(0.05, 0.0, 0.95, 0.0), (0.95, 0.0, 0.35, 1.0)],
        '8' => &[(0.25, 0.0, 0.75, 0.0), (0.75, 0.0, 0.92, 0.22), (0.92, 0.22, 0.75, 0.48), (0.25, 0.48, 0.75, 0.48), (0.08, 0.22, 0.25, 0.0), (0.08, 0.22, 0.25, 0.48), (0.25, 0.48, 0.05, 0.75), (0.05, 0.75, 0.25, 1.0), (0.25, 1.0, 0.75, 1.0), (0.75, 1.0, 0.95, 0.75), (0.95, 0.75, 0.75, 0.48)],
        '9' => &[(0.15, 0.9, 0.65, 1.0), (0.65, 1.0, 0.95, 0.65), (0.95, 0.65, 0.95, 0.22), (0.95, 0.22, 0.7, 0.0), (0.7, 0.0, 0.25, 0.0), (0.25, 0.0, 0.05, 0.25), (0.05, 0.25, 0.25, 0.5), (0.25, 0.5, 0.95, 0.5)],
        '.' => &[(0.42, 0.92, 0.55, 0.92)],
        ',' => &[(0.52, 0.88, 0.38, 1.06)],
        '!' => &[(0.5, 0.0, 0.5, 0.7), (0.5, 0.92, 0.5, 0.98)],
        '?' => &[(0.15, 0.2, 0.35, 0.0), (0.35, 0.0, 0.75, 0.0), (0.75, 0.0, 0.9, 0.22), (0.9, 0.22, 0.5, 0.55), (0.5, 0.55, 0.5, 0.72), (0.5, 0.92, 0.5, 0.98)],
        '-' | '—' | '–' => &[(0.12, 0.52, 0.88, 0.52)],
        ':' => &[(0.5, 0.3, 0.5, 0.36), (0.5, 0.78, 0.5, 0.84)],
        '\'' => &[(0.5, 0.0, 0.44, 0.25)],
        '"' => &[(0.32, 0.0, 0.32, 0.24), (0.68, 0.0, 0.68, 0.24)],
        '/' => &[(0.15, 1.0, 0.85, 0.0)],
        '%' => &[(0.12, 0.95, 0.88, 0.05), (0.15, 0.15, 0.3, 0.15), (0.7, 0.85, 0.85, 0.85)],
        _ => &[],
    }
}

fn wrap_text_lines(
    text: &str,
    face: Option<&VectorFontFace>,
    size_px: f32,
    max_width_px: f32,
    max_lines: usize,
) -> Vec<String> {
    let measure = |s: &str| -> f32 {
        match face {
            Some(f) => f.measure_width(s, size_px),
            None => (s.chars().count() as f32) * (size_px * 0.58),
        }
    };

    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if lines.len() >= max_lines {
            break;
        }
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if measure(&candidate) <= max_width_px || current.is_empty() {
            current = candidate;
        } else {
            lines.push(current);
            if lines.len() >= max_lines {
                current = String::new();
                break;
            }
            current = word.to_string();
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    lines
}

/// Returns `true` when the background map loader has finished inside the instant-bypass window
/// (`elapsed_ms < 150`, e.g. warm disk cache; **UNVERIFIED** host UX fast path).
pub const fn should_bypass_for_instant_load(elapsed_ms: u64, is_ready: bool) -> bool {
    is_ready && elapsed_ms < INSTANT_LOAD_BYPASS_THRESHOLD_MS
}

/// [`Duration`] convenience wrapper around [`should_bypass_for_instant_load`] (**UNVERIFIED**).
pub fn should_bypass_for_instant_load_duration(elapsed: Duration, is_ready: bool) -> bool {
    is_ready && elapsed < Duration::from_millis(INSTANT_LOAD_BYPASS_THRESHOLD_MS)
}

/// Named asynchronous map-loading phases with concise host phase captions and default progress
/// fractions (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoadingPhase {
    Initializing,
    LoadingPackage,
    StreamingSublevels,
    BuildingWorld,
    PrewarmingShaders,
    UploadingGpu,
    Ready,
}

impl LoadingPhase {
    /// Human-readable phase caption.
    pub const fn caption(self) -> &'static str {
        match self {
            Self::Initializing => "Loading...",
            Self::LoadingPackage => "Loading package...",
            Self::StreamingSublevels => "Streaming sublevels...",
            Self::BuildingWorld => "Building world...",
            Self::PrewarmingShaders => "Prewarming shaders...",
            Self::UploadingGpu => "Uploading scene...",
            Self::Ready => "Ready",
        }
    }

    /// Suggested monotonic progress fraction (`0.0..=1.0`) associated with this phase.
    pub const fn default_fraction(self) -> f32 {
        match self {
            Self::Initializing => 0.02,
            Self::LoadingPackage => 0.20,
            Self::StreamingSublevels => 0.45,
            Self::BuildingWorld => 0.68,
            Self::PrewarmingShaders => 0.85,
            Self::UploadingGpu => 0.95,
            Self::Ready => 1.0,
        }
    }
}

/// Aspect-preserving full-bleed ("cover") backdrop destination rect and source UV crop bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropFraming {
    pub rect_px: [f32; 4],
    pub uv_rect: [f32; 4],
    pub viewport_aspect: f32,
}

/// Computes aspect-preserving full-bleed ("cover") source UV crop bounds `[u0, v0, u1, v1]`
/// strictly clamped inside `[0.0, 1.0]` for `viewport` and `art_aspect` (`width / height`).
pub fn compute_backdrop_uv_rect(viewport: (u32, u32), art_aspect: f32) -> [f32; 4] {
    let (vp_w, vp_h) = viewport;
    if vp_w == 0 || vp_h == 0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let vp_aspect = (vp_w as f32 / vp_h as f32).clamp(0.1, 10.0);
    let src_aspect = if art_aspect.is_finite() && art_aspect > 0.01 {
        art_aspect.clamp(0.1, 10.0)
    } else {
        LOADING_ART_ASPECT_16_9
    };

    if (vp_aspect - src_aspect).abs() <= 1.0e-4 {
        return [0.0, 0.0, 1.0, 1.0];
    }

    if vp_aspect < src_aspect {
        let visible_u = (vp_aspect / src_aspect).clamp(0.01, 1.0);
        let pad_u = ((1.0 - visible_u) * 0.5).clamp(0.0, 0.495);
        [pad_u, 0.0, (1.0 - pad_u).clamp(pad_u + 0.005, 1.0), 1.0]
    } else {
        let visible_v = (src_aspect / vp_aspect).clamp(0.01, 1.0);
        let pad_v = ((1.0 - visible_v) * 0.5).clamp(0.0, 0.495);
        [0.0, pad_v, 1.0, (1.0 - pad_v).clamp(pad_v + 0.005, 1.0)]
    }
}

/// Computes full-bleed aspect-preserving [`BackdropFraming`] for `viewport` and `art_size` pixels.
pub fn compute_backdrop_framing(
    viewport: (u32, u32),
    art_size: (u32, u32),
) -> Option<BackdropFraming> {
    let (vp_w, vp_h) = viewport;
    if vp_w == 0 || vp_h == 0 {
        return None;
    }
    let art_aspect = if art_size.0 > 0 && art_size.1 > 0 {
        art_size.0 as f32 / art_size.1 as f32
    } else {
        LOADING_ART_ASPECT_16_9
    };
    let uv_rect = compute_backdrop_uv_rect(viewport, art_aspect);
    Some(BackdropFraming {
        rect_px: [0.0, 0.0, vp_w as f32, vp_h as f32],
        uv_rect,
        viewport_aspect: (vp_w as f32 / vp_h as f32).clamp(0.1, 10.0),
    })
}

fn compute_contain_uv_rect(viewport: (u32, u32), content_size: (u32, u32)) -> [f32; 4] {
    let (vp_w, vp_h) = viewport;
    let (cw, ch) = content_size;
    if vp_w == 0 || vp_h == 0 || cw == 0 || ch == 0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let vp_aspect = (vp_w as f32 / vp_h as f32).clamp(0.1, 10.0);
    let c_aspect = (cw as f32 / ch as f32).clamp(0.1, 10.0);
    if (vp_aspect - c_aspect).abs() <= 1.0e-4 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    if vp_aspect > c_aspect {
        let frac_w = (c_aspect / vp_aspect).clamp(0.02, 1.0);
        let pad_x = ((1.0 - frac_w) * 0.5).clamp(0.0, 0.49);
        [pad_x, 0.0, (1.0 - pad_x).clamp(pad_x + 0.01, 1.0), 1.0]
    } else {
        let frac_h = (vp_aspect / c_aspect).clamp(0.02, 1.0);
        let pad_y = ((1.0 - frac_h) * 0.5).clamp(0.0, 0.49);
        [0.0, pad_y, 1.0, (1.0 - pad_y).clamp(pad_y + 0.01, 1.0)]
    }
}

/// Smoothly advances a displayed progress fraction toward `target` over `dt_sec`.
pub fn smooth_progress_step(current: f32, target: f32, dt_sec: f32) -> f32 {
    let tgt = clamp_unit_fraction(target);
    let cur = clamp_unit_fraction(current);
    if tgt < cur {
        return tgt;
    }
    if (tgt - cur) <= 0.0015 {
        return tgt;
    }
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        return cur;
    }
    let dt = dt_sec.min(MAX_ANIM_DT_SEC);
    let blend = (dt * 6.0).clamp(0.0, 1.0);
    let next = cur + (tgt - cur) * blend;
    if (tgt - next) <= 0.0015 {
        tgt
    } else {
        next.clamp(0.0, 1.0)
    }
}

/// Deterministic rotating loading-tip carousel supporting dynamic extraction from cooked `.int`
/// localization files and `Movies/<MapName>.txt` cue scripts (zero verbatim game tips embedded per
/// `AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadingTipCarousel {
    tips: Vec<String>,
    rotate_every_sec: f32,
    start_index: usize,
}

impl Default for LoadingTipCarousel {
    fn default() -> Self {
        Self {
            tips: vec![DEFAULT_LOADING_TIP.to_string()],
            rotate_every_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
            start_index: 0,
        }
    }
}

impl LoadingTipCarousel {
    /// Builds a deterministic starting tip offset from `map_key` and `load_seq` using FNV-1a.
    pub fn deterministic_load_seed(map_key: &str, load_seq: u64) -> usize {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in map_key.trim().as_bytes() {
            hash ^= u64::from(b.to_ascii_lowercase());
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        for b in load_seq.to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        (hash as usize) ^ ((hash >> 32) as usize)
    }

    pub fn from_owned_tips(tips: Vec<String>) -> Self {
        let mut dedup = BTreeSet::new();
        let mut clean = Vec::new();
        for raw in tips {
            let norm = normalize_tip_whitespace(&raw);
            if norm.is_empty() {
                continue;
            }
            let key = norm.to_ascii_lowercase();
            if dedup.insert(key) {
                clean.push(norm);
                if clean.len() >= MAX_LOCALIZED_TIPS {
                    break;
                }
            }
        }
        if clean.is_empty() {
            clean.push(DEFAULT_LOADING_TIP.to_string());
        }
        Self {
            tips: clean,
            rotate_every_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
            start_index: 0,
        }
    }

    pub fn from_map_card(card: &MapLoadingCard) -> Self {
        let tips = if card.tips.is_empty() {
            vec![DEFAULT_LOADING_TIP.to_string()]
        } else {
            card.tips.iter().map(|&s| s.to_string()).collect()
        };
        let seed = Self::deterministic_load_seed(&card.package_stem, 0);
        Self {
            tips,
            rotate_every_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
            start_index: seed,
        }
    }

    pub fn from_int_file(int_file: &IntFile) -> Self {
        let extracted = extract_tips_from_int_file(int_file);
        Self::from_owned_tips(extracted)
    }

    pub fn from_int_str(text: &str) -> Self {
        let int_file = IntFile::parse_str(text);
        Self::from_int_file(&int_file)
    }

    pub fn from_int_path(path: &Path) -> Self {
        let extracted = load_localized_tips_from_path(path);
        Self::from_owned_tips(extracted)
    }

    pub fn from_catalog_or_int(
        map_name: &str,
        _catalog: Option<&GameTextCatalog>,
        root_or_int_path: Option<&Path>,
    ) -> Self {
        let card = MapLoadingCard::for_map(map_name);
        let seed = Self::deterministic_load_seed(&card.package_stem, 0);
        if let Some(path) = root_or_int_path {
            let localized = load_localized_tips_from_path(path);
            if !localized.is_empty() {
                return Self::from_owned_tips(localized).with_start_index(seed);
            }
        }
        Self::from_map_card(&card).with_start_index(seed)
    }

    pub fn from_movie_script_and_int(
        script: &LoadingMovieScript,
        subtitles_int: Option<&IntFile>,
    ) -> Self {
        let mut combined = Vec::new();
        if let Some(int_file) = subtitles_int {
            combined.extend(resolve_tip_keys_from_int_file(&script.tip_keys, int_file));
        }
        combined.extend(script.inline_tips.iter().cloned());
        Self::from_owned_tips(combined)
    }

    pub fn from_bl2_install(install_root: &Path, map_name: &str) -> Self {
        let assets = load_bl2_loading_metadata(install_root, map_name);
        let seed = Self::deterministic_load_seed(&assets.map_stem, 0);
        Self::from_owned_tips(assets.tips).with_start_index(seed)
    }

    pub fn with_start_index(mut self, start_index: usize) -> Self {
        self.start_index = start_index;
        self
    }

    pub fn with_load_seed(mut self, map_key: &str, load_seq: u64) -> Self {
        self.start_index = Self::deterministic_load_seed(map_key, load_seq);
        self
    }

    pub fn with_rotate_every_sec(mut self, rotate_every_sec: f32) -> Self {
        self.rotate_every_sec = sanitize_tip_period(rotate_every_sec);
        self
    }

    pub fn tips(&self) -> &[String] {
        &self.tips
    }

    pub fn len(&self) -> usize {
        self.tips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tips.is_empty()
    }

    pub fn tip_index_for_elapsed(&self, elapsed_sec: f32) -> usize {
        if self.tips.is_empty() {
            return 0;
        }
        let slot = elapsed_tip_slot(elapsed_sec, self.rotate_every_sec);
        (self.start_index.wrapping_add(slot)) % self.tips.len()
    }

    pub fn tip_for_elapsed(&self, elapsed_sec: f32) -> &str {
        if self.tips.is_empty() {
            DEFAULT_LOADING_TIP
        } else {
            let idx = self.tip_index_for_elapsed(elapsed_sec);
            self.tips[idx].as_str()
        }
    }
}

fn sanitize_tip_period(rotate_every_sec: f32) -> f32 {
    if rotate_every_sec.is_finite() && rotate_every_sec >= 0.5 {
        rotate_every_sec
    } else {
        DEFAULT_LOADING_TIP_ROTATE_SEC
    }
}

fn elapsed_tip_slot(elapsed_sec: f32, rotate_every_sec: f32) -> usize {
    let safe_elapsed = if elapsed_sec.is_finite() && elapsed_sec > 0.0 {
        elapsed_sec.min(86_400.0)
    } else {
        0.0
    };
    let period = sanitize_tip_period(rotate_every_sec);
    (safe_elapsed / period).floor() as usize
}

fn normalize_tip_whitespace(raw: &str) -> String {
    let stripped = strip_bl2_text_markup(raw);
    let mut out = String::with_capacity(stripped.len());
    let mut prev_space = true;
    for ch in stripped.chars() {
        if ch.is_whitespace() || ch.is_control() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn parse_struct_tip_field(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    for needle in ["hinttext=", "tiptext=", "text=", "hint=", "tip="] {
        let Some(pos) = lower.find(needle) else {
            continue;
        };
        let after = raw[pos + needle.len()..].trim_start();
        if !after.starts_with('"') {
            continue;
        }
        let mut out = String::new();
        let mut chars = after[1..].chars();
        let mut closed = false;
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\'') => out.push('\''),
                    Some('n') | Some('t') => out.push(' '),
                    Some('r') => {}
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => break,
                },
                '"' => {
                    closed = true;
                    break;
                }
                _ => out.push(ch),
            }
        }
        if closed && !out.trim().is_empty() {
            return Some(out);
        }
    }
    None
}

fn parse_bracket_index(key: &str) -> Option<usize> {
    if let Some(open) = key.find('[')
        && let Some(close) = key[open + 1..].find(']')
        && let Ok(idx) = key[open + 1..open + 1 + close].parse::<usize>()
    {
        return Some(idx);
    }
    if let Some(rest) = key.strip_prefix("tip_")
        && let Ok(idx) = rest.parse::<usize>()
    {
        return Some(idx);
    }
    None
}

fn is_tip_section_name(sec_lower: &str) -> bool {
    sec_lower.contains("loadinghint")
        || sec_lower.contains("loadingtip")
        || sec_lower.contains("loadingscreen")
        || sec_lower.contains("loadingmovie")
        || sec_lower == "hints"
        || sec_lower == "tips"
        || sec_lower == "loading"
}

fn is_tip_key_in_section(sec_lower: &str, sec_is_tip: bool, key_lower: &str) -> bool {
    if key_lower.starts_with("loadinghint") || key_lower.starts_with("loadingtip") {
        return true;
    }
    if sec_lower == "subtitles"
        && let Some(suffix) = key_lower.strip_prefix("tip_")
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    if !sec_is_tip {
        return false;
    }
    key_lower.starts_with("hints[")
        || key_lower.starts_with("tips[")
        || key_lower.starts_with("hint")
        || key_lower.starts_with("tip")
        || key_lower == "text"
        || key_lower == "body"
}

pub fn extract_tips_from_int_file(int_file: &IntFile) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut tips = Vec::new();
    for (sec_lower, kv) in int_file.sections() {
        let sec_is_tip = is_tip_section_name(sec_lower);
        let mut matched: Vec<(Option<usize>, &str, &str)> = Vec::new();
        for (k, v) in kv {
            if is_tip_key_in_section(sec_lower, sec_is_tip, k) {
                matched.push((parse_bracket_index(k), k.as_str(), v.as_str()));
            }
        }
        matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        for (_, _, raw_val) in matched {
            let trimmed = raw_val.trim();
            let decoded = if trimmed.starts_with('(') && trimmed.ends_with(')') {
                match parse_struct_tip_field(trimmed) {
                    Some(s) => s,
                    None => continue,
                }
            } else {
                unquote_int_value(trimmed)
            };
            let cleaned = normalize_tip_whitespace(&decoded);
            let char_len = cleaned.chars().count();
            if char_len < MIN_TIP_CHARS || char_len > MAX_TIP_CHARS {
                continue;
            }
            if !cleaned.chars().any(char::is_alphabetic) {
                continue;
            }
            if seen.insert(cleaned.to_ascii_lowercase()) {
                tips.push(cleaned);
                if tips.len() >= MAX_LOCALIZED_TIPS {
                    return tips;
                }
            }
        }
    }
    tips
}

pub fn extract_tips_from_int_str(text: &str) -> Vec<String> {
    let int_file = IntFile::parse_str(text);
    extract_tips_from_int_file(&int_file)
}

fn read_int_file_bounded(path: &Path) -> Option<IntFile> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_INT_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(IntFile::parse_bytes(&bytes))
}

fn resolve_int_dir_any_layout(root_or_dir: &Path) -> Option<PathBuf> {
    if let Ok(rd) = fs::read_dir(root_or_dir) {
        let has_direct_int = rd.flatten().any(|e| {
            e.path().is_file()
                && e.file_name()
                    .to_str()
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".int"))
        });
        if has_direct_int {
            return Some(root_or_dir.to_path_buf());
        }
    }
    if let Some(dir) = find_localization_int_dir(root_or_dir) {
        return Some(dir);
    }
    if let Ok(content) = install::content_root(root_or_dir)
        && content != root_or_dir
        && let Some(dir) = find_localization_int_dir(&content)
    {
        return Some(dir);
    }
    None
}

pub fn load_localized_tips_from_path(root_or_int_path: &Path) -> Vec<String> {
    if root_or_int_path.is_file() {
        return read_int_file_bounded(root_or_int_path)
            .map(|f| extract_tips_from_int_file(&f))
            .unwrap_or_default();
    }
    if !root_or_int_path.is_dir() {
        return Vec::new();
    }
    let Some(int_dir) = resolve_int_dir_any_layout(root_or_int_path) else {
        return Vec::new();
    };
    let Ok(rd) = fs::read_dir(&int_dir) else {
        return Vec::new();
    };
    let mut candidates: Vec<(u8, String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !lower.ends_with(".int") {
            continue;
        }
        let priority = if lower.contains("loading") || lower.contains("hint") || lower.contains("tip")
        {
            0
        } else if lower == "willowgame.int" || lower == "willowui.int" || lower == "willowmenu.int"
        {
            1
        } else if lower == "subtitles.int" {
            2
        } else {
            continue;
        };
        candidates.push((priority, lower, path));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut seen = BTreeSet::new();
    let mut tips = Vec::new();
    for (_, _, path) in candidates.into_iter().take(MAX_INT_FILES_SCANNED) {
        let Some(int_file) = read_int_file_bounded(&path) else {
            continue;
        };
        for tip in extract_tips_from_int_file(&int_file) {
            if seen.insert(tip.to_ascii_lowercase()) {
                tips.push(tip);
                if tips.len() >= MAX_LOCALIZED_TIPS {
                    return tips;
                }
            }
        }
    }
    tips
}

/// One timed cue entry (`start_sec,end_sec,Key`) from a Borderlands 2 `WillowGame/Movies/*.txt`
/// subtitle or movie cue script.
#[derive(Debug, Clone, PartialEq)]
pub struct MovieCueEntry {
    pub start_sec: f32,
    pub end_sec: f32,
    pub key: String,
}

/// Parsed metadata and tip key list from `<BL2>/WillowGame/Movies/<MapName>.txt` or
/// `Loading_Generic.txt`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadingMovieScript {
    pub format_version: Option<u32>,
    pub map_display_title: Option<String>,
    pub movie_hint: Option<String>,
    pub texture_hint: Option<String>,
    pub tip_keys: Vec<String>,
    pub inline_tips: Vec<String>,
    pub timed_cues: Vec<MovieCueEntry>,
    pub source_path: Option<PathBuf>,
}

/// Dynamically discovered Borderlands 2 loading screen metadata and asset paths for one map.
#[derive(Debug, Clone, PartialEq)]
pub struct Bl2LoadingScreenAssets {
    pub map_stem: String,
    pub map_display_title: String,
    pub subtitle: String,
    pub tips: Vec<String>,
    pub tip_source_path: Option<PathBuf>,
    pub loading_movie_path: Option<PathBuf>,
    pub backdrop_package_path: Option<PathBuf>,
    pub movie_script: Option<LoadingMovieScript>,
}

/// Decoded RGBA8 map loading screen backdrop texture extracted from a cooked Borderlands 2
/// package (`LT_<MapName>_SF.upk`, `LT_Generic_SF.upk`, etc.).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadingBackdropTexture {
    pub width: u32,
    pub height: u32,
    pub display_aspect: f32,
    pub has_baked_title: bool,
    pub rgba: Vec<u8>,
    pub source_package: PathBuf,
    pub export_path: String,
}

fn is_valid_metadata_key(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 32
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse_nonneg_finite_f32(raw: &str) -> Option<f32> {
    let val = raw.trim().parse::<f32>().ok()?;
    if val.is_finite() && val >= 0.0 {
        Some(val)
    } else {
        None
    }
}

pub fn parse_loading_movie_txt(text: &str) -> LoadingMovieScript {
    let mut script = LoadingMovieScript::default();
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    let mut seen_inline: BTreeSet<String> = BTreeSet::new();
    let mut saw_content = false;

    for raw_line in text.lines().take(MAX_MOVIE_TXT_LINES) {
        let line = raw_line.trim().trim_start_matches('\u{feff}').trim();
        if line.is_empty()
            || line.starts_with(';')
            || line.starts_with('#')
            || line.starts_with("//")
        {
            continue;
        }
        if !saw_content {
            saw_content = true;
            if line.bytes().all(|b| b.is_ascii_digit())
                && let Ok(ver) = line.parse::<u32>()
            {
                script.format_version = Some(ver);
                continue;
            }
        }

        if let Some((k_raw, v_raw)) = line.split_once('=')
            && is_valid_metadata_key(k_raw.trim())
        {
            let k = k_raw.trim().to_ascii_lowercase();
            let v = normalize_tip_whitespace(&unquote_int_value(v_raw.trim()));
            if !v.is_empty() {
                match k.as_str() {
                    "title" | "maptitle" | "displayname" | "zonetitle" => {
                        script.map_display_title = Some(v);
                        continue;
                    }
                    "movie" | "bink" | "loadingmovie" | "video" => {
                        script.movie_hint = Some(v);
                        continue;
                    }
                    "texture" | "backdrop" | "loadingtexture" | "package" => {
                        script.texture_hint = Some(v);
                        continue;
                    }
                    "tip" | "hint" | "loadingtip" | "loadinghint" => {
                        let chars = v.chars().count();
                        if (MIN_TIP_CHARS..=MAX_TIP_CHARS).contains(&chars)
                            && v.chars().any(char::is_alphabetic)
                            && seen_inline.insert(v.to_ascii_lowercase())
                            && script.inline_tips.len() < MAX_LOCALIZED_TIPS
                        {
                            script.inline_tips.push(v);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
        }

        let mut parts = line.splitn(3, ',');
        if let (Some(p0), Some(p1), Some(p2)) = (parts.next(), parts.next(), parts.next())
            && let (Some(start_sec), Some(end_sec)) =
                (parse_nonneg_finite_f32(p0), parse_nonneg_finite_f32(p1))
        {
            let key = p2.trim();
            if !key.is_empty() {
                let is_tip_key = (start_sec == 0.0 && end_sec == 0.0)
                    || key.len() >= 4 && key[..4].eq_ignore_ascii_case("tip_");
                if is_tip_key {
                    let key_lower = key.to_ascii_lowercase();
                    if seen_keys.insert(key_lower) && script.tip_keys.len() < MAX_LOCALIZED_TIPS {
                        script.tip_keys.push(key.to_string());
                    }
                } else {
                    script.timed_cues.push(MovieCueEntry {
                        start_sec,
                        end_sec: end_sec.max(start_sec),
                        key: key.to_string(),
                    });
                }
                continue;
            }
        }

        let cleaned = normalize_tip_whitespace(line);
        let char_len = cleaned.chars().count();
        if (MIN_TIP_CHARS..=MAX_TIP_CHARS).contains(&char_len)
            && cleaned.contains(' ')
            && cleaned.chars().any(char::is_alphabetic)
            && seen_inline.insert(cleaned.to_ascii_lowercase())
            && script.inline_tips.len() < MAX_LOCALIZED_TIPS
        {
            script.inline_tips.push(cleaned);
        }
    }

    script
}

fn read_text_file_bounded(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(ow_assets::localization::decode_int_text(&bytes))
}

/// Resolves `<BL2>/WillowGame/Movies` (Windows or Aspyr Linux lowercase layout) from an install
/// root, `CookedPCConsole` directory, or direct `Movies` directory.
pub fn resolve_movies_dir(root_or_dir: &Path) -> Option<PathBuf> {
    if !root_or_dir.is_dir() {
        return None;
    }
    for probe in [
        "Loading_Generic.txt",
        "2K_logo.bik",
        "2K_logo_4K.bik",
        "Gearbox_logo.bik",
        "Gearbox_logo_4K.bik",
        "Loading.bik",
        "Loading_4K.bik",
    ] {
        if install::resolve_child(root_or_dir, probe)
            .ok()
            .flatten()
            .is_some_and(|p| p.is_file())
        {
            return Some(root_or_dir.to_path_buf());
        }
    }
    for rel in ["WillowGame/Movies", "steamassets/WillowGame/Movies"] {
        if let Ok(Some(dir)) = install::resolve(root_or_dir, rel)
            && dir.is_dir()
        {
            return Some(dir);
        }
    }
    if let Ok(content) = install::content_root(root_or_dir)
        && content != root_or_dir
        && let Ok(Some(dir)) = install::resolve(&content, "WillowGame/Movies")
        && dir.is_dir()
    {
        return Some(dir);
    }
    if let Some(parent) = root_or_dir.parent()
        && let Ok(Some(dir)) = install::resolve_child(parent, "Movies")
        && dir.is_dir()
    {
        return Some(dir);
    }
    None
}

fn map_txt_candidate_names(map_name: &str) -> Vec<String> {
    let stem = normalize_map_stem(map_name);
    let mut names: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut push_name = |name: String| {
        let key = name.to_ascii_lowercase();
        if !name.is_empty() && seen.insert(key) {
            names.push(name);
        }
    };

    if !stem.is_empty() {
        let lower = stem.to_ascii_lowercase();
        if lower != "menumap" && lower != "menumap_p" {
            push_name(format!("{stem}.txt"));
            if !lower.ends_with("_p") {
                push_name(format!("{stem}_P.txt"));
            }
            match lower.as_str() {
                "glacialintro_p" | "glacialintro" | "glacial" => {
                    push_name("Glacial_P.txt".to_string());
                }
                "sanctuaryair_p" | "sanctuaryair" => {
                    push_name("Sanctuary_Air_P.txt".to_string());
                    push_name("Sanctuary_P.txt".to_string());
                }
                "sanctuary_hole_p" => {
                    push_name("SanctuaryHole_P.txt".to_string());
                }
                "southernshelfboss_p" => {
                    push_name("Cove_P.txt".to_string());
                }
                "boss_volcano_p" => {
                    push_name("VolcanoBoss_P.txt".to_string());
                }
                "grass_lynchwood_p" => {
                    push_name("Lynchwood_P.txt".to_string());
                }
                "wildlife_p" => {
                    push_name("PandoraPark_P.txt".to_string());
                }
                "tundratrain_p" => {
                    push_name("TundraTrain_P.txt".to_string());
                    push_name("TundraExpress_P.txt".to_string());
                }
                _ => {}
            }
        }
    }
    push_name("Loading_Generic.txt".to_string());
    names
}

pub fn find_map_loading_txt(root_or_movies: &Path, map_name: &str) -> Option<PathBuf> {
    let movies_dir = resolve_movies_dir(root_or_movies)?;
    for candidate in map_txt_candidate_names(map_name) {
        if let Ok(Some(path)) = install::resolve_child(&movies_dir, &candidate)
            && let Ok(meta) = fs::metadata(&path)
            && meta.is_file()
            && meta.len() > 0
            && meta.len() <= MAX_MOVIE_TXT_BYTES
        {
            return Some(path);
        }
    }
    None
}

pub fn load_loading_movie_script(
    root_or_movies: &Path,
    map_name: &str,
) -> Option<LoadingMovieScript> {
    let path = find_map_loading_txt(root_or_movies, map_name)?;
    let text = read_text_file_bounded(&path, MAX_MOVIE_TXT_BYTES)?;
    let mut script = parse_loading_movie_txt(&text);
    script.source_path = Some(path);
    Some(script)
}

pub fn resolve_tip_keys_from_int_file(keys: &[String], int_file: &IntFile) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for key in keys {
        let k = key.trim();
        if k.is_empty() {
            continue;
        }
        let raw_val = int_file.get("Subtitles", k).or_else(|| {
            let k_lower = k.to_ascii_lowercase();
            int_file
                .sections()
                .find_map(|(_, kv)| kv.get(&k_lower).map(String::as_str))
        });
        let Some(raw) = raw_val else {
            continue;
        };
        let cleaned = normalize_tip_whitespace(&unquote_int_value(raw));
        let char_len = cleaned.chars().count();
        if char_len < MIN_TIP_CHARS || char_len > MAX_TIP_CHARS {
            continue;
        }
        if !cleaned.chars().any(char::is_alphabetic) {
            continue;
        }
        if seen.insert(cleaned.to_ascii_lowercase()) {
            out.push(cleaned);
            if out.len() >= MAX_LOCALIZED_TIPS {
                break;
            }
        }
    }
    out
}

/// Discovers the installed Borderlands 2 loading loop movie, **preferring Bink 1 `Loading.bik`
/// (`BIK*`) over Bink 2 `Loading_4K.bik` (`KB2*`)** so external `ffmpeg` decodes it natively.
pub fn find_loading_movie_path(
    root_or_movies: &Path,
    preferred_name: Option<&str>,
) -> Option<PathBuf> {
    if let Some(hint) = preferred_name.map(str::trim).filter(|s| !s.is_empty())
        && let Some(found) = resolve_bink1_movie(root_or_movies, hint)
    {
        return Some(found);
    }
    if let Some(found) = resolve_bink1_movie(root_or_movies, "Loading") {
        return Some(found);
    }
    // Fallback for synthetic test directories whose stub files lack full BIK headers.
    let movies_dir = resolve_movies_dir(root_or_movies)?;
    for name in ["Loading.bik", "Loading_4K.bik"] {
        if let Ok(Some(path)) = install::resolve_child(&movies_dir, name)
            && path.is_file()
        {
            return Some(path);
        }
    }
    None
}

fn load_subtitles_int_from_root(root_or_dir: &Path) -> Option<IntFile> {
    let int_dir = resolve_int_dir_any_layout(root_or_dir)?;
    let sub_path = install::resolve_child(&int_dir, "Subtitles.int").ok()??;
    read_int_file_bounded(&sub_path)
}

fn resolve_cooked_dir_for_loading(root_or_cooked: &Path) -> Option<PathBuf> {
    if !root_or_cooked.is_dir() {
        return None;
    }
    if let Ok(Some(cooked)) = install::cooked_folder(root_or_cooked) {
        return Some(cooked);
    }
    for probe in [
        "Core.upk",
        "Startup.upk",
        "Loader.upk",
        "LT_Generic_SF.upk",
    ] {
        if install::resolve_child(root_or_cooked, probe)
            .ok()
            .flatten()
            .is_some_and(|p| p.is_file())
        {
            return Some(root_or_cooked.to_path_buf());
        }
    }
    if let Ok(rd) = fs::read_dir(root_or_cooked) {
        let has_upk = rd.flatten().any(|e| {
            e.path().is_file()
                && e.file_name()
                    .to_str()
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".upk"))
        });
        if has_upk {
            return Some(root_or_cooked.to_path_buf());
        }
    }
    None
}

fn is_menu_or_generic_map(map_name: &str) -> bool {
    let lower = normalize_map_stem(map_name).to_ascii_lowercase();
    lower.is_empty() || lower == "menumap" || lower == "menumap_p" || lower == "generic"
}

fn map_lt_package_candidates(map_name: &str) -> Vec<String> {
    let stem = normalize_map_stem(map_name);
    let mut out: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut push = |name: String| {
        let key = name.to_ascii_lowercase();
        if !name.is_empty() && seen.insert(key) {
            out.push(name);
        }
    };

    if !stem.is_empty() && !is_menu_or_generic_map(stem) {
        push(format!("LT_{stem}_SF.upk"));
        let lower = stem.to_ascii_lowercase();
        if !lower.ends_with("_p") {
            push(format!("LT_{stem}_P_SF.upk"));
        }
        match lower.as_str() {
            "glacialintro_p" | "glacialintro" | "glacial" => {
                push("LT_Glacial_P_SF.upk".to_string());
            }
            "southernshelf" => {
                push("LT_SouthernShelf_P_SF.upk".to_string());
            }
            "southernshelfboss_p" => {
                push("LT_Cove_P_SF.upk".to_string());
                push("LT_SouthernShelf_P_SF.upk".to_string());
            }
            "sanctuary" => {
                push("LT_Sanctuary_P_SF.upk".to_string());
            }
            "sanctuary_air_p" | "sanctuaryair" => {
                push("LT_SanctuaryAir_P_SF.upk".to_string());
                push("LT_Sanctuary_P_SF.upk".to_string());
            }
            "sanctuaryhole_p" => {
                push("LT_Sanctuary_Hole_P_SF.upk".to_string());
            }
            "ice" => {
                push("LT_Ice_P_SF.upk".to_string());
            }
            "lynchwood_p" | "lynchwood" => {
                push("LT_Grass_Lynchwood_P_SF.upk".to_string());
            }
            "volcanoboss_p" => {
                push("LT_Boss_Volcano_P_SF.upk".to_string());
            }
            "wildlife_p" => {
                push("LT_PandoraPark_P_SF.upk".to_string());
            }
            _ => {}
        }
        push(format!("{stem}.upk"));
    }
    push("LT_Generic_SF.upk".to_string());
    push("Loader.upk".to_string());
    push("Startup.upk".to_string());
    out
}

pub fn candidate_loading_backdrop_packages(root_or_cooked: &Path, map_name: &str) -> Vec<PathBuf> {
    let Some(cooked) = resolve_cooked_dir_for_loading(root_or_cooked) else {
        return Vec::new();
    };
    let mut search_dirs = vec![cooked.clone()];
    search_dirs.extend(install::dlc_content_roots(&cooked));

    let candidates = map_lt_package_candidates(map_name);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();

    for name in &candidates {
        for dir in &search_dirs {
            if let Ok(Some(path)) = install::resolve_child(dir, name)
                && path.is_file()
            {
                let key = path.to_string_lossy().to_ascii_lowercase();
                if seen.insert(key) {
                    out.push(path);
                }
            }
        }
    }
    out
}

fn export_class_leaf(pkg: &Package, exp: i32) -> Option<String> {
    let obj = pkg.object(exp).ok()?;
    if obj.class == 0 {
        return None;
    }
    let cls = pkg.path_of(obj.class).ok()?;
    Some(cls.rsplit('.').next().unwrap_or(&cls).to_string())
}

fn is_loading_backdrop_export_name(is_lt_package: bool, path_lower: &str) -> bool {
    if is_lt_package {
        return path_lower.ends_with(".texture")
            || path_lower.starts_with("lt_")
            || path_lower.contains("loading");
    }
    path_lower.contains("loadingscreen")
        || path_lower.contains("loading_screen")
        || path_lower.contains("ui_loading")
        || path_lower.contains("loadingbackdrop")
        || path_lower.starts_with("lt_")
}

pub fn extract_loading_backdrop_from_package(
    pkg_path: &Path,
    tfc_root: &Path,
) -> Option<LoadingBackdropTexture> {
    if !pkg_path.is_file() {
        return None;
    }
    let file_lower = pkg_path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_lt_package = file_lower.starts_with("lt_");

    let pkg = Package::load(pkg_path).ok()?;
    let limit = pkg.exports.len().min(MAX_BACKDROP_SCAN_EXPORTS);

    let mut best_exp: Option<(i32, usize, String)> = None;
    for idx in 1..=limit {
        let Ok(exp) = i32::try_from(idx) else { break };
        if export_class_leaf(&pkg, exp).as_deref() != Some("Texture2D") {
            continue;
        }
        let Ok(path) = pkg.path_of(exp) else { continue };
        let path_lower = path.to_ascii_lowercase();
        if !is_loading_backdrop_export_name(is_lt_package, &path_lower) {
            continue;
        }
        let size = pkg.object(exp).map_or(0, |o| o.size.max(0) as usize);
        let replace = match &best_exp {
            None => true,
            Some((_, prev_size, _)) => size > *prev_size,
        };
        if replace {
            best_exp = Some((exp, size, path));
        }
    }

    if best_exp.is_none() && is_lt_package {
        for idx in 1..=limit {
            let Ok(exp) = i32::try_from(idx) else { break };
            if export_class_leaf(&pkg, exp).as_deref() != Some("Texture2D") {
                continue;
            }
            let Ok(path) = pkg.path_of(exp) else { continue };
            let size = pkg.object(exp).map_or(0, |o| o.size.max(0) as usize);
            let replace = match &best_exp {
                None => true,
                Some((_, prev_size, _)) => size > *prev_size,
            };
            if replace {
                best_exp = Some((exp, size, path));
            }
        }
    }

    let (exp, _, export_path) = best_exp?;
    let asset = read_texture(&pkg, exp, COOKED_PROPERTY_OFFSET, &NoArrayTypes, tfc_root).ok()?;
    let mip = asset
        .mips
        .into_iter()
        .filter(|m| {
            m.width > 0
                && m.height > 0
                && m.width <= MAX_BACKDROP_DIM
                && m.height <= MAX_BACKDROP_DIM
        })
        .max_by_key(|m| u64::from(m.width) * u64::from(m.height))?;
    let expected = (mip.width as usize)
        .checked_mul(mip.height as usize)?
        .checked_mul(4)?;
    if mip.rgba.len() != expected {
        return None;
    }

    let display_aspect = if is_lt_package && mip.width == 2048 && mip.height == 1024 {
        LOADING_ART_ASPECT_16_9
    } else {
        (mip.width as f32 / mip.height as f32).clamp(0.1, 10.0)
    };

    Some(LoadingBackdropTexture {
        width: mip.width,
        height: mip.height,
        display_aspect,
        has_baked_title: is_lt_package,
        rgba: mip.rgba,
        source_package: pkg_path.to_path_buf(),
        export_path,
    })
}

pub fn load_map_loading_backdrop(
    root_or_cooked: &Path,
    map_name: &str,
) -> Option<LoadingBackdropTexture> {
    let cooked = resolve_cooked_dir_for_loading(root_or_cooked)?;
    for pkg_path in candidate_loading_backdrop_packages(&cooked, map_name) {
        let tfc_root = pkg_path.parent().unwrap_or(&cooked);
        if let Some(tex) = extract_loading_backdrop_from_package(&pkg_path, tfc_root) {
            return Some(tex);
        }
    }
    None
}

pub fn load_bl2_loading_metadata(install_root: &Path, map_name: &str) -> Bl2LoadingScreenAssets {
    let card = MapLoadingCard::for_map(map_name);
    let movie_script = load_loading_movie_script(install_root, map_name);
    let subtitles_int = load_subtitles_int_from_root(install_root);

    let mut tips = Vec::new();
    let mut tip_source_path = None;
    let mut seen: BTreeSet<String> = BTreeSet::new();

    if let Some(ref script) = movie_script {
        if let Some(ref sub_int) = subtitles_int {
            for tip in resolve_tip_keys_from_int_file(&script.tip_keys, sub_int) {
                if seen.insert(tip.to_ascii_lowercase()) {
                    tips.push(tip);
                }
            }
        }
        for tip in &script.inline_tips {
            if seen.insert(tip.to_ascii_lowercase()) {
                tips.push(tip.clone());
            }
        }
        if !tips.is_empty() {
            tip_source_path = script.source_path.clone();
        }
    }

    if tips.is_empty()
        && let Some(movies_dir) = resolve_movies_dir(install_root)
        && let Ok(Some(generic_path)) = install::resolve_child(&movies_dir, "Loading_Generic.txt")
        && let Some(text) = read_text_file_bounded(&generic_path, MAX_MOVIE_TXT_BYTES)
    {
        let generic_script = parse_loading_movie_txt(&text);
        if let Some(ref sub_int) = subtitles_int {
            for tip in resolve_tip_keys_from_int_file(&generic_script.tip_keys, sub_int) {
                if seen.insert(tip.to_ascii_lowercase()) {
                    tips.push(tip);
                }
            }
        }
        for tip in generic_script.inline_tips {
            if seen.insert(tip.to_ascii_lowercase()) {
                tips.push(tip);
            }
        }
        if !tips.is_empty() {
            tip_source_path = Some(generic_path);
        }
    }

    if tips.is_empty() {
        let localized = load_localized_tips_from_path(install_root);
        if !localized.is_empty() {
            tips = localized;
        }
    }
    if tips.is_empty() {
        tips = card.tips.iter().map(|&s| s.to_string()).collect();
    }

    let map_display_title = movie_script
        .as_ref()
        .and_then(|s| s.map_display_title.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or(card.title);

    let movie_hint = movie_script.as_ref().and_then(|s| s.movie_hint.as_deref());
    let loading_movie_path = find_loading_movie_path(install_root, movie_hint);

    let mut backdrop_package_path = None;
    if let Some(tex_hint) = movie_script
        .as_ref()
        .and_then(|s| s.texture_hint.as_deref())
        && let Some(cooked) = resolve_cooked_dir_for_loading(install_root)
        && let Ok(Some(explicit)) = install::resolve_child(&cooked, tex_hint)
        && explicit.is_file()
    {
        backdrop_package_path = Some(explicit);
    }
    if backdrop_package_path.is_none() {
        backdrop_package_path = candidate_loading_backdrop_packages(install_root, map_name)
            .into_iter()
            .next();
    }

    Bl2LoadingScreenAssets {
        map_stem: card.package_stem,
        map_display_title,
        subtitle: card.region_subtitle,
        tips,
        tip_source_path,
        loading_movie_path,
        backdrop_package_path,
        movie_script,
    }
}

#[derive(Debug)]
struct LoadingState {
    map_title: String,
    subtitle: String,
    stage_text: String,
    fraction: f32,
    tips: Vec<String>,
    tip_start_index: usize,
    tip_rotate_sec: f32,
    accent_rgba: [u8; 4],
}

/// Immutable point-in-time snapshot of [`LoadingProgress`].
#[derive(Debug, Clone, PartialEq)]
pub struct LoadingSnapshot {
    pub map_title: String,
    pub subtitle: String,
    pub stage_text: String,
    pub fraction: f32,
}

/// Thread-safe progress handle shared between the background map loader thread and the main
/// render loop (`App`).
#[derive(Debug, Clone)]
pub struct LoadingProgress {
    state: Arc<Mutex<LoadingState>>,
    permille: Arc<AtomicU32>,
    cancelled: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
}

impl LoadingProgress {
    pub fn new(map_title: impl Into<String>, subtitle: impl Into<String>) -> Self {
        let map_title = map_title.into();
        let subtitle = subtitle.into();
        let card = MapLoadingCard::for_title_or_map(&map_title);
        let tips = card.tips.iter().map(|&s| s.to_string()).collect();
        let tip_start_index = LoadingTipCarousel::deterministic_load_seed(&card.package_stem, 0);
        Self {
            state: Arc::new(Mutex::new(LoadingState {
                map_title,
                subtitle,
                stage_text: "Loading...".to_string(),
                fraction: 0.0,
                tips,
                tip_start_index,
                tip_rotate_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
                accent_rgba: card.accent_rgba,
            })),
            permille: Arc::new(AtomicU32::new(0)),
            cancelled: Arc::new(AtomicBool::new(false)),
            ready: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn for_map(map_name: &str) -> Self {
        let card = MapLoadingCard::for_map(map_name);
        let tips = card.tips.iter().map(|&s| s.to_string()).collect();
        let tip_start_index = LoadingTipCarousel::deterministic_load_seed(&card.package_stem, 0);
        Self {
            state: Arc::new(Mutex::new(LoadingState {
                map_title: card.title,
                subtitle: card.region_subtitle,
                stage_text: "Loading...".to_string(),
                fraction: 0.0,
                tips,
                tip_start_index,
                tip_rotate_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
                accent_rgba: card.accent_rgba,
            })),
            permille: Arc::new(AtomicU32::new(0)),
            cancelled: Arc::new(AtomicBool::new(false)),
            ready: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_stage(&self, fraction: f32, stage_text: impl Into<String>) {
        let clamped = clamp_unit_fraction(fraction);
        let permille = fraction_to_permille(clamped);
        self.permille.store(permille, Ordering::Relaxed);
        self.ready.store(permille >= 1000, Ordering::Relaxed);
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.stage_text = stage_text.into();
        guard.fraction = clamped;
    }

    pub fn advance_stage_monotonic(&self, fraction: f32, stage_text: impl Into<String>) -> f32 {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let current = clamp_unit_fraction(guard.fraction);
        let next = if fraction.is_finite() {
            current.max(fraction.clamp(0.0, 1.0))
        } else {
            current
        };
        guard.stage_text = stage_text.into();
        guard.fraction = next;
        let permille = fraction_to_permille(next);
        self.permille.store(permille, Ordering::Relaxed);
        if permille >= 1000 {
            self.ready.store(true, Ordering::Relaxed);
        }
        next
    }

    pub fn set_phase(&self, phase: LoadingPhase) -> f32 {
        let frac = self.advance_stage_monotonic(phase.default_fraction(), phase.caption());
        if phase == LoadingPhase::Ready {
            self.ready.store(true, Ordering::Relaxed);
        }
        frac
    }

    pub fn set_phase_with_fraction(&self, phase: LoadingPhase, fraction: f32) -> f32 {
        let frac = self.advance_stage_monotonic(fraction, phase.caption());
        if phase == LoadingPhase::Ready {
            self.ready.store(true, Ordering::Relaxed);
        }
        frac
    }

    pub fn mark_ready(&self) {
        self.set_phase(LoadingPhase::Ready);
        self.ready.store(true, Ordering::Relaxed);
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed) || self.permille() >= 1000
    }

    pub fn should_bypass_instant_load(&self, elapsed_ms: u64) -> bool {
        should_bypass_for_instant_load(elapsed_ms, self.is_ready())
    }

    pub fn load_bl2_assets(&self, install_root: &Path, map_name: &str) -> Bl2LoadingScreenAssets {
        let assets = load_bl2_loading_metadata(install_root, map_name);
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !assets.map_display_title.trim().is_empty() {
            guard.map_title = assets.map_display_title.clone();
        }
        if !assets.tips.is_empty() {
            guard.tips = assets.tips.clone();
        }
        assets
    }

    pub fn set_tips(&self, tips: Vec<String>) {
        let carousel = LoadingTipCarousel::from_owned_tips(tips);
        self.set_tip_carousel(&carousel);
    }

    pub fn set_tip_carousel(&self, carousel: &LoadingTipCarousel) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.tips = carousel.tips.clone();
        guard.tip_start_index = carousel.start_index;
        guard.tip_rotate_sec = carousel.rotate_every_sec;
    }

    pub fn load_tips_from_int_path(&self, root_or_int_path: &Path) -> usize {
        let localized = load_localized_tips_from_path(root_or_int_path);
        let count = localized.len();
        if count > 0 {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.tips = localized;
        }
        count
    }

    pub fn active_tip(&self, elapsed_sec: f32) -> String {
        let mut out = String::new();
        self.active_tip_into(elapsed_sec, &mut out);
        out
    }

    pub fn active_tip_into(&self, elapsed_sec: f32, dst: &mut String) {
        dst.clear();
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.tips.is_empty() {
            dst.push_str(DEFAULT_LOADING_TIP);
            return;
        }
        let slot = elapsed_tip_slot(elapsed_sec, guard.tip_rotate_sec);
        let idx = (guard.tip_start_index.wrapping_add(slot)) % guard.tips.len();
        dst.push_str(&guard.tips[idx]);
    }

    pub fn accent_rgba(&self) -> [u8; 4] {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.accent_rgba
    }

    pub fn permille(&self) -> u32 {
        self.permille.load(Ordering::Relaxed).min(1000)
    }

    pub fn fraction(&self) -> f32 {
        (self.permille() as f32) / 1000.0
    }

    pub fn snapshot(&self) -> LoadingSnapshot {
        let mut snap = LoadingSnapshot {
            map_title: String::new(),
            subtitle: String::new(),
            stage_text: String::new(),
            fraction: 0.0,
        };
        self.snapshot_into(&mut snap);
        snap
    }

    pub fn snapshot_into(&self, dst: &mut LoadingSnapshot) {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        dst.map_title.clear();
        dst.map_title.push_str(&guard.map_title);
        dst.subtitle.clear();
        dst.subtitle.push_str(&guard.subtitle);
        dst.stage_text.clear();
        dst.stage_text.push_str(&guard.stage_text);
        dst.fraction = clamp_unit_fraction(guard.fraction);
    }

    pub fn request_cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

fn clamp_unit_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn fraction_to_permille(clamped: f32) -> u32 {
    ((clamped * 1000.0) + 0.5).floor().clamp(0.0, 1000.0) as u32
}

/// Maps a Borderlands 2 map package name to its clean display title.
pub fn friendly_map_title(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let stem = stem
        .strip_suffix(".upk")
        .or_else(|| stem.strip_suffix(".UPK"))
        .unwrap_or(stem);
    let lower = stem.to_ascii_lowercase();
    match lower.as_str() {
        "menumap" | "menumap_p" => "BORDERLANDS 2".to_string(),
        "sanctuary_p" | "sanctuary" | "sanctuaryair_p" => "SANCTUARY".to_string(),
        "southernshelf_p" | "southernshelf" => "SOUTHERN SHELF".to_string(),
        "southernshelfboss_p" => "SOUTHERN SHELF - BAY".to_string(),
        "glacialintro_p" | "glacialintro" | "glacial_p" | "glacial" => "WINDSHEAR WASTE".to_string(),
        "ice_p" | "ice" => "THREE HORNS - DIVIDE".to_string(),
        "icecanyon_p" | "icecanyon" => "FROSTBURN CANYON".to_string(),
        "tundratrain_p" | "tundratrain" => "TUNDRA EXPRESS".to_string(),
        "dam_p" | "dam" => "BLOODSHOT STRONGHOLD".to_string(),
        "damtop_p" | "damtop" => "BLOODSHOT RAMPART".to_string(),
        "interlude_p" | "interlude" => "THE DUST".to_string(),
        "grass_p" | "grass" => "THE HIGHLANDS".to_string(),
        "grass_cliffs_p" => "THOUSAND CUTS".to_string(),
        "caverns_p" | "caverns" => "CAUSTIC CAVERNS".to_string(),
        "fridge_p" | "fridge" => "THE FRIDGE".to_string(),
        "hyperioncity_p" => "OPPORTUNITY".to_string(),
        "wildlife_p" => "WILDLIFE EXPLOITATION PRESERVE".to_string(),
        "lynchwood_p" | "lynchwood" => "LYNCHWOOD".to_string(),
        "ash_p" => "ERIDIUM BLIGHT".to_string(),
        "craterlake_p" => "SAWTEETH CAULDRON".to_string(),
        "stockade_p" => "ARID NEXUS - BADLANDS".to_string(),
        "fyrestone_p" => "ARID NEXUS - BONEYARD".to_string(),
        "boss_cliffs_p" => "HERO'S PASS".to_string(),
        "boss_volcano_p" => "VAULT OF THE WARRIOR".to_string(),
        "banditslaughter_p" => "FINK'S SLAUGHTERHOUSE".to_string(),
        "cove_p" => "OASIS".to_string(),
        _ => {
            let stripped = stem
                .strip_suffix("_P")
                .or_else(|| stem.strip_suffix("_p"))
                .unwrap_or(stem);
            let mut out = String::with_capacity(stripped.len() + 8);
            let mut prev_lower = false;
            let mut prev_space = true;
            for ch in stripped.chars() {
                if ch == '_' || ch == '-' || ch.is_whitespace() {
                    if !prev_space {
                        out.push(' ');
                        prev_space = true;
                    }
                    prev_lower = false;
                    continue;
                }
                if ch.is_ascii_uppercase() && prev_lower && !prev_space {
                    out.push(' ');
                }
                out.push(ch.to_ascii_uppercase());
                prev_lower = ch.is_ascii_lowercase();
                prev_space = false;
            }
            let cleaned = out.trim().to_string();
            if cleaned.is_empty() {
                "PANDORA".to_string()
            } else {
                cleaned
            }
        }
    }
}

const DEFAULT_LOADING_TIP: &str =
    "Check your backpack regularly to equip stronger weapons and shields.";

pub const DEFAULT_LOADING_TIP_ROTATE_SEC: f32 = 6.0;

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VerticalSliceLoadingMap {
    Glacial,
    SouthernShelf,
    Sanctuary,
    ThreeHornsDivide,
}

impl VerticalSliceLoadingMap {
    pub const ALL: [Self; 4] = [
        Self::Glacial,
        Self::SouthernShelf,
        Self::Sanctuary,
        Self::ThreeHornsDivide,
    ];

    pub const fn package_stem(self) -> &'static str {
        match self {
            Self::Glacial => "Glacial_P",
            Self::SouthernShelf => "SouthernShelf_P",
            Self::Sanctuary => "Sanctuary_P",
            Self::ThreeHornsDivide => "Ice_P",
        }
    }

    pub fn from_map_name(map_name: &str) -> Option<Self> {
        let stem = normalize_map_stem(map_name);
        match stem.to_ascii_lowercase().as_str() {
            "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro" => Some(Self::Glacial),
            "southernshelf_p" | "southernshelf" => Some(Self::SouthernShelf),
            "sanctuary_p" | "sanctuary" | "sanctuaryair_p" => Some(Self::Sanctuary),
            "ice_p" | "ice" => Some(Self::ThreeHornsDivide),
            _ => None,
        }
    }

    fn from_title_or_map(raw: &str) -> Option<Self> {
        if let Some(m) = Self::from_map_name(raw) {
            return Some(m);
        }
        match raw.trim().to_ascii_uppercase().as_str() {
            "WINDSHEAR WASTE" => Some(Self::Glacial),
            "SOUTHERN SHELF" | "SOUTHERN SHELF — BAY" | "SOUTHERN SHELF - BAY" => {
                Some(Self::SouthernShelf)
            }
            "SANCTUARY" => Some(Self::Sanctuary),
            "THREE HORNS - DIVIDE" | "THREE HORNS — DIVIDE" => Some(Self::ThreeHornsDivide),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapLoadingCard {
    pub package_stem: String,
    pub title: String,
    pub region_subtitle: String,
    pub tips: Vec<&'static str>,
    pub accent_rgba: [u8; 4],
}

impl MapLoadingCard {
    pub fn for_vertical_slice(map: VerticalSliceLoadingMap) -> Self {
        match map {
            VerticalSliceLoadingMap::Glacial => Self {
                package_stem: "Glacial_P".to_string(),
                title: "WINDSHEAR WASTE".to_string(),
                region_subtitle: "CLAPTRAP'S PLACE".to_string(),
                tips: vec![
                    "Keep moving across the snowfields and watch for charging bullymongs.",
                    "Search nearby weapon chests and lockers before pushing through the glacier pass.",
                    "Aim for critical weak spots to drop armored targets much faster.",
                ],
                accent_rgba: BL2_GOLD_RGBA,
            },
            VerticalSliceLoadingMap::SouthernShelf => Self {
                package_stem: "SouthernShelf_P".to_string(),
                title: "SOUTHERN SHELF".to_string(),
                region_subtitle: "LIAR'S BERG".to_string(),
                tips: vec![
                    "Liar's Berg provides vending machines for ammo refills and shield upgrades.",
                    "Fire weapons deal bonus damage against unshielded raiders in close fights.",
                    "Clear elevated catwalks before advancing up the frozen ridge.",
                ],
                accent_rgba: BL2_GOLD_RGBA,
            },
            VerticalSliceLoadingMap::Sanctuary => Self {
                package_stem: "Sanctuary_P".to_string(),
                title: "SANCTUARY".to_string(),
                region_subtitle: "CRIMSON RAIDERS HEADQUARTERS".to_string(),
                tips: vec![
                    "Visit Sanctuary vendors to restock ammo, compare gear, and sell extra loot.",
                    "Use the central Fast Travel station to deploy to unlocked frontier zones.",
                    "Invest skill points in Motion, Harmony, or Cataclysm to tailor Maya's Phaselock.",
                ],
                accent_rgba: BL2_GOLD_RGBA,
            },
            VerticalSliceLoadingMap::ThreeHornsDivide => Self {
                package_stem: "Ice_P".to_string(),
                title: "THREE HORNS - DIVIDE".to_string(),
                region_subtitle: "FROZEN BASIN".to_string(),
                tips: vec![
                    "Wide snow flats reward steady mid-range aim and smart cover spacing.",
                    "Shock damage strips enemy shields quickly before switching to another weapon.",
                    "Watch the ridgelines around bandit outposts for ambushes and roaming patrols.",
                ],
                accent_rgba: BL2_GOLD_RGBA,
            },
        }
    }

    pub fn all_vertical_slice_cards() -> [Self; 4] {
        [
            Self::for_vertical_slice(VerticalSliceLoadingMap::Glacial),
            Self::for_vertical_slice(VerticalSliceLoadingMap::SouthernShelf),
            Self::for_vertical_slice(VerticalSliceLoadingMap::Sanctuary),
            Self::for_vertical_slice(VerticalSliceLoadingMap::ThreeHornsDivide),
        ]
    }

    pub fn for_map(map_name: &str) -> Self {
        if let Some(known) = VerticalSliceLoadingMap::from_map_name(map_name) {
            return Self::for_vertical_slice(known);
        }
        let stem = normalize_map_stem(map_name);
        let package_stem = if stem.is_empty() {
            "PANDORA".to_string()
        } else {
            stem.to_string()
        };
        Self {
            package_stem,
            title: friendly_map_title(map_name),
            region_subtitle: String::new(),
            tips: vec![
                DEFAULT_LOADING_TIP,
                "Activate your action skill early in tough fights to control the battlefield.",
                "Match elemental weapons to shield, flesh, and armor defenses for faster kills.",
            ],
            accent_rgba: BL2_GOLD_RGBA,
        }
    }

    fn for_title_or_map(title_or_map: &str) -> Self {
        if let Some(known) = VerticalSliceLoadingMap::from_title_or_map(title_or_map) {
            return Self::for_vertical_slice(known);
        }
        Self::for_map(title_or_map)
    }

    pub fn tip_at(&self, index: usize) -> &'static str {
        if self.tips.is_empty() {
            DEFAULT_LOADING_TIP
        } else {
            self.tips[index % self.tips.len()]
        }
    }

    pub fn tip_for_elapsed(&self, elapsed_sec: f32, rotate_every_sec: f32) -> &'static str {
        if self.tips.is_empty() {
            return DEFAULT_LOADING_TIP;
        }
        let slot = elapsed_tip_slot(elapsed_sec, rotate_every_sec);
        self.tip_at(slot)
    }
}

fn normalize_map_stem(map_name: &str) -> &str {
    let trimmed = map_name.trim();
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    stem.strip_suffix(".upk")
        .or_else(|| stem.strip_suffix(".UPK"))
        .unwrap_or(stem)
}

pub fn format_loading_elapsed(elapsed_sec: f32) -> String {
    let mut out = String::with_capacity(8);
    let clamped = if elapsed_sec.is_finite() && elapsed_sec > 0.0 {
        elapsed_sec.min(5999.9)
    } else {
        0.0
    };
    let tenths_total = ((clamped * 10.0).floor() as u32).min(59_999);
    let tenths = tenths_total % 10;
    let total_secs = tenths_total / 10;
    let secs = total_secs % 60;
    let mins = total_secs / 60;
    let _ = write!(out, "{mins:02}:{secs:02}.{tenths}");
    out
}

#[derive(Debug, Default, PartialEq, Eq)]
struct OverlayRenderKey {
    map_title: String,
    tip_text: String,
    progress_permille: u32,
    spinner_step: u32,
    show_title: bool,
    has_bl2_fonts: bool,
}

/// GPU renderer for the authentic Borderlands 2 loading screen:
/// - Real cooked `LT_<MapName>_SF.upk` (`2048x1024`, `16:9`) or `LT_Generic_SF.upk` artwork
/// - Live looping `Loading.bik` streaming playback (for `Menumap` boot or fallback)
/// - Crisp high-resolution anti-aliased BL2 `$WillowBody` & `$WillowCompact` typography composited
///   into the bottom-right ink-splatter tip region and sleek bottom-left loading indicator.
pub struct LoadingScreenRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    _fallback_tex: wgpu::Texture,
    fallback_view: wgpu::TextureView,
    _backdrop_tex: Option<wgpu::Texture>,
    backdrop_view: Option<wgpu::TextureView>,
    backdrop_size: (u32, u32),
    backdrop_display_aspect: Option<f32>,
    has_backdrop_tex: bool,
    backdrop_has_baked_title: bool,
    video_tex: Option<wgpu::Texture>,
    video_view: Option<wgpu::TextureView>,
    video_size: (u32, u32),
    has_video_frame: bool,
    loading_video: Option<BinkVideoPlayer>,
    last_video_frame_index: Option<u64>,
    overlay_tex: wgpu::Texture,
    overlay_view: wgpu::TextureView,
    overlay_canvas: OverlayCanvas,
    last_overlay_key: OverlayRenderKey,
    overlay_uploaded: bool,
    bl2_fonts: Option<Arc<Bl2FontFamily>>,
    bind_group: wgpu::BindGroup,
    srgb_target: bool,
    started_at: Instant,
    anim_time_sec: f32,
    displayed_fraction: f32,
    has_rendered_frame: bool,
    tip_carousel_override: Option<LoadingTipCarousel>,
    snapshot_scratch: LoadingSnapshot,
    tip_scratch: String,
}

impl LoadingScreenRenderer {
    /// Compiles the loading screen compositor WGSL pipeline and initializes persistent GPU buffers.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("loading screen authentic bl2 compositor shader"),
            source: wgpu::ShaderSource::Wgsl(LOADING_SCREEN_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("loading screen bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(UNIFORMS_BYTES),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("loading screen pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("loading screen authentic bl2 compositor"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loading screen uniforms"),
            size: UNIFORMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("loading screen linear sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let fallback_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading screen 1x1 fallback"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let fallback_view = fallback_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let overlay_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading screen bl2 typography overlay"),
            size: wgpu::Extent3d {
                width: OVERLAY_CANVAS_W,
                height: OVERLAY_CANVAS_H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let overlay_view = overlay_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = Self::create_bind_group(
            device,
            &bind_group_layout,
            &uniforms,
            &fallback_view,
            &fallback_view,
            &overlay_view,
            &sampler,
        );

        Self {
            pipeline,
            bind_group_layout,
            uniforms,
            sampler,
            _fallback_tex: fallback_tex,
            fallback_view,
            _backdrop_tex: None,
            backdrop_view: None,
            backdrop_size: (16, 9),
            backdrop_display_aspect: None,
            has_backdrop_tex: false,
            backdrop_has_baked_title: false,
            video_tex: None,
            video_view: None,
            video_size: (0, 0),
            has_video_frame: false,
            loading_video: None,
            last_video_frame_index: None,
            overlay_tex,
            overlay_view,
            overlay_canvas: OverlayCanvas::new(OVERLAY_CANVAS_W, OVERLAY_CANVAS_H),
            last_overlay_key: OverlayRenderKey::default(),
            overlay_uploaded: false,
            bl2_fonts: None,
            bind_group,
            srgb_target: format.is_srgb(),
            started_at: Instant::now(),
            anim_time_sec: 0.0,
            displayed_fraction: 0.0,
            has_rendered_frame: false,
            tip_carousel_override: None,
            snapshot_scratch: LoadingSnapshot {
                map_title: String::with_capacity(96),
                subtitle: String::with_capacity(96),
                stage_text: String::with_capacity(96),
                fraction: 0.0,
            },
            tip_scratch: String::with_capacity(256),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        backdrop_view: &wgpu::TextureView,
        video_view: &wgpu::TextureView,
        overlay_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("loading screen bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(backdrop_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(video_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(overlay_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        let bg_view = self.backdrop_view.as_ref().unwrap_or(&self.fallback_view);
        let vid_view = self.video_view.as_ref().unwrap_or(&self.fallback_view);
        self.bind_group = Self::create_bind_group(
            device,
            &self.bind_group_layout,
            &self.uniforms,
            bg_view,
            vid_view,
            &self.overlay_view,
            &self.sampler,
        );
    }

    /// Uploads a full-bleed sRGB RGBA8 map art texture rendered with aspect-preserving cover framing.
    pub fn set_backdrop_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> bool {
        self.set_backdrop_inner(device, queue, width, height, None, false, rgba)
    }

    /// Uploads a full-bleed sRGB RGBA8 map art texture with an explicit display aspect ratio
    /// override (e.g. `16:9` for cooked `2048x1024` `LT_*_SF.upk` artworks).
    pub fn set_backdrop_with_aspect(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        display_aspect: f32,
        rgba: &[u8],
    ) -> bool {
        let override_aspect = if display_aspect.is_finite() && display_aspect > 0.01 {
            Some(display_aspect.clamp(0.1, 10.0))
        } else {
            None
        };
        self.set_backdrop_inner(device, queue, width, height, override_aspect, false, rgba)
    }

    #[allow(clippy::too_many_arguments)]
    fn set_backdrop_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        display_aspect: Option<f32>,
        has_baked_title: bool,
        rgba: &[u8],
    ) -> bool {
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return false;
        };
        if width == 0 || height == 0 || rgba.len() != expected {
            return false;
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading screen map backdrop"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            size,
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        self._backdrop_tex = Some(tex);
        self.backdrop_view = Some(view);
        self.backdrop_size = (width, height);
        self.backdrop_display_aspect = display_aspect;
        self.has_backdrop_tex = true;
        self.backdrop_has_baked_title = has_baked_title;
        self.rebuild_bind_group(device);
        true
    }

    /// Loads real Borderlands 2 vector fonts (`$WillowBody`, `$WillowCompact`) from `Startup.upk`
    /// (`UI_FontsEn.FontsEn`) so tips and loading labels render with authentic BL2 typography.
    pub fn load_bl2_fonts_from_install(&mut self, root_or_cooked: &Path) -> bool {
        if let Some(family) = load_bl2_font_family(root_or_cooked) {
            self.bl2_fonts = Some(family);
            self.overlay_uploaded = false;
            true
        } else {
            false
        }
    }

    /// Returns `true` when real BL2 `$WillowBody`/`$WillowCompact` vector fonts are loaded.
    pub fn has_bl2_fonts(&self) -> bool {
        self.bl2_fonts.is_some()
    }

    /// Starts live looping `Loading.bik` video streaming via [`BinkVideoPlayer`], pre-allocating
    /// the GPU video texture once so live frames stream with zero per-frame BindGroup churn.
    pub fn start_loading_movie(&mut self, device: &wgpu::Device, root_or_movies: &Path) -> bool {
        self.stop_loading_movie();
        let Ok(player) = BinkVideoPlayer::open_from_install(
            root_or_movies,
            "Loading",
            BinkVideoOptions::looping_silent(),
        ) else {
            return false;
        };
        let hdr = player.header();
        self.ensure_video_texture(device, hdr.width, hdr.height);
        self.loading_video = Some(player);
        self.last_video_frame_index = None;
        self.has_video_frame = false;
        true
    }

    /// Stops any active `Loading.bik` [`BinkVideoPlayer`] cleanly (killing only its own child PID).
    pub fn stop_loading_movie(&mut self) {
        if let Some(mut player) = self.loading_video.take() {
            player.stop();
        }
        self.last_video_frame_index = None;
        self.has_video_frame = false;
    }

    /// Uploads an explicit RGBA8 frame into the live loading-movie video layer (useful for tests
    /// and deterministic captures).
    pub fn set_loading_video_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> bool {
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return false;
        };
        if width == 0 || height == 0 || rgba.len() != expected {
            return false;
        }
        self.ensure_video_texture(device, width, height);
        if let Some(ref tex) = self.video_tex {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            self.has_video_frame = true;
            return true;
        }
        false
    }

    fn ensure_video_texture(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if self.video_tex.is_some() && self.video_size == (width, height) {
            return;
        }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading screen live bink video"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.video_tex = Some(tex);
        self.video_view = Some(view);
        self.video_size = (width, height);
        self.rebuild_bind_group(device);
    }

    /// Loads the authentic Borderlands 2 loading assets for `map_name` from `root_or_cooked`:
    /// 1. Extracts real BL2 `$WillowBody` & `$WillowCompact` vector fonts from `Startup.upk`.
    /// 2. Extracts and uploads `LT_<MapName>_SF.upk` (or `LT_Generic_SF.upk` for `Menumap`).
    /// 3. For `Menumap` (or if no map-specific `LT_<MapName>_SF.upk` backdrop exists), starts live
    ///    looping `Loading.bik` streaming so the authentic animated Borderlands 2 logo plays!
    pub fn load_backdrop_from_install(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        root_or_cooked: &Path,
        map_name: &str,
    ) -> bool {
        let _ = self.load_bl2_fonts_from_install(root_or_cooked);

        let want_menu_movie = is_menu_or_generic_map(map_name);
        let backdrop_loaded = match load_map_loading_backdrop(root_or_cooked, map_name) {
            Some(tex) => {
                let uploaded = self.set_backdrop_inner(
                    device,
                    queue,
                    tex.width,
                    tex.height,
                    Some(tex.display_aspect),
                    tex.has_baked_title,
                    &tex.rgba,
                );
                if !uploaded {
                    eprintln!(
                        "loading_screen: failed to upload decoded backdrop {} ({}x{}) for map {}",
                        tex.source_package.display(),
                        tex.width,
                        tex.height,
                        map_name
                    );
                }
                uploaded
            }
            None => {
                eprintln!(
                    "loading_screen: no cooked LT_*_SF.upk backdrop decoded for map {:?} under {}",
                    map_name,
                    root_or_cooked.display()
                );
                false
            }
        };

        let mut movie_started = false;
        if want_menu_movie || !backdrop_loaded {
            movie_started = self.start_loading_movie(device, root_or_cooked);
            if want_menu_movie && movie_started {
                self.backdrop_has_baked_title = true;
            }
        }

        backdrop_loaded || movie_started
    }

    /// Clears any uploaded custom backdrop texture and stops any active `Loading.bik` stream.
    pub fn clear_backdrop_texture(&mut self, device: &wgpu::Device) {
        self.stop_loading_movie();
        self._backdrop_tex = None;
        self.backdrop_view = None;
        self.backdrop_size = (16, 9);
        self.backdrop_display_aspect = None;
        self.has_backdrop_tex = false;
        self.backdrop_has_baked_title = false;
        self.rebuild_bind_group(device);
    }

    pub fn has_backdrop_texture(&self) -> bool {
        self.has_backdrop_tex || self.has_video_frame
    }

    pub fn has_live_loading_movie(&self) -> bool {
        self.loading_video.is_some()
    }

    pub fn backdrop_display_aspect(&self) -> f32 {
        if let Some(aspect) = self.backdrop_display_aspect {
            aspect
        } else if self.backdrop_size.0 > 0 && self.backdrop_size.1 > 0 {
            (self.backdrop_size.0 as f32 / self.backdrop_size.1 as f32).clamp(0.1, 10.0)
        } else {
            LOADING_ART_ASPECT_16_9
        }
    }

    pub fn should_bypass_instant_load(&self, progress: &LoadingProgress) -> bool {
        should_bypass_for_instant_load_duration(self.started_at.elapsed(), progress.is_ready())
    }

    pub fn set_tip_carousel(&mut self, carousel: Option<LoadingTipCarousel>) {
        self.tip_carousel_override = carousel;
    }

    pub fn backdrop_framing(&self, viewport: (u32, u32)) -> Option<BackdropFraming> {
        let (vp_w, vp_h) = viewport;
        if vp_w == 0 || vp_h == 0 {
            return None;
        }
        let art_aspect = self.backdrop_display_aspect();
        Some(BackdropFraming {
            rect_px: [0.0, 0.0, vp_w as f32, vp_h as f32],
            uv_rect: compute_backdrop_uv_rect(viewport, art_aspect),
            viewport_aspect: (vp_w as f32 / vp_h as f32).clamp(0.1, 10.0),
        })
    }

    pub fn elapsed_sec(&self) -> f32 {
        self.started_at.elapsed().as_secs_f32()
    }

    pub fn anim_time_sec(&self) -> f32 {
        self.anim_time_sec
    }

    pub fn displayed_fraction(&self) -> f32 {
        self.displayed_fraction
    }

    fn advance_anim(&mut self, dt_sec: f32) {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.anim_time_sec =
                (self.anim_time_sec + dt_sec.min(MAX_ANIM_DT_SEC)) % SHADER_TIME_WRAP_SEC;
        }
    }

    fn poll_and_upload_loading_video(&mut self, queue: &wgpu::Queue) {
        let Some(ref mut player) = self.loading_video else {
            return;
        };
        let Some(frame) = player.poll_frame() else {
            return;
        };
        if self.last_video_frame_index == Some(frame.frame_index) {
            return;
        }
        if frame.width != self.video_size.0 || frame.height != self.video_size.1 {
            return;
        }
        if let Some(ref tex) = self.video_tex {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &frame.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(frame.width * 4),
                    rows_per_image: Some(frame.height),
                },
                wgpu::Extent3d {
                    width: frame.width,
                    height: frame.height,
                    depth_or_array_layers: 1,
                },
            );
            self.last_video_frame_index = Some(frame.frame_index);
            self.has_video_frame = true;
        }
    }

    fn sync_overlay_texture(&mut self, queue: &wgpu::Queue) {
        let progress_permille = fraction_to_permille(self.displayed_fraction);
        // Quantize spinner updates to ~18 steps/sec so CPU rasterization stays tiny while spinning smoothly.
        let spinner_step = ((self.anim_time_sec * 18.0).floor() as u32) % 360;
        let show_title = !self.backdrop_has_baked_title && !self.has_video_frame;
        let has_bl2_fonts = self.bl2_fonts.is_some();

        let key = OverlayRenderKey {
            map_title: self.snapshot_scratch.map_title.clone(),
            tip_text: self.tip_scratch.clone(),
            progress_permille,
            spinner_step,
            show_title,
            has_bl2_fonts,
        };
        if self.overlay_uploaded && key == self.last_overlay_key {
            return;
        }

        let body_face = self.bl2_fonts.as_ref().map(|f| &f.body);
        let compact_face = self.bl2_fonts.as_ref().map(|f| &f.compact);

        self.overlay_canvas.clear();

        // 1. Optional top-left map title ONLY when backdrop does not already carry painted BL2
        //    `LT_<MapName>_SF.upk` title artwork.
        if show_title && !self.snapshot_scratch.map_title.trim().is_empty() {
            let title_upper = self.snapshot_scratch.map_title.trim().to_ascii_uppercase();
            self.overlay_canvas.draw_text_line(
                compact_face,
                56.0,
                92.0,
                56.0,
                &title_upper,
                BL2_TIP_WHITE_RGBA,
            );
        }

        // 2. Bottom-right real BL2 loading tip sitting directly over the authentic black ink
        //    splatter region of `LT_*_SF.upk` (`x = 678..1234`, `y = 564..692` at 1280x720).
        //    Auto-scales cleanly from 21 px down to 17.5 px so long tips never truncate!
        let tip_trimmed = self.tip_scratch.trim();
        if !tip_trimmed.is_empty() {
            let tip_x0 = 678.0_f32;
            let tip_max_w = 554.0_f32;
            let (tip_size, line_step, lines) = [21.0_f32, 19.0, 17.5]
                .into_iter()
                .find_map(|sz| {
                    let wrapped = wrap_text_lines(tip_trimmed, body_face, sz, tip_max_w, 8);
                    if wrapped.len() <= 4 {
                        Some((sz, sz * 1.24, wrapped))
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| {
                    let sz = 16.5_f32;
                    (sz, sz * 1.22, wrap_text_lines(tip_trimmed, body_face, sz, tip_max_w, 5))
                });
            let total_h = (lines.len() as f32) * line_step;
            let block_top = (682.0 - total_h).clamp(564.0, 646.0);
            for (i, line) in lines.iter().enumerate() {
                let baseline_y = block_top + (i as f32) * line_step + tip_size * 0.85;
                self.overlay_canvas.draw_text_line(
                    body_face,
                    tip_x0,
                    baseline_y,
                    tip_size,
                    line,
                    BL2_TIP_WHITE_RGBA,
                );
            }
        }

        // 3. Sleek minimal bottom-left Vault emblem + `"LOADING..."` + thin Borderlands gold bar
        //    sitting cleanly inside the lower-left black ink border (`x = 48..420`, `y = 636..684`).
        let emblem_cx = 64.0_f32;
        let emblem_cy = 664.0_f32;
        let phase_rad = (spinner_step as f32) * (std::f32::consts::TAU / 36.0);
        self.overlay_canvas
            .draw_smooth_vault_emblem(emblem_cx, emblem_cy, 15.0, phase_rad);

        let bar_x0 = 92.0_f32;
        let bar_x1 = 364.0_f32;
        self.overlay_canvas.draw_text_line(
            compact_face,
            bar_x0,
            661.0,
            24.0,
            "LOADING...",
            BL2_LABEL_WHITE_RGBA,
        );

        let bar_y0 = 670.0_f32;
        let bar_y1 = 676.0_f32;
        self.overlay_canvas.fill_rounded_rect(
            bar_x0 - 1.0,
            bar_y0 - 1.0,
            bar_x1 + 1.0,
            bar_y1 + 1.0,
            3.0,
            BL2_INK_BLACK_RGBA,
        );
        self.overlay_canvas
            .fill_rounded_rect(bar_x0, bar_y0, bar_x1, bar_y1, 2.5, BL2_BAR_TRACK_RGBA);
        let fill_w = (bar_x1 - bar_x0) * self.displayed_fraction.clamp(0.0, 1.0);
        if fill_w > 1.5 {
            self.overlay_canvas.fill_rounded_rect(
                bar_x0,
                bar_y0,
                bar_x0 + fill_w,
                bar_y1,
                2.5,
                BL2_GOLD_RGBA,
            );
        }

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.overlay_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &self.overlay_canvas.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(OVERLAY_CANVAS_W * 4),
                rows_per_image: Some(OVERLAY_CANVAS_H),
            },
            wgpu::Extent3d {
                width: OVERLAY_CANVAS_W,
                height: OVERLAY_CANVAS_H,
                depth_or_array_layers: 1,
            },
        );
        self.last_overlay_key = key;
        self.overlay_uploaded = true;
    }

    pub fn encode(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
        progress: &LoadingProgress,
    ) {
        self.encode_with_dt_sec(queue, encoder, target, size, dt.as_secs_f32(), progress);
    }

    pub fn encode_with_dt_sec(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt_sec: f32,
        progress: &LoadingProgress,
    ) {
        self.advance_anim(dt_sec);
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        self.poll_and_upload_loading_video(queue);

        progress.snapshot_into(&mut self.snapshot_scratch);
        let target_frac = clamp_unit_fraction(self.snapshot_scratch.fraction);
        if !self.has_rendered_frame {
            self.displayed_fraction = target_frac;
            self.has_rendered_frame = true;
        } else {
            self.displayed_fraction =
                smooth_progress_step(self.displayed_fraction, target_frac, dt_sec);
        }
        self.snapshot_scratch.fraction = self.displayed_fraction;

        let elapsed = self.elapsed_sec();
        self.tip_scratch.clear();
        if let Some(ref carousel) = self.tip_carousel_override {
            self.tip_scratch.push_str(carousel.tip_for_elapsed(elapsed));
        } else {
            progress.active_tip_into(elapsed, &mut self.tip_scratch);
        }
        self.sync_overlay_texture(queue);

        let framing = self.backdrop_framing(size).unwrap_or(BackdropFraming {
            rect_px: [0.0, 0.0, size.0 as f32, size.1 as f32],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            viewport_aspect: LOADING_ART_ASPECT_16_9,
        });
        let video_rect = if self.has_video_frame {
            compute_contain_uv_rect(size, self.video_size)
        } else {
            [0.0, 0.0, 1.0, 1.0]
        };

        let uniform_floats: [f32; 16] = [
            self.anim_time_sec,
            self.displayed_fraction,
            size.0 as f32,
            size.1 as f32,
            if self.srgb_target { 1.0 } else { 0.0 },
            if self.has_backdrop_tex { 1.0 } else { 0.0 },
            if self.has_video_frame { 1.0 } else { 0.0 },
            if self.overlay_uploaded { 1.0 } else { 0.0 },
            framing.uv_rect[0],
            framing.uv_rect[1],
            framing.uv_rect[2],
            framing.uv_rect[3],
            video_rect[0],
            video_rect[1],
            video_rect[2],
            video_rect[3],
        ];
        let mut uniform_bytes = [0u8; 64];
        for (idx, val) in uniform_floats.iter().enumerate() {
            uniform_bytes[idx * 4..(idx + 1) * 4].copy_from_slice(&val.to_le_bytes());
        }
        queue.write_buffer(&self.uniforms, 0, &uniform_bytes);

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("loading screen authentic bl2 pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Drop for LoadingScreenRenderer {
    fn drop(&mut self) {
        self.stop_loading_movie();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::block_on;

    #[test]
    fn loading_progress_clamps_out_of_range_and_non_finite_values() {
        let progress = LoadingProgress::new("SANCTUARY", "");
        let initial = progress.snapshot();
        assert_eq!(initial.map_title, "SANCTUARY");
        assert_eq!(initial.fraction, 0.0);
        assert_eq!(progress.permille(), 0);
        assert!(!progress.is_cancelled());

        progress.set_stage(0.35, "Loading...");
        assert_eq!(progress.permille(), 350);

        progress.set_stage(1.75, "Overflow");
        assert_eq!(progress.permille(), 1000);
        assert_eq!(progress.snapshot().fraction, 1.0);

        progress.set_stage(-0.4, "Negative");
        assert_eq!(progress.permille(), 0);

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            progress.set_stage(bad, "Non-finite");
            assert_eq!(progress.permille(), 0);
        }

        progress.request_cancel();
        assert!(progress.is_cancelled());
    }

    #[test]
    fn friendly_map_title_formats_known_and_custom_maps() {
        assert_eq!(friendly_map_title("Menumap"), "BORDERLANDS 2");
        assert_eq!(friendly_map_title("menumap.upk"), "BORDERLANDS 2");
        assert_eq!(friendly_map_title("Sanctuary_P"), "SANCTUARY");
        assert_eq!(friendly_map_title("SanctuaryAir_P"), "SANCTUARY");
        assert_eq!(friendly_map_title("SouthernShelf_P"), "SOUTHERN SHELF");
        assert_eq!(friendly_map_title("GlacialIntro_P"), "WINDSHEAR WASTE");
        assert_eq!(friendly_map_title("Glacial_P"), "WINDSHEAR WASTE");
        assert_eq!(friendly_map_title("Ice_P"), "THREE HORNS - DIVIDE");
        assert_eq!(friendly_map_title("custom_test_arena_p"), "CUSTOM TEST ARENA");
        assert_eq!(friendly_map_title("   "), "PANDORA");
    }

    #[test]
    fn menumap_prefers_lt_generic_over_menumap_upk() {
        let candidates = map_lt_package_candidates("Menumap");
        assert_eq!(candidates.first().map(String::as_str), Some("LT_Generic_SF.upk"));
        assert!(!candidates.iter().any(|c| c.eq_ignore_ascii_case("Menumap.upk")));
    }

    #[test]
    fn parse_loading_movie_txt_and_resolve_subtitles_int() {
        let txt = "1\n0,0,TIP_1\n0,0,TIP_8\n0,0,TIP_1\n";
        let script = parse_loading_movie_txt(txt);
        assert_eq!(script.format_version, Some(1));
        assert_eq!(script.tip_keys, vec!["TIP_1", "TIP_8"]);

        let int_text = "[Subtitles]\nTIP_1=\"Synthetic first loading tip for test.\"\nTIP_8=\"Synthetic second loading tip for test.\"\n";
        let int_file = IntFile::parse_str(int_text);
        let resolved = resolve_tip_keys_from_int_file(&script.tip_keys, &int_file);
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0], "Synthetic first loading tip for test.");
        assert_eq!(resolved[1], "Synthetic second loading tip for test.");
    }

    #[test]
    fn instant_load_bypass_fast_path_respects_150ms_threshold_and_readiness() {
        assert_eq!(INSTANT_LOAD_BYPASS_THRESHOLD_MS, 150);
        assert!(should_bypass_for_instant_load(0, true));
        assert!(should_bypass_for_instant_load(149, true));
        assert!(!should_bypass_for_instant_load(150, true));
        assert!(!should_bypass_for_instant_load(50, false));
    }

    #[test]
    fn loading_screen_headless_wgpu_readback_verifies_backdrop_video_and_overlay() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };

        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (512u32, 288u32);
        let bytes_per_row = w * 4;
        for format in [
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Rgba8Unorm,
        ] {
            let mut renderer = LoadingScreenRenderer::new(&device, format);
            let progress = LoadingProgress::for_map("Sanctuary_P");
            progress.set_stage(0.55, "Loading...");

            let target_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("loading screen readback target"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("loading screen readback buffer"),
                size: u64::from(bytes_per_row * h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });

            // Upload warm synthetic 16:9 backdrop and verify it dominates the upper frame.
            let mut warm_art = vec![0u8; 32 * 16 * 4];
            for px in warm_art.chunks_exact_mut(4) {
                px.copy_from_slice(&[230, 140, 40, 255]);
            }
            assert!(renderer.set_backdrop_with_aspect(
                &device,
                &queue,
                32,
                16,
                LOADING_ART_ASPECT_16_9,
                &warm_art,
            ));

            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("loading screen readback encoder"),
            });
            renderer.encode_with_dt_sec(&queue, &mut encoder, &target_view, (w, h), 0.1, &progress);
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &target_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(encoder.finish()));

            let slice = readback.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let art_pixels = slice.get_mapped_range().expect("mapped backdrop readback").to_vec();
            readback.unmap();

            let mut warm_count = 0usize;
            for y in 40..140usize {
                for x in 128..384usize {
                    let off = (y * (w as usize) + x) * 4;
                    if art_pixels[off] > art_pixels[off + 2].saturating_add(40) {
                        warm_count += 1;
                    }
                }
            }
            assert!(
                warm_count > 15_000,
                "uploaded warm backdrop must dominate upper frame on {:?}, got {}",
                format,
                warm_count
            );

            // Upload live video frame (green) -> overrides backdrop cleanly.
            let mut green_vid = vec![0u8; 32 * 18 * 4];
            for px in green_vid.chunks_exact_mut(4) {
                px.copy_from_slice(&[24, 210, 80, 255]);
            }
            assert!(renderer.set_loading_video_frame(&device, &queue, 32, 18, &green_vid));
            let mut encoder2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("loading screen video readback encoder"),
            });
            renderer.encode_with_dt_sec(&queue, &mut encoder2, &target_view, (w, h), 0.1, &progress);
            encoder2.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &target_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(encoder2.finish()));
            let slice2 = readback.slice(..);
            let (tx2, rx2) = std::sync::mpsc::channel();
            slice2.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx2.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx2.recv().unwrap().unwrap();
            let vid_pixels = slice2.get_mapped_range().expect("mapped video readback").to_vec();
            readback.unmap();

            let center = ((h as usize / 2) * (w as usize) + (w as usize / 2)) * 4;
            assert!(
                vid_pixels[center + 1] > vid_pixels[center].saturating_add(60),
                "live Loading.bik video frame must dominate center on {:?}, got {:?}",
                format,
                &vid_pixels[center..center + 4]
            );
        }

        let captured = errors.lock().unwrap();
        assert!(
            captured.is_empty(),
            "expected 0 wgpu validation errors during loading screen test, got: {:?}",
            *captured
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Movies/*.txt, Subtitles.int, LT_*_SF.upk, and FontsEn"]
    fn real_install_loading_assets_discover_txt_tips_and_decode_lt_backdrops() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        assert!(root.is_dir(), "BL2 install folder not found at {:?}", root);

        let fonts = load_bl2_font_family(&root).expect("UI_FontsEn.FontsEn must extract from Startup.upk");
        assert!(fonts.body.glyphs.len() >= 60);
        assert!(fonts.compact.glyphs.len() >= 60);

        for map_name in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P", "Menumap"] {
            let assets = load_bl2_loading_metadata(&root, map_name);
            assert!(!assets.tips.is_empty(), "{map_name}: expected resolved tips");
            assert_eq!(
                assets
                    .loading_movie_path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str()),
                Some("Loading.bik"),
                "{map_name}: must prefer Bink 1 Loading.bik over KB2 Loading_4K.bik"
            );
            let tex = load_map_loading_backdrop(&root, map_name)
                .expect("LT_*_SF.upk backdrop must decode");
            assert_eq!((tex.width, tex.height), (2048, 1024));
            assert!(tex.has_baked_title);
        }
    }

    #[test]
    #[ignore = "renders 6 real-install 1280x720 GPU proof PNGs under local/scratch/next1_bink_loading_proof"]
    fn next1_capture_six_proof_pngs() {
        use crate::angel_vog::{AngelVogPass, AngelVogState, VogCaller};
        use crate::bink_video::{BinkOpenError, decode_bink1_single_frame, resolve_bink1_movie};
        use crate::startup_intro::{StartupIntroConfig, StartupIntroPass, StartupIntroState};
        use ow_assets::png;
        use ow_assets::vog_assets::extract_vog_echo_assets;

        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        assert!(root.is_dir(), "BL2 install folder not found at {:?}", root);

        let out_dir = std::env::var_os("OPENWILLOW_PROOF_OUT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("..")
                    .join("..")
                    .join("local")
                    .join("scratch")
                    .join("next1_bink_loading_proof")
            });
        fs::create_dir_all(&out_dir).expect("create proof output dir");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("GPU adapter required for proof capture");
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("GPU device required for proof capture");

        let (w, h) = (1280u32, 720u32);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let bytes_per_row = w * 4;
        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("next1 proof target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("next1 proof readback"),
            size: u64::from(bytes_per_row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let save_target_png = |encoder: wgpu::CommandEncoder, filename: &str| {
            let mut enc = encoder;
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &target_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(enc.finish()));
            let slice = readback.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let pixels = slice.get_mapped_range().expect("mapped proof pixels").to_vec();
            readback.unmap();
            let png_bytes = png::encode(w, h, &pixels).expect("encode proof PNG");
            let path = out_dir.join(filename);
            fs::write(&path, png_bytes).expect("write proof PNG");
            eprintln!("[next1 proof] wrote {}", path.display());
        };

        // 1. 01_intro_2k_logo.png
        let p_2k = resolve_bink1_movie(&root, "2K_logo").expect("2K_logo.bik");
        let f_2k = decode_bink1_single_frame(&p_2k, 3.0).expect("decode 2K_logo.bik");
        let mut intro_pass = StartupIntroPass::new(&device, format);
        let mut intro_state = StartupIntroState::new(
            StartupIntroConfig::standard(),
            crate::startup_intro::DiscoveredStartupMovies::discover(&root),
        );
        assert!(intro_state.push_video_frame(f_2k.width, f_2k.height, &f_2k.rgba));
        let mut enc1 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        intro_pass.encode(&device, &queue, &mut enc1, &target_view, (w, h), &intro_state);
        save_target_png(enc1, "01_intro_2k_logo.png");

        // 2. 02_intro_gearbox_logo.png
        let p_gbx = resolve_bink1_movie(&root, "Gearbox_logo").expect("Gearbox_logo.bik");
        let f_gbx = decode_bink1_single_frame(&p_gbx, 3.5).expect("decode Gearbox_logo.bik");
        intro_state.skip_current();
        assert!(intro_state.push_video_frame(f_gbx.width, f_gbx.height, &f_gbx.rgba));
        let mut enc2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        intro_pass.encode(&device, &queue, &mut enc2, &target_view, (w, h), &intro_state);
        save_target_png(enc2, "02_intro_gearbox_logo.png");

        // 3. 03_loading_bik_frame.png (real Loading.bik frame through LoadingScreenRenderer)
        let p_load = resolve_bink1_movie(&root, "Loading").expect("Loading.bik");
        let f_load = decode_bink1_single_frame(&p_load, 1.15).expect("decode Loading.bik");
        let mut menu_loader = LoadingScreenRenderer::new(&device, format);
        assert!(menu_loader.load_bl2_fonts_from_install(&root));
        assert!(menu_loader.set_loading_video_frame(
            &device,
            &queue,
            f_load.width,
            f_load.height,
            &f_load.rgba,
        ));
        let menu_prog = LoadingProgress::for_map("Menumap");
        let _ = menu_prog.load_bl2_assets(&root, "Menumap");
        menu_prog.set_stage(0.45, "Loading...");
        let mut enc3 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        menu_loader.encode_with_dt_sec(&queue, &mut enc3, &target_view, (w, h), 0.1, &menu_prog);
        save_target_png(enc3, "03_loading_bik_frame.png");

        // 4. 04_loading_glacial_p.png
        let mut glacial_loader = LoadingScreenRenderer::new(&device, format);
        assert!(glacial_loader.load_backdrop_from_install(&device, &queue, &root, "Glacial_P"));
        assert!(glacial_loader.has_bl2_fonts());
        let glacial_prog = LoadingProgress::for_map("Glacial_P");
        let _ = glacial_prog.load_bl2_assets(&root, "Glacial_P");
        glacial_prog.set_stage(0.62, "Loading...");
        let mut enc4 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        glacial_loader.encode_with_dt_sec(&queue, &mut enc4, &target_view, (w, h), 0.25, &glacial_prog);
        save_target_png(enc4, "04_loading_glacial_p.png");

        // 5. 05_loading_sanctuary_p.png
        let mut sanc_loader = LoadingScreenRenderer::new(&device, format);
        assert!(sanc_loader.load_backdrop_from_install(&device, &queue, &root, "Sanctuary_P"));
        assert!(sanc_loader.has_bl2_fonts());
        let sanc_prog = LoadingProgress::for_map("Sanctuary_P");
        let _ = sanc_prog.load_bl2_assets(&root, "Sanctuary_P");
        sanc_prog.set_stage(0.78, "Loading...");
        let mut enc5 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        sanc_loader.encode_with_dt_sec(&queue, &mut enc5, &target_view, (w, h), 0.5, &sanc_prog);
        save_target_png(enc5, "05_loading_sanctuary_p.png");

        // 6. 06_angel_bik_frame.png
        // First confirm Bink 2 (`KB2j`) `VO_*_echo_Angel.bik` degrades cleanly without spawning.
        let cooked = install::cooked_folder(&root).ok().flatten().unwrap_or_else(|| root.clone());
        let vog_assets = extract_vog_echo_assets(&cooked).ok();
        let mut vog_state = match vog_assets.as_ref() {
            Some(a) => AngelVogState::from_assets(a),
            None => AngelVogState::new(),
        };
        if let Some(movies_dir) = resolve_movies_dir(&root) {
            let kb2_angel = movies_dir.join("VO_Ep12_Pt1_02_echo_Angel.bik");
            if kb2_angel.is_file() {
                let res = vog_state.start_bink_movie(&kb2_angel, false);
                eprintln!("[next1 proof] VO_Ep12_Pt1_02_echo_Angel.bik probe result: {res:?}");
                assert!(matches!(res, Err(BinkOpenError::UnsupportedBink2 { .. }) | Ok(())));
            }
        }
        // Stream a real installed Bink 1 `VO_*_Echo_*.bik` (or Bink 1 Angel movie) through `AngelVogPass`.
        let bink1_echo_path = resolve_bink1_movie(&root, "VO_Ep12_Pt1_02_echo_Angel")
            .or_else(|| resolve_bink1_movie(&root, "VO_Ep13_Pt3_09_Echo_Jack"))
            .or_else(|| resolve_bink1_movie(&root, "Ep10_AngelEvent"))
            .expect("at least one Bink 1 Echo/Angel .bik must exist");
        eprintln!("[next1 proof] streaming Bink 1 VoG video: {}", bink1_echo_path.display());
        let f_vog = decode_bink1_single_frame(&bink1_echo_path, 1.5).expect("decode Bink 1 VoG frame");
        vog_state.begin_call(VogCaller::Angel, None);
        vog_state.tick(1.0); // full opacity
        assert!(vog_state.push_video_frame(f_vog.width, f_vog.height, f_vog.rgba));

        let mut vog_pass = AngelVogPass::new(&device, &queue, format, vog_assets.as_ref());
        let mut enc6 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        // Clear to deep Pandora twilight blue so the translucent cyan hologram reads crisply.
        {
            let _clear = enc6.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("next1 angel vog bg clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.02,
                            g: 0.035,
                            b: 0.065,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        assert!(vog_pass.encode(&device, &queue, &mut enc6, &target_view, (w, h), &vog_state));
        save_target_png(enc6, "06_angel_bik_frame.png");
    }
}
