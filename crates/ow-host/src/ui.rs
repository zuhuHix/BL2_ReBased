//! Owner: lane H5-RUFFLE-HOST. Embedded Ruffle 0.7.1 [`MoviePlayer`] backend and fullscreen WGSL UI
//! compositor for `ow-host` (`docs/verification/ENGINE_BENCHMARK.md`, `docs/verification/NATIVE_GFX_BRIDGE.md`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Written from the public Ruffle 0.7.1, wgpu 30.0.1, and Adobe SWF
//! specifications plus the clean-room contract in `docs/verification/NATIVE_GFX_BRIDGE.md`, not from any
//! game listing.
//!
//! Two execution backends share the same [`RuffleMoviePlayer`] implementation:
//! - **Headless (`new_headless`):** uses `ruffle_render::backend::null::NullRenderer`, so unit tests and
//!   headless `--play-script` runs execute real SWF movies without creating a GPU device.
//! - **GPU (`new_wgpu`):** shares `ow-host`'s existing `wgpu::Instance`, `wgpu::Adapter`, `wgpu::Device`, and
//!   `wgpu::Queue` through `ruffle_render_wgpu::descriptors::Descriptors` and renders each active movie into its
//!   own `Rgba8Unorm` `wgpu::Texture` via a lightweight [`GpuTextureTarget`] (no per-frame CPU readback).
//!   [`UiCompositor`] alpha-blends those textures over the 3D scene in one render pass.
//!
//! **Status: UNVERIFIED in the running game.** Every GFx / Scaleform bridge rule (path resolution, value
//! conversion, `_global` CLIK/sound hooks, `CFX`/`GFX` header normalization, and pause/close semantics) comes
//! from `docs/verification/NATIVE_GFX_BRIDGE.md` and `tools/gfx_to_swf.py` and has not been confirmed against
//! the running game via `bl-sdk`.

use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ow_core::num::{cos_f64, sin_f64, tan_f64};
use ow_core::{NotYet, OrderedMap};
use ow_ui::movie::{
    AdvanceReport, AsValue, GFX_BRIDGE_RECORD, MovieCallback, MovieDescriptor, MovieError,
    MovieHandle, MoviePlayer,
};
use ruffle_core::StageScaleMode;
use ruffle_core::backend::locale::DeterministicLocaleBackend;
use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
use ruffle_core::config::Letterbox;
use ruffle_core::context::UpdateContext;
use ruffle_core::external::{
    ExternalInterfaceProvider, FsCommandProvider, Value as ExternalValue,
};
use ruffle_core::limits::ExecutionLimit;
use ruffle_core::swf::read as swf_read;
use ruffle_core::swf::write as swf_write;
use ruffle_core::swf::{Compression, Header, Rectangle, TagCode, Twips};
use ruffle_core::tag_utils::SwfMovieData;
use ruffle_core::{FloatDuration, LoadBehavior, Player, PlayerBuilder, ViewportDimensions};
use ruffle_render::backend::null::NullRenderer;
use ruffle_render_wgpu::backend::WgpuRenderBackend;
use ruffle_render_wgpu::descriptors::Descriptors;
use ruffle_render_wgpu::target::{RenderTarget, RenderTargetFrame};

/// Default viewport dimensions (width, height) when a caller does not specify a custom size.
pub const DEFAULT_VIEWPORT_SIZE: (u32, u32) = (1280, 720);

/// Maximum uncompressed SWF payload accepted during preflight (128 MiB, matching Ruffle's `swf` reader cap).
pub const MAX_UNCOMPRESSED_SWF_BYTES: u32 = 128 * 1024 * 1024;

/// Maximum recursion depth allowed when converting nested `AsValue` <-> Ruffle `ExternalValue` trees.
pub const MAX_VALUE_DEPTH: usize = 32;

/// Maximum object/array nodes visited while sanitizing an ActionScript return value before crossing
/// Ruffle's `ExternalInterface` boundary (guards against cyclic graphs, diamond DAGs, and huge arrays).
pub const MAX_SANITIZE_NODES: usize = 1024;

/// Maximum dotted path segment count accepted by `get_variable`, `set_variable`, and `invoke`.
pub const MAX_PATH_SEGMENTS: usize = 64;

/// Maximum deterministic timeline frames stepped in a single [`MoviePlayer::advance`] call.
pub const MAX_FRAMES_PER_ADVANCE: u32 = 8;

/// Maximum synchronous `preload()` + `executor.run()` passes performed while resolving `ImportAssets`
/// tags on movie load. Bounds startup cleanly if an imported library is missing.
const MAX_PRELOAD_PASSES: usize = 64;

/// Sentinel filename written into rewritten `ImportAssets` tags when a referenced virtual asset is
/// absent from the registered [`VirtualAssetTable`], guaranteeing Ruffle never escapes the sandbox.
const MISSING_VIRTUAL_ASSET_SENTINEL: &str = "__ow_missing_virtual_asset__.swf";

/// Monotonic sequence counter for per-movie RAII virtual asset staging directories.
static NEXT_STAGE_DIR_ID: AtomicU64 = AtomicU64::new(1);

/// Monotonic process-wide unique ID assigned to each loaded [`MovieHandle`] instance so external
/// dirty-sync caches never collide across recreated players or reused handle numbers.
static NEXT_MOVIE_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

/// Scale mode for a Ruffle UI movie viewport (matches Flash `Stage.scaleMode`; `ExactFit` matches
/// BL2's 1280x720 Scaleform HUD stretch behavior in `docs/verification/ACTION_SKILL_HUD.md`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiScaleMode {
    ExactFit,
    ShowAll,
    NoBorder,
    NoScale,
}

impl UiScaleMode {
    fn to_ruffle(self) -> StageScaleMode {
        match self {
            UiScaleMode::ExactFit => StageScaleMode::ExactFit,
            UiScaleMode::ShowAll => StageScaleMode::ShowAll,
            UiScaleMode::NoBorder => StageScaleMode::NoBorder,
            UiScaleMode::NoScale => StageScaleMode::NoScale,
        }
    }
}

/// Axis-aligned bounding box returned by AVM1 `MovieClip.getBounds()` in the clip's local or target space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipBounds {
    pub x_min: f64,
    pub y_min: f64,
    pub x_max: f64,
    pub y_max: f64,
}

impl ClipBounds {
    /// True when all coordinates are finite, ordered, and not Ruffle's empty-clip sentinel (~6.7e6).
    pub fn is_valid(&self) -> bool {
        self.x_min.is_finite()
            && self.y_min.is_finite()
            && self.x_max.is_finite()
            && self.y_max.is_finite()
            && self.x_max >= self.x_min
            && self.y_max >= self.y_min
            && self.x_min.abs() < 1.0e6
            && self.y_min.abs() < 1.0e6
            && self.x_max.abs() < 1.0e6
            && self.y_max.abs() < 1.0e6
    }

    /// Width of the bounding box (`x_max - x_min`).
    pub fn width(&self) -> f64 {
        self.x_max - self.x_min
    }

    /// Height of the bounding box (`y_max - y_min`).
    pub fn height(&self) -> f64 {
        self.y_max - self.y_min
    }
}

/// Default perspective focal length on a `1280x720` stage for Scaleform's `_yrotation` 3D ECHO tilt
/// (`640 / tan(27.5 deg) = 1229.0` px; `tools/hud_overlay/menu3d.js`; **UNVERIFIED** against Scaleform's internal FOV).
pub const DEFAULT_MENU_3D_FOCAL_LENGTH: f32 = 1229.0;

/// Reference stage width in pixels for [`Menu3dTilt`] perspective projection.
pub const MENU_3D_STAGE_WIDTH: f32 = 1280.0;

/// Reference stage height in pixels for [`Menu3dTilt`] perspective projection.
pub const MENU_3D_STAGE_HEIGHT: f32 = 720.0;

/// Optional 3D ECHO perspective tilt about the vertical and horizontal axes (`_yrotation` in
/// Scaleform `StatusMenu.swf` plus mouse-parallax pitch/yaw sway and open/close GPU scale/alpha
/// tween), matching `tools/hud_overlay/menu3d.js` (`FOCAL_LENGTH = 1229.0` on a `1280x720` stage;
/// **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Menu3dTilt {
    /// Rotation about the vertical Y axis in degrees (typically ~11.0 for `inventory`).
    pub y_rotation_deg: f32,
    /// Rotation about the horizontal X axis in degrees (vertical pitch around `origin_y` for
    /// subtle mouse-parallax sway; default `0.0`).
    pub x_rotation_deg: f32,
    /// Horizontal rotation origin in `1280x720` stage pixels (`inventory._x`).
    pub origin_x: f32,
    /// Vertical rotation origin in `1280x720` stage pixels (`inventory._y`).
    pub origin_y: f32,
    /// Perspective focal length in `1280x720` stage pixels (`1229.0`).
    pub focal_length: f32,
    /// Uniform scale about `(origin_x, origin_y)` for open/close holographic pop-in (default `1.0`).
    pub scale: f32,
    /// Overall opacity multiplier (`0.0..=1.0`) for smooth open/close fade (default `1.0`).
    pub alpha: f32,
}

impl Default for Menu3dTilt {
    fn default() -> Self {
        Self::identity()
    }
}

impl Menu3dTilt {
    /// Zero-rotation identity projection on a `1280x720` stage.
    pub const fn identity() -> Self {
        Self {
            y_rotation_deg: 0.0,
            x_rotation_deg: 0.0,
            origin_x: MENU_3D_STAGE_WIDTH * 0.5,
            origin_y: MENU_3D_STAGE_HEIGHT * 0.5,
            focal_length: DEFAULT_MENU_3D_FOCAL_LENGTH,
            scale: 1.0,
            alpha: 1.0,
        }
    }

    /// Constructs a [`Menu3dTilt`] from live movie `_yrotation`, `_x`, `_y` readings, falling back to
    /// [`Self::identity`] if any coordinate is non-finite.
    pub fn from_movie_pose(y_rotation_deg: f64, origin_x: f64, origin_y: f64) -> Self {
        if !y_rotation_deg.is_finite() || !origin_x.is_finite() || !origin_y.is_finite() {
            return Self::identity();
        }
        Self {
            y_rotation_deg: y_rotation_deg as f32,
            x_rotation_deg: 0.0,
            origin_x: origin_x as f32,
            origin_y: origin_y as f32,
            focal_length: DEFAULT_MENU_3D_FOCAL_LENGTH,
            scale: 1.0,
            alpha: 1.0,
        }
    }

    /// Returns a finite-checked sanitized copy of `self`, replacing any non-finite or invalid
    /// perspective field with [`Self::identity`] defaults (**UNVERIFIED** host UI guard).
    pub fn sanitized(&self) -> Self {
        let id = Self::identity();
        Self {
            y_rotation_deg: if self.y_rotation_deg.is_finite() {
                self.y_rotation_deg
            } else {
                id.y_rotation_deg
            },
            x_rotation_deg: if self.x_rotation_deg.is_finite() {
                self.x_rotation_deg
            } else {
                id.x_rotation_deg
            },
            origin_x: if self.origin_x.is_finite() {
                self.origin_x
            } else {
                id.origin_x
            },
            origin_y: if self.origin_y.is_finite() {
                self.origin_y
            } else {
                id.origin_y
            },
            focal_length: if self.focal_length.is_finite() && self.focal_length > 1.0 {
                self.focal_length
            } else {
                id.focal_length
            },
            scale: if self.scale.is_finite() && self.scale > 0.0 {
                self.scale
            } else {
                id.scale
            },
            alpha: if self.alpha.is_finite() {
                self.alpha.clamp(0.0, 1.0)
            } else {
                id.alpha
            },
        }
    }

    /// Composes subtle mouse-parallax sway (`sway_yaw_deg` clamped to `[-3.0, 3.0]`,
    /// `sway_pitch_deg` clamped to `[-2.0, 2.0]`) and a smooth cubic ease-out (`1 - (1 - t)^3`)
    /// open/close GPU transition (`transition_t` in `0.0..=1.0`) on top of `self`.
    ///
    /// At `transition_t = 0.0` the menu is swept `+12.0 deg` in yaw, scaled to `0.94`, and faded
    /// to `alpha = 0.0`; at `transition_t = 1.0` it reaches full base pose + mouse sway (`scale = 1.0`,
    /// `alpha = 1.0`). Host presentation polish (**UNVERIFIED** in the running game).
    pub fn with_sway_and_transition(
        self,
        sway_yaw_deg: f32,
        sway_pitch_deg: f32,
        transition_t: f32,
    ) -> Self {
        let base = self.sanitized();
        let t = if transition_t.is_finite() {
            transition_t.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let inv = 1.0 - t;
        let ease = 1.0 - inv * inv * inv;
        let yaw_sway = if sway_yaw_deg.is_finite() {
            sway_yaw_deg.clamp(-3.0, 3.0)
        } else {
            0.0
        };
        let pitch_sway = if sway_pitch_deg.is_finite() {
            sway_pitch_deg.clamp(-2.0, 2.0)
        } else {
            0.0
        };
        Self {
            y_rotation_deg: base.y_rotation_deg + (1.0 - ease) * 12.0 + yaw_sway * ease,
            x_rotation_deg: base.x_rotation_deg + pitch_sway * ease,
            origin_x: base.origin_x,
            origin_y: base.origin_y,
            focal_length: base.focal_length,
            scale: base.scale * (0.94 + 0.06 * ease),
            alpha: (base.alpha * ease).clamp(0.0, 1.0),
        }
    }

    /// True when the tilt is well-formed, has a non-trivial rotation, scale, or alpha, and keeps
    /// all 4 stage corners safely in front of the camera plane (`w > 0.05`).
    pub fn is_active(&self) -> bool {
        if !self.y_rotation_deg.is_finite()
            || !self.x_rotation_deg.is_finite()
            || !self.origin_x.is_finite()
            || !self.origin_y.is_finite()
            || !self.focal_length.is_finite()
            || !self.scale.is_finite()
            || !self.alpha.is_finite()
            || self.focal_length <= 1.0
            || self.scale <= 1.0e-4
            || self.y_rotation_deg.abs() >= 80.0
            || self.x_rotation_deg.abs() >= 80.0
        {
            return false;
        }
        let non_trivial = self.y_rotation_deg.abs() > 1.0e-4
            || self.x_rotation_deg.abs() > 1.0e-4
            || (self.scale - 1.0).abs() > 1.0e-4
            || (self.alpha - 1.0).abs() > 1.0e-4;
        if !non_trivial {
            return false;
        }
        let sin_y = sin_f64(f64::from(self.y_rotation_deg).to_radians());
        let sin_x = sin_f64(f64::from(self.x_rotation_deg).to_radians());
        let cos_x = cos_f64(f64::from(self.x_rotation_deg).to_radians());
        let f = f64::from(self.focal_length);
        let ox = f64::from(self.origin_x);
        let oy = f64::from(self.origin_y);
        let s = f64::from(self.scale);
        let corners = [
            (0.0, 0.0),
            (f64::from(MENU_3D_STAGE_WIDTH), 0.0),
            (f64::from(MENU_3D_STAGE_WIDTH), f64::from(MENU_3D_STAGE_HEIGHT)),
            (0.0, f64::from(MENU_3D_STAGE_HEIGHT)),
        ];
        corners.into_iter().all(|(cx, cy)| {
            let dx = (cx - ox) * s;
            let dy = (cy - oy) * s;
            let pz = dy * sin_x + (dx * sin_y) * cos_x;
            1.0 + pz / f > 0.05
        })
    }

    /// Projects one unturned `1280x720` stage coordinate `(x, y)` into homogeneous clip coordinates
    /// `[clip_x * w, clip_y * w, w]` matching `TILTED_COMPOSITOR_SHADER::vs_tilted` bit-for-bit
    /// (scale about `(origin_x, origin_y)`, yaw `y_rotation_deg` around Y, pitch `x_rotation_deg`
    /// around X, then perspective projection with `focal_length`).
    pub fn project_stage_to_clip(&self, x: f32, y: f32) -> [f32; 3] {
        if !x.is_finite() || !y.is_finite() {
            return [0.0, 0.0, 1.0];
        }
        let stage_w = MENU_3D_STAGE_WIDTH;
        let stage_h = MENU_3D_STAGE_HEIGHT;
        if !self.is_active() {
            let clip_x = (x / stage_w) * 2.0 - 1.0;
            let clip_y = 1.0 - (y / stage_h) * 2.0;
            let out = [clip_x, clip_y, 1.0];
            return if out.iter().all(|v| v.is_finite()) { out } else { [0.0, 0.0, 1.0] };
        }
        let ox = self.origin_x;
        let oy = self.origin_y;
        let scale = self.scale;
        let dx = (x - ox) * scale;
        let dy = (y - oy) * scale;

        let rad_y = f64::from(self.y_rotation_deg).to_radians();
        let rad_x = f64::from(self.x_rotation_deg).to_radians();
        let sin_y = sin_f64(rad_y) as f32;
        let cos_y = cos_f64(rad_y) as f32;
        let f = self.focal_length;
        let sin_x = sin_f64(rad_x) as f32;
        let cos_x = cos_f64(rad_x) as f32;

        let rx = dx * cos_y;
        let rz = dx * sin_y;
        let px = rx;
        let py = dy * cos_x - rz * sin_x;
        let pz = dy * sin_x + rz * cos_x;

        let w_persp = (1.0 + pz / f).max(0.05);
        let x_num = ox * w_persp + px;
        let y_num = oy * w_persp + py;
        let clip_x = (x_num / stage_w) * 2.0 - w_persp;
        let clip_y = w_persp - (y_num / stage_h) * 2.0;
        let out = [clip_x, clip_y, w_persp];
        if out.iter().all(|v| v.is_finite()) { out } else { [0.0, 0.0, 1.0] }
    }

    /// Forward projection from unturned `1280x720` movie coordinates to tilted `1280x720` screen coordinates
    /// (`tools/hud_overlay/menu3d.js` `toScreen`, extended with uniform `scale` and X-axis pitch).
    pub fn to_screen(&self, x: f64, y: f64) -> (f64, f64) {
        if !x.is_finite() || !y.is_finite() {
            return (0.0, 0.0);
        }
        if !self.is_active() {
            return (x, y);
        }
        let ay = f64::from(self.y_rotation_deg).to_radians();
        let ax = f64::from(self.x_rotation_deg).to_radians();
        let sin_y = sin_f64(ay);
        let cos_y = cos_f64(ay);
        let sin_x = sin_f64(ax);
        let cos_x = cos_f64(ax);
        let ox = f64::from(self.origin_x);
        let oy = f64::from(self.origin_y);
        let f = f64::from(self.focal_length);
        let s = f64::from(self.scale);
        let dx = (x - ox) * s;
        let dy = (y - oy) * s;
        let rx = dx * cos_y;
        let rz = dx * sin_y;
        let px = rx;
        let py = dy * cos_x - rz * sin_x;
        let pz = dy * sin_x + rz * cos_x;
        let denom = f + pz;
        if !denom.is_finite() || denom.abs() < 1.0e-6 {
            return (x, y);
        }
        let k = f / denom;
        let ox_out = ox + px * k;
        let oy_out = oy + py * k;
        if ox_out.is_finite() && oy_out.is_finite() {
            (ox_out, oy_out)
        } else {
            (0.0, 0.0)
        }
    }

    /// Inverse projection from tilted `1280x720` screen coordinates back to unturned movie coordinates
    /// (`tools/hud_overlay/menu3d.js` `toMovie`, exact inverse for any `scale`, Y-yaw, and X-pitch).
    pub fn to_movie(&self, xs: f64, ys: f64) -> (f64, f64) {
        if !xs.is_finite() || !ys.is_finite() {
            return (0.0, 0.0);
        }
        if !self.is_active() {
            return (xs, ys);
        }
        let ay = f64::from(self.y_rotation_deg).to_radians();
        let ax = f64::from(self.x_rotation_deg).to_radians();
        let sin_y = sin_f64(ay);
        let cos_y = cos_f64(ay);
        let sin_x = sin_f64(ax);
        let cos_x = cos_f64(ax);
        let ox = f64::from(self.origin_x);
        let oy = f64::from(self.origin_y);
        let f = f64::from(self.focal_length);
        let s = f64::from(self.scale);
        if s.abs() < 1.0e-6 {
            return (xs, ys);
        }
        let sx = xs - ox;
        let sy = ys - oy;
        let m00 = cos_y;
        let m10 = -sin_y * sin_x;
        let m11 = cos_x;
        let m20 = sin_y * cos_x;
        let m21 = sin_x;

        let a00 = f * m00 - sx * m20;
        let a01 = -sx * m21;
        let a10 = f * m10 - sy * m20;
        let a11 = f * m11 - sy * m21;
        let det = a00 * a11 - a01 * a10;
        if !det.is_finite() || det.abs() < 1.0e-9 {
            return (xs, ys);
        }
        let b0 = sx * f;
        let b1 = sy * f;
        let dx = (b0 * a11 - a01 * b1) / det;
        let dy = (a00 * b1 - b0 * a10) / det;
        let mx = ox + dx / s;
        let my = oy + dy / s;
        if mx.is_finite() && my.is_finite() {
            (mx, my)
        } else {
            (0.0, 0.0)
        }
    }

    /// Projects a `1280x720` movie-space [`ClipBounds`] rectangle to its screen-space AABB
    /// (`tools/hud_overlay/menu3d.js` `projectBounds`).
    pub fn project_bounds(&self, bounds: ClipBounds) -> ClipBounds {
        if !bounds.x_min.is_finite()
            || !bounds.y_min.is_finite()
            || !bounds.x_max.is_finite()
            || !bounds.y_max.is_finite()
        {
            return ClipBounds {
                x_min: 0.0,
                y_min: 0.0,
                x_max: 0.0,
                y_max: 0.0,
            };
        }
        let corners = [
            self.to_screen(bounds.x_min, bounds.y_min),
            self.to_screen(bounds.x_max, bounds.y_min),
            self.to_screen(bounds.x_max, bounds.y_max),
            self.to_screen(bounds.x_min, bounds.y_max),
        ];
        let mut x_min = f64::INFINITY;
        let mut y_min = f64::INFINITY;
        let mut x_max = f64::NEG_INFINITY;
        let mut y_max = f64::NEG_INFINITY;
        for (px, py) in corners {
            if px.is_finite() && py.is_finite() {
                x_min = x_min.min(px);
                y_min = y_min.min(py);
                x_max = x_max.max(px);
                y_max = y_max.max(py);
            }
        }
        if !x_min.is_finite() || !y_min.is_finite() || !x_max.is_finite() || !y_max.is_finite() {
            return ClipBounds {
                x_min: 0.0,
                y_min: 0.0,
                x_max: 0.0,
                y_max: 0.0,
            };
        }
        ClipBounds {
            x_min,
            y_min,
            x_max,
            y_max,
        }
    }

    /// Convenience helper returning `[x0, y0, x1, y1]` in `1280x720` screen pixels.
    pub fn project_rect_f32(&self, bounds: ClipBounds) -> [f32; 4] {
        let p = self.project_bounds(bounds);
        [p.x_min as f32, p.y_min as f32, p.x_max as f32, p.y_max as f32]
    }
}

// ------------------------------------------------------------------------------------------------ HUD 3D perspective warp & supersampling

/// Maximum number of simultaneous 3D perspective warp regions supported by [`Hud3dWarp`] and
/// `HUD_WARP_COMPOSITOR_SHADER` (lane UI-PARITY-C; AI-assisted (Antigravity / Gemini 4 Neon)).
pub const MAX_HUD_WARP_REGIONS: usize = 8;

/// Reference Scaleform HUD stage width in pixels for [`Hud3dWarp`] (`1280x720`; `docs/verification/HUD_PARITY.md`).
pub const HUD_WARP_STAGE_WIDTH: f32 = 1280.0;

/// Reference Scaleform HUD stage height in pixels for [`Hud3dWarp`] (`1280x720`; `docs/verification/HUD_PARITY.md`).
pub const HUD_WARP_STAGE_HEIGHT: f32 = 720.0;

/// Default fitted unturned-plane magnification `F / D` for [`Hud3dWarp`] (`tools/hud_overlay/hud_warp.js`;
/// **UNVERIFIED** against Scaleform's internal projection).
pub const HUD_WARP_DEFAULT_SCALE: f32 = 1.095;

/// Maximum supersampled Ruffle UI render texture size `(width, height)` returned by
/// [`recommended_ui_render_size`] on discrete GPUs (`2560x1440`, 2x over `1280x720`;
/// `docs/verification/HUD_PARITY.md`).
pub const MAX_SUPERSAMPLED_UI_SIZE: (u32, u32) = (2560, 1440);

/// Returns the recommended Ruffle UI offscreen render texture size `(width, height)` for crisp
/// Scaleform Flash text and thin HUD borders (lane UI-PARITY-C; AI-assisted (Antigravity / Gemini 4 Neon);
/// `docs/verification/HUD_PARITY.md`).
///
/// - On discrete GPUs (`!is_integrated_gpu`) below 1080p (`viewport_h < 1080`): returns
///   `(viewport_w * 2, viewport_h * 2)` clamped to [`MAX_SUPERSAMPLED_UI_SIZE`] (`2560x1440`) so
///   720p Scaleform glyphs and turned HUD outlines rasterize at 2x sharpness.
/// - On discrete GPUs at 1080p or higher (`viewport_h >= 1080`): keeps `1x` native resolution
///   clamped to [`MAX_SUPERSAMPLED_UI_SIZE`] (`2560x1440`) to avoid unnecessary 4K-class Ruffle
///   fill-rate overhead while preserving native crispness.
/// - On integrated GPUs (`is_integrated_gpu`): returns `(viewport_w, viewport_h)` (`1x`) so iGPU
///   frame times stay fast.
/// - Zero dimensions clamp safely to `1` so `wgpu` never receives an empty texture extent.
pub fn recommended_ui_render_size(
    viewport_w: u32,
    viewport_h: u32,
    is_integrated_gpu: bool,
) -> (u32, u32) {
    let w = viewport_w.max(1);
    let h = viewport_h.max(1);
    if is_integrated_gpu {
        (w, h)
    } else if h >= 1080 {
        (
            w.min(MAX_SUPERSAMPLED_UI_SIZE.0),
            h.min(MAX_SUPERSAMPLED_UI_SIZE.1),
        )
    } else {
        (
            w.saturating_mul(2).min(MAX_SUPERSAMPLED_UI_SIZE.0),
            h.saturating_mul(2).min(MAX_SUPERSAMPLED_UI_SIZE.1),
        )
    }
}

/// Perspective focal length in `1280x720` stage pixels derived from Scaleform's `View3DFOV = 70 deg`
/// (`640 / tan(35 deg) ~= 914.015 px`; `docs/verification/HUD_PARITY.md`, `tools/hud_overlay/hud_warp.js`).
pub fn hud_warp_default_focal_px() -> f64 {
    640.0 / tan_f64(35.0_f64.to_radians())
}

/// One rectangular cluster on the flat `1280x720` Scaleform HUD stage turned in true 3D perspective
/// about a vertical axis through `origin_x_stage` (lane UI-PARITY-C; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudWarpRegion {
    /// Rotation about the vertical Y axis in degrees (`+25.0` for BL2 left cluster, `-25.0` for right).
    pub angle_deg: f32,
    /// Vertical rotation axis X position in flat `1280x720` stage pixels.
    pub origin_x_stage: f32,
    /// Flat `1280x720` stage source rectangle `[x0, y0, x1, y1]`.
    pub stage_rect: [f32; 4],
}

/// Compiled normalized-UV `[0, 1] x [0, 1]` 3x3 homography pair for one active [`HudWarpRegion`]
/// (lane UI-PARITY-C; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledHudWarpRegion {
    pub region: HudWarpRegion,
    /// Clamped source UV rectangle `[u0, v0, u1, v1]` in `[0, 1] x [0, 1]`.
    pub src_uv_rect: [f32; 4],
    /// Row-major 3x3 forward homography mapping source UV `(u, v, 1)` to output screen UV.
    pub fwd_uv: [f64; 9],
    /// Row-major 3x3 inverse homography mapping output screen UV `(u, v, 1)` to source UV.
    pub back_uv: [f64; 9],
}

impl CompiledHudWarpRegion {
    /// Applies the forward UV homography, returning `None` if homogeneous `w` is non-finite or `<= 1e-6`.
    pub fn forward_uv(&self, u: f64, v: f64) -> Option<(f64, f64)> {
        apply_homography_3x3(&self.fwd_uv, u, v)
    }

    /// Applies the inverse UV homography, returning `None` if homogeneous `w` is non-finite or `<= 1e-6`.
    pub fn inverse_uv(&self, u: f64, v: f64) -> Option<(f64, f64)> {
        apply_homography_3x3(&self.back_uv, u, v)
    }

    /// True when `(u, v)` lies inside `[u0, u1) x [v0, v1)`.
    pub fn contains_src_uv(&self, u: f64, v: f64) -> bool {
        u.is_finite()
            && v.is_finite()
            && u >= f64::from(self.src_uv_rect[0])
            && u < f64::from(self.src_uv_rect[2])
            && v >= f64::from(self.src_uv_rect[1])
            && v < f64::from(self.src_uv_rect[3])
    }
}

fn mat3_mul(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut out = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            out[3 * r + c] =
                a[3 * r] * b[c] + a[3 * r + 1] * b[3 + c] + a[3 * r + 2] * b[6 + c];
        }
    }
    out
}

fn mat3_inv(m: &[f64; 9]) -> Option<[f64; 9]> {
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let [a, b, c, d, e, f, g, h, i] = *m;
    let c00 = e * i - f * h;
    let c01 = -(d * i - f * g);
    let c02 = d * h - e * g;
    let det = a * c00 + b * c01 + c * c02;
    if !det.is_finite() || det.abs() < 1.0e-12 {
        return None;
    }
    let inv_det = 1.0 / det;
    let out = [
        c00 * inv_det,
        -(b * i - c * h) * inv_det,
        (b * f - c * e) * inv_det,
        c01 * inv_det,
        (a * i - c * g) * inv_det,
        -(a * f - c * d) * inv_det,
        c02 * inv_det,
        -(a * h - b * g) * inv_det,
        (a * e - b * d) * inv_det,
    ];
    out.iter().all(|v| v.is_finite()).then_some(out)
}

fn apply_homography_3x3(m: &[f64; 9], x: f64, y: f64) -> Option<(f64, f64)> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let w = m[6] * x + m[7] * y + m[8];
    if !w.is_finite() || w <= 1.0e-6 {
        return None;
    }
    let ox = (m[0] * x + m[1] * y + m[2]) / w;
    let oy = (m[3] * x + m[4] * y + m[5]) / w;
    (ox.is_finite() && oy.is_finite()).then_some((ox, oy))
}

/// Multi-region 3x3 homography perspective warp for Borderlands 2's Scaleform gameplay HUD
/// (lane UI-PARITY-C; AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Ports the exact 3D projection model from `docs/verification/HUD_PARITY.md` and
/// `tools/hud_overlay/hud_warp.js` (`FOCAL = 640 / tan(35 deg) ~= 914.015 px`, `SCALE = 1.095`
/// on a `1280x720` stage) into resolution-independent normalized UV `[0, 1] x [0, 1]` homographies
/// so both `1x` and `2x` supersampled Ruffle HUD textures composite cleanly on the GPU.
///
/// **Status:** Homography model matches `docs/verification/HUD_PARITY.md` & `tools/hud_overlay/hud_warp.js`;
/// `SCALE = 1.095` and the default cluster rects/origins in [`Self::default_bl2_gameplay`] are
/// **UNVERIFIED** against Scaleform's internal 3D matrices in the running game.
#[derive(Debug, Clone, PartialEq)]
pub struct Hud3dWarp {
    focal_px: f64,
    scale: f64,
    regions: Vec<CompiledHudWarpRegion>,
}

impl Default for Hud3dWarp {
    fn default() -> Self {
        Self::identity()
    }
}

impl Hud3dWarp {
    /// Inactive identity warp (no turned HUD regions; [`Self::is_active`] returns `false`).
    pub fn identity() -> Self {
        Self {
            focal_px: hud_warp_default_focal_px(),
            scale: f64::from(HUD_WARP_DEFAULT_SCALE),
            regions: Vec::new(),
        }
    }

    /// Compiles a multi-region [`Hud3dWarp`] using BL2's default `View3DFOV = 70 deg` focal length
    /// (`~914.015 px`) and fitted scale (`1.095`, **UNVERIFIED**).
    pub fn from_regions(regions: &[HudWarpRegion]) -> Self {
        Self::with_params(
            regions,
            hud_warp_default_focal_px(),
            f64::from(HUD_WARP_DEFAULT_SCALE),
        )
    }

    /// Compiles up to [`MAX_HUD_WARP_REGIONS`] regions with explicit `focal_px` and `scale`,
    /// rejecting non-finite parameters, zero/extreme angles, empty/out-of-bounds rectangles,
    /// degenerate homographies, and any region whose corners project behind the camera plane.
    pub fn with_params(regions: &[HudWarpRegion], focal_px: f64, scale: f64) -> Self {
        if !focal_px.is_finite() || focal_px <= 1.0 || !scale.is_finite() || scale <= 1.0e-4 {
            return Self {
                focal_px: hud_warp_default_focal_px(),
                scale: f64::from(HUD_WARP_DEFAULT_SCALE),
                regions: Vec::new(),
            };
        }

        let stage_w = f64::from(HUD_WARP_STAGE_WIDTH);
        let stage_h = f64::from(HUD_WARP_STAGE_HEIGHT);
        let cx = stage_w * 0.5;
        let cy = stage_h * 0.5;
        let depth = focal_px / scale;

        // K maps 1280x720 stage px -> normalized UV [0, 1] x [0, 1]; Ki is its inverse.
        let k_mat = [1.0 / stage_w, 0.0, 0.0, 0.0, 1.0 / stage_h, 0.0, 0.0, 0.0, 1.0];
        let ki_mat = [stage_w, 0.0, 0.0, 0.0, stage_h, 0.0, 0.0, 0.0, 1.0];
        // Ruffle's flat-stage drawing matrix (`p1` scaled by `scale` about `(cx, cy)`).
        let r_mat = [
            scale,
            0.0,
            cx * (1.0 - scale),
            0.0,
            scale,
            cy * (1.0 - scale),
            0.0,
            0.0,
            1.0,
        ];
        let Some(r_inv) = mat3_inv(&r_mat) else {
            return Self {
                focal_px,
                scale,
                regions: Vec::new(),
            };
        };
        let r_inv_ki = mat3_mul(&r_inv, &ki_mat);

        let mut compiled = Vec::with_capacity(regions.len().min(MAX_HUD_WARP_REGIONS));
        for &region in regions {
            if compiled.len() >= MAX_HUD_WARP_REGIONS {
                break;
            }
            if !region.angle_deg.is_finite()
                || !region.origin_x_stage.is_finite()
                || !region.stage_rect.iter().all(|v| v.is_finite())
            {
                continue;
            }
            if region.angle_deg.abs() <= 1.0e-4 || region.angle_deg.abs() >= 80.0 {
                continue;
            }
            let [x0, y0, x1, y1] = region.stage_rect;
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let u0 = (f64::from(x0) / stage_w).clamp(0.0, 1.0);
            let v0 = (f64::from(y0) / stage_h).clamp(0.0, 1.0);
            let u1 = (f64::from(x1) / stage_w).clamp(0.0, 1.0);
            let v1 = (f64::from(y1) / stage_h).clamp(0.0, 1.0);
            if u1 <= u0 || v1 <= v0 {
                continue;
            }

            // Exact clipHomography from `tools/hud_overlay/hud_warp.js:53-59`.
            let rad = f64::from(region.angle_deg).to_radians();
            let s = sin_f64(rad);
            let c = cos_f64(rad);
            let ox = f64::from(region.origin_x_stage);
            let kx = cx * s + focal_px * c;
            let clip_h = [
                kx,
                0.0,
                -kx * ox + cx * depth + focal_px * (ox - cx),
                cy * s,
                focal_px,
                -cy * s * ox - focal_px * cy + cy * depth,
                s,
                0.0,
                depth - s * ox,
            ];

            // `fwd_uv = K * clipHomography(a, ox, F, scale) * inv(R(scale)) * inv(K)`.
            let fwd_uv = mat3_mul(&k_mat, &mat3_mul(&clip_h, &r_inv_ki));
            let Some(back_uv) = mat3_inv(&fwd_uv) else {
                continue;
            };

            // Verify all 4 corners stay safely in front of the camera plane in both directions.
            let corners = [(u0, v0), (u1, v0), (u1, v1), (u0, v1)];
            let corners_valid = corners.into_iter().all(|(cu, cv)| {
                let wf = fwd_uv[6] * cu + fwd_uv[7] * cv + fwd_uv[8];
                if !wf.is_finite() || wf <= 0.05 {
                    return false;
                }
                let Some((pu, pv)) = apply_homography_3x3(&fwd_uv, cu, cv) else {
                    return false;
                };
                let wb = back_uv[6] * pu + back_uv[7] * pv + back_uv[8];
                wb.is_finite() && wb > 1.0e-4
            });
            if !corners_valid {
                continue;
            }

            compiled.push(CompiledHudWarpRegion {
                region,
                src_uv_rect: [u0 as f32, v0 as f32, u1 as f32, v1 as f32],
                fwd_uv,
                back_uv,
            });
        }

        Self {
            focal_px,
            scale,
            regions: compiled,
        }
    }

    /// Default Borderlands 2 gameplay HUD perspective warp (**UNVERIFIED** live; exact homography
    /// math from `docs/verification/HUD_PARITY.md`, `docs/verification/HUD_MINIMAP.md`, &
    /// `tools/hud_overlay/hud_warp.js`, 5 non-overlapping cluster rects measured from
    /// `UI_HUD/HUD.swf` post-`1.095x` stage layout):
    /// - Region 0 — Bottom-left main (`p1.health` / `p1.shield`): `+25.0 deg`, origin `x = 120.0`,
    ///   stage rect `[0.0, 618.0, 390.0, 720.0]` (clears `p1.levelClassMod` `411.0` & `p1.xpbar`
    ///   `419.3` by `21-29 px`).
    /// - Region 1 — Bottom-right (`p1.bullets` / `p1.grenades`): `-25.0 deg`, origin `x = 1160.0`,
    ///   stage rect `[890.0, 618.0, 1280.0, 720.0]` (mirror-symmetric; clears `p1.xpbar` `858.4`
    ///   by `31.6 px`).
    /// - Region 2 — Top-right upper (`minimapEcho` + `echo`): `-22.0 deg`, origin `x = 1160.0`,
    ///   stage rect `[930.0, 0.0, 1280.0, 132.0]` (clears `p1.bossModule` `903.7` &
    ///   `p1.WorldDiscovery` `893.3`).
    /// - Region 3 — Top-right lower (`minimapEcho` bottom + `MissionNotifications` `Mod1..6`,
    ///   ECHO on/off, `Complete 1.4x`): `-22.0 deg`, origin `x = 1160.0`, stage rect
    ///   `[720.0, 132.0, 1280.0, 396.0]` (identical `-22 deg` plane to Region 2 -> zero horizontal
    ///   seam at `y = 132`; clears `p1.reload` icon `x <= 709.6` & text `y >= 397.6`).
    /// - Region 4 — Bottom-left upper (`p1.character` Action Skill icon + `flaskBuff`):
    ///   `+25.0 deg`, origin `x = 120.0`, stage rect `[0.0, 560.0, 180.0, 618.0]` (identical
    ///   `+25 deg` plane to Region 0 -> zero horizontal seam at `y = 618`; clears subtitles
    ///   `x >= 190` & `p1.init` `x >= 297.7`).
    ///
    /// Keeps `BL_main` at index `0` (`stage_rect[1] == 618.0`) so compact 1-2 line BL2
    /// subtitles (`x = 190..1090, y = 512..596`), `p1.init` (`y ~ 445..508`), center crosshair,
    /// `p1.xpbar` (`x = 419.3..858.4`), `p1.levelClassMod` (`x = 411.0..779.8`), `p1.ring`,
    /// `p1.bossModule`, `p1.WorldDiscovery`, and `p1.reload` composite 100% flat and un-sheared.
    pub fn default_bl2_gameplay() -> Self {
        Self::from_regions(&[
            // 0: Bottom-left main (health / shield): clears levelClassMod (411.0) & xpbar (419.3) by 21-29 px.
            HudWarpRegion {
                angle_deg: 25.0,
                origin_x_stage: 120.0,
                stage_rect: [0.0, 618.0, 390.0, 720.0],
            },
            // 1: Bottom-right (bullets / grenades): mirror-symmetric; clears xpbar (858.4) by 31.6 px.
            HudWarpRegion {
                angle_deg: -25.0,
                origin_x_stage: 1160.0,
                stage_rect: [890.0, 618.0, 1280.0, 720.0],
            },
            // 2: Top-right upper (minimapEcho + echo): clears bossModule (903.7) & WorldDiscovery (893.3).
            HudWarpRegion {
                angle_deg: -22.0,
                origin_x_stage: 1160.0,
                stage_rect: [930.0, 0.0, 1280.0, 132.0],
            },
            // 3: Top-right lower (minimapEcho bottom + MissionNotifications Mod1..6, ECHO on/off, Complete 1.4x):
            //    identical -22 deg plane to region 2 -> ZERO horizontal seam at y=132; clears reload icon (x<=709.6) & text (y>=397.6).
            HudWarpRegion {
                angle_deg: -22.0,
                origin_x_stage: 1160.0,
                stage_rect: [720.0, 132.0, 1280.0, 396.0],
            },
            // 4: Bottom-left upper (p1.character Siren icon + flaskBuff): identical +25 deg plane to region 0 ->
            //    ZERO horizontal seam at y=618; clears subtitles (x>=190) & p1.init (x>=297.7).
            HudWarpRegion {
                angle_deg: 25.0,
                origin_x_stage: 120.0,
                stage_rect: [0.0, 560.0, 180.0, 618.0],
            },
        ])
    }

    /// Gameplay HUD perspective warp extended with transient side-popup clusters when active
    /// (`UNVERIFIED` live; matches `15_real_respawn_cost_panel.png` visor curvature):
    /// - When `training_active` is `true`, adds Region 5 covering left-side `p1.training`
    ///   (`Reconstruction` / training boxes: `+25.0 deg`, `origin_x_stage = 120.0`,
    ///   `stage_rect = [0.0, 230.0, 390.0, 505.0]`).
    /// - When `cash_active` is `true`, adds Region 6 covering right-side `p1.slotmachine` and
    ///   `p1.moneyRemoval` (`-$fee` / cash counter: `-22.0 deg`, `origin_x_stage = 1160.0`,
    ///   `stage_rect = [960.0, 396.0, 1280.0, 520.0]`).
    ///
    /// When both flags are `false`, returns the exact 5-region [`Self::default_bl2_gameplay`].
    pub fn gameplay_with_popups(training_active: bool, cash_active: bool) -> Self {
        if !training_active && !cash_active {
            return Self::default_bl2_gameplay();
        }
        let mut regions = vec![
            HudWarpRegion {
                angle_deg: 25.0,
                origin_x_stage: 120.0,
                stage_rect: [0.0, 618.0, 390.0, 720.0],
            },
            HudWarpRegion {
                angle_deg: -25.0,
                origin_x_stage: 1160.0,
                stage_rect: [890.0, 618.0, 1280.0, 720.0],
            },
            HudWarpRegion {
                angle_deg: -22.0,
                origin_x_stage: 1160.0,
                stage_rect: [930.0, 0.0, 1280.0, 132.0],
            },
            HudWarpRegion {
                angle_deg: -22.0,
                origin_x_stage: 1160.0,
                stage_rect: [720.0, 132.0, 1280.0, 396.0],
            },
            HudWarpRegion {
                angle_deg: 25.0,
                origin_x_stage: 120.0,
                stage_rect: [0.0, 560.0, 180.0, 618.0],
            },
        ];
        if training_active {
            regions.push(HudWarpRegion {
                angle_deg: 25.0,
                origin_x_stage: 120.0,
                stage_rect: [0.0, 230.0, 390.0, 505.0],
            });
        }
        if cash_active {
            regions.push(HudWarpRegion {
                angle_deg: -22.0,
                origin_x_stage: 1160.0,
                stage_rect: [960.0, 396.0, 1280.0, 520.0],
            });
        }
        Self::from_regions(&regions)
    }

    /// True when at least one valid, non-degenerate warped HUD region is active.
    pub fn is_active(&self) -> bool {
        !self.regions.is_empty()
    }

    /// Compiled active regions (at most [`MAX_HUD_WARP_REGIONS`]).
    pub fn regions(&self) -> &[CompiledHudWarpRegion] {
        &self.regions
    }

    /// Perspective focal length in `1280x720` stage pixels.
    pub fn focal_px(&self) -> f64 {
        self.focal_px
    }

    /// Unturned-plane magnification (`F / D`) used by this warp.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Returns `true` when `rect` (`[x0, y0, x1, y1]` in `1280x720` stage pixels) is finite,
    /// non-degenerate (`x1 > x0 && y1 > y0`), and has zero interior overlap with every compiled
    /// warped region in this [`Hud3dWarp`].
    ///
    /// Touching edges (`x1 <= rx0`, `x0 >= rx1`, `y1 <= ry0`, `y0 >= ry1`) count as clear.
    pub fn clears_stage_rect(&self, rect: [f64; 4]) -> bool {
        if !rect.iter().all(|v| v.is_finite()) {
            return false;
        }
        let [x0, y0, x1, y1] = rect;
        if x1 <= x0 || y1 <= y0 {
            return false;
        }
        self.regions.iter().all(|compiled| {
            let [rx0, ry0, rx1, ry1] = compiled.region.stage_rect;
            x1 <= f64::from(rx0)
                || x0 >= f64::from(rx1)
                || y1 <= f64::from(ry0)
                || y0 >= f64::from(ry1)
        })
    }
}

// ------------------------------------------------------------------------------------------------ virtual asset table

/// Percent-decodes `%XX` sequences in a URL path segment (clean-room, zero extra crates).
fn percent_decode_url(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Strips any `?query` or `#fragment` suffix and checks for disallowed URL schemes or Windows drive
/// prefixes before virtual path resolution.
fn strip_url_query_and_check_scheme(raw: &str) -> Result<String, MovieError> {
    let decoded = percent_decode_url(raw.trim_end());
    let without_frag = decoded.split('#').next().unwrap_or("");
    let without_query = without_frag.split('?').next().unwrap_or("");
    let slashed = without_query.replace('\\', "/");

    if let Some(colon) = slashed.find(':') {
        let before_colon = &slashed[..colon];
        if before_colon.eq_ignore_ascii_case("file") {
            let rest = slashed[colon + 1..].trim_start_matches('/');
            if !rest.contains(':') {
                return Ok(rest.to_string());
            }
        }
        return Err(MovieError::InvalidArgument {
            operation: "virtual_asset_path",
            reason: format!("disallowed URL scheme or drive prefix in {raw:?}"),
        });
    }
    Ok(slashed)
}

/// Translates Scaleform's `"/ package/<Package>/<Movie>"` convention (matching `tools/hud_overlay/serve.py`)
/// into `"<Package>/<Movie>.swf"` when present.
fn strip_scaleform_package_prefix(slashed: &str) -> Option<String> {
    let trimmed = slashed.strip_prefix('/').unwrap_or(slashed);
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with(" package/") {
        &trimmed[" package/".len()..]
    } else if lower.starts_with("package/") {
        &trimmed["package/".len()..]
    } else {
        return None;
    };
    let rest = rest.trim_matches('/');
    if rest.is_empty() {
        return None;
    }
    if rest.to_ascii_lowercase().ends_with(".swf") {
        Some(rest.to_string())
    } else {
        Some(format!("{rest}.swf"))
    }
}

/// Normalizes a virtual asset key to a canonical lowercase POSIX path relative to the virtual root
/// (e.g. `"UI_HUD/HUD.swf"` -> `"ui_hud/hud.swf"`). Refuses empty paths, external schemes, and `..`
/// escapes above the virtual root.
pub fn normalize_virtual_asset_key(raw: &str) -> Result<String, MovieError> {
    let slashed = strip_url_query_and_check_scheme(raw)?;
    let candidate = strip_scaleform_package_prefix(&slashed).unwrap_or(slashed);
    resolve_posix_segments(&[], &candidate, raw)
}

/// Converts a movie descriptor path into its canonical virtual path (`"UI_HUD.HUD"` -> `"ui_hud/hud.swf"`,
/// `"UI_HUD/HUD.swf"` -> `"ui_hud/hud.swf"`).
pub fn movie_virtual_path(descriptor_path: &str) -> Result<String, MovieError> {
    let slashed = strip_url_query_and_check_scheme(descriptor_path)?;
    if !slashed.contains('/') && slashed.contains('.') && !slashed.to_ascii_lowercase().ends_with(".swf")
    {
        if let Some((pkg, movie)) = slashed.split_once('.') {
            if !pkg.is_empty() && !movie.is_empty() {
                return normalize_virtual_asset_key(&format!("{pkg}/{movie}.swf"));
            }
        }
    }
    normalize_virtual_asset_key(&slashed)
}

/// Resolves a relative, root-relative, or Scaleform `/ package/` URL against `base_movie_path` into a
/// canonical lowercase virtual asset key inside the virtual root.
pub fn resolve_virtual_asset_path(base_movie_path: &str, raw_url: &str) -> Result<String, MovieError> {
    let slashed = strip_url_query_and_check_scheme(raw_url)?;
    if let Some(pkg_mapped) = strip_scaleform_package_prefix(&slashed) {
        return resolve_posix_segments(&[], &pkg_mapped, raw_url);
    }
    if let Some(root_rel) = slashed.strip_prefix('/') {
        return resolve_posix_segments(&[], root_rel, raw_url);
    }
    let base_norm = movie_virtual_path(base_movie_path)?;
    let mut base_dir: Vec<&str> = base_norm.split('/').collect();
    // Drop the movie filename so relative paths resolve against its containing directory.
    if !base_dir.is_empty() {
        base_dir.pop();
    }
    resolve_posix_segments(&base_dir, &slashed, raw_url)
}

fn resolve_posix_segments(
    base_dir: &[&str],
    relative: &str,
    original_label: &str,
) -> Result<String, MovieError> {
    let mut stack: Vec<String> = base_dir.iter().map(|s| s.to_ascii_lowercase()).collect();
    for seg in relative.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if stack.pop().is_none() {
                return Err(MovieError::InvalidArgument {
                    operation: "virtual_asset_path",
                    reason: format!("virtual path {original_label:?} escapes virtual root"),
                });
            }
            continue;
        }
        if seg.contains('\0') || seg.contains(':') {
            return Err(MovieError::InvalidArgument {
                operation: "virtual_asset_path",
                reason: format!("virtual path {original_label:?} contains disallowed character"),
            });
        }
        stack.push(seg.to_ascii_lowercase());
    }
    if stack.is_empty() {
        return Err(MovieError::InvalidArgument {
            operation: "virtual_asset_path",
            reason: format!("virtual path {original_label:?} resolved to empty path"),
        });
    }
    Ok(stack.join("/"))
}

/// Rewrites Scaleform `GFX`/`CFX` header magic to standard `FWS`/`CWS` in memory for imported/child
/// SWF assets (without injecting a duplicate AVM1 host bridge).
fn normalize_child_swf_header(raw: &[u8]) -> Vec<u8> {
    let mut out = raw.to_vec();
    if out.len() >= 3 {
        if &out[0..3] == b"GFX" {
            out[0..3].copy_from_slice(b"FWS");
        } else if &out[0..3] == b"CFX" {
            out[0..3].copy_from_slice(b"CWS");
        }
    }
    out
}

/// In-memory virtual SWF/asset table backed by `Arc<BTreeMap<String, Vec<u8>>>` (normalized lowercase
/// POSIX keys).
///
/// Resolves relative `ImportAssets` URLs (`../SharedWillowComponents/SharedWillowComponents.swf`,
/// `../SharedComponents/ConsoleComponents.swf`, `gfxfontlib.swf`), root-relative paths, and Scaleform
/// `/ package/<Package>/<Movie>` URLs cleanly in memory without any HTTP server or network access.
///
/// Note on `ruffle_core 0.7.1`: `ruffle_core` does not re-export `url::Url` or `async_channel::{Receiver, Sender}`
/// used in `NavigatorBackend`'s trait signatures, and `ow-host` keeps zero extra third-party crates
/// (`AGENTS.md` rule 6, `tests/crate_edges_test.py`). [`RuffleMoviePlayer`] therefore resolves and
/// validates every virtual asset through this in-memory table, canonicalizes `ImportAssets(2)` and
/// `loadMovie` URLs in memory, and feeds Ruffle's `NullNavigatorBackend::with_base_path` + `NullExecutor`
/// via a scoped RAII temp directory cleaned up automatically on `Drop`.
#[derive(Debug, Clone, Default)]
pub struct VirtualAssetTable {
    entries: Arc<BTreeMap<String, Vec<u8>>>,
}

impl VirtualAssetTable {
    /// Creates an empty virtual asset table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a virtual asset table from raw `(path, bytes)` entries, normalizing every key and
    /// rewriting Scaleform `GFX`/`CFX` headers to `FWS`/`CWS` in memory.
    pub fn from_map(raw: BTreeMap<String, Vec<u8>>) -> Result<Self, MovieError> {
        let mut table = Self::new();
        table.extend(raw)?;
        Ok(table)
    }

    /// Inserts normalized entries into this table (write-free preflight validates all keys first).
    pub fn extend(&mut self, raw: BTreeMap<String, Vec<u8>>) -> Result<(), MovieError> {
        let mut validated = Vec::with_capacity(raw.len());
        for (key, bytes) in raw {
            let norm = normalize_virtual_asset_key(&key)?;
            validated.push((norm, normalize_child_swf_header(&bytes)));
        }
        let map = Arc::make_mut(&mut self.entries);
        for (norm, bytes) in validated {
            map.insert(norm, bytes);
        }
        Ok(())
    }

    /// True when no virtual assets are registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Number of registered virtual assets.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Underlying normalized `Arc<BTreeMap<String, Vec<u8>>>`.
    pub fn entries(&self) -> &Arc<BTreeMap<String, Vec<u8>>> {
        &self.entries
    }

    /// Resolves `raw_url` relative to `base_movie_path` and returns `(canonical_key, bytes)` or a
    /// clean [`MovieError::Backend`] when absent.
    pub fn resolve_bytes<'a>(
        &'a self,
        base_movie_path: &str,
        raw_url: &str,
    ) -> Result<(&'a str, &'a [u8]), MovieError> {
        let primary = resolve_virtual_asset_path(base_movie_path, raw_url)?;
        if let Some((k, v)) = self.entries.get_key_value(&primary) {
            return Ok((k.as_str(), v.as_slice()));
        }
        // Fallback for virtual-root relative paths (e.g. `UI_HUD_AAIcons/AA-Siren.swf` or
        // `gfxfontlib.swf` requested without `../` from inside `UI_HUD/HUD.swf`).
        let slashed = raw_url.replace('\\', "/");
        if !slashed.starts_with('/') && !slashed.contains("..") {
            if let Ok(root_key) = normalize_virtual_asset_key(raw_url) {
                if let Some((k, v)) = self.entries.get_key_value(&root_key) {
                    return Ok((k.as_str(), v.as_slice()));
                }
            }
        }
        Err(MovieError::Backend(format!(
            "virtual UI asset not found: {raw_url:?} (resolved {primary:?})"
        )))
    }

    /// Computes a canonical POSIX relative URL from `base_movie_path`'s containing directory to
    /// `target_key` (both normalized lowercase POSIX paths inside the virtual root).
    pub fn relative_url_from(base_movie_path: &str, target_key: &str) -> String {
        let base_norm = movie_virtual_path(base_movie_path)
            .unwrap_or_else(|_| base_movie_path.to_ascii_lowercase());
        let mut base_parts: Vec<&str> = base_norm.split('/').collect();
        if !base_parts.is_empty() {
            base_parts.pop();
        }
        let target_parts: Vec<&str> = target_key.split('/').collect();
        let mut common = 0usize;
        while common < base_parts.len()
            && common < target_parts.len().saturating_sub(1)
            && base_parts[common] == target_parts[common]
        {
            common += 1;
        }
        let mut out = Vec::new();
        for _ in common..base_parts.len() {
            out.push("..");
        }
        for part in &target_parts[common..] {
            out.push(*part);
        }
        out.join("/")
    }
}

/// Deterministic FNV-1a 64-bit content hash for detecting identical staged virtual SWF assets.
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Scoped RAII staging directory for [`NullNavigatorBackend::with_base_path`], deleted automatically
/// when the last movie referencing it is unloaded or dropped. Tracks already-written `(len, hash)`
/// signatures so reopening movies or loading sibling SWFs that share libraries (`gfxfontlib.swf`,
/// `SharedWillowComponents.swf`, `ConsoleComponents.swf`) performs zero redundant disk writes.
#[derive(Debug)]
struct VirtualAssetStage {
    root: PathBuf,
    staged_files: Mutex<BTreeMap<String, (usize, u64)>>,
    disk_writes: AtomicU64,
}

impl VirtualAssetStage {
    fn create_empty() -> Result<Self, MovieError> {
        let pid = std::process::id();
        let mut root = None;
        for _ in 0..128 {
            let seq = NEXT_STAGE_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let candidate = std::env::temp_dir().join(format!("ow-ruffle-vfs-{pid}-{seq}"));
            match std::fs::create_dir(&candidate) {
                Ok(()) => {
                    root = Some(candidate);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(MovieError::Backend(format!(
                        "failed to create virtual UI staging dir: {e}"
                    )));
                }
            }
        }
        let root = root.ok_or_else(|| {
            MovieError::Backend("failed to allocate unique virtual UI staging dir".to_string())
        })?;
        Ok(Self {
            root,
            staged_files: Mutex::new(BTreeMap::new()),
            disk_writes: AtomicU64::new(0),
        })
    }

    fn can_reuse_for(&self, table: &VirtualAssetTable) -> bool {
        let Ok(staged) = self.staged_files.lock() else {
            return false;
        };
        for (rel_key, bytes) in table.entries().iter() {
            if let Some(&(existing_len, existing_hash)) = staged.get(rel_key) {
                if existing_len != bytes.len() || existing_hash != fnv1a_64(bytes) {
                    return false;
                }
            }
        }
        true
    }

    fn ensure_staged(
        &self,
        table: &VirtualAssetTable,
        movie_virtual_rel: &str,
    ) -> Result<PathBuf, MovieError> {
        let mut staged = self.staged_files.lock().map_err(|_| {
            MovieError::Backend("virtual UI staging map lock poisoned".to_string())
        })?;
        for (rel_key, bytes) in table.entries().iter() {
            let sig = (bytes.len(), fnv1a_64(bytes));
            let dest = self.join_safe(rel_key)?;
            if staged.get(rel_key) == Some(&sig) && dest.is_file() {
                continue;
            }
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    MovieError::Backend(format!(
                        "failed to create virtual UI staging subdir for {rel_key}: {e}"
                    ))
                })?;
            }
            std::fs::write(&dest, bytes).map_err(|e| {
                MovieError::Backend(format!(
                    "failed to stage virtual UI asset {rel_key}: {e}"
                ))
            })?;
            staged.insert(rel_key.clone(), sig);
            self.disk_writes.fetch_add(1, Ordering::Relaxed);
        }

        // Ensure the movie's own directory exists inside the stage root so
        // `NullNavigatorBackend::with_base_path` resolves relative imports from it cleanly.
        let movie_staged_path = self.join_safe(movie_virtual_rel)?;
        let movie_dir = movie_staged_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.root.clone());
        std::fs::create_dir_all(&movie_dir).map_err(|e| {
            MovieError::Backend(format!("failed to create virtual UI movie dir: {e}"))
        })?;
        Ok(movie_dir)
    }

    fn disk_writes(&self) -> u64 {
        self.disk_writes.load(Ordering::Relaxed)
    }

    fn join_safe(&self, normalized_key: &str) -> Result<PathBuf, MovieError> {
        let mut path = self.root.clone();
        for seg in normalized_key.split('/') {
            if seg.is_empty()
                || seg == "."
                || seg == ".."
                || seg.contains('\\')
                || seg.contains(':')
                || seg.contains('\0')
            {
                return Err(MovieError::InvalidArgument {
                    operation: "VirtualAssetStage::join_safe",
                    reason: format!("invalid normalized virtual key {normalized_key:?}"),
                });
            }
            path.push(seg);
        }
        Ok(path)
    }
}

impl Drop for VirtualAssetStage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Fallback frame rate (FPS) used when a movie header reports a non-positive or non-finite rate.
const DEFAULT_FRAME_RATE: f64 = 24.0;

/// Internal `ExternalInterface.addCallback` name installed by the injected AVM1 host bridge.
const BRIDGE_CALLBACK_NAME: &str = "__ow_bridge";
const CLIK_LOAD_CALLBACK: &str = "__ow_clik_load";
const CLIK_UNLOAD_CALLBACK: &str = "__ow_clik_unload";
const PROCESS_SOUND_CALLBACK: &str = "__ow_sound";

// ------------------------------------------------------------------------------------------------ SWF / GFX normalization

/// Original 3-byte container signature recognised by [`normalize_swf_bytes`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwfContainerKind {
    /// Standard uncompressed Flash (`FWS`).
    Fws,
    /// Standard zlib-compressed Flash (`CWS`).
    Cws,
    /// Scaleform uncompressed (`GFX`, normalized in memory to `FWS`).
    Gfx,
    /// Scaleform zlib-compressed (`CFX`, normalized in memory to `CWS`).
    Cfx,
}

/// Validated, normalized uncompressed SWF payload ready for Ruffle.
#[derive(Debug, Clone)]
pub struct NormalizedSwf {
    pub container: SwfContainerKind,
    pub original_version: u8,
    pub is_avm2: bool,
    pub frame_rate: f64,
    pub width_px: u32,
    pub height_px: u32,
    /// Uncompressed `FWS` bytes (with the AVM1 host bridge injected for AVM1 movies).
    pub bytes: Vec<u8>,
}

/// Rewrites an SWF / Scaleform GFX payload's header `FrameSize` RECT to `0..width_px` x `0..height_px`
/// (in twips: e.g. `1280x720` -> `0..25600` x `0..14400`, matching `tools/hud_harness_swf.py:157-169`)
/// and returns uncompressed `FWS` bytes with all tags preserved verbatim.
///
/// Used so Borderlands 2's `StatusMenu.swf` (native `990x665` SWF RECT) runs directly on a native
/// `1280x720` stage with `1:1` square pixels (`sx = 1.0, sy = 1.0`) and zero horizontal stretch.
pub fn rewrite_swf_stage_rect(
    raw: &[u8],
    width_px: u32,
    height_px: u32,
) -> Result<Vec<u8>, MovieError> {
    if width_px == 0 || height_px == 0 || width_px > 16384 || height_px > 16384 {
        return Err(MovieError::InvalidArgument {
            operation: "rewrite_swf_stage_rect",
            reason: format!("target SWF stage {width_px}x{height_px} must be within 1..=16384"),
        });
    }
    if raw.len() < 8 {
        return Err(MovieError::Backend(format!(
            "SWF/GFX payload too short ({} bytes, need at least 8)",
            raw.len()
        )));
    }
    let container = match &raw[0..3] {
        b"FWS" => SwfContainerKind::Fws,
        b"CWS" => SwfContainerKind::Cws,
        b"GFX" => SwfContainerKind::Gfx,
        b"CFX" => SwfContainerKind::Cfx,
        other => {
            return Err(MovieError::Backend(format!(
                "unsupported SWF/GFX header signature {:02X} {:02X} {:02X}",
                other[0], other[1], other[2]
            )));
        }
    };
    if raw[3] == 0 {
        return Err(MovieError::Backend("invalid SWF/GFX version 0".to_string()));
    }
    let uncompressed_len = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
    if uncompressed_len < 12 || uncompressed_len > MAX_UNCOMPRESSED_SWF_BYTES {
        return Err(MovieError::Backend(format!(
            "invalid SWF/GFX uncompressed length {uncompressed_len}"
        )));
    }
    let is_compressed = matches!(container, SwfContainerKind::Cws | SwfContainerKind::Cfx);
    if !is_compressed && raw.len() < uncompressed_len as usize {
        return Err(MovieError::Backend(format!(
            "truncated uncompressed SWF/GFX payload: have {} bytes, header claims {}",
            raw.len(),
            uncompressed_len
        )));
    }

    let mut standard = raw.to_vec();
    match container {
        SwfContainerKind::Gfx => standard[0..3].copy_from_slice(b"FWS"),
        SwfContainerKind::Cfx => standard[0..3].copy_from_slice(b"CWS"),
        SwfContainerKind::Fws | SwfContainerKind::Cws => {}
    }

    let swf_buf = swf_read::decompress_swf(&standard[..]).map_err(|e| {
        MovieError::Backend(format!("failed to decode SWF/GFX stream: {e}"))
    })?;
    let _ = validate_and_rewrite_tags(&swf_buf.data, None)?;

    let mut header: Header = swf_buf.header.swf_header().clone();
    header.compression = Compression::None;
    header.stage_size = Rectangle {
        x_min: Twips::ZERO,
        x_max: Twips::from_pixels(f64::from(width_px)),
        y_min: Twips::ZERO,
        y_max: Twips::from_pixels(f64::from(height_px)),
    };

    let mut out = Vec::with_capacity(swf_buf.data.len() + 32);
    swf_write::write_swf_raw_tags(&header, &swf_buf.data, &mut out).map_err(|e| {
        MovieError::Backend(format!("failed to serialize stage-rewritten SWF: {e}"))
    })?;
    Ok(out)
}

/// Target `GlowFilter` blur radius (stage px) applied in memory to small dark outer outline
/// glows (`blur <= 2.5 px`, `strength >= 2.0`) inside `UI_HUD/HUD.swf` to compensate for Ruffle
/// 0.7.1's `radius = (blur * scale - 1.0) / 2.0` kernel width vs Scaleform's symmetric
/// `[-fsize..+fsize]` `FS2_FBox2Shadow` kernel (`blur = 3.5` yields `1.5 px` @ 2x / `1.25 px` @
/// 1x; **UNVERIFIED** Ruffle kernel calibration).
pub const HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX: f64 = 3.5;

/// Selectively rewrites small dark outer `GlowFilter` tags (`blur <= 2.5 px`, `strength >= 2.0`,
/// dark RGB `<= 16`, opaque alpha `>= 200`) inside top-level and `DefineSprite`-nested
/// `PlaceObject3` tags in memory to `target_blur_px`, leaving all other SWF tags byte-identical.
///
/// **UNVERIFIED** Ruffle 0.7.1 kernel-width calibration: compensates for Ruffle's narrower
/// `(blur * scale - 1.0) / 2.0` glow box-blur radius vs Scaleform GFx's `FS2_FBox2Shadow` outline.
/// Returns `(rewritten_swf_bytes, lifted_filter_count)`.
pub fn lift_swf_small_dark_glow_filters(
    raw: &[u8],
    target_blur_px: f64,
) -> Result<(Vec<u8>, usize), MovieError> {
    if !target_blur_px.is_finite() || target_blur_px <= 0.0 || target_blur_px > 32.0 {
        return Err(MovieError::InvalidArgument {
            operation: "lift_swf_small_dark_glow_filters",
            reason: format!("target_blur_px {target_blur_px} must be finite and in (0, 32]"),
        });
    }
    if raw.len() < 8 {
        return Err(MovieError::Backend(format!(
            "SWF/GFX payload too short ({} bytes, need at least 8)",
            raw.len()
        )));
    }
    let container = match &raw[0..3] {
        b"FWS" => SwfContainerKind::Fws,
        b"CWS" => SwfContainerKind::Cws,
        b"GFX" => SwfContainerKind::Gfx,
        b"CFX" => SwfContainerKind::Cfx,
        other => {
            return Err(MovieError::Backend(format!(
                "unsupported SWF/GFX header signature {:02X} {:02X} {:02X}",
                other[0], other[1], other[2]
            )));
        }
    };
    if raw[3] == 0 {
        return Err(MovieError::Backend(
            "invalid SWF/GFX version 0".to_string(),
        ));
    }
    let mut standard = raw.to_vec();
    match container {
        SwfContainerKind::Gfx => standard[0..3].copy_from_slice(b"FWS"),
        SwfContainerKind::Cfx => standard[0..3].copy_from_slice(b"CWS"),
        SwfContainerKind::Fws | SwfContainerKind::Cws => {}
    }
    let swf_buf = swf_read::decompress_swf(&standard[..])
        .map_err(|e| MovieError::Backend(format!("failed to decode SWF/GFX stream: {e}")))?;
    let header: Header = swf_buf.header.swf_header().clone();
    let version = header.version;
    let target_fixed = ruffle_core::swf::Fixed16::from_f64(target_blur_px);

    let (rewritten_tags, lifted) =
        rewrite_glow_tags_recursive(&swf_buf.data, version, target_fixed, 0)?;
    if lifted == 0 {
        return Ok((raw.to_vec(), 0));
    }

    let mut out_header = header;
    out_header.compression = Compression::None;
    let mut out = Vec::with_capacity(rewritten_tags.len() + 32);
    swf_write::write_swf_raw_tags(&out_header, &rewritten_tags, &mut out).map_err(|e| {
        MovieError::Backend(format!("failed to serialize glow-lifted SWF: {e}"))
    })?;
    Ok((out, lifted))
}

fn rewrite_glow_tags_recursive(
    tags: &[u8],
    swf_version: u8,
    target_blur: ruffle_core::swf::Fixed16,
    depth: usize,
) -> Result<(Vec<u8>, usize), MovieError> {
    if depth > 4 {
        return Ok((tags.to_vec(), 0));
    }
    let mut pos = 0usize;
    let mut out = Vec::with_capacity(tags.len());
    let mut lifted = 0usize;
    let mut saw_end = false;

    while pos < tags.len() {
        if pos + 2 > tags.len() {
            return Err(MovieError::Backend("truncated SWF tag header".to_string()));
        }
        let tag_start = pos;
        let code_len = u16::from_le_bytes([tags[pos], tags[pos + 1]]);
        pos += 2;
        let code = code_len >> 6;
        let short_len = (code_len & 0x3F) as usize;
        let body_len = if short_len == 0x3F {
            if pos + 4 > tags.len() {
                return Err(MovieError::Backend(
                    "truncated SWF long tag length".to_string(),
                ));
            }
            let len = u32::from_le_bytes([tags[pos], tags[pos + 1], tags[pos + 2], tags[pos + 3]])
                as usize;
            pos += 4;
            len
        } else {
            short_len
        };
        let next = pos
            .checked_add(body_len)
            .ok_or_else(|| MovieError::Backend("SWF tag length overflow".to_string()))?;
        if next > tags.len() {
            return Err(MovieError::Backend(format!(
                "truncated SWF tag {code}: body needs {body_len} bytes, only {} remain",
                tags.len() - pos
            )));
        }
        let body = &tags[pos..next];

        if code == TagCode::PlaceObject3 as u16 {
            let mut reader = swf_read::Reader::new(body, swf_version);
            if let Ok(mut po) = reader.read_place_object_2_or_3(3) {
                let mut tag_modified = false;
                if let Some(filters) = po.filters.as_mut() {
                    for filter in filters.iter_mut() {
                        if let ruffle_core::swf::Filter::GlowFilter(glow) = filter {
                            let is_dark_outer_outline = !glow.is_inner()
                                && !glow.is_knockout()
                                && glow.color.r <= 16
                                && glow.color.g <= 16
                                && glow.color.b <= 16
                                && glow.color.a >= 200
                                && glow.strength.to_f64() >= 2.0;
                            if is_dark_outer_outline {
                                let bx = glow.blur_x.to_f64();
                                let by = glow.blur_y.to_f64();
                                if bx > 0.0
                                    && bx <= 2.5
                                    && by > 0.0
                                    && by <= 2.5
                                    && (glow.blur_x < target_blur || glow.blur_y < target_blur)
                                {
                                    glow.blur_x = target_blur;
                                    glow.blur_y = target_blur;
                                    tag_modified = true;
                                    lifted += 1;
                                }
                            }
                        }
                    }
                }
                if tag_modified {
                    swf_write::write_tag(
                        &ruffle_core::swf::Tag::PlaceObject(Box::new(po)),
                        swf_version,
                        &mut out,
                    )
                    .map_err(|e| {
                        MovieError::Backend(format!("failed to rewrite PlaceObject3 tag: {e}"))
                    })?;
                } else {
                    out.extend_from_slice(&tags[tag_start..next]);
                }
            } else {
                out.extend_from_slice(&tags[tag_start..next]);
            }
        } else if code == TagCode::DefineSprite as u16 && body.len() >= 4 {
            let (child_tags, child_lifted) =
                rewrite_glow_tags_recursive(&body[4..], swf_version, target_blur, depth + 1)?;
            if child_lifted > 0 {
                let mut new_body = Vec::with_capacity(4 + child_tags.len());
                new_body.extend_from_slice(&body[..4]);
                new_body.extend_from_slice(&child_tags);
                out.extend_from_slice(&encode_swf_tag(code, &new_body));
                lifted += child_lifted;
            } else {
                out.extend_from_slice(&tags[tag_start..next]);
            }
        } else {
            out.extend_from_slice(&tags[tag_start..next]);
        }

        pos = next;
        if code == 0 {
            saw_end = true;
            break;
        }
    }

    if !saw_end {
        return Err(MovieError::Backend(
            "SWF tag stream missing terminating End tag".to_string(),
        ));
    }
    Ok((out, lifted))
}

/// Validates raw SWF / Scaleform GFX bytes and normalizes `GFX`/`CFX` headers in memory to standard
/// uncompressed `FWS` bytes. For AVM1 movies, injects a small frame-1 `DoAction` bridge so
/// `get_variable`, `set_variable`, `invoke`, and the three Scaleform `_global` hooks work synchronously.
///
/// Write-free preflight: refuses truncated, corrupt, unsupported (`ZWS`, unknown magic), or malformed tag
/// streams cleanly with [`MovieError::Backend`].
pub fn normalize_swf_bytes(raw: &[u8]) -> Result<NormalizedSwf, MovieError> {
    normalize_swf_bytes_with_imports(raw, None)
}

fn normalize_swf_bytes_with_imports(
    raw: &[u8],
    import_context: Option<(&str, &VirtualAssetTable)>,
) -> Result<NormalizedSwf, MovieError> {
    if raw.len() < 8 {
        return Err(MovieError::Backend(format!(
            "SWF/GFX payload too short ({} bytes, need at least 8)",
            raw.len()
        )));
    }
    let container = match &raw[0..3] {
        b"FWS" => SwfContainerKind::Fws,
        b"CWS" => SwfContainerKind::Cws,
        b"GFX" => SwfContainerKind::Gfx,
        b"CFX" => SwfContainerKind::Cfx,
        other => {
            return Err(MovieError::Backend(format!(
                "unsupported SWF/GFX header signature {:02X} {:02X} {:02X}",
                other[0], other[1], other[2]
            )));
        }
    };
    let original_version = raw[3];
    if original_version == 0 {
        return Err(MovieError::Backend(
            "invalid SWF/GFX version 0".to_string(),
        ));
    }
    let uncompressed_len = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
    if uncompressed_len < 12 || uncompressed_len > MAX_UNCOMPRESSED_SWF_BYTES {
        return Err(MovieError::Backend(format!(
            "invalid SWF/GFX uncompressed length {uncompressed_len}"
        )));
    }

    let is_compressed = matches!(container, SwfContainerKind::Cws | SwfContainerKind::Cfx);
    if !is_compressed && raw.len() < uncompressed_len as usize {
        return Err(MovieError::Backend(format!(
            "truncated uncompressed SWF/GFX payload: have {} bytes, header claims {}",
            raw.len(),
            uncompressed_len
        )));
    }

    // Rewrite Scaleform magic bytes in memory before handing to Ruffle's `swf` decoder.
    let mut standard = raw.to_vec();
    match container {
        SwfContainerKind::Gfx => standard[0..3].copy_from_slice(b"FWS"),
        SwfContainerKind::Cfx => standard[0..3].copy_from_slice(b"CWS"),
        SwfContainerKind::Fws | SwfContainerKind::Cws => {}
    }

    let swf_buf = swf_read::decompress_swf(&standard[..]).map_err(|e| {
        MovieError::Backend(format!("failed to decode SWF/GFX stream: {e}"))
    })?;

    // Strict tag-stream bounds validation (AGENTS.md rule 5): `swf::read::decompress_swf` only logs
    // mid-stream decompression/truncation warnings, so we walk every tag header and verify it fits and
    // terminates with a valid `End` tag. When virtual assets are active, also canonicalize ImportAssets(2)
    // URLs in memory so Ruffle resolves them strictly within the virtual root (case-insensitively).
    let (rewritten_tags, insert_offset) =
        validate_and_rewrite_tags(&swf_buf.data, import_context)?;

    let is_avm2 = swf_buf.header.is_action_script_3();
    let mut header: Header = swf_buf.header.swf_header().clone();
    header.compression = Compression::None;

    let raw_tags = if is_avm2 {
        rewritten_tags
    } else {
        // ExternalInterface.addCallback requires Flash 8+, and Ruffle preserves empty strings verbatim
        // across ExternalInterface starting at SWF version 9.
        if header.version < 9 {
            header.version = 9;
        }
        let bridge_tag = encode_swf_tag(TagCode::DoAction as u16, &build_avm1_bridge_actions());
        let mut combined = Vec::with_capacity(rewritten_tags.len() + bridge_tag.len());
        combined.extend_from_slice(&rewritten_tags[..insert_offset]);
        combined.extend_from_slice(&bridge_tag);
        combined.extend_from_slice(&rewritten_tags[insert_offset..]);
        combined
    };

    let mut out = Vec::with_capacity(raw_tags.len() + 32);
    swf_write::write_swf_raw_tags(&header, &raw_tags, &mut out).map_err(|e| {
        MovieError::Backend(format!("failed to assemble normalized SWF: {e}"))
    })?;

    let raw_rate: f64 = header.frame_rate.into();
    let frame_rate = if raw_rate.is_finite() && raw_rate > 0.0 {
        raw_rate
    } else {
        DEFAULT_FRAME_RATE
    };
    let width_px = (header.stage_size.width().to_pixels() as i64).clamp(1, 16384) as u32;
    let height_px = (header.stage_size.height().to_pixels() as i64).clamp(1, 16384) as u32;

    Ok(NormalizedSwf {
        container,
        original_version,
        is_avm2,
        frame_rate,
        width_px,
        height_px,
        bytes: out,
    })
}

/// Walks the decompressed SWF tag stream, verifying strict bounds on every tag header, optionally
/// canonicalizing `ImportAssets` (57) / `ImportAssets2` (71) URLs against `import_context`, and
/// returning the (possibly rewritten) tag stream plus the byte offset right after leading
/// header-metadata tags where the frame-1 bridge `DoAction` can be inserted.
fn validate_and_rewrite_tags(
    tags: &[u8],
    import_context: Option<(&str, &VirtualAssetTable)>,
) -> Result<(Vec<u8>, usize), MovieError> {
    let mut pos = 0usize;
    let mut bridge_offset: Option<usize> = None;
    let mut saw_end = false;
    let mut out = Vec::with_capacity(tags.len());

    while pos < tags.len() {
        if pos + 2 > tags.len() {
            return Err(MovieError::Backend(
                "truncated SWF tag header".to_string(),
            ));
        }
        let tag_start = pos;
        let code_len = u16::from_le_bytes([tags[pos], tags[pos + 1]]);
        pos += 2;
        let code = code_len >> 6;
        let short_len = (code_len & 0x3F) as usize;
        let body_len = if short_len == 0x3F {
            if pos + 4 > tags.len() {
                return Err(MovieError::Backend(
                    "truncated SWF long tag length".to_string(),
                ));
            }
            let len = u32::from_le_bytes([tags[pos], tags[pos + 1], tags[pos + 2], tags[pos + 3]])
                as usize;
            pos += 4;
            len
        } else {
            short_len
        };

        let next = pos.checked_add(body_len).ok_or_else(|| {
            MovieError::Backend("SWF tag length overflow".to_string())
        })?;
        if next > tags.len() {
            return Err(MovieError::Backend(format!(
                "truncated SWF tag {code}: body needs {body_len} bytes, only {} remain",
                tags.len() - pos
            )));
        }

        // Insert right after leading file-level header tags (FileAttributes=69, Metadata=77,
        // SetBackgroundColor=9, ScriptLimits=65, ProductInfo=41, EnableDebugger2=64).
        let is_leading_meta = matches!(code, 69 | 77 | 9 | 65 | 41 | 64);
        if bridge_offset.is_none() && !is_leading_meta {
            bridge_offset = Some(out.len());
        }

        let body = &tags[pos..next];
        if let Some((base_movie, table)) = import_context
            && matches!(code, 57 | 71)
            && !table.is_empty()
        {
            if let Some(nul) = body.iter().position(|&b| b == 0) {
                let raw_url = String::from_utf8_lossy(&body[..nul]);
                let rewritten_url = match table.resolve_bytes(base_movie, &raw_url) {
                    Ok((target_key, _)) => VirtualAssetTable::relative_url_from(base_movie, target_key),
                    Err(_) => MISSING_VIRTUAL_ASSET_SENTINEL.to_string(),
                };
                let mut new_body = Vec::with_capacity(rewritten_url.len() + 1 + body.len() - nul);
                new_body.extend_from_slice(rewritten_url.as_bytes());
                new_body.extend_from_slice(&body[nul..]);
                out.extend_from_slice(&encode_swf_tag(code, &new_body));
            } else {
                out.extend_from_slice(&tags[tag_start..next]);
            }
        } else {
            out.extend_from_slice(&tags[tag_start..next]);
        }

        pos = next;
        if code == 0 {
            saw_end = true;
            break;
        }
    }

    if !saw_end {
        return Err(MovieError::Backend(
            "SWF tag stream missing terminating End tag".to_string(),
        ));
    }
    Ok((out, bridge_offset.unwrap_or(0)))
}

fn encode_swf_tag(code: u16, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 6);
    if body.len() < 0x3F {
        let hdr = (code << 6) | (body.len() as u16);
        out.extend_from_slice(&hdr.to_le_bytes());
    } else {
        let hdr = (code << 6) | 0x3F;
        out.extend_from_slice(&hdr.to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    }
    out.extend_from_slice(body);
    out
}

// ------------------------------------------------------------------------------------------------ AVM1 host bridge assembler

/// Minimal AVM1 bytecode assembler (Adobe SWF v9 specification) used only to emit our own host bridge
/// callback and `_global` CLIK/sound hooks. Contains no game data.
struct Avm1Asm {
    code: Vec<u8>,
    labels: BTreeMap<&'static str, usize>,
    fixups: Vec<(usize, &'static str)>,
}

const OP_END: u8 = 0x00;
const OP_NOT: u8 = 0x12;
const OP_POP: u8 = 0x17;
const OP_GET_VAR: u8 = 0x1C;
const OP_DELETE: u8 = 0x3A;
const OP_RETURN: u8 = 0x3E;
const OP_INIT_ARRAY: u8 = 0x42;
const OP_INIT_OBJECT: u8 = 0x43;
const OP_TYPE_OF: u8 = 0x44;
const OP_LESS2: u8 = 0x48;
const OP_EQUALS2: u8 = 0x49;
const OP_GET_MEMBER: u8 = 0x4E;
const OP_SET_MEMBER: u8 = 0x4F;
const OP_INCREMENT: u8 = 0x50;
const OP_DECREMENT: u8 = 0x51;
const OP_CALL_METHOD: u8 = 0x52;
const OP_INSTANCE_OF: u8 = 0x54;
const OP_ENUMERATE2: u8 = 0x55;
const OP_STRICT_EQUALS: u8 = 0x66;
const OP_STORE_REG: u8 = 0x87;
const OP_DEFINE_FUNCTION2: u8 = 0x8E;
const OP_PUSH: u8 = 0x96;
const OP_JUMP: u8 = 0x99;
const OP_DEFINE_FUNCTION: u8 = 0x9B;
const OP_IF: u8 = 0x9D;

impl Avm1Asm {
    fn new() -> Self {
        Self {
            code: Vec::new(),
            labels: BTreeMap::new(),
            fixups: Vec::new(),
        }
    }

    fn op(&mut self, code: u8) {
        self.code.push(code);
    }

    fn op_payload(&mut self, code: u8, payload: &[u8]) {
        self.code.push(code);
        self.code
            .extend_from_slice(&(payload.len() as u16).to_le_bytes());
        self.code.extend_from_slice(payload);
    }

    fn push_str(&mut self, text: &str) {
        let mut payload = Vec::with_capacity(text.len() + 2);
        payload.push(0); // string tag
        payload.extend_from_slice(text.as_bytes());
        payload.push(0);
        self.op_payload(OP_PUSH, &payload);
    }

    fn push_null(&mut self) {
        self.op_payload(OP_PUSH, &[2]);
    }

    fn push_undefined(&mut self) {
        self.op_payload(OP_PUSH, &[3]);
    }

    fn push_reg(&mut self, reg: u8) {
        self.op_payload(OP_PUSH, &[4, reg]);
    }

    fn push_bool(&mut self, flag: bool) {
        self.op_payload(OP_PUSH, &[5, u8::from(flag)]);
    }

    fn push_i32(&mut self, value: i32) {
        let mut payload = [0u8; 5];
        payload[0] = 7;
        payload[1..5].copy_from_slice(&value.to_le_bytes());
        self.op_payload(OP_PUSH, &payload);
    }

    fn store_reg(&mut self, reg: u8) {
        self.op_payload(OP_STORE_REG, &[reg]);
    }

    fn branch(&mut self, code: u8, target: &'static str) {
        self.code.push(code);
        self.code.extend_from_slice(&2u16.to_le_bytes());
        let patch_pos = self.code.len();
        self.code.extend_from_slice(&0i16.to_le_bytes());
        self.fixups.push((patch_pos, target));
    }

    fn label(&mut self, name: &'static str) {
        self.labels.insert(name, self.code.len());
    }

    fn define_anon_fn(&mut self, params: &[&str], body: &[u8]) {
        let mut payload = Vec::new();
        payload.push(0); // anonymous function name
        payload.extend_from_slice(&(params.len() as u16).to_le_bytes());
        for p in params {
            payload.extend_from_slice(p.as_bytes());
            payload.push(0);
        }
        payload.extend_from_slice(&(body.len() as u16).to_le_bytes());
        self.op_payload(OP_DEFINE_FUNCTION, &payload);
        self.code.extend_from_slice(body);
    }

    fn define_anon_fn2(&mut self, register_count: u8, params: &[(u8, &str)], body: &[u8]) {
        let mut payload = Vec::new();
        payload.push(0); // anonymous function name
        payload.extend_from_slice(&(params.len() as u16).to_le_bytes());
        payload.push(register_count);
        payload.extend_from_slice(&0u16.to_le_bytes()); // flags: no preloaded registers
        for &(reg, name) in params {
            payload.push(reg);
            payload.extend_from_slice(name.as_bytes());
            payload.push(0);
        }
        payload.extend_from_slice(&(body.len() as u16).to_le_bytes());
        self.op_payload(OP_DEFINE_FUNCTION2, &payload);
        self.code.extend_from_slice(body);
    }

    fn push_external_interface(&mut self) {
        self.push_str("flash");
        self.op(OP_GET_VAR);
        self.push_str("external");
        self.op(OP_GET_MEMBER);
        self.push_str("ExternalInterface");
        self.op(OP_GET_MEMBER);
    }

    fn finish(mut self) -> Vec<u8> {
        for (patch_pos, target) in self.fixups {
            let Some(&dest) = self.labels.get(target) else {
                continue;
            };
            let Some(origin) = patch_pos.checked_add(2) else {
                continue;
            };
            let delta = (dest as isize).wrapping_sub(origin as isize) as i16;
            if let Some(slot) = self.code.get_mut(patch_pos..origin) {
                slot.copy_from_slice(&delta.to_le_bytes());
            }
        }
        self.code
    }
}

/// Builds the frame-1 `DoAction` bytecode that registers `__ow_bridge` and installs the three
/// Scaleform `_global` hooks (`CLIK_loadCallback`, `CLIK_unloadCallback`, `gfxProcessSound`).
fn build_avm1_bridge_actions() -> Vec<u8> {
    let bridge_body = build_bridge_fn_body();
    let clik_load_body = build_two_arg_ei_relay(CLIK_LOAD_CALLBACK);
    let clik_unload_body = build_two_arg_ei_relay(CLIK_UNLOAD_CALLBACK);
    let sound_body = build_one_arg_ei_relay(PROCESS_SOUND_CALLBACK);

    let mut a = Avm1Asm::new();

    // flash.external.ExternalInterface.addCallback("__ow_bridge", _root, bridge_fn)
    a.define_anon_fn2(12, &[(1, "op"), (2, "segments"), (3, "arg")], &bridge_body);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str(BRIDGE_CALLBACK_NAME);
    a.push_i32(3);
    a.push_external_interface();
    a.push_str("addCallback");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);

    // _global.CLIK_loadCallback = function(wName, wPath) { ... }
    a.push_str("_global");
    a.op(OP_GET_VAR);
    a.push_str("CLIK_loadCallback");
    a.define_anon_fn(&["a", "b"], &clik_load_body);
    a.op(OP_SET_MEMBER);

    // _global.CLIK_unloadCallback = function(wName, wPath) { ... }
    a.push_str("_global");
    a.op(OP_GET_VAR);
    a.push_str("CLIK_unloadCallback");
    a.define_anon_fn(&["a", "b"], &clik_unload_body);
    a.op(OP_SET_MEMBER);

    // _global.gfxProcessSound = function(evName) { ... }
    a.push_str("_global");
    a.op(OP_GET_VAR);
    a.push_str("gfxProcessSound");
    a.define_anon_fn(&["a"], &sound_body);
    a.op(OP_SET_MEMBER);

    a.op(OP_END);
    a.finish()
}

fn build_one_arg_ei_relay(ei_name: &str) -> Vec<u8> {
    let mut a = Avm1Asm::new();
    a.push_str("a");
    a.op(OP_GET_VAR);
    a.push_str(ei_name);
    a.push_i32(2);
    a.push_external_interface();
    a.push_str("call");
    a.op(OP_CALL_METHOD);
    a.op(OP_RETURN);
    a.finish()
}

fn build_two_arg_ei_relay(ei_name: &str) -> Vec<u8> {
    let mut a = Avm1Asm::new();
    a.push_str("b");
    a.op(OP_GET_VAR);
    a.push_str("a");
    a.op(OP_GET_VAR);
    a.push_str(ei_name);
    a.push_i32(3);
    a.push_external_interface();
    a.push_str("call");
    a.op(OP_CALL_METHOD);
    a.op(OP_RETURN);
    a.finish()
}

/// Builds a `DefineFunction2` sanitizer `sanitize(r1=self_fn, r2=val, r3=depth, r4=seen, r5=state)`
/// that runs inside AVM1 before values cross Ruffle's `ExternalInterface` (`Value::from_avm1`):
/// - Maps `"movieclip"` and `"function"` values to `undefined` (`NATIVE_GFX_BRIDGE.md:223,233`).
/// - Passes primitives (`undefined`, `null`, `boolean`, `number`, `string`) straight through.
/// - Clones `Array` and plain `Object` values into acyclic, depth-bounded (`MAX_VALUE_DEPTH`) and
///   node-budget-bounded (`MAX_SANITIZE_NODES`) copies, breaking any cyclic reference (`===`) or
///   excess nesting to `undefined` so Ruffle's `Value::from_avm1` can never recurse unboundedly.
fn build_sanitize_fn_body() -> Vec<u8> {
    let mut a = Avm1Asm::new();

    // r6 = typeof(r2)
    a.push_reg(2);
    a.op(OP_TYPE_OF);
    a.store_reg(6);
    a.op(OP_POP);

    // if (r6 == "movieclip") return undefined
    a.push_reg(6);
    a.push_str("movieclip");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    // if (r6 == "function") return undefined
    a.push_reg(6);
    a.push_str("function");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    // if (r6 != "object") return r2 (safe primitive)
    a.push_reg(6);
    a.push_str("object");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "is_object");
    a.push_reg(2);
    a.op(OP_RETURN);

    a.label("is_object");
    // if (!(r3 < MAX_VALUE_DEPTH)) return undefined
    a.push_reg(3);
    a.push_i32(MAX_VALUE_DEPTH as i32);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "ret_undef");

    // r7 = state[0]; if (!(r7 < MAX_SANITIZE_NODES)) return undefined; state[0] = r7 + 1
    a.push_reg(5);
    a.push_i32(0);
    a.op(OP_GET_MEMBER);
    a.store_reg(7);
    a.op(OP_POP);
    a.push_reg(7);
    a.push_i32(MAX_SANITIZE_NODES as i32);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "ret_undef");
    a.push_reg(5);
    a.push_i32(0);
    a.push_reg(7);
    a.op(OP_INCREMENT);
    a.op(OP_SET_MEMBER);

    // Check cycle against active ancestor stack `seen` (r4) using strict identity (===).
    a.push_i32(0);
    a.store_reg(6);
    a.op(OP_POP);
    a.push_reg(4);
    a.push_str("length");
    a.op(OP_GET_MEMBER);
    a.store_reg(7);
    a.op(OP_POP);

    a.label("seen_loop");
    a.push_reg(6);
    a.push_reg(7);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "not_seen");

    a.push_reg(4);
    a.push_reg(6);
    a.op(OP_GET_MEMBER);
    a.push_reg(2);
    a.op(OP_STRICT_EQUALS);
    a.branch(OP_IF, "ret_undef");

    a.push_reg(6);
    a.op(OP_INCREMENT);
    a.store_reg(6);
    a.op(OP_POP);
    a.branch(OP_JUMP, "seen_loop");

    a.label("not_seen");
    // seen.push(r2)
    a.push_reg(2);
    a.push_i32(1);
    a.push_reg(4);
    a.push_str("push");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);

    // if (r2 instanceof Array) goto do_array
    a.push_reg(2);
    a.push_str("Array");
    a.op(OP_GET_VAR);
    a.op(OP_INSTANCE_OF);
    a.branch(OP_IF, "do_array");

    // Plain object: r8 = {}, r9 = [] (own enumerable keys)
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.store_reg(8);
    a.op(OP_POP);

    a.push_i32(0);
    a.op(OP_INIT_ARRAY);
    a.store_reg(9);
    a.op(OP_POP);

    // Drain OP_ENUMERATE2 keys into r9 so the operand stack stays clean across recursive calls.
    a.push_reg(2);
    a.op(OP_ENUMERATE2);
    a.label("enum_drain");
    a.store_reg(10);
    a.push_undefined();
    a.op(OP_STRICT_EQUALS);
    a.branch(OP_IF, "enum_done");
    a.push_reg(10);
    a.push_i32(1);
    a.push_reg(9);
    a.push_str("push");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);
    a.branch(OP_JUMP, "enum_drain");

    a.label("enum_done");
    a.push_i32(0);
    a.store_reg(6);
    a.op(OP_POP);
    a.push_reg(9);
    a.push_str("length");
    a.op(OP_GET_MEMBER);
    a.store_reg(7);
    a.op(OP_POP);

    a.label("obj_loop");
    a.push_reg(6);
    a.push_reg(7);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "pop_and_return");

    // r10 = keys[i]; r11 = r2[r10]
    a.push_reg(9);
    a.push_reg(6);
    a.op(OP_GET_MEMBER);
    a.store_reg(10);
    a.op(OP_POP);

    a.push_reg(2);
    a.push_reg(10);
    a.op(OP_GET_MEMBER);
    a.store_reg(11);
    a.op(OP_POP);

    // r11 = r1.call(null, r1, r11, r3 + 1, r4, r5)
    a.push_reg(5);
    a.push_reg(4);
    a.push_reg(3);
    a.op(OP_INCREMENT);
    a.push_reg(11);
    a.push_reg(1);
    a.push_null();
    a.push_i32(6);
    a.push_reg(1);
    a.push_str("call");
    a.op(OP_CALL_METHOD);
    a.store_reg(11);
    a.op(OP_POP);

    // r8[r10] = r11
    a.push_reg(8);
    a.push_reg(10);
    a.push_reg(11);
    a.op(OP_SET_MEMBER);

    a.push_reg(6);
    a.op(OP_INCREMENT);
    a.store_reg(6);
    a.op(OP_POP);
    a.branch(OP_JUMP, "obj_loop");

    a.label("do_array");
    // r7 = r2.length; refuse huge/sparse arrays beyond MAX_SANITIZE_NODES cleanly.
    a.push_reg(2);
    a.push_str("length");
    a.op(OP_GET_MEMBER);
    a.store_reg(7);
    a.op(OP_POP);
    a.push_i32(MAX_SANITIZE_NODES as i32);
    a.push_reg(7);
    a.op(OP_LESS2);
    a.branch(OP_IF, "pop_and_undef");

    a.push_i32(0);
    a.op(OP_INIT_ARRAY);
    a.store_reg(8);
    a.op(OP_POP);

    a.push_i32(0);
    a.store_reg(6);
    a.op(OP_POP);

    a.label("arr_loop");
    a.push_reg(6);
    a.push_reg(7);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "pop_and_return");

    a.push_reg(2);
    a.push_reg(6);
    a.op(OP_GET_MEMBER);
    a.store_reg(11);
    a.op(OP_POP);

    // r11 = r1.call(null, r1, r11, r3 + 1, r4, r5)
    a.push_reg(5);
    a.push_reg(4);
    a.push_reg(3);
    a.op(OP_INCREMENT);
    a.push_reg(11);
    a.push_reg(1);
    a.push_null();
    a.push_i32(6);
    a.push_reg(1);
    a.push_str("call");
    a.op(OP_CALL_METHOD);
    a.store_reg(11);
    a.op(OP_POP);

    a.push_reg(11);
    a.push_i32(1);
    a.push_reg(8);
    a.push_str("push");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);

    a.push_reg(6);
    a.op(OP_INCREMENT);
    a.store_reg(6);
    a.op(OP_POP);
    a.branch(OP_JUMP, "arr_loop");

    a.label("pop_and_return");
    a.push_i32(0);
    a.push_reg(4);
    a.push_str("pop");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);
    a.push_reg(8);
    a.op(OP_RETURN);

    a.label("pop_and_undef");
    a.push_i32(0);
    a.push_reg(4);
    a.push_str("pop");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);

    a.label("ret_undef");
    a.push_undefined();
    a.op(OP_RETURN);

    a.finish()
}

/// Builds the `DefineFunction2` host bridge `bridge(r1=op, r2=segments, r3=arg)` using local
/// registers (`r4=cur`, `r5=i`, `r6=last_idx`, `r7=result/next`, `r8..r10=sanitize scratch`).
fn build_bridge_fn_body() -> Vec<u8> {
    let sanitize_body = build_sanitize_fn_body();
    let mut a = Avm1Asm::new();

    // r4 = _root
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.store_reg(4);
    a.op(OP_POP);

    // r6 = segments.length - 1
    a.push_reg(2);
    a.push_str("length");
    a.op(OP_GET_MEMBER);
    a.op(OP_DECREMENT);
    a.store_reg(6);
    a.op(OP_POP);

    // r5 = 0
    a.push_i32(0);
    a.store_reg(5);
    a.op(OP_POP);

    // if (op == "set") goto do_set
    a.push_reg(1);
    a.push_str("set");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "do_set");

    // Walk segments[0..last_idx] for "get" and "invoke"
    a.label("walk_loop");
    a.push_reg(5);
    a.push_reg(6);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "after_walk");

    a.push_reg(4);
    a.push_null();
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    a.push_reg(4);
    a.push_reg(2);
    a.push_reg(5);
    a.op(OP_GET_MEMBER);
    a.op(OP_GET_MEMBER);
    a.store_reg(4);
    a.op(OP_POP);

    a.push_reg(5);
    a.op(OP_INCREMENT);
    a.store_reg(5);
    a.op(OP_POP);
    a.branch(OP_JUMP, "walk_loop");

    a.label("after_walk");
    a.push_reg(4);
    a.push_null();
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    // if (op == "delete") goto do_delete (deletes own property segments[last_idx] on parent r4)
    a.push_reg(1);
    a.push_str("delete");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "do_delete");

    // r7 = cur[segments[last_idx]]
    a.push_reg(4);
    a.push_reg(2);
    a.push_reg(6);
    a.op(OP_GET_MEMBER);
    a.op(OP_GET_MEMBER);
    a.store_reg(7);
    a.op(OP_POP);

    // if (op == "get") goto sanitize_and_return
    a.push_reg(1);
    a.push_str("get");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "sanitize_and_return");

    // if (op == "keys") goto do_keys (enumerates enumerable property/child names on r7 into Array)
    a.push_reg(1);
    a.push_str("keys");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "do_keys");

    // if (op == "bounds") goto do_bounds (invokes r7.getBounds(targetClip) where targetClip is resolved from r3)
    a.push_reg(1);
    a.push_str("bounds");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "do_bounds");

    // "invoke": if (typeof(r7) != "function") return undefined
    a.push_reg(7);
    a.op(OP_TYPE_OF);
    a.push_str("function");
    a.op(OP_EQUALS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "ret_undef");

    // r7 = r7.apply(cur, arg)
    a.push_reg(3);
    a.push_reg(4);
    a.push_i32(2);
    a.push_reg(7);
    a.push_str("apply");
    a.op(OP_CALL_METHOD);
    a.store_reg(7);
    a.op(OP_POP);

    a.label("sanitize_and_return");
    // Fast path for primitives, MovieClips, and functions before creating any sanitizer arrays.
    a.push_reg(7);
    a.op(OP_TYPE_OF);
    a.store_reg(8);
    a.op(OP_POP);

    a.push_reg(8);
    a.push_str("movieclip");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    a.push_reg(8);
    a.push_str("function");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    a.push_reg(8);
    a.push_str("object");
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "sanitize_object");

    a.push_reg(7);
    a.op(OP_RETURN);

    a.label("sanitize_object");
    // r8 = sanitize_fn, r9 = [] (seen stack), r10 = [0] (visited node counter)
    a.define_anon_fn2(
        12,
        &[
            (1, "self_fn"),
            (2, "val"),
            (3, "depth"),
            (4, "seen"),
            (5, "state"),
        ],
        &sanitize_body,
    );
    a.store_reg(8);
    a.op(OP_POP);

    a.push_i32(0);
    a.op(OP_INIT_ARRAY);
    a.store_reg(9);
    a.op(OP_POP);

    a.push_i32(0);
    a.push_i32(1);
    a.op(OP_INIT_ARRAY);
    a.store_reg(10);
    a.op(OP_POP);

    // return r8.call(null, r8, r7, 0, r9, r10)
    a.push_reg(10);
    a.push_reg(9);
    a.push_i32(0);
    a.push_reg(7);
    a.push_reg(8);
    a.push_null();
    a.push_i32(6);
    a.push_reg(8);
    a.push_str("call");
    a.op(OP_CALL_METHOD);
    a.op(OP_RETURN);

    a.label("do_set");
    a.label("set_loop");
    a.push_reg(5);
    a.push_reg(6);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "set_leaf");

    // r7 = cur[segments[i]]
    a.push_reg(4);
    a.push_reg(2);
    a.push_reg(5);
    a.op(OP_GET_MEMBER);
    a.op(OP_GET_MEMBER);
    a.store_reg(7);
    a.op(OP_POP);

    a.push_reg(7);
    a.push_null();
    a.op(OP_EQUALS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "set_have_next");

    // r7 = {} ; cur[segments[i]] = r7
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.store_reg(7);
    a.op(OP_POP);
    a.push_reg(4);
    a.push_reg(2);
    a.push_reg(5);
    a.op(OP_GET_MEMBER);
    a.push_reg(7);
    a.op(OP_SET_MEMBER);

    a.label("set_have_next");
    a.push_reg(7);
    a.store_reg(4);
    a.op(OP_POP);

    a.push_reg(5);
    a.op(OP_INCREMENT);
    a.store_reg(5);
    a.op(OP_POP);
    a.branch(OP_JUMP, "set_loop");

    a.label("set_leaf");
    a.push_reg(4);
    a.push_reg(2);
    a.push_reg(6);
    a.op(OP_GET_MEMBER);
    a.push_reg(3);
    a.op(OP_SET_MEMBER);
    a.push_bool(true);
    a.op(OP_RETURN);

    a.label("do_keys");
    // r8 = [] ; if (r7 == null) return r8
    a.push_i32(0);
    a.op(OP_INIT_ARRAY);
    a.store_reg(8);
    a.op(OP_POP);

    a.push_reg(7);
    a.push_null();
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "keys_done");

    a.push_reg(7);
    a.op(OP_ENUMERATE2);
    a.label("keys_drain");
    a.store_reg(9);
    a.push_undefined();
    a.op(OP_STRICT_EQUALS);
    a.branch(OP_IF, "keys_done");

    a.push_reg(9);
    a.push_i32(1);
    a.push_reg(8);
    a.push_str("push");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);
    a.branch(OP_JUMP, "keys_drain");

    a.label("keys_done");
    a.push_reg(8);
    a.op(OP_RETURN);

    a.label("do_delete");
    // ActionDelete (0x3A): pops property name, then target object; deletes own property on parent
    // object `r4` while leaving any same-named DisplayObject child exposed, and pushes `bool`.
    a.push_reg(4);
    a.push_reg(2);
    a.push_reg(6);
    a.op(OP_GET_MEMBER);
    a.op(OP_DELETE);
    a.op(OP_RETURN);

    a.label("do_bounds");
    // r7 is MovieClip A; r3 is Array of path segments for target coordinate space MovieClip B (empty => _root).
    a.push_reg(7);
    a.push_null();
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    // r8 = _root
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.store_reg(8);
    a.op(OP_POP);

    // r5 = 0; r6 = r3.length
    a.push_i32(0);
    a.store_reg(5);
    a.op(OP_POP);
    a.push_reg(3);
    a.push_str("length");
    a.op(OP_GET_MEMBER);
    a.store_reg(6);
    a.op(OP_POP);

    a.label("bounds_walk");
    a.push_reg(5);
    a.push_reg(6);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "bounds_call");

    a.push_reg(8);
    a.push_null();
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    // r8 = r8[r3[r5]]
    a.push_reg(8);
    a.push_reg(3);
    a.push_reg(5);
    a.op(OP_GET_MEMBER);
    a.op(OP_GET_MEMBER);
    a.store_reg(8);
    a.op(OP_POP);

    a.push_reg(5);
    a.op(OP_INCREMENT);
    a.store_reg(5);
    a.op(OP_POP);
    a.branch(OP_JUMP, "bounds_walk");

    a.label("bounds_call");
    a.push_reg(8);
    a.push_null();
    a.op(OP_EQUALS2);
    a.branch(OP_IF, "ret_undef");

    // r7 = r7.getBounds(r8)
    a.push_reg(8);
    a.push_i32(1);
    a.push_reg(7);
    a.push_str("getBounds");
    a.op(OP_CALL_METHOD);
    a.store_reg(7);
    a.op(OP_POP);
    a.branch(OP_JUMP, "sanitize_and_return");

    a.label("ret_undef");
    a.push_undefined();
    a.op(OP_RETURN);

    a.finish()
}

// ------------------------------------------------------------------------------------------------ value & path conversion

fn parse_dotted_path(path: &str, operation: &'static str) -> Result<Vec<String>, MovieError> {
    if path.trim().is_empty() {
        return Err(MovieError::InvalidArgument {
            operation,
            reason: "path must not be empty".to_string(),
        });
    }
    let mut segments = Vec::new();
    for segment in path.split('.') {
        if segment.is_empty() || segment.trim().is_empty() {
            return Err(MovieError::InvalidArgument {
                operation,
                reason: format!("dotted path {path:?} contains an empty segment"),
            });
        }
        segments.push(segment.to_string());
        if segments.len() > MAX_PATH_SEGMENTS {
            return Err(MovieError::InvalidArgument {
                operation,
                reason: format!("path exceeds maximum segment count ({MAX_PATH_SEGMENTS})"),
            });
        }
    }
    Ok(segments)
}

fn as_value_to_external(
    value: &AsValue,
    operation: &'static str,
    depth: usize,
) -> Result<ExternalValue, MovieError> {
    if depth > MAX_VALUE_DEPTH {
        return Err(MovieError::InvalidArgument {
            operation,
            reason: format!("ActionScript value nesting exceeds limit ({MAX_VALUE_DEPTH})"),
        });
    }
    match value {
        AsValue::Undefined => Ok(ExternalValue::Undefined),
        AsValue::Null => Ok(ExternalValue::Null),
        AsValue::Bool(b) => Ok(ExternalValue::Bool(*b)),
        AsValue::Number(n) => {
            if !n.is_finite() {
                return Err(MovieError::InvalidArgument {
                    operation,
                    reason: "ActionScript number must be finite".to_string(),
                });
            }
            Ok(ExternalValue::Number(*n))
        }
        AsValue::String(s) => Ok(ExternalValue::String(s.clone())),
        AsValue::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(as_value_to_external(item, operation, depth + 1)?);
            }
            Ok(ExternalValue::List(out))
        }
        AsValue::Record(fields) => {
            let mut out = BTreeMap::new();
            for (k, v) in fields.iter() {
                out.insert(k.clone(), as_value_to_external(v, operation, depth + 1)?);
            }
            Ok(ExternalValue::Object(out))
        }
        AsValue::Object(_) => Err(MovieError::NotYet(NotYet::not_ported(
            "RuffleMoviePlayer AsValue::Object handle marshalling",
            GFX_BRIDGE_RECORD,
        ))),
        _ => Err(MovieError::NotYet(NotYet::not_ported(
            "RuffleMoviePlayer unknown AsValue variant",
            GFX_BRIDGE_RECORD,
        ))),
    }
}

fn external_to_as_value(value: ExternalValue, depth: usize) -> AsValue {
    if depth > MAX_VALUE_DEPTH {
        return AsValue::Undefined;
    }
    match value {
        ExternalValue::Undefined => AsValue::Undefined,
        ExternalValue::Null => AsValue::Null,
        ExternalValue::Bool(b) => AsValue::Bool(b),
        ExternalValue::Number(n) => {
            if n.is_finite() {
                AsValue::Number(n)
            } else {
                AsValue::Undefined
            }
        }
        ExternalValue::String(s) => AsValue::String(s),
        ExternalValue::List(items) => AsValue::Array(
            items
                .into_iter()
                .map(|v| external_to_as_value(v, depth + 1))
                .collect(),
        ),
        ExternalValue::Object(map) => {
            let mut out = OrderedMap::new();
            for (k, v) in map {
                out.insert(k, external_to_as_value(v, depth + 1));
            }
            AsValue::Record(out)
        }
    }
}

fn external_arg_as_string(args: &[ExternalValue], index: usize) -> String {
    match args.get(index) {
        Some(ExternalValue::String(s)) => s.clone(),
        Some(ExternalValue::Number(n)) if n.is_finite() => n.to_string(),
        Some(ExternalValue::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

// ------------------------------------------------------------------------------------------------ callback capture

#[derive(Default)]
struct MovieCallbackState {
    bridge_ready: bool,
    pending: Vec<MovieCallback>,
}

struct HostExternalInterface {
    state: Rc<RefCell<MovieCallbackState>>,
}

impl ExternalInterfaceProvider for HostExternalInterface {
    fn call_method(
        &self,
        _context: &mut UpdateContext<'_>,
        name: &str,
        args: &[ExternalValue],
    ) -> ExternalValue {
        let mut st = self.state.borrow_mut();
        match name {
            CLIK_LOAD_CALLBACK => {
                st.pending.push(MovieCallback::ClikWidgetInitialized {
                    widget_name: external_arg_as_string(args, 0),
                    widget_path: external_arg_as_string(args, 1),
                    widget: None,
                });
                ExternalValue::Bool(true)
            }
            CLIK_UNLOAD_CALLBACK => {
                st.pending.push(MovieCallback::ClikWidgetUnloaded {
                    widget_name: external_arg_as_string(args, 0),
                    widget_path: external_arg_as_string(args, 1),
                    widget: None,
                });
                ExternalValue::Bool(true)
            }
            PROCESS_SOUND_CALLBACK => {
                st.pending.push(MovieCallback::ProcessSound {
                    event_name: external_arg_as_string(args, 0),
                });
                ExternalValue::Undefined
            }
            other => {
                let converted = args
                    .iter()
                    .cloned()
                    .map(|v| external_to_as_value(v, 0))
                    .collect();
                st.pending.push(MovieCallback::ExternalInterface {
                    method: other.to_string(),
                    args: converted,
                });
                ExternalValue::Undefined
            }
        }
    }

    fn on_callback_available(&self, name: &str) {
        if name == BRIDGE_CALLBACK_NAME {
            self.state.borrow_mut().bridge_ready = true;
        }
    }

    fn get_id(&self) -> Option<String> {
        Some("ow-host".to_string())
    }
}

struct HostFsCommand {
    state: Rc<RefCell<MovieCallbackState>>,
}

impl FsCommandProvider for HostFsCommand {
    fn on_fs_command(&self, command: &str, args: &str) -> bool {
        self.state.borrow_mut().pending.push(MovieCallback::FsCommand {
            command: command.to_string(),
            arg: args.to_string(),
        });
        true
    }
}

// ------------------------------------------------------------------------------------------------ GPU texture target

#[derive(Debug)]
struct GpuTextureTargetFrame(wgpu::TextureView);

impl RenderTargetFrame for GpuTextureTargetFrame {
    fn view(&self) -> &wgpu::TextureView {
        &self.0
    }

    fn into_view(self) -> wgpu::TextureView {
        self.0
    }
}

/// Offscreen `Rgba8Unorm` texture target for Ruffle on `ow-host`'s shared `wgpu::Device`.
/// Unlike `ruffle_render_wgpu::target::TextureTarget`, this does not allocate or copy into a `MAP_READ`
/// staging buffer on every submit, so rendered frames stay on the GPU ready for [`UiCompositor`].
#[derive(Debug)]
struct GpuTextureTarget {
    texture: wgpu::Texture,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    generation: u64,
}

impl GpuTextureTarget {
    fn new(device: &wgpu::Device, size: (u32, u32)) -> Result<Self, MovieError> {
        Self::with_generation(device, size, 1)
    }

    fn with_generation(
        device: &wgpu::Device,
        size: (u32, u32),
        generation: u64,
    ) -> Result<Self, MovieError> {
        let max_dim = device.limits().max_texture_dimension_2d;
        if size.0 == 0 || size.1 == 0 || size.0 > max_dim || size.1 > max_dim {
            return Err(MovieError::InvalidArgument {
                operation: "GpuTextureTarget::new",
                reason: format!(
                    "texture target size {}x{} must be within 1..={max_dim}",
                    size.0, size.1
                ),
            });
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ow-host ruffle ui movie"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            view_formats: &[format],
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        });
        Ok(Self {
            texture,
            format,
            width: size.0,
            height: size.1,
            generation,
        })
    }

    fn texture(&self) -> wgpu::Texture {
        self.texture.clone()
    }

    fn generation(&self) -> u64 {
        self.generation
    }
}

impl RenderTarget for GpuTextureTarget {
    type Frame = GpuTextureTargetFrame;

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let max_dim = device.limits().max_texture_dimension_2d.max(1);
        let w = width.clamp(1, max_dim);
        let h = height.clamp(1, max_dim);
        let next_gen = self.generation.saturating_add(1);
        if let Ok(rebuilt) = Self::with_generation(device, (w, h), next_gen) {
            *self = rebuilt;
        }
    }

    fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn get_next_texture(&mut self) -> Option<Self::Frame> {
        Some(GpuTextureTargetFrame(
            self.texture.create_view(&wgpu::TextureViewDescriptor::default()),
        ))
    }

    fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        command_buffers: I,
        _frame: Self::Frame,
    ) -> wgpu::SubmissionIndex {
        queue.submit(command_buffers)
    }
}

// ------------------------------------------------------------------------------------------------ RuffleMoviePlayer

enum RenderMode {
    Headless,
    Wgpu { descriptors: Arc<Descriptors> },
}

struct LoadedMovie {
    path: String,
    virtual_path: String,
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    virtual_assets: VirtualAssetTable,
    _stage: Option<Arc<VirtualAssetStage>>,
    callbacks: Rc<RefCell<MovieCallbackState>>,
    paused: bool,
    frame_rate: f64,
    frame_accumulator_secs: f64,
    frames_stepped: u64,
    viewport_size: (u32, u32),
    stage_size: (u32, u32),
    instance_id: u64,
}

/// Embedded Ruffle 0.7.1 backend implementing [`ow_ui::movie::MoviePlayer`].
///
/// Manages multiple concurrent [`MovieHandle`] instances with deterministic frame stepping, in-memory
/// `CFX`/`GFX` Scaleform header normalization, virtual `ImportAssets`/`loadMovie` asset resolution,
/// synchronous AVM1 variable/method/keys/bounds bridging, callback capture, and optional shared-device
/// wgpu texture rendering.
pub struct RuffleMoviePlayer {
    mode: RenderMode,
    default_viewport: (u32, u32),
    default_scale_mode: UiScaleMode,
    virtual_assets: VirtualAssetTable,
    shared_stage: Option<Arc<VirtualAssetStage>>,
    next_id: u64,
    movies: BTreeMap<MovieHandle, LoadedMovie>,
}

impl RuffleMoviePlayer {
    /// Creates a headless movie player backed by `ruffle_render::backend::null::NullRenderer`.
    /// Suitable for unit tests and headless `--play-script` runs with no GPU device.
    pub fn new_headless() -> Self {
        Self {
            mode: RenderMode::Headless,
            default_viewport: DEFAULT_VIEWPORT_SIZE,
            default_scale_mode: UiScaleMode::ExactFit,
            virtual_assets: VirtualAssetTable::new(),
            shared_stage: None,
            next_id: 1,
            movies: BTreeMap::new(),
        }
    }

    /// Creates a headless movie player with explicit default viewport dimensions (must be non-zero).
    pub fn new_headless_with_size(width: u32, height: u32) -> Result<Self, MovieError> {
        if width == 0 || height == 0 {
            return Err(MovieError::InvalidArgument {
                operation: "RuffleMoviePlayer::new_headless_with_size",
                reason: "viewport dimensions must be non-zero".to_string(),
            });
        }
        Ok(Self {
            mode: RenderMode::Headless,
            default_viewport: (width, height),
            default_scale_mode: UiScaleMode::ExactFit,
            virtual_assets: VirtualAssetTable::new(),
            shared_stage: None,
            next_id: 1,
            movies: BTreeMap::new(),
        })
    }

    /// Creates a GPU-backed movie player sharing `ow-host`'s existing wgpu instance, adapter, device,
    /// and queue. Each loaded movie renders into its own `Rgba8Unorm` `wgpu::Texture` of `default_size`.
    pub fn new_wgpu(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        default_size: (u32, u32),
    ) -> Result<Self, MovieError> {
        let max_dim = device.limits().max_texture_dimension_2d;
        if default_size.0 == 0
            || default_size.1 == 0
            || default_size.0 > max_dim
            || default_size.1 > max_dim
        {
            return Err(MovieError::InvalidArgument {
                operation: "RuffleMoviePlayer::new_wgpu",
                reason: format!(
                    "default viewport size {}x{} must be within 1..={max_dim}",
                    default_size.0, default_size.1
                ),
            });
        }
        let descriptors = Arc::new(Descriptors::new(instance, adapter, device, queue));
        Ok(Self {
            mode: RenderMode::Wgpu { descriptors },
            default_viewport: default_size,
            default_scale_mode: UiScaleMode::ExactFit,
            virtual_assets: VirtualAssetTable::new(),
            shared_stage: None,
            next_id: 1,
            movies: BTreeMap::new(),
        })
    }

    /// Registers in-memory virtual SWF/asset payloads used to resolve `ImportAssets` and `loadMovie`
    /// calls on subsequent [`MoviePlayer::load`] calls (write-free preflight validates all keys first).
    pub fn register_virtual_assets(
        &mut self,
        assets: BTreeMap<String, Vec<u8>>,
    ) -> Result<(), MovieError> {
        self.virtual_assets.extend(assets)
    }

    /// Clears all player-level registered virtual assets (already-loaded movies keep their snapshot).
    pub fn clear_virtual_assets(&mut self) {
        self.virtual_assets = VirtualAssetTable::new();
    }

    /// Returns the player's currently registered [`VirtualAssetTable`].
    pub fn virtual_assets(&self) -> &VirtualAssetTable {
        &self.virtual_assets
    }

    /// Loads `descriptor` using the player's registered virtual assets merged with `extra_assets`
    /// (`extra_assets` overrides matching keys for this movie only).
    pub fn load_with_virtual_assets(
        &mut self,
        descriptor: &MovieDescriptor,
        extra_assets: BTreeMap<String, Vec<u8>>,
    ) -> Result<MovieHandle, MovieError> {
        let mut merged = self.virtual_assets.clone();
        merged.extend(extra_assets)?;
        self.load_inner(descriptor, merged)
    }

    /// Sets the `Stage.scaleMode` of a loaded movie.
    pub fn set_scale_mode(
        &mut self,
        movie: MovieHandle,
        mode: UiScaleMode,
    ) -> Result<(), MovieError> {
        let Some(entry) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let mut guard = entry.player.lock().map_err(|_| {
            MovieError::Backend("Ruffle player lock poisoned".to_string())
        })?;
        guard.set_scale_mode(mode.to_ruffle());
        Ok(())
    }

    /// Enumerates enumerable property and child MovieClip names on the target clip/object at `path`.
    pub fn list_keys(
        &mut self,
        movie: MovieHandle,
        path: &str,
    ) -> Result<Vec<String>, MovieError> {
        let segments = parse_dotted_path(path, "RuffleMoviePlayer::list_keys")?;
        let Some(entry) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let val = Self::call_bridge(entry, "keys", segments, ExternalValue::Undefined)?;
        match val {
            AsValue::Array(items) => Ok(items
                .into_iter()
                .filter_map(|v| match v {
                    AsValue::String(s) if !s.is_empty() => Some(s),
                    _ => None,
                })
                .collect()),
            _ => Ok(Vec::new()),
        }
    }

    /// Deletes an own ActionScript property at `path` via AVM1 `ActionDelete` (`0x3A`), leaving any
    /// DisplayObject child with the same instance name exposed again.
    pub fn delete_variable(
        &mut self,
        movie: MovieHandle,
        path: &str,
    ) -> Result<bool, MovieError> {
        let segments = parse_dotted_path(path, "RuffleMoviePlayer::delete_variable")?;
        let Some(entry) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let val = Self::call_bridge(entry, "delete", segments, ExternalValue::Undefined)?;
        Ok(matches!(val, AsValue::Bool(true)))
    }

    /// Calls `getBounds()` on the MovieClip at `path`, returning `Ok(Some(bounds))` when the clip
    /// exists and reports finite, non-sentinel coordinates in its own local space.
    pub fn get_bounds(
        &mut self,
        movie: MovieHandle,
        path: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        let method = format!("{path}.getBounds");
        let val = self.invoke(movie, &method, &[])?;
        Ok(parse_clip_bounds(val))
    }

    /// Resolves `clip_path` to MovieClip A and `target_space_path` (`""` or `"_root"` -> `_root`,
    /// otherwise dotted path from `_root`) to MovieClip B, invokes `A.getBounds(B)`, and returns
    /// `Ok(Some(bounds))` when the coordinates are finite and non-sentinel.
    pub fn get_bounds_in(
        &mut self,
        movie: MovieHandle,
        clip_path: &str,
        target_space_path: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        let clip_segments = parse_dotted_path(clip_path, "RuffleMoviePlayer::get_bounds_in")?;
        let target_segments = if target_space_path.is_empty() || target_space_path == "_root" {
            Vec::new()
        } else {
            parse_dotted_path(target_space_path, "RuffleMoviePlayer::get_bounds_in")?
        };
        let Some(entry) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let target_arg = ExternalValue::List(
            target_segments
                .into_iter()
                .map(ExternalValue::String)
                .collect(),
        );
        let val = Self::call_bridge(entry, "bounds", clip_segments, target_arg)?;
        Ok(parse_clip_bounds(val))
    }

    /// Whether this player renders through a shared `wgpu::Device` (false when headless).
    pub fn is_wgpu(&self) -> bool {
        matches!(self.mode, RenderMode::Wgpu { .. })
    }

    /// Number of currently loaded movies.
    pub fn movie_count(&self) -> usize {
        self.movies.len()
    }

    /// All live [`MovieHandle`]s in deterministic ascending order.
    pub fn active_handles(&self) -> Vec<MovieHandle> {
        self.movies.keys().copied().collect()
    }

    /// Logical path registered for a loaded movie, if loaded.
    pub fn movie_path(&self, movie: MovieHandle) -> Option<&str> {
        self.movies.get(&movie).map(|m| m.path.as_str())
    }

    /// Whether `movie` is currently paused, or `None` if not loaded.
    pub fn is_paused(&self, movie: MovieHandle) -> Option<bool> {
        self.movies.get(&movie).map(|m| m.paused)
    }

    /// Total timeline frames stepped for `movie` (including frame 1 on load), or `None` if not loaded.
    pub fn frames_stepped(&self, movie: MovieHandle) -> Option<u64> {
        self.movies.get(&movie).map(|m| m.frames_stepped)
    }

    /// SWF header stage dimensions `(width_px, height_px)` of `movie`, or `None` if not loaded.
    pub fn movie_stage_size(&self, movie: MovieHandle) -> Option<(u32, u32)> {
        self.movies.get(&movie).map(|m| m.stage_size)
    }

    /// Process-wide unique monotonic instance ID for `movie`, or `None` if not loaded.
    pub fn movie_instance_id(&self, movie: MovieHandle) -> Option<u64> {
        self.movies.get(&movie).map(|m| m.instance_id)
    }

    /// Total files written to the shared virtual asset staging directory (for cache-reuse diagnostics).
    pub fn shared_stage_disk_writes(&self) -> u64 {
        self.shared_stage
            .as_ref()
            .map_or(0, |s| s.disk_writes())
    }

    /// Drains any queued ActionScript callbacks (`ExternalInterface`, `fscommand`, CLIK, sound) for
    /// `movie` without advancing its timeline.
    pub fn drain_callbacks(&mut self, movie: MovieHandle) -> Result<Vec<MovieCallback>, MovieError> {
        let Some(entry) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let callbacks = std::mem::take(&mut entry.callbacks.borrow_mut().pending);
        Ok(callbacks)
    }

    /// Resizes a loaded movie's viewport and (in wgpu mode) its backing texture target.
    pub fn resize(
        &mut self,
        movie: MovieHandle,
        width: u32,
        height: u32,
    ) -> Result<(), MovieError> {
        if width == 0 || height == 0 {
            return Err(MovieError::InvalidArgument {
                operation: "RuffleMoviePlayer::resize",
                reason: "viewport dimensions must be non-zero".to_string(),
            });
        }
        if let RenderMode::Wgpu { ref descriptors } = self.mode {
            let max_dim = descriptors.limits.max_texture_dimension_2d;
            if width > max_dim || height > max_dim {
                return Err(MovieError::InvalidArgument {
                    operation: "RuffleMoviePlayer::resize",
                    reason: format!(
                        "viewport size {width}x{height} exceeds max texture dimension {max_dim}"
                    ),
                });
            }
        }
        let Some(entry) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        if entry.viewport_size == (width, height) {
            return Ok(());
        }
        let mut guard = entry.player.lock().map_err(|_| {
            MovieError::Backend("Ruffle player lock poisoned".to_string())
        })?;
        guard.set_viewport_dimensions(ViewportDimensions {
            width,
            height,
            scale_factor: 1.0,
        });
        entry.viewport_size = (width, height);
        Ok(())
    }

    /// Resizes the default viewport and every currently loaded movie (write-free preflight before
    /// mutating any movie or the stored default size).
    pub fn resize_all(&mut self, width: u32, height: u32) -> Result<(), MovieError> {
        if width == 0 || height == 0 {
            return Err(MovieError::InvalidArgument {
                operation: "RuffleMoviePlayer::resize_all",
                reason: "viewport dimensions must be non-zero".to_string(),
            });
        }
        if let RenderMode::Wgpu { ref descriptors } = self.mode {
            let max_dim = descriptors.limits.max_texture_dimension_2d;
            if width > max_dim || height > max_dim {
                return Err(MovieError::InvalidArgument {
                    operation: "RuffleMoviePlayer::resize_all",
                    reason: format!(
                        "viewport size {width}x{height} exceeds max texture dimension {max_dim}"
                    ),
                });
            }
        }
        let handles = self.active_handles();
        for handle in handles {
            self.resize(handle, width, height)?;
        }
        self.default_viewport = (width, height);
        Ok(())
    }

    /// Renders `movie` into its offscreen `Rgba8Unorm` `wgpu::Texture` and returns `(texture, generation)`
    /// where `generation` increments only when the underlying `wgpu::Texture` is reallocated on resize.
    pub fn render_to_texture_with_generation(
        &mut self,
        movie: MovieHandle,
    ) -> Result<(wgpu::Texture, u64), MovieError> {
        let Some(entry) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        if !self.is_wgpu() {
            return Err(MovieError::Backend(
                "render_to_texture requires a wgpu backend; player is headless".to_string(),
            ));
        }
        let mut guard = entry.player.lock().map_err(|_| {
            MovieError::Backend("Ruffle player lock poisoned".to_string())
        })?;
        guard.render();
        let backend = <dyn Any>::downcast_ref::<WgpuRenderBackend<GpuTextureTarget>>(
            guard.renderer(),
        )
        .ok_or_else(|| {
            MovieError::Backend("unexpected renderer backend inside wgpu movie".to_string())
        })?;
        Ok((backend.target().texture(), backend.target().generation()))
    }

    /// Renders `movie` into its offscreen `Rgba8Unorm` `wgpu::Texture` and returns a handle to that
    /// texture ready to composite over the 3D scene via [`UiCompositor`].
    ///
    /// Fails cleanly on an unloaded handle or when the player was created in headless mode.
    pub fn render_to_texture(&mut self, movie: MovieHandle) -> Result<wgpu::Texture, MovieError> {
        self.render_to_texture_with_generation(movie).map(|(tex, _)| tex)
    }

    /// Returns a [`wgpu::TextureView`] of `movie`'s rendered offscreen texture (after rendering it).
    pub fn render_to_texture_view(
        &mut self,
        movie: MovieHandle,
    ) -> Result<wgpu::TextureView, MovieError> {
        let texture = self.render_to_texture(movie)?;
        Ok(texture.create_view(&wgpu::TextureViewDescriptor::default()))
    }

    fn call_bridge(
        entry: &LoadedMovie,
        op: &str,
        segments: Vec<String>,
        arg: ExternalValue,
    ) -> Result<AsValue, MovieError> {
        if !entry.callbacks.borrow().bridge_ready {
            return Ok(AsValue::Undefined);
        }
        let seg_list = ExternalValue::List(
            segments
                .into_iter()
                .map(ExternalValue::String)
                .collect(),
        );
        let mut guard = entry.player.lock().map_err(|_| {
            MovieError::Backend("Ruffle player lock poisoned".to_string())
        })?;
        let raw = guard.call_internal_interface(
            BRIDGE_CALLBACK_NAME,
            [ExternalValue::String(op.to_string()), seg_list, arg],
        );
        Ok(external_to_as_value(raw, 0))
    }
    fn load_inner(
        &mut self,
        descriptor: &MovieDescriptor,
        virtual_assets: VirtualAssetTable,
    ) -> Result<MovieHandle, MovieError> {
        // Write-free preflight: validate descriptor, virtual path, and SWF/GFX bytes before allocating.
        descriptor.validate()?;
        let virtual_path = if virtual_assets.is_empty() {
            movie_virtual_path(&descriptor.path)
                .unwrap_or_else(|_| descriptor.path.replace('\\', "/").to_ascii_lowercase())
        } else {
            movie_virtual_path(&descriptor.path)?
        };
        let import_ctx = if virtual_assets.is_empty() {
            None
        } else {
            Some((virtual_path.as_str(), &virtual_assets))
        };
        let normalized = normalize_swf_bytes_with_imports(&descriptor.bytes, import_ctx)?;

        let mut executor = NullExecutor::new();
        let (stage, navigator) = if virtual_assets.is_empty() {
            (None, NullNavigatorBackend::new())
        } else {
            let stage_arc = match self.shared_stage.as_ref() {
                Some(existing) if existing.can_reuse_for(&virtual_assets) => Arc::clone(existing),
                _ => {
                    let fresh = Arc::new(VirtualAssetStage::create_empty()?);
                    if self.shared_stage.is_none() {
                        self.shared_stage = Some(Arc::clone(&fresh));
                    }
                    fresh
                }
            };
            let movie_dir = stage_arc.ensure_staged(&virtual_assets, &virtual_path)?;
            let nav = NullNavigatorBackend::with_base_path(&movie_dir, &executor).map_err(|e| {
                MovieError::Backend(format!("failed to initialize virtual navigator backend: {e}"))
            })?;
            (Some(stage_arc), nav)
        };

        let url = format!("file:///{}", virtual_path.trim_start_matches('/'));
        let swf_movie = SwfMovieData::from_data(&normalized.bytes, url, None, None).map_err(
            |e| MovieError::Backend(format!("Ruffle refused normalized SWF: {e}")),
        )?;

        let (vp_w, vp_h) = self.default_viewport;
        let callback_state = Rc::new(RefCell::new(MovieCallbackState::default()));

        let mut builder = PlayerBuilder::new()
            .with_movie(swf_movie)
            .with_locale(DeterministicLocaleBackend::default())
            .with_navigator(navigator)
            .with_load_behavior(LoadBehavior::Blocking)
            .with_letterbox(Letterbox::Off)
            .with_scale_mode(self.default_scale_mode.to_ruffle(), false)
            .with_autoplay(true)
            .with_viewport_dimensions(vp_w, vp_h, 1.0)
            .with_external_interface(Box::new(HostExternalInterface {
                state: Rc::clone(&callback_state),
            }))
            .with_fs_commands(Box::new(HostFsCommand {
                state: Rc::clone(&callback_state),
            }));

        builder = match &self.mode {
            RenderMode::Headless => builder.with_renderer(NullRenderer::new(ViewportDimensions {
                width: vp_w,
                height: vp_h,
                scale_factor: 1.0,
            })),
            RenderMode::Wgpu { descriptors } => {
                let target = GpuTextureTarget::new(&descriptors.device, (vp_w, vp_h))?;
                let backend =
                    WgpuRenderBackend::new(Arc::clone(descriptors), target).map_err(|e| {
                        MovieError::Backend(format!("failed to create wgpu Ruffle backend: {e}"))
                    })?;
                builder.with_renderer(backend)
            }
        };

        let player = builder.build();
        {
            let mut guard = player.lock().map_err(|_| {
                MovieError::Backend("Ruffle player lock poisoned".to_string())
            })?;
            guard.set_window_mode("transparent");
        }
        // Pump `preload()` + `executor.run()` outside the mutex so every virtual `ImportAssets(2)`
        // library completes synchronously before frame 1 executes.
        for _ in 0..MAX_PRELOAD_PASSES {
            let done = {
                let mut guard = player.lock().map_err(|_| {
                    MovieError::Backend("Ruffle player lock poisoned".to_string())
                })?;
                guard.preload(&mut ExecutionLimit::none())
            };
            executor.run();
            if done {
                break;
            }
        }
        {
            let mut guard = player.lock().map_err(|_| {
                MovieError::Backend("Ruffle player lock poisoned".to_string())
            })?;
            // Step frame 1 immediately so the injected AVM1 bridge registers and initial frame
            // variables/functions become visible right after load().
            guard.run_frame();
            guard.set_is_playing(!descriptor.start_paused);
        }
        executor.run();

        let handle = MovieHandle::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).ok_or_else(|| {
            MovieError::Backend("MovieHandle counter exhausted".to_string())
        })?;
        self.movies.insert(
            handle,
            LoadedMovie {
                path: descriptor.path.clone(),
                virtual_path,
                player,
                executor,
                virtual_assets,
                _stage: stage,
                callbacks: callback_state,
                paused: descriptor.start_paused,
                frame_rate: normalized.frame_rate,
                frame_accumulator_secs: 0.0,
                frames_stepped: 1,
                viewport_size: (vp_w, vp_h),
                stage_size: (normalized.width_px, normalized.height_px),
                instance_id: NEXT_MOVIE_INSTANCE_ID.fetch_add(1, Ordering::Relaxed),
            },
        );
        Ok(handle)
    }
}

impl MoviePlayer for RuffleMoviePlayer {
    fn load(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
        let assets = self.virtual_assets.clone();
        self.load_inner(descriptor, assets)
    }

    fn close(&mut self, movie: MovieHandle, unload: bool) -> Result<(), MovieError> {
        if !self.movies.contains_key(&movie) {
            return Err(MovieError::InvalidMovie(movie));
        }
        if unload {
            self.movies.remove(&movie);
        } else if let Some(entry) = self.movies.get_mut(&movie) {
            let mut guard = entry.player.lock().map_err(|_| {
                MovieError::Backend("Ruffle player lock poisoned".to_string())
            })?;
            guard.set_is_playing(false);
            entry.paused = true;
        }
        Ok(())
    }

    fn set_paused(&mut self, movie: MovieHandle, paused: bool) -> Result<(), MovieError> {
        let Some(entry) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let mut guard = entry.player.lock().map_err(|_| {
            MovieError::Backend("Ruffle player lock poisoned".to_string())
        })?;
        guard.set_is_playing(!paused);
        entry.paused = paused;
        Ok(())
    }

    fn is_loaded(&self, movie: MovieHandle) -> bool {
        self.movies.contains_key(&movie)
    }

    fn get_variable(&mut self, movie: MovieHandle, path: &str) -> Result<AsValue, MovieError> {
        let segments = parse_dotted_path(path, "RuffleMoviePlayer::get_variable")?;
        let Some(entry) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        Self::call_bridge(entry, "get", segments, ExternalValue::Undefined)
    }

    fn set_variable(
        &mut self,
        movie: MovieHandle,
        path: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        let segments = parse_dotted_path(path, "RuffleMoviePlayer::set_variable")?;
        let ext_val = as_value_to_external(&value, "RuffleMoviePlayer::set_variable", 0)?;
        let Some(entry) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let _ = Self::call_bridge(entry, "set", segments, ext_val)?;
        Ok(())
    }

    fn invoke(
        &mut self,
        movie: MovieHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        let segments = parse_dotted_path(method, "RuffleMoviePlayer::invoke")?;
        let mut ext_args = Vec::with_capacity(args.len());
        for arg in args {
            ext_args.push(as_value_to_external(arg, "RuffleMoviePlayer::invoke", 0)?);
        }
        let Some(entry) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        // Rewrite virtual URLs passed to `loadMovie(url)` (or Scaleform `/ package/...` paths passed
        // to methods like `inventory.SetPortrait` / `skills.SetCharacter` that forward directly to
        // internal AVM1 `loadMovie`) to canonical relative paths inside the movie's virtual asset sandbox.
        let is_load_movie = segments
            .last()
            .is_some_and(|s| s.eq_ignore_ascii_case("loadmovie"));
        if !entry.virtual_assets.is_empty() {
            if is_load_movie {
                if let Some(ExternalValue::String(raw_url)) = ext_args.first_mut() {
                    if let Ok((target_key, _)) =
                        entry.virtual_assets.resolve_bytes(&entry.virtual_path, raw_url)
                    {
                        *raw_url =
                            VirtualAssetTable::relative_url_from(&entry.virtual_path, target_key);
                    } else {
                        *raw_url = MISSING_VIRTUAL_ASSET_SENTINEL.to_string();
                    }
                }
            } else {
                for arg in &mut ext_args {
                    if let ExternalValue::String(raw_url) = arg {
                        let lower = raw_url.trim().to_ascii_lowercase();
                        if lower.starts_with("/ package/")
                            || lower.starts_with("/package/")
                            || lower.starts_with("/%20package/")
                        {
                            if let Ok((target_key, _)) =
                                entry.virtual_assets.resolve_bytes(&entry.virtual_path, raw_url)
                            {
                                *raw_url = VirtualAssetTable::relative_url_from(
                                    &entry.virtual_path,
                                    target_key,
                                );
                            } else {
                                *raw_url = MISSING_VIRTUAL_ASSET_SENTINEL.to_string();
                            }
                        }
                    }
                }
            }
        }
        let res = Self::call_bridge(entry, "invoke", segments, ExternalValue::List(ext_args))?;
        // Pump any async fetch spawned by `loadMovie` immediately (outside the player lock).
        entry.executor.run();
        Ok(res)
    }

    fn advance(
        &mut self,
        movie: MovieHandle,
        delta_seconds: f32,
    ) -> Result<AdvanceReport, MovieError> {
        if !delta_seconds.is_finite() || delta_seconds < 0.0 {
            return Err(MovieError::InvalidArgument {
                operation: "RuffleMoviePlayer::advance",
                reason: "delta_seconds must be finite and non-negative".to_string(),
            });
        }
        let Some(entry) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };

        if !entry.paused && delta_seconds > 0.0 {
            let dt = f64::from(delta_seconds);
            let frame_duration = 1.0 / entry.frame_rate;
            entry.frame_accumulator_secs += dt;

            let mut steps = 0u32;
            {
                let mut guard = entry.player.lock().map_err(|_| {
                    MovieError::Backend("Ruffle player lock poisoned".to_string())
                })?;

                while steps < MAX_FRAMES_PER_ADVANCE && entry.frame_accumulator_secs >= frame_duration
                {
                    guard.run_frame();
                    entry.frame_accumulator_secs -= frame_duration;
                    entry.frames_stepped = entry.frames_stepped.saturating_add(1);
                    steps += 1;
                }
                if entry.frame_accumulator_secs >= frame_duration {
                    // Drop excess accumulator after a stall instead of fast-forwarding unboundedly.
                    entry.frame_accumulator_secs = 0.0;
                }
                guard.update_timers(FloatDuration::from_secs(dt));
            }
        }
        entry.executor.run();

        let callbacks = std::mem::take(&mut entry.callbacks.borrow_mut().pending);
        Ok(AdvanceReport::new(callbacks))
    }
}

// ------------------------------------------------------------------------------------------------ WGSL UI compositor

fn parse_clip_bounds(val: AsValue) -> Option<ClipBounds> {
    let AsValue::Record(fields) = val else {
        return None;
    };
    let num = |k: &str| match fields.get(k) {
        Some(AsValue::Number(n)) if n.is_finite() => Some(*n),
        _ => None,
    };
    let (Some(x_min), Some(y_min), Some(x_max), Some(y_max)) =
        (num("xMin"), num("yMin"), num("xMax"), num("yMax"))
    else {
        return None;
    };
    let bounds = ClipBounds {
        x_min,
        y_min,
        x_max,
        y_max,
    };
    bounds.is_valid().then_some(bounds)
}

const TILTED_COMPOSITOR_SHADER: &str = r#"
struct TiltUniform {
    // .x = origin_x, .y = origin_y, .z = stage_w, .w = stage_h
    origin_stage: vec4<f32>,
    // .x = sin(y_rot), .y = cos(y_rot), .z = focal_length, .w = right_fade_enabled (1.0 or 0.0)
    rot_focal: vec4<f32>,
    // .x = sin(x_rot), .y = cos(x_rot), .z = scale, .w = alpha (0.0..=1.0)
    pitch_scale_alpha: vec4<f32>,
};

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var ui_texture: texture_2d<f32>;
@group(0) @binding(1) var ui_sampler: sampler;
@group(0) @binding(2) var<uniform> tilt: TiltUniform;

@vertex
fn vs_tilted(@builtin(vertex_index) idx: u32) -> VertexOut {
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let uv = uvs[idx];
    let ox = tilt.origin_stage.x;
    let oy = tilt.origin_stage.y;
    let stage_w = tilt.origin_stage.z;
    let stage_h = tilt.origin_stage.w;
    let x = uv.x * stage_w;
    let y = uv.y * stage_h;
    let scale = tilt.pitch_scale_alpha.z;
    let dx = (x - ox) * scale;
    let dy = (y - oy) * scale;

    let sin_y = tilt.rot_focal.x;
    let cos_y = tilt.rot_focal.y;
    let f = tilt.rot_focal.z;
    let sin_x = tilt.pitch_scale_alpha.x;
    let cos_x = tilt.pitch_scale_alpha.y;

    let rx = dx * cos_y;
    let rz = dx * sin_y;
    let px = rx;
    let py = dy * cos_x - rz * sin_x;
    let pz = dy * sin_x + rz * cos_x;

    let w_persp = max(0.05, 1.0 + pz / f);
    let x_num = ox * w_persp + px;
    let y_num = oy * w_persp + py;
    let clip_x = (x_num / stage_w) * 2.0 - w_persp;
    let clip_y = w_persp - (y_num / stage_h) * 2.0;

    var out: VertexOut;
    out.position = vec4<f32>(clip_x, clip_y, 0.0, w_persp);
    out.uv = uv;
    return out;
}

fn right_edge_fade(uv_x: f32) -> f32 {
    if (tilt.rot_focal.w < 0.5) {
        return 1.0;
    }
    // Matches tools/hud_overlay/inventory.html:11-12 linear fade from 73% to 77% across the stage
    // so 3rd-person Maya stands cleanly on the right in normal Inventory (disabled in Compare/Inspect).
    return clamp((0.77 - uv_x) / (0.77 - 0.73), 0.0, 1.0);
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@fragment
fn fs_srgb_target(in: VertexOut) -> @location(0) vec4<f32> {
    let opacity = clamp(tilt.pitch_scale_alpha.w, 0.0, 1.0) * right_edge_fade(in.uv.x);
    return textureSample(ui_texture, ui_sampler, in.uv) * opacity;
}

@fragment
fn fs_linear_target(in: VertexOut) -> @location(0) vec4<f32> {
    let opacity = clamp(tilt.pitch_scale_alpha.w, 0.0, 1.0) * right_edge_fade(in.uv.x);
    let tex = textureSample(ui_texture, ui_sampler, in.uv);
    let alpha = clamp(tex.a, 0.0, 1.0);
    if (alpha <= 0.0001) {
        let add_lin = vec3<f32>(
            srgb_channel_to_linear(max(tex.r, 0.0)),
            srgb_channel_to_linear(max(tex.g, 0.0)),
            srgb_channel_to_linear(max(tex.b, 0.0)),
        );
        return vec4<f32>(add_lin * opacity, 0.0);
    }
    let base_srgb = min(max(tex.rgb, vec3<f32>(0.0)), vec3<f32>(alpha));
    let extra_srgb = max(tex.rgb - vec3<f32>(alpha), vec3<f32>(0.0));
    let straight = clamp(base_srgb / alpha, vec3<f32>(0.0), vec3<f32>(1.0));
    let lin_base = vec3<f32>(
        srgb_channel_to_linear(straight.r),
        srgb_channel_to_linear(straight.g),
        srgb_channel_to_linear(straight.b),
    ) * alpha;
    let lin_extra = vec3<f32>(
        srgb_channel_to_linear(extra_srgb.r),
        srgb_channel_to_linear(extra_srgb.g),
        srgb_channel_to_linear(extra_srgb.b),
    );
    return vec4<f32>((lin_base + lin_extra) * opacity, alpha * opacity);
}
"#;

fn encode_tilt_uniform_bytes(tilt: Menu3dTilt, right_fade_enabled: bool) -> [u8; 48] {
    let y_deg = if tilt.y_rotation_deg.is_finite() {
        tilt.y_rotation_deg
    } else {
        0.0
    };
    let x_deg = if tilt.x_rotation_deg.is_finite() {
        tilt.x_rotation_deg
    } else {
        0.0
    };
    let ox = if tilt.origin_x.is_finite() {
        tilt.origin_x
    } else {
        MENU_3D_STAGE_WIDTH * 0.5
    };
    let oy = if tilt.origin_y.is_finite() {
        tilt.origin_y
    } else {
        MENU_3D_STAGE_HEIGHT * 0.5
    };
    let focal = if tilt.focal_length.is_finite() && tilt.focal_length > 1.0 {
        tilt.focal_length
    } else {
        DEFAULT_MENU_3D_FOCAL_LENGTH
    };
    let scale = if tilt.scale.is_finite() && tilt.scale > 0.0 {
        tilt.scale
    } else {
        1.0
    };
    let alpha = if tilt.alpha.is_finite() {
        tilt.alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let rad_y = f64::from(y_deg).to_radians();
    let rad_x = f64::from(x_deg).to_radians();
    let vals: [f32; 12] = [
        ox,
        oy,
        MENU_3D_STAGE_WIDTH,
        MENU_3D_STAGE_HEIGHT,
        sin_f64(rad_y) as f32,
        cos_f64(rad_y) as f32,
        focal,
        if right_fade_enabled { 1.0 } else { 0.0 },
        sin_f64(rad_x) as f32,
        cos_f64(rad_x) as f32,
        scale,
        alpha,
    ];
    let mut out = [0u8; 48];
    for (i, v) in vals.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

const COMPOSITOR_SHADER: &str = r#"
struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var ui_texture: texture_2d<f32>;
@group(0) @binding(1) var ui_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
    // Fullscreen triangle covering clip space [-1, 1] x [-1, 1] with top-left UV (0, 0).
    let x = f32((idx << 1u) & 2u);
    let y = f32(idx & 2u);
    var out: VertexOut;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@fragment
fn fs_srgb_target(in: VertexOut) -> @location(0) vec4<f32> {
    // Ruffle renders sRGB-encoded premultiplied RGBA into Rgba8Unorm.
    return textureSample(ui_texture, ui_sampler, in.uv);
}

@fragment
fn fs_linear_target(in: VertexOut) -> @location(0) vec4<f32> {
    // Target is sRGB (hardware encodes linear -> sRGB on write). Unpremultiply sRGB, convert to
    // linear, then re-premultiply for PREMULTIPLIED_ALPHA_BLENDING while preserving any additive
    // glow component (where tex.rgb > tex.a or tex.a == 0 with non-zero rgb).
    let tex = textureSample(ui_texture, ui_sampler, in.uv);
    let alpha = clamp(tex.a, 0.0, 1.0);
    if (alpha <= 0.0001) {
        let add_lin = vec3<f32>(
            srgb_channel_to_linear(max(tex.r, 0.0)),
            srgb_channel_to_linear(max(tex.g, 0.0)),
            srgb_channel_to_linear(max(tex.b, 0.0)),
        );
        return vec4<f32>(add_lin, 0.0);
    }
    let base_srgb = min(max(tex.rgb, vec3<f32>(0.0)), vec3<f32>(alpha));
    let extra_srgb = max(tex.rgb - vec3<f32>(alpha), vec3<f32>(0.0));
    let straight = clamp(base_srgb / alpha, vec3<f32>(0.0), vec3<f32>(1.0));
    let lin_base = vec3<f32>(
        srgb_channel_to_linear(straight.r),
        srgb_channel_to_linear(straight.g),
        srgb_channel_to_linear(straight.b),
    ) * alpha;
    let lin_extra = vec3<f32>(
        srgb_channel_to_linear(extra_srgb.r),
        srgb_channel_to_linear(extra_srgb.g),
        srgb_channel_to_linear(extra_srgb.b),
    );
    return vec4<f32>(lin_base + lin_extra, alpha);
}
"#;

/// Packed uniform byte size for `HUD_WARP_COMPOSITOR_SHADER`:
/// `meta: vec4<u32>` (16 bytes) + `MAX_HUD_WARP_REGIONS` (8) * 4 `vec4<f32>` (64 bytes each) = 528 bytes.
const HUD_WARP_UNIFORM_BYTES: usize = 16 + MAX_HUD_WARP_REGIONS * 64;

/// Multi-region 3x3 homography perspective warp compositor shader for BL2's Scaleform gameplay HUD
/// (lane UI-PARITY-C; AI-assisted (Antigravity / Gemini 4 Neon); exact homography model from
/// `docs/verification/HUD_PARITY.md` & `tools/hud_overlay/hud_warp.js`).
///
/// Resolution-independent in normalized UV `[0, 1] x [0, 1]` space:
/// - Automatically applies an exact 2x2 subpixel grid (`+-0.25` output px) when the source UI texture
///   is 2x supersampled relative to the target swapchain (`HUD_PARITY.md`), and a single linear tap at 1x.
/// - For each active region, inverse-maps output UV through `back_uv`, samples with clamped-to-region
///   linear filtering and smooth 1px edge anti-aliasing, and suppresses the unwarped flat copy inside
///   each region's original source rect so no ghost double-image ever appears.
const HUD_WARP_COMPOSITOR_SHADER: &str = r#"
const MAX_HUD_WARP_REGIONS: u32 = 8u;

struct HudWarpRegionUniform {
    back_row0: vec4<f32>,
    back_row1: vec4<f32>,
    back_row2: vec4<f32>,
    src_uv_rect: vec4<f32>,
};

struct HudWarpUniform {
    counts: vec4<u32>,
    regions: array<HudWarpRegionUniform, 8>,
};

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var ui_texture: texture_2d<f32>;
@group(0) @binding(1) var ui_sampler: sampler;
@group(0) @binding(2) var<uniform> hud_warp: HudWarpUniform;

@vertex
fn vs_hud_warp(@builtin(vertex_index) idx: u32) -> VertexOut {
    let x = f32((idx << 1u) & 2u);
    let y = f32(idx & 2u);
    var out: VertexOut;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn premul_srgb_to_linear(tex: vec4<f32>) -> vec4<f32> {
    let alpha = clamp(tex.a, 0.0, 1.0);
    if (alpha <= 0.0001) {
        let add_lin = vec3<f32>(
            srgb_channel_to_linear(max(tex.r, 0.0)),
            srgb_channel_to_linear(max(tex.g, 0.0)),
            srgb_channel_to_linear(max(tex.b, 0.0)),
        );
        return vec4<f32>(add_lin, 0.0);
    }
    let base_srgb = min(max(tex.rgb, vec3<f32>(0.0)), vec3<f32>(alpha));
    let extra_srgb = max(tex.rgb - vec3<f32>(alpha), vec3<f32>(0.0));
    let straight = clamp(base_srgb / alpha, vec3<f32>(0.0), vec3<f32>(1.0));
    let lin_base = vec3<f32>(
        srgb_channel_to_linear(straight.r),
        srgb_channel_to_linear(straight.g),
        srgb_channel_to_linear(straight.b),
    ) * alpha;
    let lin_extra = vec3<f32>(
        srgb_channel_to_linear(extra_srgb.r),
        srgb_channel_to_linear(extra_srgb.g),
        srgb_channel_to_linear(extra_srgb.b),
    );
    return vec4<f32>(lin_base + lin_extra, alpha);
}

fn eval_hud_warp_sample(uv: vec2<f32>, texel: vec2<f32>, pixel_uv: vec2<f32>) -> vec4<f32> {
    let count = min(hud_warp.counts.x, MAX_HUD_WARP_REGIONS);
    var in_any_source = false;
    for (var k: u32 = 0u; k < count; k = k + 1u) {
        let rect = hud_warp.regions[k].src_uv_rect;
        if (uv.x >= rect.x && uv.x < rect.z && uv.y >= rect.y && uv.y < rect.w) {
            in_any_source = true;
            break;
        }
    }

    var out_color = vec4<f32>(0.0);
    if (!in_any_source && uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0) {
        out_color = textureSampleLevel(ui_texture, ui_sampler, uv, 0.0);
    }

    let feather = max(pixel_uv, texel);
    let half_texel = texel * 0.5;
    let p = vec3<f32>(uv, 1.0);

    for (var k: u32 = 0u; k < count; k = k + 1u) {
        let reg = hud_warp.regions[k];
        let hz = dot(reg.back_row2.xyz, p);
        if (hz <= 0.0001) {
            continue;
        }
        let src_uv = vec2<f32>(
            dot(reg.back_row0.xyz, p) / hz,
            dot(reg.back_row1.xyz, p) / hz,
        );
        let rect = reg.src_uv_rect;
        if (src_uv.x < rect.x || src_uv.x >= rect.z || src_uv.y < rect.y || src_uv.y >= rect.w) {
            continue;
        }
        // CPU-precomputed 4-bit same-plane sibling presence mask packed in `back_row0.w`:
        // bit 0 = has_top, bit 1 = has_bot, bit 2 = has_left, bit 3 = has_right.
        let neighbor_mask = u32(reg.back_row0.w + 0.5);
        let has_top = (neighbor_mask & 1u) != 0u;
        let has_bot = (neighbor_mask & 2u) != 0u;
        let has_left = (neighbor_mask & 4u) != 0u;
        let has_right = (neighbor_mask & 8u) != 0u;

        let dx_l = select(src_uv.x - rect.x, 1.0, has_left);
        let dx_r = select(rect.z - src_uv.x, 1.0, has_right);
        let dy_t = select(src_uv.y - rect.y, 1.0, has_top);
        let dy_b = select(rect.w - src_uv.y, 1.0, has_bot);
        let dx = min(dx_l, dx_r);
        let dy = min(dy_t, dy_b);
        let coverage = smoothstep(0.0, feather.x, dx) * smoothstep(0.0, feather.y, dy);
        if (coverage <= 0.0) {
            continue;
        }
        let mid_uv = (rect.xy + rect.zw) * 0.5;
        let min_uv = vec2<f32>(
            select(min(rect.x + half_texel.x, mid_uv.x), rect.x, has_left),
            select(min(rect.y + half_texel.y, mid_uv.y), rect.y, has_top),
        );
        let max_uv = vec2<f32>(
            select(max(rect.z - half_texel.x, mid_uv.x), rect.z, has_right),
            select(max(rect.w - half_texel.y, mid_uv.y), rect.w, has_bot),
        );
        let clamped_uv = clamp(src_uv, min_uv, max_uv);
        let w_sample = textureSampleLevel(ui_texture, ui_sampler, clamped_uv, 0.0) * coverage;
        out_color = w_sample + out_color * (1.0 - clamp(w_sample.a, 0.0, 1.0));
    }
    return out_color;
}

fn eval_hud_warp(in_uv: vec2<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>) -> vec4<f32> {
    let tex_dims = max(vec2<f32>(textureDimensions(ui_texture)), vec2<f32>(1.0));
    let texel = vec2<f32>(1.0) / tex_dims;
    let pixel_uv = max(vec2<f32>(abs(duv_dx.x), abs(duv_dy.y)), texel);
    let ss_ratio = max(abs(duv_dx.x) * tex_dims.x, abs(duv_dy.y) * tex_dims.y);
    if (ss_ratio > 1.35) {
        let o0 = in_uv - 0.25 * duv_dx - 0.25 * duv_dy;
        let o1 = in_uv + 0.25 * duv_dx - 0.25 * duv_dy;
        let o2 = in_uv - 0.25 * duv_dx + 0.25 * duv_dy;
        let o3 = in_uv + 0.25 * duv_dx + 0.25 * duv_dy;
        let sub_px = pixel_uv * 0.5;
        return 0.25 * (
            eval_hud_warp_sample(o0, texel, sub_px) +
            eval_hud_warp_sample(o1, texel, sub_px) +
            eval_hud_warp_sample(o2, texel, sub_px) +
            eval_hud_warp_sample(o3, texel, sub_px)
        );
    }
    return eval_hud_warp_sample(in_uv, texel, pixel_uv);
}

@fragment
fn fs_srgb_target(in: VertexOut) -> @location(0) vec4<f32> {
    let duv_dx = dpdx(in.uv);
    let duv_dy = dpdy(in.uv);
    return eval_hud_warp(in.uv, duv_dx, duv_dy);
}

@fragment
fn fs_linear_target(in: VertexOut) -> @location(0) vec4<f32> {
    let duv_dx = dpdx(in.uv);
    let duv_dy = dpdy(in.uv);
    let srgb_premul = eval_hud_warp(in.uv, duv_dx, duv_dy);
    return premul_srgb_to_linear(srgb_premul);
}
"#;

fn hud_warp_regions_same_plane(a: &CompiledHudWarpRegion, b: &CompiledHudWarpRegion) -> bool {
    const PLANE_EPS: f64 = 1.0e-5;
    (0..9).all(|i| (a.back_uv[i] - b.back_uv[i]).abs() < PLANE_EPS)
}

/// Computes the 4-bit same-plane sibling presence mask for region `idx` (`bit 0 = has_top`,
/// `bit 1 = has_bot`, `bit 2 = has_left`, `bit 3 = has_right`) so `HUD_WARP_COMPOSITOR_SHADER`
/// avoids an `O(N^2)` nested sibling scan per fragment.
fn hud_warp_region_neighbor_mask(regions: &[CompiledHudWarpRegion], idx: usize) -> u32 {
    const EDGE_EPS: f32 = 1.0e-4;
    let Some(cur) = regions.get(idx) else {
        return 0;
    };
    let r = cur.src_uv_rect;
    let mut mask = 0u32;
    for (j, other) in regions.iter().enumerate() {
        if j == idx || !hud_warp_regions_same_plane(cur, other) {
            continue;
        }
        let o = other.src_uv_rect;
        let x_overlap = o[0] < r[2] - EDGE_EPS && o[2] > r[0] + EDGE_EPS;
        let y_overlap = o[1] < r[3] - EDGE_EPS && o[3] > r[1] + EDGE_EPS;
        if x_overlap && o[1] < r[1] && o[3] >= r[1] - EDGE_EPS {
            mask |= 1;
        }
        if x_overlap && o[3] > r[3] && o[1] <= r[3] + EDGE_EPS {
            mask |= 2;
        }
        if y_overlap && o[0] < r[0] && o[2] >= r[0] - EDGE_EPS {
            mask |= 4;
        }
        if y_overlap && o[2] > r[2] && o[0] <= r[2] + EDGE_EPS {
            mask |= 8;
        }
    }
    mask
}

fn encode_hud_warp_uniform_bytes(warp: &Hud3dWarp) -> [u8; HUD_WARP_UNIFORM_BYTES] {
    let mut out = [0u8; HUD_WARP_UNIFORM_BYTES];
    let count = warp.regions.len().min(MAX_HUD_WARP_REGIONS);
    let active = &warp.regions[..count];
    out[0..4].copy_from_slice(&(count as u32).to_le_bytes());
    let finite_or_zero = |v: f32| if v.is_finite() { v } else { 0.0 };
    for (idx, compiled) in active.iter().enumerate() {
        let base = 16 + idx * 64;
        let b = compiled.back_uv;
        let r = compiled.src_uv_rect;
        let neighbor_mask = hud_warp_region_neighbor_mask(active, idx) as f32;
        let vals: [f32; 16] = [
            finite_or_zero(b[0] as f32),
            finite_or_zero(b[1] as f32),
            finite_or_zero(b[2] as f32),
            neighbor_mask,
            finite_or_zero(b[3] as f32),
            finite_or_zero(b[4] as f32),
            finite_or_zero(b[5] as f32),
            0.0,
            finite_or_zero(b[6] as f32),
            finite_or_zero(b[7] as f32),
            finite_or_zero(b[8] as f32),
            0.0,
            finite_or_zero(r[0]),
            finite_or_zero(r[1]),
            finite_or_zero(r[2]),
            finite_or_zero(r[3]),
        ];
        for (i, v) in vals.iter().enumerate() {
            let off = base + i * 4;
            if let Some(slot) = out.get_mut(off..off + 4) {
                slot.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

/// One pre-built cached UI compositor draw reference with an optional target-pixel scissor
/// rectangle `[x, y, width, height]` (lane POLISH-UI, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host compositor helper).
#[derive(Clone, Copy)]
pub struct CachedLayerRef<'a> {
    pub bind_group: &'a wgpu::BindGroup,
    pub is_tilted: bool,
    pub scissor_rect: Option<[u32; 4]>,
}

impl<'a> CachedLayerRef<'a> {
    /// Creates an unclipped cached layer reference (`scissor_rect = None`).
    pub const fn new(bind_group: &'a wgpu::BindGroup, is_tilted: bool) -> Self {
        Self {
            bind_group,
            is_tilted,
            scissor_rect: None,
        }
    }

    /// Attaches an optional target-pixel scissor rectangle `[x, y, width, height]`.
    pub const fn with_scissor_rect(mut self, scissor_rect: Option<[u32; 4]>) -> Self {
        self.scissor_rect = scissor_rect;
        self
    }
}

/// Clamps a requested scissor rectangle `[x, y, width, height]` to `target_size = (w, h)`.
/// Returns `None` if the target or clamped rectangle is empty (`w == 0` or `h == 0`).
pub fn clamp_scissor_rect(rect: [u32; 4], target_size: (u32, u32)) -> Option<[u32; 4]> {
    let (tw, th) = target_size;
    if tw == 0 || th == 0 {
        return None;
    }
    let cx = rect[0].min(tw);
    let cy = rect[1].min(th);
    let cw = rect[2].min(tw.saturating_sub(cx));
    let ch = rect[3].min(th.saturating_sub(cy));
    if cw == 0 || ch == 0 {
        None
    } else {
        Some([cx, cy, cw, ch])
    }
}

/// Returns the non-sRGB companion texture format for an sRGB render target (`Bgra8UnormSrgb ->
/// Bgra8Unorm`, `Rgba8UnormSrgb -> Rgba8Unorm`, or `format.remove_srgb_suffix()` for any other
/// sRGB format), leaving already non-sRGB formats unchanged.
///
/// Used so `UiCompositor` composites BL2 Scaleform UI directly in sRGB space
/// (`D3DRS_SRGBWRITEENABLE = FALSE`), matching live-confirmed `ORACLE-LIVE-3`
/// (`WillowHUDGFxMovie_4.bEnableGammaCorrection = False`, `hud_over_bright.png` `p5 = 10.9` /
/// `ref_01.png` `p5 = 13.8`).
pub fn non_srgb_companion_format(format: wgpu::TextureFormat) -> wgpu::TextureFormat {
    match format {
        wgpu::TextureFormat::Bgra8UnormSrgb => wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8UnormSrgb => wgpu::TextureFormat::Rgba8Unorm,
        other => other.remove_srgb_suffix(),
    }
}

/// Attempts to create a non-sRGB [`wgpu::TextureView`] (`Bgra8Unorm` / `Rgba8Unorm`) aliasing an
/// sRGB `texture` whose `view_formats` includes its non-sRGB companion.
///
/// Returns `None` without leaking any uncaptured wgpu validation error when `texture` is already
/// non-sRGB (caller can draw onto its default view directly) or when `texture` was created
/// without the companion format in `view_formats`.
pub fn try_create_non_srgb_view_for_texture(
    device: &wgpu::Device,
    texture: &wgpu::Texture,
) -> Option<wgpu::TextureView> {
    let format = texture.format();
    if !format.is_srgb() {
        return None;
    }
    let companion = non_srgb_companion_format(format);
    if companion == format {
        return None;
    }
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("ow-host ui non-srgb view"),
        format: Some(companion),
        ..Default::default()
    });
    match crate::executor::block_on(scope.pop()) {
        None => Some(view),
        Some(_) => None,
    }
}

/// Attempts to create a non-sRGB [`wgpu::TextureView`] aliasing `target`'s backing texture when
/// `target` is an sRGB render target configured with its non-sRGB companion in `view_formats`.
pub fn try_create_non_srgb_view(
    device: &wgpu::Device,
    target: &wgpu::TextureView,
) -> Option<wgpu::TextureView> {
    try_create_non_srgb_view_for_texture(device, target.texture())
}

const SRGB_BRIDGE_BLIT_SHADER: &str = r#"
@group(0) @binding(0) var blit_tex: texture_2d<f32>;

@vertex
fn vs_blit(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(pos[idx], 0.0, 1.0);
}

@fragment
fn fs_blit(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(blit_tex, vec2<i32>(frag_coord.xy), 0);
}
"#;

struct CompositorPipelines {
    pipeline: wgpu::RenderPipeline,
    tilted_pipeline: wgpu::RenderPipeline,
    hud_warp_pipeline: wgpu::RenderPipeline,
}

impl CompositorPipelines {
    fn build(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        shader: &wgpu::ShaderModule,
        pipeline_layout: &wgpu::PipelineLayout,
        tilted_shader: &wgpu::ShaderModule,
        tilted_pipeline_layout: &wgpu::PipelineLayout,
        hud_warp_shader: &wgpu::ShaderModule,
        hud_warp_pipeline_layout: &wgpu::PipelineLayout,
    ) -> Self {
        let fragment_entry = if target_format.is_srgb() {
            "fs_linear_target"
        } else {
            "fs_srgb_target"
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host ui compositor"),
            layout: Some(pipeline_layout),
            vertex: wgpu::VertexState {
                module: shader,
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
                module: shader,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let tilted_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host ui compositor tilted"),
            layout: Some(tilted_pipeline_layout),
            vertex: wgpu::VertexState {
                module: tilted_shader,
                entry_point: Some("vs_tilted"),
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
                module: tilted_shader,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let hud_warp_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host ui compositor hud warp"),
            layout: Some(hud_warp_pipeline_layout),
            vertex: wgpu::VertexState {
                module: hud_warp_shader,
                entry_point: Some("vs_hud_warp"),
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
                module: hud_warp_shader,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            tilted_pipeline,
            hud_warp_pipeline,
        }
    }
}

struct SrgbBridgeScratch {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    non_srgb_view: wgpu::TextureView,
    srgb_bind_group: wgpu::BindGroup,
}

struct DirectSrgbCompositor {
    format: wgpu::TextureFormat,
    pipelines: CompositorPipelines,
    blit_pipeline: wgpu::RenderPipeline,
    blit_bind_group_layout: wgpu::BindGroupLayout,
    bridge_scratch: Mutex<Option<SrgbBridgeScratch>>,
}

/// Fullscreen premultiplied-alpha compositor for blitting Ruffle UI movie textures over `ow-host`'s
/// 3D scene target in a single render pass (`LoadOp::Load`, no depth attachment).
///
/// Supports flat fullscreen layers ([`Self::encode`], [`Self::encode_many`]), optional 3D ECHO
/// perspective-tilted menu planes ([`Self::encode_with_tilt`], [`Self::encode_many_with_tilts`]),
/// and multi-region 3x3 homography gameplay HUD perspective warping ([`Self::encode_hud_warped`]).
///
/// When targeting an sRGB surface/offscreen format (`Bgra8UnormSrgb` / `Rgba8UnormSrgb`), the
/// compositor prefers blending directly in sRGB space onto a non-sRGB companion `TextureView`
/// (`Bgra8Unorm` / `Rgba8Unorm`) via `fs_srgb_target` + `PREMULTIPLIED_ALPHA_BLENDING` (matching
/// BL2's `bEnableGammaCorrection = False` / `D3DRS_SRGBWRITEENABLE = FALSE`, confirmed in
/// `ORACLE-LIVE-3`), bridging via a scratch copy for `COPY_SRC` offscreen capture targets lacking
/// `view_formats`, and falling back gracefully to legacy `fs_linear_target` otherwise.
pub struct UiCompositor {
    device: wgpu::Device,
    pipelines: CompositorPipelines,
    srgb_direct: Option<DirectSrgbCompositor>,
    bind_group_layout: wgpu::BindGroupLayout,
    tilted_bind_group_layout: wgpu::BindGroupLayout,
    tilt_uniform: wgpu::Buffer,
    last_tilt_bytes: Option<[u8; 48]>,
    secondary_tilt_uniform: wgpu::Buffer,
    last_secondary_tilt_bytes: Option<[u8; 48]>,
    hud_warp_bind_group_layout: wgpu::BindGroupLayout,
    hud_warp_uniform: wgpu::Buffer,
    last_hud_warp_bytes: Option<[u8; HUD_WARP_UNIFORM_BYTES]>,
    sampler: wgpu::Sampler,
    target_format: wgpu::TextureFormat,
}

impl UiCompositor {
    /// Builds the compositor pipeline targeting `target_format` (handles both sRGB and non-sRGB
    /// targets, preferring direct non-sRGB sRGB-space blending whenever the target texture allows
    /// a non-sRGB view or `COPY_SRC` bridge).
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host ui compositor shader"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITOR_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ow-host ui compositor layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host ui compositor pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let tilted_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host ui compositor tilted shader"),
            source: wgpu::ShaderSource::Wgsl(TILTED_COMPOSITOR_SHADER.into()),
        });
        let tilted_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("ow-host ui compositor tilted layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZeroU64::new(48),
                        },
                        count: None,
                    },
                ],
            });
        let tilted_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("ow-host ui compositor tilted pipeline layout"),
                bind_group_layouts: &[Some(&tilted_bind_group_layout)],
                immediate_size: 0,
            });
        let initial_tilt = encode_tilt_uniform_bytes(Menu3dTilt::identity(), false);
        let tilt_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host ui menu3d tilt uniform"),
            size: initial_tilt.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        if let Ok(mut mapped) = tilt_uniform.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&initial_tilt);
        }
        tilt_uniform.unmap();
        let secondary_tilt_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host ui menu3d secondary tilt uniform"),
            size: initial_tilt.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        if let Ok(mut mapped) = secondary_tilt_uniform.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&initial_tilt);
        }
        secondary_tilt_uniform.unmap();
        let hud_warp_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host ui compositor hud warp shader"),
            source: wgpu::ShaderSource::Wgsl(HUD_WARP_COMPOSITOR_SHADER.into()),
        });
        let hud_warp_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("ow-host ui compositor hud warp layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZeroU64::new(
                                HUD_WARP_UNIFORM_BYTES as u64,
                            ),
                        },
                        count: None,
                    },
                ],
            });
        let hud_warp_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("ow-host ui compositor hud warp pipeline layout"),
                bind_group_layouts: &[Some(&hud_warp_bind_group_layout)],
                immediate_size: 0,
            });
        let pipelines = CompositorPipelines::build(
            device,
            target_format,
            &shader,
            &pipeline_layout,
            &tilted_shader,
            &tilted_pipeline_layout,
            &hud_warp_shader,
            &hud_warp_pipeline_layout,
        );
        let companion = non_srgb_companion_format(target_format);
        let srgb_direct = if target_format.is_srgb() && companion != target_format {
            let direct_pipelines = CompositorPipelines::build(
                device,
                companion,
                &shader,
                &pipeline_layout,
                &tilted_shader,
                &tilted_pipeline_layout,
                &hud_warp_shader,
                &hud_warp_pipeline_layout,
            );
            let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("ow-host ui srgb bridge blit shader"),
                source: wgpu::ShaderSource::Wgsl(SRGB_BRIDGE_BLIT_SHADER.into()),
            });
            let blit_bind_group_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("ow-host ui srgb bridge blit layout"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    }],
                });
            let blit_pipeline_layout =
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("ow-host ui srgb bridge blit pipeline layout"),
                    bind_group_layouts: &[Some(&blit_bind_group_layout)],
                    immediate_size: 0,
                });
            let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ow-host ui srgb bridge blit"),
                layout: Some(&blit_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &blit_shader,
                    entry_point: Some("vs_blit"),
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
                    module: &blit_shader,
                    entry_point: Some("fs_blit"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
            Some(DirectSrgbCompositor {
                format: companion,
                pipelines: direct_pipelines,
                blit_pipeline,
                blit_bind_group_layout,
                bridge_scratch: Mutex::new(None),
            })
        } else {
            None
        };
        let initial_hud_warp = encode_hud_warp_uniform_bytes(&Hud3dWarp::identity());
        let hud_warp_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host ui hud3d warp uniform"),
            size: initial_hud_warp.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        if let Ok(mut mapped) = hud_warp_uniform.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&initial_hud_warp);
        }
        hud_warp_uniform.unmap();
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ow-host ui compositor sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        Self {
            device: device.clone(),
            pipelines,
            srgb_direct,
            bind_group_layout,
            tilted_bind_group_layout,
            tilt_uniform,
            last_tilt_bytes: Some(initial_tilt),
            secondary_tilt_uniform,
            last_secondary_tilt_bytes: Some(initial_tilt),
            hud_warp_bind_group_layout,
            hud_warp_uniform,
            last_hud_warp_bytes: Some(initial_hud_warp),
            sampler,
            target_format,
        }
    }

    /// Surface/target texture format this compositor was constructed for.
    pub fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Preferred render-pass texture format used for Scaleform sRGB-space blending (`Bgra8Unorm` /
    /// `Rgba8Unorm` when direct non-sRGB compositing is available, otherwise [`Self::target_format`]).
    pub fn composite_format(&self) -> wgpu::TextureFormat {
        self.srgb_direct
            .as_ref()
            .map_or(self.target_format, |direct| direct.format)
    }

    /// Returns `true` when this compositor has a direct non-sRGB (`fs_srgb_target`) sRGB-space
    /// blending pipeline compiled (either natively on a non-sRGB target or via companion views on
    /// an sRGB target).
    pub fn uses_direct_srgb_blend(&self) -> bool {
        !self.target_format.is_srgb() || self.srgb_direct.is_some()
    }

    /// Executes `draw` against the best available target view:
    /// 1. Native non-sRGB target (`!self.target_format.is_srgb()`): renders directly onto `target`
    ///    with `fs_srgb_target` + `PREMULTIPLIED_ALPHA_BLENDING`.
    /// 2. sRGB target with companion non-sRGB `view_formats` (live swapchain / offscreen targets):
    ///    creates a zero-copy non-sRGB view on `target.texture()` and blends directly in sRGB space.
    /// 3. sRGB `COPY_SRC` offscreen capture target lacking `view_formats` (e.g. `capture_with`):
    ///    copies `target.texture()` into a companion-enabled scratch texture, blends in sRGB space,
    ///    and blits back losslessly (`REPLACE`) onto `target`.
    /// 4. Legacy sRGB target lacking both `view_formats` and `COPY_SRC`: falls back gracefully to
    ///    `fs_linear_target` directly on `target` with zero validation errors.
    fn with_resolved_target<F>(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        draw: F,
    ) where
        F: FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView, &CompositorPipelines),
    {
        let Some(ref direct) = self.srgb_direct else {
            draw(encoder, target, &self.pipelines);
            return;
        };
        if let Some(non_srgb_view) = try_create_non_srgb_view(&self.device, target) {
            draw(encoder, &non_srgb_view, &direct.pipelines);
            return;
        }
        let tex = target.texture();
        let width = tex.width();
        let height = tex.height();
        if tex.format() == self.target_format
            && tex.usage().contains(wgpu::TextureUsages::COPY_SRC)
            && width > 0
            && height > 0
            && let Ok(mut guard) = direct.bridge_scratch.lock()
        {
            let needs_alloc = guard
                .as_ref()
                .is_none_or(|s| s.width != width || s.height != height);
            if needs_alloc {
                let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
                let scratch_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("ow-host ui srgb bridge scratch"),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.target_format,
                    usage: wgpu::TextureUsages::COPY_DST
                        | wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[direct.format],
                });
                let non_srgb_view = scratch_tex.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("ow-host ui srgb bridge scratch non-srgb view"),
                    format: Some(direct.format),
                    ..Default::default()
                });
                let srgb_view = scratch_tex.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("ow-host ui srgb bridge scratch srgb view"),
                    format: Some(self.target_format),
                    ..Default::default()
                });
                let srgb_bind_group =
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("ow-host ui srgb bridge blit bind group"),
                        layout: &direct.blit_bind_group_layout,
                        entries: &[wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&srgb_view),
                        }],
                    });
                if crate::executor::block_on(scope.pop()).is_none() {
                    *guard = Some(SrgbBridgeScratch {
                        width,
                        height,
                        texture: scratch_tex,
                        non_srgb_view,
                        srgb_bind_group,
                    });
                } else {
                    *guard = None;
                }
            }
            if let Some(ref scratch) = *guard {
                encoder.copy_texture_to_texture(
                    tex.as_image_copy(),
                    scratch.texture.as_image_copy(),
                    wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                );
                draw(encoder, &scratch.non_srgb_view, &direct.pipelines);
                let mut blit_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ow-host ui srgb bridge blit"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                blit_pass.set_pipeline(&direct.blit_pipeline);
                blit_pass.set_bind_group(0, &scratch.srgb_bind_group, &[]);
                blit_pass.draw(0..3, 0..1);
                return;
            }
        }
        draw(encoder, target, &self.pipelines);
    }

    /// Creates a reusable bind group for one movie texture view.
    pub fn create_bind_group(
        &self,
        device: &wgpu::Device,
        movie_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host ui movie bind group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(movie_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Composites a pre-built movie bind group over `target`, keeping existing scene pixels.
    pub fn encode_bind_group(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        bind_group: &wgpu::BindGroup,
    ) {
        self.with_resolved_target(encoder, target, |encoder, resolved, pipelines| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host ui composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: resolved,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipelines.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        });
    }

    /// One-call convenience helper: composites `movie_view` over `target` with premultiplied alpha.
    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        movie_view: &wgpu::TextureView,
    ) {
        let bind_group = self.create_bind_group(device, movie_view);
        self.encode_bind_group(encoder, target, &bind_group);
    }

    /// Creates a reusable bind group for one tilted movie layer bound to this compositor's
    /// persistent `tilt_uniform` buffer (zero per-frame GPU buffer allocation).
    pub fn create_tilted_bind_group(
        &self,
        device: &wgpu::Device,
        movie_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host ui movie tilted bind group (persistent)"),
            layout: &self.tilted_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(movie_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.tilt_uniform.as_entire_binding(),
                },
            ],
        })
    }

    /// Updates the persistent `tilt_uniform` buffer via `queue.write_buffer` ONLY when `tilt` or
    /// `right_fade_enabled` changed since the previous upload. Returns `true` if a GPU upload ran.
    pub fn update_tilt_uniform(
        &mut self,
        queue: &wgpu::Queue,
        tilt: Menu3dTilt,
        right_fade_enabled: bool,
    ) -> bool {
        let bytes = encode_tilt_uniform_bytes(tilt, right_fade_enabled);
        if self.last_tilt_bytes == Some(bytes) {
            return false;
        }
        queue.write_buffer(&self.tilt_uniform, 0, &bytes);
        self.last_tilt_bytes = Some(bytes);
        true
    }

    /// Creates a reusable bind group for a secondary tilted layer (e.g. FrontEnd/Pause menu header
    /// band) bound to `secondary_tilt_uniform` while sharing `self.tilted_bind_group_layout`,
    /// allowing multi-band tilted menus to composite in a single `wgpu::RenderPass`.
    pub fn create_secondary_tilted_bind_group(
        &self,
        device: &wgpu::Device,
        movie_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host ui movie secondary tilted bind group (persistent)"),
            layout: &self.tilted_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(movie_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.secondary_tilt_uniform.as_entire_binding(),
                },
            ],
        })
    }

    /// Updates `secondary_tilt_uniform` via `queue.write_buffer` ONLY when `tilt` or
    /// `right_fade_enabled` changed since the previous upload. Returns `true` if a GPU upload ran.
    pub fn update_secondary_tilt_uniform(
        &mut self,
        queue: &wgpu::Queue,
        tilt: Menu3dTilt,
        right_fade_enabled: bool,
    ) -> bool {
        let bytes = encode_tilt_uniform_bytes(tilt, right_fade_enabled);
        if self.last_secondary_tilt_bytes == Some(bytes) {
            return false;
        }
        queue.write_buffer(&self.secondary_tilt_uniform, 0, &bytes);
        self.last_secondary_tilt_bytes = Some(bytes);
        true
    }

    /// Composites pre-built cached bind groups (`(bind_group, is_tilted)`) over `target` in one
    /// render pass with zero GPU buffer or bind-group allocations.
    pub fn encode_cached_layers(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        layers: &[(&wgpu::BindGroup, bool)],
    ) {
        if layers.is_empty() {
            return;
        }
        self.with_resolved_target(encoder, target, |encoder, resolved, pipelines| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host ui composite cached layers"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: resolved,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            for &(group, is_tilted) in layers {
                if is_tilted {
                    pass.set_pipeline(&pipelines.tilted_pipeline);
                    pass.set_bind_group(0, group, &[]);
                    pass.draw(0..6, 0..1);
                } else {
                    pass.set_pipeline(&pipelines.pipeline);
                    pass.set_bind_group(0, group, &[]);
                    pass.draw(0..3, 0..1);
                }
            }
        });
    }

    /// Composites pre-built [`CachedLayerRef`] entries over `target` (`target_size = (width, height)`)
    /// in one render pass, applying each layer's optional `[x, y, width, height]` scissor clip and
    /// resetting to the full target when `scissor_rect` is `None`.
    ///
    /// Layers whose clamped scissor rectangle is empty are skipped so `wgpu` never receives a
    /// zero-sized or out-of-bounds scissor rectangle (lane POLISH-UI, AI-assisted (Antigravity /
    /// Gemini 4 Neon); **UNVERIFIED** host compositor helper).
    pub fn encode_cached_layers_scissored(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        layers: &[CachedLayerRef<'_>],
    ) {
        let (target_w, target_h) = target_size;
        if layers.is_empty() || target_w == 0 || target_h == 0 {
            return;
        }
        self.with_resolved_target(encoder, target, |encoder, resolved, pipelines| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host ui composite cached scissored layers"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: resolved,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            for layer in layers {
                let [sx, sy, sw, sh] = match layer.scissor_rect {
                    Some(rect) => match clamp_scissor_rect(rect, target_size) {
                        Some(clamped) => clamped,
                        None => continue,
                    },
                    None => [0, 0, target_w, target_h],
                };
                pass.set_scissor_rect(sx, sy, sw, sh);
                if layer.is_tilted {
                    pass.set_pipeline(&pipelines.tilted_pipeline);
                    pass.set_bind_group(0, layer.bind_group, &[]);
                    pass.draw(0..6, 0..1);
                } else {
                    pass.set_pipeline(&pipelines.pipeline);
                    pass.set_bind_group(0, layer.bind_group, &[]);
                    pass.draw(0..3, 0..1);
                }
            }
        });
    }

    /// Composites `movie_view` over `target` with `tilt` and optional right-edge fade mask
    /// (`x = 0.73..0.77`), reusing the persistent `tilt_uniform` buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_tilt_and_fade(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        movie_view: &wgpu::TextureView,
        tilt: Menu3dTilt,
        right_fade_enabled: bool,
    ) {
        if !tilt.is_active() && !right_fade_enabled {
            self.encode(device, encoder, target, movie_view);
            return;
        }
        let _ = self.update_tilt_uniform(queue, tilt, right_fade_enabled);
        let group = self.create_tilted_bind_group(device, movie_view);
        self.encode_cached_layers(encoder, target, &[(&group, true)]);
    }

    /// Creates a one-off bind group for one tilted movie layer with its [`Menu3dTilt`] uniform
    /// (used by legacy `&self` convenience helpers when no `&wgpu::Queue` is passed).
    fn create_ephemeral_tilted_bind_group(
        &self,
        device: &wgpu::Device,
        movie_view: &wgpu::TextureView,
        tilt: Menu3dTilt,
        right_fade_enabled: bool,
    ) -> wgpu::BindGroup {
        let bytes = encode_tilt_uniform_bytes(tilt, right_fade_enabled);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host ui menu3d tilt uniform (ephemeral)"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        if let Ok(mut mapped) = uniform.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&bytes);
        }
        uniform.unmap();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host ui movie tilted bind group"),
            layout: &self.tilted_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(movie_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
    }

    /// Composites `movie_view` over `target` applying the optional 3D ECHO perspective [`Menu3dTilt`].
    /// Falls back directly to [`Self::encode`] when `tilt` is inactive/identity.
    pub fn encode_with_tilt(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        movie_view: &wgpu::TextureView,
        tilt: Menu3dTilt,
    ) {
        if !tilt.is_active() {
            self.encode(device, encoder, target, movie_view);
            return;
        }
        let bind_group = self.create_ephemeral_tilted_bind_group(device, movie_view, tilt, false);
        self.encode_cached_layers(encoder, target, &[(&bind_group, true)]);
    }

    /// Composites several active movie layers over `target` in slice order (back to front) inside one
    /// render pass, applying an optional per-layer [`Menu3dTilt`]. No-op when `layers` is empty.
    pub fn encode_many_with_tilts(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        layers: &[(&wgpu::TextureView, Option<Menu3dTilt>)],
    ) {
        if layers.is_empty() {
            return;
        }
        let prepared: Vec<(bool, wgpu::BindGroup)> = layers
            .iter()
            .map(|(view, tilt)| match tilt.filter(Menu3dTilt::is_active) {
                Some(active_tilt) => (
                    true,
                    self.create_ephemeral_tilted_bind_group(device, view, active_tilt, false),
                ),
                None => (false, self.create_bind_group(device, view)),
            })
            .collect();
        let refs: Vec<(&wgpu::BindGroup, bool)> = prepared
            .iter()
            .map(|(is_tilted, group)| (group, *is_tilted))
            .collect();
        self.encode_cached_layers(encoder, target, &refs);
    }

    /// Composites several active movie layers over `target` in slice order (back to front) inside one
    /// render pass. No-op when `movie_views` is empty.
    pub fn encode_many(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        movie_views: &[&wgpu::TextureView],
    ) {
        if movie_views.is_empty() {
            return;
        }
        let groups: Vec<wgpu::BindGroup> = movie_views
            .iter()
            .map(|view| self.create_bind_group(device, view))
            .collect();
        self.with_resolved_target(encoder, target, |encoder, resolved, pipelines| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host ui composite layers"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: resolved,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipelines.pipeline);
            for group in &groups {
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..3, 0..1);
            }
        });
    }

    /// Creates a reusable bind group for one gameplay HUD texture view bound to this compositor's
    /// persistent `hud_warp_uniform` buffer (zero per-frame GPU buffer allocation; lane UI-PARITY-C;
    /// AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn create_hud_warp_bind_group(
        &self,
        device: &wgpu::Device,
        movie_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host ui hud warp bind group (persistent)"),
            layout: &self.hud_warp_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(movie_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.hud_warp_uniform.as_entire_binding(),
                },
            ],
        })
    }

    /// Updates the persistent `hud_warp_uniform` buffer via `queue.write_buffer` ONLY when `warp`
    /// changed since the previous upload. Returns `true` if a GPU upload ran.
    pub fn update_hud_warp_uniform(&mut self, queue: &wgpu::Queue, warp: &Hud3dWarp) -> bool {
        let bytes = encode_hud_warp_uniform_bytes(warp);
        if self.last_hud_warp_bytes == Some(bytes) {
            return false;
        }
        queue.write_buffer(&self.hud_warp_uniform, 0, &bytes);
        self.last_hud_warp_bytes = Some(bytes);
        true
    }

    /// Composites a pre-built HUD-warp bind group over `target` using the multi-region 3x3
    /// perspective warp shader (`LoadOp::Load`, premultiplied alpha).
    pub fn encode_hud_warp_bind_group(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        bind_group: &wgpu::BindGroup,
    ) {
        self.with_resolved_target(encoder, target, |encoder, resolved, pipelines| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ow-host ui composite hud warped"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: resolved,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipelines.hud_warp_pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        });
    }

    /// Composites `source_view` over `target` applying the multi-region 3x3 GPU perspective
    /// [`Hud3dWarp`] (lane UI-PARITY-C; AI-assisted (Antigravity / Gemini 4 Neon)).
    ///
    /// Works seamlessly at both `1x` and `2x` supersampled source textures (downscaling smoothly
    /// via a 2x2 subpixel grid when supersampled). Falls back directly to flat [`Self::encode`]
    /// when `warp.is_active()` is `false`.
    pub fn encode_hud_warped(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        source_view: &wgpu::TextureView,
        warp: &Hud3dWarp,
    ) {
        if !warp.is_active() {
            self.encode(&self.device, encoder, target, source_view);
            return;
        }
        let bytes = encode_hud_warp_uniform_bytes(warp);
        let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host ui hud3d warp uniform (ephemeral)"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        if let Ok(mut mapped) = uniform.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&bytes);
        }
        uniform.unmap();
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ow-host ui hud warp bind group"),
            layout: &self.hud_warp_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        self.encode_hud_warp_bind_group(encoder, target, &bind_group);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Lane W2-HUD-INTERACT: Borderlands-Style Elemental Floating Combat Callouts & Banner Styling
//
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// **UNVERIFIED host stand-in scope (AGENTS.md rules 4 & 7):**
// - Color palette, outline RGBA, scale/pop curves, banner headers (`CRITICAL!`, `RESIST`), lifetime bounds,
//   rise velocity, and deterministic horizontal pellet jitter are clean-room host stand-ins for floating
//   combat feedback and have not been confirmed against the running `Borderlands2.exe`.
// ---------------------------------------------------------------------------------------------------------------

/// Minimum clamped lifetime (seconds) for a floating combat callout (**UNVERIFIED**).
pub const COMBAT_CALLOUT_MIN_LIFETIME_SEC: f32 = 0.25;

/// Maximum clamped lifetime (seconds) for a floating combat callout (**UNVERIFIED**).
pub const COMBAT_CALLOUT_MAX_LIFETIME_SEC: f32 = 3.0;

/// Default horizontal spread radius (stage pixels) for simultaneous pellet bursts (**UNVERIFIED**).
pub const COMBAT_CALLOUT_DEFAULT_JITTER_RADIUS_PX: f32 = 28.0;

/// Maximum horizontal jitter radius clamp (stage pixels; **UNVERIFIED**).
pub const COMBAT_CALLOUT_MAX_JITTER_RADIUS_PX: f32 = 256.0;

/// Maximum number of floating combat callouts evaluated in one batch by default (**UNVERIFIED**).
pub const COMBAT_CALLOUT_DEFAULT_MAX_VISIBLE: usize = 64;

/// Floating combat popup visual category (**UNVERIFIED** host stand-in presets).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CombatCalloutKind {
    Normal,
    Critical,
    Fire,
    Shock,
    Corrosive,
    Slag,
    Explosive,
    Heal,
    Resist,
}

/// Visual styling preset for one [`CombatCalloutKind`] (**UNVERIFIED** host stand-in palette & scales).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatCalloutStyle {
    pub kind: CombatCalloutKind,
    /// Primary sRGB fill RGBA (`0..=255`).
    pub fill_srgb: [u8; 4],
    /// High-contrast dark ink outline RGBA (`0..=255`).
    pub outline_srgb: [u8; 4],
    /// Optional uppercase banner above the number (`Some("CRITICAL!")` / `Some("RESIST")`).
    pub banner_text: Option<&'static str>,
    /// Optional banner tint RGBA when `banner_text` is `Some`.
    pub banner_color_srgb: Option<[u8; 4]>,
    /// Settled display scale multiplier (`1.0` = baseline damage number).
    pub base_scale: f32,
    /// Initial impact pop scale multiplier decaying smoothly toward `base_scale`.
    pub pop_peak_scale: f32,
    /// Default total popup lifetime in seconds.
    pub lifetime_sec: f32,
    /// Upward drift speed in `1280x720` stage pixels per second.
    pub rise_px_per_sec: f32,
}

impl CombatCalloutKind {
    /// Returns the static color, banner, scale, and lifetime preset for this callout kind (**UNVERIFIED**).
    pub const fn style(self) -> CombatCalloutStyle {
        const INK_OUTLINE: [u8; 4] = [14, 14, 18, 245];
        match self {
            Self::Normal => CombatCalloutStyle {
                kind: self,
                fill_srgb: [245, 245, 245, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: None,
                banner_color_srgb: None,
                base_scale: 1.0,
                pop_peak_scale: 1.24,
                lifetime_sec: 1.15,
                rise_px_per_sec: 46.0,
            },
            Self::Critical => CombatCalloutStyle {
                kind: self,
                fill_srgb: [255, 64, 52, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: Some("CRITICAL!"),
                banner_color_srgb: Some([255, 224, 72, 255]),
                base_scale: 1.45,
                pop_peak_scale: 1.82,
                lifetime_sec: 1.35,
                rise_px_per_sec: 54.0,
            },
            Self::Fire => CombatCalloutStyle {
                kind: self,
                fill_srgb: [255, 118, 36, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: None,
                banner_color_srgb: None,
                base_scale: 1.06,
                pop_peak_scale: 1.30,
                lifetime_sec: 1.15,
                rise_px_per_sec: 48.0,
            },
            Self::Shock => CombatCalloutStyle {
                kind: self,
                fill_srgb: [88, 206, 255, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: None,
                banner_color_srgb: None,
                base_scale: 1.06,
                pop_peak_scale: 1.30,
                lifetime_sec: 1.15,
                rise_px_per_sec: 48.0,
            },
            Self::Corrosive => CombatCalloutStyle {
                kind: self,
                fill_srgb: [108, 238, 66, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: None,
                banner_color_srgb: None,
                base_scale: 1.06,
                pop_peak_scale: 1.30,
                lifetime_sec: 1.15,
                rise_px_per_sec: 48.0,
            },
            Self::Slag => CombatCalloutStyle {
                kind: self,
                fill_srgb: [188, 86, 255, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: None,
                banner_color_srgb: None,
                base_scale: 1.08,
                pop_peak_scale: 1.34,
                lifetime_sec: 1.20,
                rise_px_per_sec: 48.0,
            },
            Self::Explosive => CombatCalloutStyle {
                kind: self,
                fill_srgb: [255, 214, 56, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: None,
                banner_color_srgb: None,
                base_scale: 1.14,
                pop_peak_scale: 1.42,
                lifetime_sec: 1.25,
                rise_px_per_sec: 50.0,
            },
            Self::Heal => CombatCalloutStyle {
                kind: self,
                fill_srgb: [78, 242, 148, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: None,
                banner_color_srgb: None,
                base_scale: 0.96,
                pop_peak_scale: 1.18,
                lifetime_sec: 1.05,
                rise_px_per_sec: 42.0,
            },
            Self::Resist => CombatCalloutStyle {
                kind: self,
                fill_srgb: [168, 194, 214, 255],
                outline_srgb: INK_OUTLINE,
                banner_text: Some("RESIST"),
                banner_color_srgb: Some([198, 218, 234, 255]),
                base_scale: 0.88,
                pop_peak_scale: 1.04,
                lifetime_sec: 1.00,
                rise_px_per_sec: 36.0,
            },
        }
    }

    /// Hex color string matching [`Self::style`]'s `fill_srgb` (**UNVERIFIED**).
    pub const fn fill_hex(self) -> &'static str {
        match self {
            Self::Normal => "#F5F5F5",
            Self::Critical => "#FF4034",
            Self::Fire => "#FF7624",
            Self::Shock => "#58CEFF",
            Self::Corrosive => "#6CEE42",
            Self::Slag => "#BC56FF",
            Self::Explosive => "#FFD638",
            Self::Heal => "#4EF294",
            Self::Resist => "#A8C2D6",
        }
    }

    /// Formats a sanitized combat number string (e.g., `"+48"` for `Heal`, `"420"` for damage,
    /// `"RESIST"` when `Resist` carries zero/tiny damage).
    pub fn format_number_text(self, amount: f32) -> String {
        let clamped = if amount.is_finite() {
            amount.abs().min(999_999_999.0)
        } else {
            0.0
        };
        let rounded = clamped.round() as u64;
        match self {
            Self::Heal => format!("+{}", rounded.max(1)),
            Self::Resist if rounded == 0 => "RESIST".to_string(),
            _ => rounded.to_string(),
        }
    }
}

fn splitmix64_callout(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Computes a deterministic, non-overlapping horizontal pixel offset in `[-spread_radius_px, +spread_radius_px]`
/// for simultaneous shotgun / SMG pellets sharing the same hit coordinate (**UNVERIFIED** host stand-in).
///
/// Uses a 16-slot outward-alternating fan combined with a bounded deterministic micro-jitter from
/// `(burst_seed, pellet_index)` so consecutive pellets (`0..10`) are guaranteed separated by at least
/// `0.13 * spread_radius_px` and never stack invisibly on the same pixel. Returns `0.0` on non-finite
/// or non-positive `spread_radius_px`.
pub fn combat_callout_horizontal_jitter_px(
    burst_seed: u64,
    pellet_index: u32,
    spread_radius_px: f32,
) -> f32 {
    if !spread_radius_px.is_finite() || spread_radius_px <= 0.0 {
        return 0.0;
    }
    const SLOTS: [f32; 16] = [
        0.10, -0.30, 0.50, -0.70, 0.90, -0.10, 0.30, -0.50,
        0.70, -0.90, 0.20, -0.40, 0.60, -0.80, -0.20, 0.40,
    ];
    let radius = spread_radius_px.min(COMBAT_CALLOUT_MAX_JITTER_RADIUS_PX);
    let sign = if (splitmix64_callout(burst_seed) & 1) == 0 {
        1.0_f32
    } else {
        -1.0_f32
    };
    let slot_base = SLOTS[(pellet_index as usize) % SLOTS.len()] * sign;
    let h = splitmix64_callout(
        burst_seed ^ (u64::from(pellet_index).wrapping_mul(0x9E37_79B9_7F4A_7C15)),
    );
    // Map upper 24 bits deterministically into [-0.035, +0.035].
    let unit = ((h >> 40) as f32) / ((1u32 << 24) as f32);
    let micro = (unit * 2.0 - 1.0) * 0.035;
    ((slot_base + micro).clamp(-1.0, 1.0)) * radius
}

/// Input specification for evaluating one floating combat callout (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatCalloutSpec {
    pub kind: CombatCalloutKind,
    pub amount: f32,
    pub anchor_px: [f32; 2],
    pub age_sec: f32,
    /// Optional lifetime override (clamped to `[COMBAT_CALLOUT_MIN_LIFETIME_SEC, COMBAT_CALLOUT_MAX_LIFETIME_SEC]`).
    pub lifetime_sec: Option<f32>,
    /// Deterministic burst identifier shared by simultaneous pellets from one shot.
    pub burst_seed: u64,
    /// 0-based index of this pellet/hit within the burst.
    pub pellet_index: u32,
    /// Horizontal spread radius in pixels (`0.0` disables jitter).
    pub jitter_radius_px: f32,
    /// True for periodic elemental DoT ticks (renders slightly smaller than direct impacts).
    pub is_dot: bool,
}

impl CombatCalloutSpec {
    /// Creates a direct-hit floating combat callout spec with default pellet jitter radius.
    pub fn new(kind: CombatCalloutKind, amount: f32, anchor_px: [f32; 2], age_sec: f32) -> Self {
        Self {
            kind,
            amount,
            anchor_px,
            age_sec,
            lifetime_sec: None,
            burst_seed: 0,
            pellet_index: 0,
            jitter_radius_px: COMBAT_CALLOUT_DEFAULT_JITTER_RADIUS_PX,
            is_dot: false,
        }
    }

    pub fn with_burst(mut self, burst_seed: u64, pellet_index: u32) -> Self {
        self.burst_seed = burst_seed;
        self.pellet_index = pellet_index;
        self
    }

    pub fn with_lifetime(mut self, lifetime_sec: f32) -> Self {
        self.lifetime_sec = Some(lifetime_sec);
        self
    }

    pub fn with_jitter_radius(mut self, radius_px: f32) -> Self {
        self.jitter_radius_px = radius_px;
        self
    }

    pub fn with_dot(mut self, is_dot: bool) -> Self {
        self.is_dot = is_dot;
        self
    }
}

/// Evaluated, finite screen-space styling output for one active floating combat callout (**UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedCombatCallout {
    pub kind: CombatCalloutKind,
    pub style: CombatCalloutStyle,
    pub number_text: String,
    pub banner_text: Option<&'static str>,
    pub screen_pos_px: [f32; 2],
    pub scale: f32,
    pub alpha: f32,
    pub normalized_age: f32,
}

/// Evaluates one [`CombatCalloutSpec`] into finite screen-space coordinates, impact pop scale, fade alpha,
/// and formatted text/banner (**UNVERIFIED** host stand-in).
///
/// Returns `None` on non-finite `anchor_px`, `age_sec`, or `amount`, negative `age_sec`, or expired callouts.
pub fn evaluate_combat_callout(spec: &CombatCalloutSpec) -> Option<EvaluatedCombatCallout> {
    if !spec.anchor_px[0].is_finite()
        || !spec.anchor_px[1].is_finite()
        || !spec.age_sec.is_finite()
        || spec.age_sec < 0.0
        || !spec.amount.is_finite()
    {
        return None;
    }

    let style = spec.kind.style();
    let lifetime = match spec.lifetime_sec {
        Some(lt) if lt.is_finite() && lt > 0.0 => {
            lt.clamp(COMBAT_CALLOUT_MIN_LIFETIME_SEC, COMBAT_CALLOUT_MAX_LIFETIME_SEC)
        }
        _ => style
            .lifetime_sec
            .clamp(COMBAT_CALLOUT_MIN_LIFETIME_SEC, COMBAT_CALLOUT_MAX_LIFETIME_SEC),
    };
    if spec.age_sec >= lifetime {
        return None;
    }

    let norm_age = (spec.age_sec / lifetime).clamp(0.0, 1.0);
    let jitter_x =
        combat_callout_horizontal_jitter_px(spec.burst_seed, spec.pellet_index, spec.jitter_radius_px);
    // Ease-out upward drift: quick initial lift that decelerates gently.
    let rise_progress = 1.0 - (1.0 - norm_age) * (1.0 - norm_age);
    let rise_px = style.rise_px_per_sec * lifetime * rise_progress;
    let screen_pos_px = [spec.anchor_px[0] + jitter_x, spec.anchor_px[1] - rise_px];
    if !screen_pos_px[0].is_finite() || !screen_pos_px[1].is_finite() {
        return None;
    }

    // Brief impact pop over the first 18% of lifetime decaying smoothly to base_scale.
    let pop_t = (norm_age / 0.18).clamp(0.0, 1.0);
    let mut scale = style.pop_peak_scale + (style.base_scale - style.pop_peak_scale) * pop_t;
    if spec.is_dot {
        scale *= 0.82;
    }
    let alpha = if norm_age <= 0.65 {
        1.0
    } else {
        ((1.0 - norm_age) / 0.35).clamp(0.0, 1.0)
    };

    Some(EvaluatedCombatCallout {
        kind: spec.kind,
        style,
        number_text: spec.kind.format_number_text(spec.amount),
        banner_text: style.banner_text,
        screen_pos_px,
        scale,
        alpha,
        normalized_age: norm_age,
    })
}

/// Evaluates a slice of [`CombatCalloutSpec`] entries, dropping invalid/expired entries and capping output
/// to `max_visible` (preserving `Critical` hits and freshest callouts first deterministically; **UNVERIFIED**).
pub fn evaluate_combat_callout_batch(
    specs: &[CombatCalloutSpec],
    max_visible: usize,
) -> Vec<EvaluatedCombatCallout> {
    if max_visible == 0 || specs.is_empty() {
        return Vec::new();
    }
    let mut active: Vec<(usize, EvaluatedCombatCallout)> = specs
        .iter()
        .enumerate()
        .filter_map(|(idx, s)| evaluate_combat_callout(s).map(|ev| (idx, ev)))
        .collect();
    if active.len() > max_visible {
        active.sort_by(|(idx_a, a), (idx_b, b)| {
            let crit_a = matches!(a.kind, CombatCalloutKind::Critical);
            let crit_b = matches!(b.kind, CombatCalloutKind::Critical);
            crit_b
                .cmp(&crit_a)
                .then_with(|| a.normalized_age.total_cmp(&b.normalized_age))
                .then_with(|| idx_a.cmp(idx_b))
        });
        active.truncate(max_visible);
    }
    active.into_iter().map(|(_, ev)| ev).collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod stage_layout_tests {
    use super::*;
    use ruffle_core::swf::{self, FileAttributes, Fixed8, Tag};

    fn build_swf_with_stage(width_px: f64, height_px: f64) -> Vec<u8> {
        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(width_px),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(height_px),
            },
            frame_rate: Fixed8::from_f32(30.0),
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic SWF must serialize");
        out
    }

    #[test]
    fn rewrite_swf_stage_rect_produces_exact_1280x720_twips_header() {
        // Synthetic 990x665 Scaleform GFX payload (matching BL2 StatusMenu.swf original header).
        let mut gfx = build_swf_with_stage(990.0, 665.0);
        gfx[0..3].copy_from_slice(b"GFX");

        let rewritten = rewrite_swf_stage_rect(&gfx, 1280, 720)
            .expect("rewrite_swf_stage_rect must succeed on valid GFX");
        assert_eq!(&rewritten[0..3], b"FWS");

        let decoded = swf_read::decompress_swf(&rewritten[..]).expect("rewritten SWF must decode");
        let rect = decoded.header.stage_size();
        assert_eq!(rect.x_min.get(), 0);
        assert_eq!(rect.x_max.get(), 25_600);
        assert_eq!(rect.y_min.get(), 0);
        assert_eq!(rect.y_max.get(), 14_400);

        let normalized = normalize_swf_bytes(&rewritten).expect("normalized rewritten SWF");
        assert_eq!(normalized.width_px, 1280);
        assert_eq!(normalized.height_px, 720);

        assert!(rewrite_swf_stage_rect(&gfx, 0, 720).is_err());
        assert!(rewrite_swf_stage_rect(&gfx, 1280, 0).is_err());
        assert!(rewrite_swf_stage_rect(b"BAD", 1280, 720).is_err());
    }

    #[test]
    fn shared_virtual_asset_stage_skips_redundant_disk_writes_on_reload() {
        let mut player = RuffleMoviePlayer::new_headless();
        let swf = build_swf_with_stage(1280.0, 720.0);
        let shared_lib = build_swf_with_stage(100.0, 100.0);
        let mut assets = BTreeMap::new();
        assets.insert("gfxfontlib.swf".to_string(), shared_lib.clone());
        assets.insert(
            "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
            shared_lib,
        );

        let h1 = player
            .load_with_virtual_assets(
                &MovieDescriptor::new("UI_HUD/HUD.swf", swf.clone()),
                assets.clone(),
            )
            .expect("first movie load");
        assert_eq!(player.shared_stage_disk_writes(), 2);
        assert_eq!(player.movie_stage_size(h1), Some((1280, 720)));

        // Second movie sharing identical virtual libraries must perform 0 redundant disk writes.
        let _h2 = player
            .load_with_virtual_assets(
                &MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf),
                assets,
            )
            .expect("second movie load");
        assert_eq!(
            player.shared_stage_disk_writes(),
            2,
            "unchanged virtual assets must not be re-written to temp disk"
        );
    }

    #[test]
    fn menu_3d_tilt_project_stage_to_clip_matches_to_screen_and_inverse_across_yaw_pitch_scale() {
        // Identity is inactive and maps stage coordinates directly to flat NDC.
        let id = Menu3dTilt::identity();
        assert!(!id.is_active());
        assert_eq!(id.x_rotation_deg, 0.0);
        assert_eq!(id.scale, 1.0);
        assert_eq!(id.alpha, 1.0);
        assert_eq!(id.project_stage_to_clip(0.0, 0.0), [-1.0, 1.0, 1.0]);
        assert_eq!(id.project_stage_to_clip(640.0, 360.0), [0.0, 0.0, 1.0]);
        assert_eq!(id.project_stage_to_clip(1280.0, 720.0), [1.0, -1.0, 1.0]);
        assert_eq!(id.to_screen(320.0, 180.0), (320.0, 180.0));
        assert_eq!(id.to_movie(320.0, 180.0), (320.0, 180.0));

        // Pitch-only, scale-only, and alpha-only tilts all activate is_active().
        let mut pitch_only = Menu3dTilt::identity();
        pitch_only.x_rotation_deg = 1.5;
        assert!(pitch_only.is_active());

        let mut scale_only = Menu3dTilt::identity();
        scale_only.scale = 0.94;
        assert!(scale_only.is_active());

        let mut alpha_only = Menu3dTilt::identity();
        alpha_only.alpha = 0.5;
        assert!(alpha_only.is_active());

        // Extreme angle / tiny focal length that would put a corner behind w <= 0.05 is rejected.
        let mut unsafe_focal = Menu3dTilt::from_movie_pose(45.0, 640.0, 360.0);
        unsafe_focal.focal_length = 200.0;
        assert!(!unsafe_focal.is_active());

        let base = Menu3dTilt::from_movie_pose(11.0, 640.0, 360.0);
        // Check cubic ease-out and sway clamping across transition_t in [0.0, 1.0].
        let t0 = base.with_sway_and_transition(10.0, -10.0, 0.0);
        assert!((t0.y_rotation_deg - 23.0).abs() < 1e-5);
        assert!((t0.x_rotation_deg - 0.0).abs() < 1e-5);
        assert!((t0.scale - 0.94).abs() < 1e-5);
        assert!((t0.alpha - 0.0).abs() < 1e-5);
        assert!(t0.is_active());

        let t_mid = base.with_sway_and_transition(10.0, -10.0, 0.5);
        let ease_mid = 1.0 - (0.5_f32 * 0.5_f32 * 0.5_f32); // 0.875
        assert!((t_mid.y_rotation_deg - (11.0 + (1.0 - ease_mid) * 12.0 + 3.0 * ease_mid)).abs() < 1e-4);
        assert!((t_mid.x_rotation_deg - (-2.0 * ease_mid)).abs() < 1e-4);
        assert!((t_mid.scale - (0.94 + 0.06 * ease_mid)).abs() < 1e-5);
        assert!((t_mid.alpha - ease_mid).abs() < 1e-5);

        let t1 = base.with_sway_and_transition(1.5, -1.25, 1.0);
        assert!((t1.y_rotation_deg - 12.5).abs() < 1e-5);
        assert!((t1.x_rotation_deg - (-1.25)).abs() < 1e-5);
        assert!((t1.scale - 1.0).abs() < 1e-5);
        assert!((t1.alpha - 1.0).abs() < 1e-5);

        // Non-finite inputs sanitize cleanly.
        let t_nan = base.with_sway_and_transition(f32::NAN, f32::INFINITY, f32::NAN);
        assert_eq!(t_nan, base);

        // Verify project_stage_to_clip matches to_screen and to_movie inverts to_screen across poses.
        let poses = [
            base,
            t0,
            t_mid,
            t1,
            base.with_sway_and_transition(-1.5, 1.5, 0.35),
            Menu3dTilt::from_movie_pose(11.0, 520.0, 340.0).with_sway_and_transition(2.0, -1.5, 0.6),
            pitch_only,
            scale_only,
            alpha_only,
        ];
        let sample_points: [(f32, f32); 8] = [
            (0.0, 0.0),
            (1280.0, 0.0),
            (1280.0, 720.0),
            (0.0, 720.0),
            (640.0, 360.0),
            (250.0, 180.0),
            (980.0, 520.0),
            (512.5, 610.25),
        ];
        for tilt in poses {
            assert!(tilt.is_active(), "pose {tilt:?} must be active");
            for (x, y) in sample_points {
                let [cx, cy, w] = tilt.project_stage_to_clip(x, y);
                assert!(w > 0.05, "corner ({x}, {y}) w={w} must stay safely in front of camera");
                let sx_clip = (f64::from(cx / w) + 1.0) * 0.5 * f64::from(MENU_3D_STAGE_WIDTH);
                let sy_clip = (1.0 - f64::from(cy / w)) * 0.5 * f64::from(MENU_3D_STAGE_HEIGHT);
                let (sx, sy) = tilt.to_screen(f64::from(x), f64::from(y));
                assert!(
                    (sx_clip - sx).abs() < 1e-3 && (sy_clip - sy).abs() < 1e-3,
                    "project_stage_to_clip ({sx_clip}, {sy_clip}) != to_screen ({sx}, {sy}) for {tilt:?} at ({x}, {y})"
                );
                let (rx, ry) = tilt.to_movie(sx, sy);
                assert!(
                    (rx - f64::from(x)).abs() < 1e-5 && (ry - f64::from(y)).abs() < 1e-5,
                    "to_movie roundtrip ({rx}, {ry}) != ({x}, {y}) for {tilt:?}"
                );
            }
            let rect = ClipBounds {
                x_min: 100.0,
                y_min: 80.0,
                x_max: 600.0,
                y_max: 420.0,
            };
            let proj = tilt.project_rect_f32(rect);
            assert!(proj[0] < proj[2] && proj[1] < proj[3]);
        }
    }

    #[test]
    fn ui_compositor_tilted_bind_group_and_right_fade_uniform_render_cleanly() {
        let tilt = Menu3dTilt::from_movie_pose(11.0, 640.0, 360.0)
            .with_sway_and_transition(1.5, -1.0, 0.5);
        let bytes_off = encode_tilt_uniform_bytes(tilt, false);
        let bytes_on = encode_tilt_uniform_bytes(tilt, true);
        assert_eq!(bytes_off.len(), 48);
        assert_eq!(f32::from_le_bytes(bytes_off[0..4].try_into().unwrap()), 640.0);
        assert_eq!(f32::from_le_bytes(bytes_off[4..8].try_into().unwrap()), 360.0);
        assert_eq!(f32::from_le_bytes(bytes_off[8..12].try_into().unwrap()), 1280.0);
        assert_eq!(f32::from_le_bytes(bytes_off[12..16].try_into().unwrap()), 720.0);
        assert_eq!(f32::from_le_bytes(bytes_off[28..32].try_into().unwrap()), 0.0);
        assert_eq!(f32::from_le_bytes(bytes_on[28..32].try_into().unwrap()), 1.0);
        assert!((f32::from_le_bytes(bytes_off[40..44].try_into().unwrap()) - tilt.scale).abs() < 1e-6);
        assert!((f32::from_le_bytes(bytes_off[44..48].try_into().unwrap()) - tilt.alpha).abs() < 1e-6);

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("ui compositor tilt fade test"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            }))
        else {
            return;
        };

        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut compositor = UiCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
        assert!(
            compositor.update_tilt_uniform(&queue, tilt, true),
            "first non-identity tilt upload must write buffer"
        );
        assert!(
            !compositor.update_tilt_uniform(&queue, tilt, true),
            "identical tilt+fade upload must be skipped cleanly"
        );
        assert!(
            compositor.update_tilt_uniform(&queue, tilt, false),
            "toggling right_fade must update uniform buffer"
        );
        let mut pitch_changed = tilt;
        pitch_changed.x_rotation_deg += 0.5;
        assert!(
            compositor.update_tilt_uniform(&queue, pitch_changed, false),
            "changing x_rotation_deg must update uniform buffer"
        );
        let mut scale_changed = pitch_changed;
        scale_changed.scale = 0.96;
        assert!(
            compositor.update_tilt_uniform(&queue, scale_changed, false),
            "changing scale must update uniform buffer"
        );
        let mut alpha_changed = scale_changed;
        alpha_changed.alpha = 0.5;
        assert!(
            compositor.update_tilt_uniform(&queue, alpha_changed, false),
            "changing alpha must update uniform buffer"
        );

        let (w, h) = (128u32, 64u32);
        let src_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("solid white ui source"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let white = vec![255u8; (w * h * 4) as usize];
        queue.write_texture(
            src_tex.as_image_copy(),
            &white,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let src_view = src_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let tilted_bg = compositor.create_tilted_bind_group(&device, &src_view);

        let render_and_sample =
            |compositor: &mut UiCompositor, pose: Menu3dTilt, fade_on: bool| -> (u8, u8) {
            let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ui fade target"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let dst_view = dst_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ui fade pass"),
            });
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear black"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dst_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            let _ = compositor.update_tilt_uniform(&queue, pose, fade_on);
            compositor.encode_cached_layers(&mut encoder, &dst_view, &[(&tilted_bg, true)]);

            let bpr = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
                * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let staging = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ui fade readback"),
                size: u64::from(bpr) * u64::from(h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                dst_tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bpr),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([encoder.finish()]);
            let slice = staging.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let data = slice.get_mapped_range().unwrap();
            let row = (h as usize / 2) * bpr as usize;
            let left_r = data[row + (w as usize / 2) * 4]; // uv.x = 0.50 (left of 0.73)
            let right_r = data[row + (w as usize * 85 / 100) * 4]; // uv.x = 0.85 (right of 0.77)
            drop(data);
            staging.unmap();
            (left_r, right_r)
        };

        let (left_faded, right_faded) = render_and_sample(&mut compositor, Menu3dTilt::identity(), true);
        assert!(left_faded > 240, "left of 0.73 must remain opaque white, got {left_faded}");
        assert!(right_faded < 5, "right of 0.77 must fade to black/transparent, got {right_faded}");

        let (left_full, right_full) = render_and_sample(&mut compositor, Menu3dTilt::identity(), false);
        assert!(left_full > 240, "fade disabled left must stay white, got {left_full}");
        assert!(right_full > 240, "fade disabled right (Compare/Inspect) must stay white, got {right_full}");

        // Combined yaw + pitch + scale + half-alpha must attenuate output cleanly in BL2
        // Scaleform sRGB-space blending (`D3DRS_SRGBWRITEENABLE = FALSE`, live-confirmed
        // `ORACLE-LIVE-3` `bEnableGammaCorrection = False`): `0.5 * 255 = ~128` sRGB.
        let (left_half, right_half) = render_and_sample(&mut compositor, alpha_changed, true);
        assert!(
            (115..140).contains(&left_half),
            "half-alpha tilted center pixel should be attenuated in sRGB space (~128 sRGB), got {left_half}"
        );
        assert!(
            right_half < 5,
            "half-alpha right edge with right_fade must stay faded to black, got {right_half}"
        );

        // Zero-alpha tween start must leave the target completely untouched (black).
        let mut zero_alpha = tilt;
        zero_alpha.alpha = 0.0;
        let (left_zero, right_zero) = render_and_sample(&mut compositor, zero_alpha, false);
        assert_eq!(left_zero, 0, "zero-alpha must draw transparent");
        assert_eq!(right_zero, 0, "zero-alpha must draw transparent");

        let validation_err = crate::executor::block_on(validation_scope.pop());
        assert!(
            validation_err.is_none(),
            "expected 0 wgpu validation errors, got {validation_err:?}"
        );
    }

    #[test]
    fn clamp_scissor_rect_handles_bounds_and_degenerate_rects() {
        assert_eq!(
            clamp_scissor_rect([0, 0, 576, 720], (1280, 720)),
            Some([0, 0, 576, 720])
        );
        assert_eq!(
            clamp_scissor_rect([576, 0, 704, 720], (1280, 720)),
            Some([576, 0, 704, 720])
        );
        // Oversized width/height clamps cleanly to target bounds.
        assert_eq!(
            clamp_scissor_rect([1000, 600, 500, 500], (1280, 720)),
            Some([1000, 600, 280, 120])
        );
        // Out-of-bounds or zero-size rects return None so wgpu never sees invalid scissors.
        assert_eq!(clamp_scissor_rect([1280, 0, 100, 720], (1280, 720)), None);
        assert_eq!(clamp_scissor_rect([0, 720, 100, 100], (1280, 720)), None);
        assert_eq!(clamp_scissor_rect([0, 0, 0, 720], (1280, 720)), None);
        assert_eq!(clamp_scissor_rect([0, 0, 100, 0], (1280, 720)), None);
        assert_eq!(clamp_scissor_rect([0, 0, 100, 100], (0, 720)), None);
        assert_eq!(clamp_scissor_rect([0, 0, 100, 100], (1280, 0)), None);
    }

    #[test]
    fn wgpu_compositor_scissored_split_draws_left_tilted_and_right_flat_without_overlap() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
                ..Default::default()
            },
        ))
        .or_else(|_| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
                ..Default::default()
            }))
        });
        let Ok(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) = crate::executor::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("ui scissor split test"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            },
        )) else {
            return;
        };
        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

        let (w, h) = (128u32, 64u32);
        let split_x = 58u32;
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        let mut compositor = UiCompositor::new(&device, fmt);

        // Two distinct solid synthetic UI textures: red for left scissor, cyan for right scissor.
        let make_solid = |rgba: [u8; 4]| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("solid test ui tex"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: fmt,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let mut pixels = Vec::with_capacity((w * h * 4) as usize);
            for _ in 0..(w * h) {
                pixels.extend_from_slice(&rgba);
            }
            queue.write_texture(
                tex.as_image_copy(),
                &pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            tex
        };
        let red_tex = make_solid([255, 0, 0, 255]);
        let cyan_tex = make_solid([0, 255, 255, 255]);
        let red_view = red_tex.create_view(&Default::default());
        let cyan_view = cyan_tex.create_view(&Default::default());
        let left_tilted_bg = compositor.create_tilted_bind_group(&device, &red_view);
        let right_flat_bg = compositor.create_bind_group(&device, &cyan_view);

        let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scissor split dst"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dst_view = dst_tex.create_view(&Default::default());

        let tilt = Menu3dTilt::from_movie_pose(15.0, 96.5, 320.0);
        let _ = compositor.update_tilt_uniform(&queue, tilt, false);

        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear dst"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        let layers = [
            CachedLayerRef::new(&left_tilted_bg, true)
                .with_scissor_rect(Some([0, 0, split_x, h])),
            CachedLayerRef::new(&right_flat_bg, false)
                .with_scissor_rect(Some([split_x, 0, w - split_x, h])),
            // Out-of-bounds degenerate layer must be skipped cleanly with 0 validation errors.
            CachedLayerRef::new(&right_flat_bg, false)
                .with_scissor_rect(Some([w + 10, 0, 10, h])),
        ];
        compositor.encode_cached_layers_scissored(&mut encoder, &dst_view, (w, h), &layers);

        let bpr = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scissor split readback"),
            size: u64::from(bpr) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            dst_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mid_row = (h as usize / 2) * bpr as usize;
        // Left of split_x must be red from the tilted pass; right of split_x must be cyan from flat pass.
        let left_px = &data[mid_row + 20 * 4..mid_row + 20 * 4 + 4];
        let right_px = &data[mid_row + 96 * 4..mid_row + 96 * 4 + 4];
        assert!(left_px[0] > 240 && left_px[1] < 10 && left_px[2] < 10, "left={left_px:?}");
        assert!(right_px[0] < 10 && right_px[1] > 240 && right_px[2] > 240, "right={right_px:?}");
        drop(data);
        staging.unmap();

        let validation_err = crate::executor::block_on(validation_scope.pop());
        assert!(
            validation_err.is_none(),
            "expected 0 wgpu validation errors, got {validation_err:?}"
        );
    }

    #[test]
    fn hud_3d_warp_gameplay_with_popups_adds_left_training_and_right_cash_regions() {
        let base = Hud3dWarp::default_bl2_gameplay();
        assert_eq!(Hud3dWarp::gameplay_with_popups(false, false), base);

        let with_training = Hud3dWarp::gameplay_with_popups(true, false);
        assert_eq!(with_training.regions().len(), 6);
        assert_eq!(with_training.regions()[5].region.angle_deg, 25.0);
        assert_eq!(with_training.regions()[5].region.stage_rect, [0.0, 230.0, 390.0, 505.0]);

        let with_both = Hud3dWarp::gameplay_with_popups(true, true);
        assert_eq!(with_both.regions().len(), 7);
        assert_eq!(with_both.regions()[6].region.angle_deg, -22.0);
        assert_eq!(with_both.regions()[6].region.stage_rect, [960.0, 396.0, 1280.0, 520.0]);
    }

    #[test]
    fn hud_3d_warp_homography_round_trip_matches_hud_warp_js_model() {
        let focal = hud_warp_default_focal_px();
        assert!(
            (focal - 914.0147).abs() < 1e-3,
            "View3DFOV=70 focal length must be ~914.015 px, got {focal}"
        );

        let warp = Hud3dWarp::default_bl2_gameplay();
        assert!(warp.is_active());
        assert_eq!(warp.regions().len(), 5);
        assert!((warp.scale() - 1.095).abs() < 1e-6);

        let left = &warp.regions()[0];
        let right = &warp.regions()[1];
        let tr_top = &warp.regions()[2];
        let tr_mid = &warp.regions()[3];
        let bl_skill = &warp.regions()[4];
        assert_eq!(left.region.angle_deg, 25.0);
        assert_eq!(left.region.origin_x_stage, 120.0);
        assert_eq!(left.region.stage_rect, [0.0, 618.0, 390.0, 720.0]);
        assert_eq!(right.region.angle_deg, -25.0);
        assert_eq!(right.region.origin_x_stage, 1160.0);
        assert_eq!(right.region.stage_rect, [890.0, 618.0, 1280.0, 720.0]);
        assert_eq!(tr_top.region.angle_deg, -22.0);
        assert_eq!(tr_top.region.origin_x_stage, 1160.0);
        assert_eq!(tr_top.region.stage_rect, [930.0, 0.0, 1280.0, 132.0]);
        assert_eq!(tr_mid.region.angle_deg, -22.0);
        assert_eq!(tr_mid.region.origin_x_stage, 1160.0);
        assert_eq!(tr_mid.region.stage_rect, [720.0, 132.0, 1280.0, 396.0]);
        assert_eq!(bl_skill.region.angle_deg, 25.0);
        assert_eq!(bl_skill.region.origin_x_stage, 120.0);
        assert_eq!(bl_skill.region.stage_rect, [0.0, 560.0, 180.0, 618.0]);

        // Center HUD landmarks (crosshair, XP bar, `p1.levelClassMod`, top-center enemy target bar,
        // boss bar, `p1.WorldDiscovery`, `p1.reload`), the `p1.init` bootup center band
        // (`y = 445..508`), AND the expanded top-down subtitle band (`x = 230..1050, y = 532..615`)
        // must stay outside all warped source rects so they composite 100% unturned and un-sheared.
        let unturned_stage_pts: [(f64, f64); 21] = [
            (640.0, 360.0),  // crosshair
            (640.0, 690.0),  // XP bar center
            (411.0, 670.0),  // p1.levelClassMod left edge
            (419.3, 665.0),  // p1.xpbar left edge
            (858.4, 665.0),  // p1.xpbar right edge
            (640.0, 90.0),   // top-center target bar (p1.ring)
            (640.0, 140.0),  // center below boss bar
            (903.7, 30.0),   // p1.bossModule right edge
            (893.3, 80.0),   // p1.WorldDiscovery right edge
            (709.0, 390.0),  // p1.reload icon right edge
            (900.0, 400.0),  // p1.reload text band
            (360.0, 445.0),  // p1.init left edge top
            (360.0, 500.0),  // p1.init left edge mid
            (360.0, 508.0),  // p1.init cyan bar bottom
            (640.0, 495.0),  // p1.init center
            (880.0, 500.0),  // p1.init right edge mid
            (880.0, 508.0),  // p1.init cyan bar bottom-right
            (230.0, 532.0),  // expanded subtitle top-left
            (230.0, 615.0),  // expanded 3-line subtitle bottom-left
            (1050.0, 532.0), // expanded subtitle top-right
            (1050.0, 615.0), // expanded 3-line subtitle bottom-right
        ];
        for (sx, sy) in unturned_stage_pts {
            let u = sx / 1280.0;
            let v = sy / 720.0;
            for (idx, reg) in warp.regions().iter().enumerate() {
                assert!(
                    !reg.contains_src_uv(u, v),
                    "({sx}, {sy}) must not be inside warp region {idx}"
                );
            }
        }

        // Top-right minimap (`tr_top`) and mission tracker (`tr_mid`) share the `-22 deg` plane,
        // and `bl_skill` shares `+25 deg` with bottom-left `left`.
        assert!(
            tr_top.contains_src_uv(1150.0 / 1280.0, 80.0 / 720.0),
            "minimap center must sit inside top-right upper warp region"
        );
        assert!(
            tr_mid.contains_src_uv(1100.0 / 1280.0, 200.0 / 720.0),
            "mission tracker must sit inside top-right lower warp region"
        );
        assert!(
            bl_skill.contains_src_uv(60.0 / 1280.0, 595.0 / 720.0),
            "p1.character action skill icon must sit inside bottom-left upper warp region"
        );
        let (_, mm_top_outer) = tr_top.forward_uv(1240.0 / 1280.0, 20.0 / 720.0).unwrap();
        let (_, mm_bot_outer) = tr_top.forward_uv(1240.0 / 1280.0, 120.0 / 720.0).unwrap();
        let (_, mm_top_inner) = tr_top.forward_uv(940.0 / 1280.0, 20.0 / 720.0).unwrap();
        let (_, mm_bot_inner) = tr_top.forward_uv(940.0 / 1280.0, 120.0 / 720.0).unwrap();
        assert!(
            (mm_bot_outer - mm_top_outer) > (mm_bot_inner - mm_top_inner) + 0.005,
            "top-right upper (-22 deg) must taper toward screen center"
        );
        let (_, ms_top_outer) = tr_mid.forward_uv(1240.0 / 1280.0, 160.0 / 720.0).unwrap();
        let (_, ms_bot_outer) = tr_mid.forward_uv(1240.0 / 1280.0, 380.0 / 720.0).unwrap();
        let (_, ms_top_inner) = tr_mid.forward_uv(760.0 / 1280.0, 160.0 / 720.0).unwrap();
        let (_, ms_bot_inner) = tr_mid.forward_uv(760.0 / 1280.0, 380.0 / 720.0).unwrap();
        assert!(
            (ms_bot_outer - ms_top_outer) > (ms_bot_inner - ms_top_inner) + 0.01,
            "top-right lower (-22 deg) must taper toward screen center"
        );

        // Exact forward/inverse round-trip (< 1e-4, and < 1e-9 in f64) plus agreement with
        // `tools/hud_overlay/hud_warp.js` `projectPoint(a, ox, x_flat, y_flat)` for every sample.
        let stage_w = 1280.0_f64;
        let stage_h = 720.0_f64;
        let cx = 640.0_f64;
        let cy = 360.0_f64;
        let scale = warp.scale();
        for compiled in warp.regions() {
            let [u0, v0, u1, v1] = compiled.src_uv_rect;
            let rad = f64::from(compiled.region.angle_deg).to_radians();
            let ox = f64::from(compiled.region.origin_x_stage);
            for ix in 0..=4 {
                for iy in 0..=4 {
                    let u = f64::from(u0) + (f64::from(u1 - u0) * f64::from(ix) / 4.0);
                    let v = f64::from(v0) + (f64::from(v1 - v0) * f64::from(iy) / 4.0);
                    let (ou, ov) = compiled
                        .forward_uv(u, v)
                        .expect("forward_uv must succeed inside valid region");
                    let (ru, rv) = compiled
                        .inverse_uv(ou, ov)
                        .expect("inverse_uv must succeed for projected point");
                    assert!(
                        (ru - u).abs() < 1e-4 && (rv - v).abs() < 1e-4,
                        "f64 round-trip mismatch: ({ru}, {rv}) vs ({u}, {v})"
                    );

                    // Also verify f32 uniform round-trip (matching GPU shader precision).
                    let b = compiled.back_uv.map(|v| v as f32);
                    let ou32 = ou as f32;
                    let ov32 = ov as f32;
                    let hz = b[6] * ou32 + b[7] * ov32 + b[8];
                    assert!(hz > 1e-4, "GPU inverse homogeneous w must stay positive, got {hz}");
                    let gu = (b[0] * ou32 + b[1] * ov32 + b[2]) / hz;
                    let gv = (b[3] * ou32 + b[4] * ov32 + b[5]) / hz;
                    assert!(
                        (f64::from(gu) - u).abs() < 1e-4 && (f64::from(gv) - v).abs() < 1e-4,
                        "GPU f32 inverse mismatch: ({gu}, {gv}) vs ({u}, {v})"
                    );

                    // Cross-check against direct `projectPoint` after undoing `p1`'s 1.095 scale.
                    let x_flat = cx + (u * stage_w - cx) / scale;
                    let y_flat = cy + (v * stage_h - cy) / scale;
                    let du = x_flat - ox;
                    let w_js = focal / scale + du * sin_f64(rad);
                    let px_js = cx + (ox + du * cos_f64(rad) - cx) * focal / w_js;
                    let py_js = cy + (y_flat - cy) * focal / w_js;
                    assert!(
                        (ou * stage_w - px_js).abs() < 1e-6 && (ov * stage_h - py_js).abs() < 1e-6,
                        "forward_uv ({}, {}) != hud_warp.js ({px_js}, {py_js})",
                        ou * stage_w,
                        ov * stage_h
                    );
                }
            }
        }

        // Perspective trapezoid invariant: left cluster is taller near the outer left edge than
        // near its inner right edge (tapers toward screen center), and right cluster is its mirror.
        let (_, ly_top_outer) = left.forward_uv(60.0 / 1280.0, 560.0 / 720.0).unwrap();
        let (_, ly_bot_outer) = left.forward_uv(60.0 / 1280.0, 660.0 / 720.0).unwrap();
        let (_, ly_top_inner) = left.forward_uv(400.0 / 1280.0, 560.0 / 720.0).unwrap();
        let (_, ly_bot_inner) = left.forward_uv(400.0 / 1280.0, 660.0 / 720.0).unwrap();
        let left_outer_h = ly_bot_outer - ly_top_outer;
        let left_inner_h = ly_bot_inner - ly_top_inner;
        assert!(
            left_outer_h > left_inner_h + 0.01,
            "left cluster must taper toward screen center (outer={left_outer_h}, inner={left_inner_h})"
        );

        let (_, ry_top_outer) = right.forward_uv(1220.0 / 1280.0, 560.0 / 720.0).unwrap();
        let (_, ry_bot_outer) = right.forward_uv(1220.0 / 1280.0, 660.0 / 720.0).unwrap();
        let (_, ry_top_inner) = right.forward_uv(880.0 / 1280.0, 560.0 / 720.0).unwrap();
        let (_, ry_bot_inner) = right.forward_uv(880.0 / 1280.0, 660.0 / 720.0).unwrap();
        let right_outer_h = ry_bot_outer - ry_top_outer;
        let right_inner_h = ry_bot_inner - ry_top_inner;
        assert!(
            (right_outer_h - left_outer_h).abs() < 1e-6 && (right_inner_h - left_inner_h).abs() < 1e-6,
            "left and right BL2 clusters must be mirror-symmetric"
        );
    }

    #[test]
    fn w5_3_hud_3d_warp_keeps_top_right_minimap_echo_and_mission_modules_seam_free() {
        let warp = Hud3dWarp::default_bl2_gameplay();
        let bl_main = &warp.regions()[0];
        let tr_top = &warp.regions()[2];
        let tr_mid = &warp.regions()[3];
        let bl_skill = &warp.regions()[4];

        // L-shaped pairs `(tr_top, tr_mid)` and `(bl_main, bl_skill)` MUST share identical
        // `fwd_uv` and `back_uv` homographies so internal shared edges (`y=132`, `y=618`) have
        // 0.000 px geometric jump.
        for i in 0..9 {
            assert!(
                (tr_top.fwd_uv[i] - tr_mid.fwd_uv[i]).abs() < 1e-12
                    && (tr_top.back_uv[i] - tr_mid.back_uv[i]).abs() < 1e-12,
                "tr_top and tr_mid must share identical -22 deg homography at entry {i}"
            );
            assert!(
                (bl_main.fwd_uv[i] - bl_skill.fwd_uv[i]).abs() < 1e-12
                    && (bl_main.back_uv[i] - bl_skill.back_uv[i]).abs() < 1e-12,
                "bl_main and bl_skill must share identical +25 deg homography at entry {i}"
            );
        }

        // All `MissionNotifications` `Mod1..6` (ECHO off, ECHO on +100.7 px, and `Complete 1.4x`,
        // `x = 720..1278`, `y = 135..394`) — including points straddling legacy `x = 1020` and
        // `y = 225` — must fall strictly inside `tr_mid` (`regions[3]`).
        let mission_ys = [135.0_f64, 143.0, 167.0, 173.0, 191.0, 215.0, 224.0, 225.0, 226.0, 317.0, 394.0];
        let mission_xs = [720.0_f64, 760.0, 920.0, 1019.0, 1020.0, 1021.0, 1160.0, 1278.0];
        for &sy in &mission_ys {
            for &sx in &mission_xs {
                let u = sx / 1280.0;
                let v = sy / 720.0;
                assert!(
                    tr_mid.contains_src_uv(u, v),
                    "mission module point ({sx}, {sy}) must sit inside tr_mid -22 deg plane"
                );
                for (idx, reg) in warp.regions().iter().enumerate() {
                    assert_eq!(
                        reg.contains_src_uv(u, v),
                        idx == 3,
                        "mission point ({sx}, {sy}) matched unexpected warp region {idx}"
                    );
                }
            }
        }

        // All of `minimapEcho` (`minimap` + `echo` portrait/caller name, `x = 960..1270`,
        // `y = 10..149`) sits strictly inside the unified `-22 deg` union `tr_top U tr_mid`
        // (exactly one region owns every point, with zero gap at `y = 132.0`).
        let minimap_ys = [10.0_f64, 48.0, 80.0, 131.5, 132.0, 132.5, 140.0, 149.0];
        let minimap_xs = [960.0_f64, 1019.0, 1020.0, 1021.0, 1160.0, 1270.0];
        for &sy in &minimap_ys {
            for &sx in &minimap_xs {
                let u = sx / 1280.0;
                let v = sy / 720.0;
                let in_top = tr_top.contains_src_uv(u, v);
                let in_mid = tr_mid.contains_src_uv(u, v);
                assert!(
                    in_top ^ in_mid,
                    "minimapEcho point ({sx}, {sy}) must belong to exactly one of tr_top/tr_mid"
                );
            }
        }

        // `WorldDiscovery` (`x = 385..893, y = 24..125`), `bossModule` (`x = 315..904, y = 1..63`),
        // and `reload` (`x = 667..709, y = 386..432`; `x = 706..1089, y = 398..458`) must stay
        // completely unwarped (outside all 5 regions).
        let flat_check_boxes: [(&str, [f64; 3], [f64; 3]); 4] = [
            ("WorldDiscovery", [385.0, 640.0, 893.0], [24.0, 75.0, 125.0]),
            ("bossModule", [315.0, 640.0, 904.0], [1.0, 32.0, 63.0]),
            ("reload_icon", [667.0, 688.0, 709.0], [386.0, 410.0, 432.0]),
            ("reload_text", [706.0, 900.0, 1089.0], [398.0, 428.0, 458.0]),
        ];
        for (name, xs, ys) in flat_check_boxes {
            for &sy in &ys {
                for &sx in &xs {
                    let u = sx / 1280.0;
                    let v = sy / 720.0;
                    for (idx, reg) in warp.regions().iter().enumerate() {
                        assert!(
                            !reg.contains_src_uv(u, v),
                            "{name} point ({sx}, {sy}) must stay flat (hit warp region {idx})"
                        );
                    }
                }
            }
        }

        // Continuity across `x = 1020`, `y = 132` (`tr_top` -> `tr_mid`), `y = 225`, and `y = 618`
        // (`bl_skill` -> `bl_main`): adjacent samples project smoothly with zero shear jump.
        let (mu_l, mv_l) = tr_top.forward_uv(1019.5 / 1280.0, 80.0 / 720.0).unwrap();
        let (mu_r, mv_r) = tr_top.forward_uv(1020.5 / 1280.0, 80.0 / 720.0).unwrap();
        assert!(
            (mu_r - mu_l).abs() < 0.003 && (mv_r - mv_l).abs() < 0.003,
            "tr_top must be continuous across x=1020: ({mu_l}, {mv_l}) vs ({mu_r}, {mv_r})"
        );
        let (su_l, sv_l) = tr_mid.forward_uv(1019.5 / 1280.0, 180.0 / 720.0).unwrap();
        let (su_r, sv_r) = tr_mid.forward_uv(1020.5 / 1280.0, 180.0 / 720.0).unwrap();
        assert!(
            (su_r - su_l).abs() < 0.003 && (sv_r - sv_l).abs() < 0.003,
            "tr_mid must be continuous across x=1020: ({su_l}, {sv_l}) vs ({su_r}, {sv_r})"
        );
        let (tu_t, tv_t) = tr_top.forward_uv(1100.0 / 1280.0, 132.0 / 720.0).unwrap();
        let (tu_b, tv_b) = tr_mid.forward_uv(1100.0 / 1280.0, 132.0 / 720.0).unwrap();
        assert!(
            (tu_b - tu_t).abs() < 1e-12 && (tv_b - tv_t).abs() < 1e-12,
            "tr_top and tr_mid must match identically at y=132: ({tu_t}, {tv_t}) vs ({tu_b}, {tv_b})"
        );
        let (yu_t, yv_t) = tr_mid.forward_uv(1050.0 / 1280.0, 224.5 / 720.0).unwrap();
        let (yu_b, yv_b) = tr_mid.forward_uv(1050.0 / 1280.0, 225.5 / 720.0).unwrap();
        assert!(
            (yu_b - yu_t).abs() < 0.003 && (yv_b - yv_t).abs() < 0.003,
            "MissionNotifications must be continuous across y=225: ({yu_t}, {yv_t}) vs ({yu_b}, {yv_b})"
        );
        let (bu_t, bv_t) = bl_skill.forward_uv(60.0 / 1280.0, 618.0 / 720.0).unwrap();
        let (bu_b, bv_b) = bl_main.forward_uv(60.0 / 1280.0, 618.0 / 720.0).unwrap();
        assert!(
            (bu_b - bu_t).abs() < 1e-12 && (bv_b - bv_t).abs() < 1e-12,
            "bl_skill and bl_main must match identically at y=618: ({bu_t}, {bv_t}) vs ({bu_b}, {bv_b})"
        );
    }

    #[test]
    fn hud_3d_warp_rejects_nan_non_finite_and_degenerate_inputs() {
        assert!(!Hud3dWarp::identity().is_active());
        assert!(Hud3dWarp::identity().regions().is_empty());

        let bad_regions = [
            // Non-finite angle, origin, and rect coordinates.
            HudWarpRegion { angle_deg: f32::NAN, origin_x_stage: 120.0, stage_rect: [0.0, 470.0, 440.0, 720.0] },
            HudWarpRegion { angle_deg: f32::INFINITY, origin_x_stage: 120.0, stage_rect: [0.0, 470.0, 440.0, 720.0] },
            HudWarpRegion { angle_deg: 25.0, origin_x_stage: f32::NAN, stage_rect: [0.0, 470.0, 440.0, 720.0] },
            HudWarpRegion { angle_deg: 25.0, origin_x_stage: 120.0, stage_rect: [0.0, f32::NAN, 440.0, 720.0] },
            // Zero and extreme near-singular angles.
            HudWarpRegion { angle_deg: 0.0, origin_x_stage: 120.0, stage_rect: [0.0, 470.0, 440.0, 720.0] },
            HudWarpRegion { angle_deg: 89.0, origin_x_stage: 120.0, stage_rect: [0.0, 470.0, 440.0, 720.0] },
            HudWarpRegion { angle_deg: -85.0, origin_x_stage: 1160.0, stage_rect: [840.0, 470.0, 1280.0, 720.0] },
            // Empty / inverted / completely off-stage rectangles.
            HudWarpRegion { angle_deg: 25.0, origin_x_stage: 120.0, stage_rect: [440.0, 470.0, 440.0, 720.0] },
            HudWarpRegion { angle_deg: 25.0, origin_x_stage: 120.0, stage_rect: [500.0, 470.0, 440.0, 720.0] },
            HudWarpRegion { angle_deg: 25.0, origin_x_stage: 120.0, stage_rect: [0.0, 720.0, 440.0, 470.0] },
            HudWarpRegion { angle_deg: 25.0, origin_x_stage: 120.0, stage_rect: [-200.0, 470.0, -10.0, 720.0] },
            HudWarpRegion { angle_deg: 25.0, origin_x_stage: 120.0, stage_rect: [1300.0, 470.0, 1500.0, 720.0] },
        ];
        let rejected = Hud3dWarp::from_regions(&bad_regions);
        assert!(!rejected.is_active(), "all degenerate regions must be rejected");

        // Invalid focal length or scale returns inactive warp.
        let valid_reg = [HudWarpRegion {
            angle_deg: 25.0,
            origin_x_stage: 120.0,
            stage_rect: [0.0, 470.0, 440.0, 720.0],
        }];
        assert!(!Hud3dWarp::with_params(&valid_reg, f64::NAN, 1.095).is_active());
        assert!(!Hud3dWarp::with_params(&valid_reg, 0.0, 1.095).is_active());
        assert!(!Hud3dWarp::with_params(&valid_reg, -500.0, 1.095).is_active());
        assert!(!Hud3dWarp::with_params(&valid_reg, 914.0, f64::NAN).is_active());
        assert!(!Hud3dWarp::with_params(&valid_reg, 914.0, 0.0).is_active());
        assert!(!Hud3dWarp::with_params(&valid_reg, 914.0, -1.0).is_active());

        // Tiny focal length pushing a corner behind the camera plane must be rejected.
        let behind_cam = [HudWarpRegion {
            angle_deg: 70.0,
            origin_x_stage: 640.0,
            stage_rect: [0.0, 0.0, 1280.0, 720.0],
        }];
        assert!(!Hud3dWarp::with_params(&behind_cam, 100.0, 1.0).is_active());

        // Singular 3x3 matrix returns None from mat3_inv.
        assert!(mat3_inv(&[1.0, 2.0, 3.0, 2.0, 4.0, 6.0, 0.0, 0.0, 0.0]).is_none());

        // Region count caps cleanly at MAX_HUD_WARP_REGIONS (8).
        let many: Vec<HudWarpRegion> = (0..12)
            .map(|i| {
                let x0 = (i as f32) * 40.0;
                HudWarpRegion {
                    angle_deg: 15.0,
                    origin_x_stage: x0 + 20.0,
                    stage_rect: [x0, 500.0, x0 + 30.0, 700.0],
                }
            })
            .collect();
        let capped = Hud3dWarp::from_regions(&many);
        assert_eq!(capped.regions().len(), MAX_HUD_WARP_REGIONS);
    }

    #[test]
    fn recommended_ui_render_size_supersamples_discrete_and_preserves_integrated() {
        // Discrete GPU below 1080p: 2x supersampling capped at 2560x1440.
        assert_eq!(recommended_ui_render_size(1280, 720, false), (2560, 1440));
        assert_eq!(recommended_ui_render_size(800, 600, false), (1600, 1200));
        // Discrete GPU at 1080p+: 1x native resolution clamped to 2560x1440.
        assert_eq!(recommended_ui_render_size(1920, 1080, false), (1920, 1080));
        assert_eq!(recommended_ui_render_size(2560, 1440, false), (2560, 1440));
        assert_eq!(recommended_ui_render_size(3840, 2160, false), (2560, 1440));
        assert_eq!(recommended_ui_render_size(u32::MAX, u32::MAX, false), (2560, 1440));

        // Integrated GPU: 1x native viewport size.
        assert_eq!(recommended_ui_render_size(1280, 720, true), (1280, 720));
        assert_eq!(recommended_ui_render_size(1920, 1080, true), (1920, 1080));
        assert_eq!(recommended_ui_render_size(800, 600, true), (800, 600));

        // Zero dimensions clamp cleanly to non-zero extents.
        assert_eq!(recommended_ui_render_size(0, 0, true), (1, 1));
        assert_eq!(recommended_ui_render_size(0, 0, false), (2, 2));
    }

    #[test]
    fn hud_warp_uniform_packs_precomputed_same_plane_neighbor_masks() {
        let warp = Hud3dWarp::default_bl2_gameplay();
        let bytes = encode_hud_warp_uniform_bytes(&warp);
        let mask_of = |idx: usize| -> u32 {
            let off = 16 + idx * 64 + 12; // back_row0.w
            let f = f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
            (f + 0.5) as u32
        };
        // Region 0 (BL main) touches Region 4 on top -> bit 0 (1).
        assert_eq!(mask_of(0), 1);
        // Region 1 (BR) has no same-plane sibling -> 0.
        assert_eq!(mask_of(1), 0);
        // Region 2 (TR upper) touches Region 3 on bottom -> bit 1 (2).
        assert_eq!(mask_of(2), 2);
        // Region 3 (TR lower) touches Region 2 on top -> bit 0 (1).
        assert_eq!(mask_of(3), 1);
        // Region 4 (BL upper) touches Region 0 on bottom -> bit 1 (2).
        assert_eq!(mask_of(4), 2);
    }

    #[test]
    fn wgpu_compositor_encode_hud_warped_validates_and_renders_1x_and_2x_cleanly() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("ui hud warp validation test"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            }))
        else {
            return;
        };

        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let warp = Hud3dWarp::default_bl2_gameplay();

        // Build synthetic HUD texture (painted differently in center, left cluster, right cluster):
        // - Center crosshair band: bright green [0, 255, 0, 255]
        // - Left cluster rect [0, 618, 390, 720]: solid red [255, 0, 0, 255]
        // - Right cluster rect [890, 618, 1280, 720]: solid cyan [0, 255, 255, 255]
        let make_hud_tex = |src_w: u32, src_h: u32| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("synthetic hud warp source"),
                size: wgpu::Extent3d {
                    width: src_w,
                    height: src_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let mut pixels = vec![0u8; (src_w * src_h * 4) as usize];
            for y in 0..src_h {
                let sy = ((y as f32) + 0.5) / (src_h as f32) * HUD_WARP_STAGE_HEIGHT;
                for x in 0..src_w {
                    let sx = ((x as f32) + 0.5) / (src_w as f32) * HUD_WARP_STAGE_WIDTH;
                    let idx = ((y * src_w + x) * 4) as usize;
                    let rgba = if sx < 390.0 && sy >= 618.0 {
                        [255, 0, 0, 255]
                    } else if sx >= 890.0 && sy >= 618.0 {
                        [0, 255, 255, 255]
                    } else if (sx - 640.0).abs() < 60.0 && (sy - 360.0).abs() < 60.0 {
                        [0, 255, 0, 255]
                    } else {
                        [0, 0, 0, 0]
                    };
                    pixels[idx..idx + 4].copy_from_slice(&rgba);
                }
            }
            queue.write_texture(
                tex.as_image_copy(),
                &pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(src_w * 4),
                    rows_per_image: Some(src_h),
                },
                wgpu::Extent3d {
                    width: src_w,
                    height: src_h,
                    depth_or_array_layers: 1,
                },
            );
            tex
        };

        let (dst_w, dst_h) = (160u32, 90u32);
        let tex_1x = make_hud_tex(dst_w, dst_h);
        let tex_2x = make_hud_tex(dst_w * 2, dst_h * 2);
        let view_1x = tex_1x.create_view(&Default::default());
        let view_2x = tex_2x.create_view(&Default::default());

        for fmt in [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8UnormSrgb] {
            let mut compositor = UiCompositor::new(&device, fmt);
            assert!(
                compositor.update_hud_warp_uniform(&queue, &warp),
                "first active HUD warp upload must write uniform buffer"
            );
            assert!(
                !compositor.update_hud_warp_uniform(&queue, &warp),
                "identical HUD warp upload must be skipped cleanly"
            );

            for (label, src_view) in [("1x", &view_1x), ("2x", &view_2x)] {
                let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("hud warp render target"),
                    size: wgpu::Extent3d {
                        width: dst_w,
                        height: dst_h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: fmt,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let dst_view = dst_tex.create_view(&Default::default());
                let mut encoder = device.create_command_encoder(&Default::default());
                {
                    let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("clear hud warp target"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &dst_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                }
                compositor.encode_hud_warped(&mut encoder, &dst_view, src_view, &warp);

                let bpr = (dst_w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
                    * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
                let staging = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("hud warp readback"),
                    size: u64::from(bpr) * u64::from(dst_h),
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                });
                encoder.copy_texture_to_buffer(
                    dst_tex.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &staging,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(bpr),
                            rows_per_image: Some(dst_h),
                        },
                    },
                    wgpu::Extent3d {
                        width: dst_w,
                        height: dst_h,
                        depth_or_array_layers: 1,
                    },
                );
                queue.submit([encoder.finish()]);
                let slice = staging.slice(..);
                let (tx, rx) = std::sync::mpsc::channel();
                slice.map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r);
                });
                let _ = device.poll(wgpu::PollType::wait_indefinitely());
                rx.recv().unwrap().unwrap();
                let data = slice.get_mapped_range().unwrap();
                let sample_px = |sx: f32, sy: f32| -> [u8; 4] {
                    let px = ((sx / HUD_WARP_STAGE_WIDTH) * (dst_w as f32))
                        .floor()
                        .clamp(0.0, (dst_w - 1) as f32) as usize;
                    let py = ((sy / HUD_WARP_STAGE_HEIGHT) * (dst_h as f32))
                        .floor()
                        .clamp(0.0, (dst_h - 1) as f32) as usize;
                    let off = py * bpr as usize + px * 4;
                    [data[off], data[off + 1], data[off + 2], data[off + 3]]
                };

                // Center crosshair stays 100% unturned bright green.
                let center = sample_px(640.0, 360.0);
                assert!(
                    center[0] < 10 && center[1] > 240 && center[2] < 10,
                    "{fmt:?} {label} center crosshair={center:?}"
                );
                // Interior of warped left cluster (`y >= 618`) is bright red.
                let left_mid = sample_px(200.0, 650.0);
                assert!(
                    left_mid[0] > 240 && left_mid[1] < 10 && left_mid[2] < 10,
                    "{fmt:?} {label} left cluster={left_mid:?}"
                );
                // Interior of warped right cluster (`y >= 618`) is bright cyan.
                let right_mid = sample_px(1080.0, 650.0);
                assert!(
                    right_mid[0] < 10 && right_mid[1] > 240 && right_mid[2] > 240,
                    "{fmt:?} {label} right cluster={right_mid:?}"
                );
                // Bottom-inner corner of the original unwarped left rect (x=375, y=710) lies
                // below the tapered bottom trapezoid edge (~y=675) and MUST stay black (zero ghost).
                let vacated_left = sample_px(375.0, 710.0);
                assert!(
                    vacated_left[0] < 10 && vacated_left[1] < 10 && vacated_left[2] < 10,
                    "{fmt:?} {label} vacated left corner must have no ghost double-image, got {vacated_left:?}"
                );
                let vacated_right = sample_px(905.0, 710.0);
                assert!(
                    vacated_right[0] < 10 && vacated_right[1] < 10 && vacated_right[2] < 10,
                    "{fmt:?} {label} vacated right corner must have no ghost double-image, got {vacated_right:?}"
                );
                drop(data);
                staging.unmap();
            }

            // Exercise persistent bind group path + inactive identity fallback path too.
            let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("hud warp persistent target"),
                size: wgpu::Extent3d {
                    width: dst_w,
                    height: dst_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: fmt,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let dst_view = dst_tex.create_view(&Default::default());
            let persistent_bg = compositor.create_hud_warp_bind_group(&device, &view_2x);
            let mut encoder = device.create_command_encoder(&Default::default());
            compositor.encode_hud_warp_bind_group(&mut encoder, &dst_view, &persistent_bg);
            compositor.encode_hud_warped(&mut encoder, &dst_view, &view_1x, &Hud3dWarp::identity());
            queue.submit([encoder.finish()]);
        }

        let validation_err = crate::executor::block_on(validation_scope.pop());
        assert!(
            validation_err.is_none(),
            "expected 0 wgpu validation errors in hud warp pipeline, got {validation_err:?}"
        );
    }

    /// Helper: renders a `1280x720` RGBA8 source buffer through `UiCompositor::encode_hud_warped`
    /// onto a `1280x720` transparent target (`Rgba8Unorm`) and returns `(rgba_rows, bytes_per_row)`
    /// plus `None` if no wgpu adapter/device is available on this machine.
    fn render_hud_warp_1280x720_readback(
        src_pixels: &[u8],
        src_w: u32,
        src_h: u32,
        warp: &Hud3dWarp,
    ) -> Option<(Vec<u8>, u32)> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })?;
        let (device, queue) =
            crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("ui hud warp pixel readback regression test"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            }))
            .ok()?;

        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (dst_w, dst_h) = (1280u32, 720u32);
        let fmt = wgpu::TextureFormat::Rgba8Unorm;

        let src_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hud warp regression source"),
            size: wgpu::Extent3d {
                width: src_w,
                height: src_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            src_tex.as_image_copy(),
            src_pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(src_w * 4),
                rows_per_image: Some(src_h),
            },
            wgpu::Extent3d {
                width: src_w,
                height: src_h,
                depth_or_array_layers: 1,
            },
        );
        let src_view = src_tex.create_view(&Default::default());

        let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hud warp regression target"),
            size: wgpu::Extent3d {
                width: dst_w,
                height: dst_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dst_view = dst_tex.create_view(&Default::default());

        let compositor = UiCompositor::new(&device, fmt);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear hud warp regression target"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        compositor.encode_hud_warped(&mut encoder, &dst_view, &src_view, warp);

        let bpr = (dst_w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud warp regression readback"),
            size: u64::from(bpr) * u64::from(dst_h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            dst_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(dst_h),
                },
            },
            wgpu::Extent3d {
                width: dst_w,
                height: dst_h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let bytes = slice.get_mapped_range().unwrap().to_vec();
        staging.unmap();

        let validation_err = crate::executor::block_on(validation_scope.pop());
        assert!(
            validation_err.is_none(),
            "expected 0 wgpu validation errors, got {validation_err:?}"
        );
        Some((bytes, bpr))
    }

    #[test]
    fn wgpu_hud_warp_xp_bar_and_level_class_mod_zero_clipping() {
        let warp = Hud3dWarp::default_bl2_gameplay();
        let (w, h) = (1280u32, 720u32);
        let mut src = vec![0u8; (w * h * 4) as usize];
        // Paint solid cyan across `p1.levelClassMod U p1.xpbar` (`x = 411..859, y = 657..710`).
        for y in 657u32..710u32 {
            for x in 411u32..859u32 {
                let off = ((y * w + x) * 4) as usize;
                src[off..off + 4].copy_from_slice(&[0, 255, 255, 255]);
            }
        }
        let Some((dst, bpr)) = render_hud_warp_1280x720_readback(&src, w, h, &warp) else {
            return;
        };
        let px_at = |x: u32, y: u32| -> [u8; 4] {
            let off = (y * bpr + x * 4) as usize;
            [dst[off], dst[off + 1], dst[off + 2], dst[off + 3]]
        };

        // Every pixel inside `[412..858, 658..686]` MUST remain solid cyan at its exact unwarped
        // coordinates (0 px clipped on left or right).
        for y in 658u32..686u32 {
            for x in 412u32..858u32 {
                let p = px_at(x, y);
                assert!(
                    p[0] <= 5 && p[1] >= 250 && p[2] >= 250 && p[3] >= 250,
                    "XP bar pixel ({x}, {y}) was clipped or warped: {p:?}"
                );
            }
        }

        // Zero cyan pixels may appear in the upward projection zones (`y = 605..645`,
        // `x = 400..455` on the left and `x = 825..880` on the right).
        for y in 605u32..645u32 {
            for x in (400u32..455u32).chain(825u32..880u32) {
                let p = px_at(x, y);
                assert!(
                    p[1] <= 5 && p[2] <= 5 && p[3] <= 5,
                    "unexpected upward-projected cyan pixel at ({x}, {y}): {p:?}"
                );
            }
        }
    }

    #[test]
    fn wgpu_hud_warp_top_right_zero_shear_and_shared_edge_zero_hairline_seam() {
        let warp = Hud3dWarp::default_bl2_gameplay();
        let tr_top = &warp.regions()[2];
        let tr_mid = &warp.regions()[3];
        let bl_skill = &warp.regions()[4];

        for scale_mult in [1u32, 2u32] {
            let (sw, sh) = (1280u32 * scale_mult, 720u32 * scale_mult);
            let mut src = vec![0u8; (sw * sh * 4) as usize];
            let mut paint_stage_rect = |x0: u32, y0: u32, x1: u32, y1: u32, rgba: [u8; 4]| {
                for y in (y0 * scale_mult)..(y1 * scale_mult) {
                    for x in (x0 * scale_mult)..(x1 * scale_mult) {
                        let off = ((y * sw + x) * 4) as usize;
                        src[off..off + 4].copy_from_slice(&rgba);
                    }
                }
            };
            // 1. Solid yellow across "Flip power breaker switch" (`x = 760..1260, y = 172..192`).
            paint_stage_rect(760, 172, 1260, 192, [255, 255, 0, 255]);
            // 2. Solid magenta across `minimapEcho` (`x = 960..1265, y = 100..149`, crossing `y = 132`).
            paint_stage_rect(960, 100, 1265, 149, [255, 0, 255, 255]);
            // 3. Solid green across `p1.character` (`x = 25..100, y = 580..630`, crossing `y = 618`).
            paint_stage_rect(25, 580, 100, 630, [0, 255, 0, 255]);

            let Some((dst, bpr)) = render_hud_warp_1280x720_readback(&src, sw, sh, &warp) else {
                return;
            };
            let px_at = |x: u32, y: u32| -> [u8; 4] {
                let off = (y * bpr + x * 4) as usize;
                [dst[off], dst[off + 1], dst[off + 2], dst[off + 3]]
            };

            // 1a. Zero flat yellow pixels left behind at `x = 950..=1020, y = 175`.
            for x in 950u32..=1020u32 {
                let p = px_at(x, 175);
                assert!(
                    p[0] <= 5 && p[1] <= 5 && p[3] <= 5,
                    "{scale_mult}x flat yellow ghost leaked at ({x}, 175): {p:?}"
                );
            }

            // 1b. Along the projected image of `(x = 770..=1250, y = 182)`, projected Y decreases
            // monotonically across legacy `x_screen = 1005` and every sampled pixel is solid yellow.
            let mut prev_py: Option<f64> = None;
            let mut crossed_legacy_1005 = false;
            for sx in (770u32..=1250u32).step_by(2) {
                let (ou, ov) = tr_mid
                    .forward_uv(f64::from(sx) / 1280.0, 182.0 / 720.0)
                    .expect("forward_uv inside MissionNotifications");
                let px = ou * 1280.0;
                let py = ov * 720.0;
                if let Some(prev) = prev_py {
                    assert!(
                        py < prev,
                        "{scale_mult}x projected Y must decrease monotonically at sx={sx}: py={py:?} vs prev={prev:?}"
                    );
                }
                prev_py = Some(py);
                if px >= 1004.0 && px <= 1007.0 {
                    crossed_legacy_1005 = true;
                }
                let p = px_at(px.floor().clamp(0.0, 1279.0) as u32, py.floor().clamp(0.0, 719.0) as u32);
                assert!(
                    p[0] >= 250 && p[1] >= 250 && p[2] <= 5 && p[3] >= 250,
                    "{scale_mult}x yellow mission bar broken at sx={sx} -> ({px:?}, {py:?}): {p:?}"
                );
            }
            assert!(crossed_legacy_1005, "sweep must cross legacy x_screen = 1005");

            // 1c. Directly verify measured yellow vertical centroid across `x_screen = 960..=1050`
            // (straddling `x = 1005`) is monotonic with no vertical shear step (> 1.0 px).
            let mut prev_centroid: Option<f64> = None;
            for x in 960u32..=1050u32 {
                let mut sum_y = 0.0_f64;
                let mut count = 0u32;
                for y in 165u32..=220u32 {
                    let p = px_at(x, y);
                    if p[0] >= 200 && p[1] >= 200 && p[2] <= 20 && p[3] >= 200 {
                        sum_y += f64::from(y);
                        count += 1;
                    }
                }
                assert!(
                    count >= 14,
                    "{scale_mult}x yellow mission bar too thin at x_screen={x}: {count} px"
                );
                let centroid = sum_y / f64::from(count);
                if let Some(prev) = prev_centroid {
                    assert!(
                        centroid <= prev + 0.35 && (prev - centroid).abs() <= 1.0,
                        "{scale_mult}x yellow shear jump at x_screen={x}: centroid={centroid:?} vs prev={prev:?}"
                    );
                }
                prev_centroid = Some(centroid);
            }

            // 2a. Zero transparent/dark 1 px hairline seam along projected `y_tex = 132.0`
            // (`x_tex = 980..=1250`, shared internal edge of `tr_top` and `tr_mid`).
            for sx in 980u32..=1250u32 {
                let (ou, ov) = tr_top
                    .forward_uv(f64::from(sx) / 1280.0, 132.0 / 720.0)
                    .expect("forward_uv on y=132 shared edge");
                let px = (ou * 1280.0).floor().clamp(0.0, 1279.0) as u32;
                let py_center = (ov * 720.0).floor().clamp(1.0, 718.0) as u32;
                for py in (py_center - 1)..=(py_center + 1) {
                    let p = px_at(px, py);
                    assert!(
                        p[0] >= 250 && p[1] <= 5 && p[2] >= 250 && p[3] >= 250,
                        "{scale_mult}x hairline seam along y_tex=132 at sx={sx} -> ({px}, {py}): {p:?}"
                    );
                }
            }

            // 2b. Zero transparent/dark 1 px hairline seam along projected `y_tex = 618.0`
            // (`x_tex = 35..=95`, shared internal edge of `bl_skill` and `bl_main`).
            for sx in 35u32..=95u32 {
                let (ou, ov) = bl_skill
                    .forward_uv(f64::from(sx) / 1280.0, 618.0 / 720.0)
                    .expect("forward_uv on y=618 shared edge");
                let px = (ou * 1280.0).floor().clamp(0.0, 1279.0) as u32;
                let py_center = (ov * 720.0).floor().clamp(1.0, 718.0) as u32;
                for py in (py_center - 1)..=(py_center + 1) {
                    let p = px_at(px, py);
                    assert!(
                        p[0] <= 5 && p[1] >= 250 && p[2] <= 5 && p[3] >= 250,
                        "{scale_mult}x hairline seam along y_tex=618 at sx={sx} -> ({px}, {py}): {p:?}"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod combat_callout_styling_tests {
    use super::*;

    #[test]
    fn all_nine_combat_callout_presets_have_distinct_colors_and_expected_banners() {
        let kinds = [
            CombatCalloutKind::Normal,
            CombatCalloutKind::Critical,
            CombatCalloutKind::Fire,
            CombatCalloutKind::Shock,
            CombatCalloutKind::Corrosive,
            CombatCalloutKind::Slag,
            CombatCalloutKind::Explosive,
            CombatCalloutKind::Heal,
            CombatCalloutKind::Resist,
        ];
        let mut seen_fills = std::collections::BTreeSet::new();
        for kind in kinds {
            let style = kind.style();
            assert!(seen_fills.insert(style.fill_srgb), "duplicate color for {kind:?}");
            assert!(style.base_scale > 0.0 && style.pop_peak_scale >= style.base_scale);
            assert!(
                (COMBAT_CALLOUT_MIN_LIFETIME_SEC..=COMBAT_CALLOUT_MAX_LIFETIME_SEC)
                    .contains(&style.lifetime_sec)
            );
            assert!(kind.fill_hex().starts_with('#') && kind.fill_hex().len() == 7);
        }
        assert_eq!(CombatCalloutKind::Critical.style().banner_text, Some("CRITICAL!"));
        assert_eq!(CombatCalloutKind::Resist.style().banner_text, Some("RESIST"));
        assert_eq!(CombatCalloutKind::Fire.style().banner_text, None);
        assert_eq!(CombatCalloutKind::Heal.format_number_text(42.4), "+42");
        assert_eq!(CombatCalloutKind::Resist.format_number_text(0.0), "RESIST");
    }

    #[test]
    fn simultaneous_shotgun_pellets_spread_deterministically_without_pixel_overlap() {
        let radius = COMBAT_CALLOUT_DEFAULT_JITTER_RADIUS_PX;
        let offsets: Vec<f32> = (0..10)
            .map(|pellet| combat_callout_horizontal_jitter_px(0x1234_ABCD, pellet, radius))
            .collect();
        // Deterministic across repeated calls.
        for (idx, &off) in offsets.iter().enumerate() {
            assert_eq!(
                off,
                combat_callout_horizontal_jitter_px(0x1234_ABCD, idx as u32, radius)
            );
            assert!(off.is_finite() && off.abs() <= radius);
        }
        // Every pair of pellets in a 10-pellet burst stays clearly separated (>= 3.5 px at 28 px radius).
        for i in 0..offsets.len() {
            for j in (i + 1)..offsets.len() {
                let sep = (offsets[i] - offsets[j]).abs();
                assert!(
                    sep >= 3.5,
                    "pellets {i} ({}) and {j} ({}) overlapped too closely (sep={sep})",
                    offsets[i],
                    offsets[j]
                );
            }
        }
        // Non-finite or non-positive spread radius returns 0.0 safely.
        assert_eq!(combat_callout_horizontal_jitter_px(7, 0, f32::NAN), 0.0);
        assert_eq!(combat_callout_horizontal_jitter_px(7, 0, f32::INFINITY), 0.0);
        assert_eq!(combat_callout_horizontal_jitter_px(7, 0, -5.0), 0.0);
    }

    #[test]
    fn evaluate_combat_callout_clamps_lifetime_sanitizes_nan_and_computes_pop_fade() {
        // Non-finite / negative / expired inputs return None.
        assert!(evaluate_combat_callout(&CombatCalloutSpec::new(
            CombatCalloutKind::Fire,
            f32::NAN,
            [640.0, 360.0],
            0.1
        ))
        .is_none());
        assert!(evaluate_combat_callout(&CombatCalloutSpec::new(
            CombatCalloutKind::Shock,
            50.0,
            [f32::INFINITY, 360.0],
            0.1
        ))
        .is_none());
        assert!(evaluate_combat_callout(&CombatCalloutSpec::new(
            CombatCalloutKind::Slag,
            50.0,
            [640.0, 360.0],
            -0.05
        ))
        .is_none());
        assert!(evaluate_combat_callout(&CombatCalloutSpec::new(
            CombatCalloutKind::Normal,
            50.0,
            [640.0, 360.0],
            1.15
        ))
        .is_none());

        // Extreme lifetime clamps cleanly to COMBAT_CALLOUT_MAX_LIFETIME_SEC (3.0s).
        let clamped_spec = CombatCalloutSpec::new(CombatCalloutKind::Critical, 999.0, [640.0, 360.0], 0.0)
            .with_lifetime(999.0);
        let at_start = evaluate_combat_callout(&clamped_spec).expect("valid start");
        assert_eq!(at_start.banner_text, Some("CRITICAL!"));
        assert_eq!(at_start.number_text, "999");
        assert!((at_start.scale - CombatCalloutKind::Critical.style().pop_peak_scale).abs() < 1e-5);
        assert!((at_start.alpha - 1.0).abs() < 1e-5);

        let expired_clamped = CombatCalloutSpec::new(CombatCalloutKind::Critical, 999.0, [640.0, 360.0], 3.01)
            .with_lifetime(999.0);
        assert!(evaluate_combat_callout(&expired_clamped).is_none());

        // Batch cap prioritizes Critical hits over older Normal ticks.
        let batch = vec![
            CombatCalloutSpec::new(CombatCalloutKind::Normal, 12.0, [600.0, 300.0], 0.5),
            CombatCalloutSpec::new(CombatCalloutKind::Corrosive, 18.0, [600.0, 300.0], 0.4).with_dot(true),
            CombatCalloutSpec::new(CombatCalloutKind::Critical, 250.0, [600.0, 300.0], 0.6),
        ];
        let out = evaluate_combat_callout_batch(&batch, 1);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, CombatCalloutKind::Critical);
    }

    #[test]
    fn non_srgb_companion_format_maps_srgb_targets_and_preserves_unorm() {
        assert_eq!(
            non_srgb_companion_format(wgpu::TextureFormat::Bgra8UnormSrgb),
            wgpu::TextureFormat::Bgra8Unorm
        );
        assert_eq!(
            non_srgb_companion_format(wgpu::TextureFormat::Rgba8UnormSrgb),
            wgpu::TextureFormat::Rgba8Unorm
        );
        assert_eq!(
            non_srgb_companion_format(wgpu::TextureFormat::Bgra8Unorm),
            wgpu::TextureFormat::Bgra8Unorm
        );
        assert_eq!(
            non_srgb_companion_format(wgpu::TextureFormat::Rgba8Unorm),
            wgpu::TextureFormat::Rgba8Unorm
        );
    }

    /// Verifies BL2 Scaleform sRGB-space HUD compositing (`D3DRS_SRGBWRITEENABLE = FALSE`,
    /// live-confirmed `ORACLE-LIVE-3` `WillowHUDGFxMovie_4.bEnableGammaCorrection = False`):
    /// compositing a semi-transparent black HUD border (`alpha = 230/256 ≈ 229/255`, matching
    /// `p1.xpbar`) over bright snow (`128/255` sRGB) produces `<= 16/255` jet-black (`~13/255`,
    /// matching `ref_01.png` `p5 = 13.8`) across:
    /// 1. Direct non-sRGB companion view on an `Rgba8UnormSrgb` target (`view_formats: &[Rgba8Unorm]`);
    /// 2. `COPY_SRC` offscreen capture bridge (`Rgba8UnormSrgb` with `view_formats: &[]`);
    /// 3. Native `Rgba8Unorm` non-sRGB target;
    /// while legacy `Rgba8UnormSrgb` without `view_formats` or `COPY_SRC` still encodes cleanly
    /// with zero wgpu validation errors.
    #[test]
    fn wgpu_srgb_compositing_dark_hud_border_over_bright_snow_hits_jet_black() {
        use crate::executor::block_on;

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
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ui srgb dark hud border test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        })) else {
            return;
        };
        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

        let (w, h) = (16u32, 16u32);
        // Premultiplied black HUD border pixel matching `p1.xpbar` (`alpha = 230/256 -> 229/255`).
        let mut border_rgba = vec![0u8; (w * h * 4) as usize];
        for px in border_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 0, 0, 229]);
        }
        let src_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dark hud border src"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            src_tex.as_image_copy(),
            &border_rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let src_view = src_tex.create_view(&Default::default());

        // Bright snow `128/255` sRGB -> `srgb_to_linear(128/255) = 0.2158605`.
        let snow_srgb = 128.0_f64 / 255.0;
        let snow_lin = ow_core::num::pow_f64((snow_srgb + 0.055) / 1.055, 2.4);

        let read_center_rgba = |target_tex: &wgpu::Texture| -> [u8; 4] {
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = (w * 4).div_ceil(align) * align;
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("srgb hud test readback"),
                size: u64::from(padded) * u64::from(h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            enc.copy_texture_to_buffer(
                target_tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([enc.finish()]);
            let slice = readback.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let off = ((h / 2) * padded + (w / 2) * 4) as usize;
            let px = [mapped[off], mapped[off + 1], mapped[off + 2], mapped[off + 3]];
            drop(mapped);
            readback.unmap();
            px
        };

        // Case 1: sRGB target with companion non-sRGB `view_formats` (live swapchain / offscreen).
        let srgb_comp = UiCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
        assert_eq!(srgb_comp.target_format(), wgpu::TextureFormat::Rgba8UnormSrgb);
        assert_eq!(srgb_comp.composite_format(), wgpu::TextureFormat::Rgba8Unorm);
        assert!(srgb_comp.uses_direct_srgb_blend());

        let direct_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("srgb target with companion view_format"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
        });
        let direct_srgb_view = direct_tex.create_view(&Default::default());
        assert!(
            try_create_non_srgb_view(&device, &direct_srgb_view).is_some(),
            "companion view_formats texture must yield a direct non-sRGB TextureView"
        );
        let mut enc = device.create_command_encoder(&Default::default());
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear snow srgb direct"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &direct_srgb_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: snow_lin,
                        g: snow_lin,
                        b: snow_lin,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        srgb_comp.encode(&device, &mut enc, &direct_srgb_view, &src_view);
        queue.submit([enc.finish()]);
        let direct_px = read_center_rgba(&direct_tex);
        assert!(
            direct_px[0] <= 16 && direct_px[1] <= 16 && direct_px[2] <= 16,
            "direct non-sRGB companion sRGB blend must produce <= 16/255 jet-black (expected ~13/255), got {direct_px:?}"
        );

        // Case 2: `COPY_SRC` sRGB offscreen capture target without `view_formats` (capture_with).
        let bridge_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("srgb capture_with target without view_formats"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let bridge_view = bridge_tex.create_view(&Default::default());
        assert!(
            try_create_non_srgb_view(&device, &bridge_view).is_none(),
            "texture with empty view_formats must return None cleanly from try_create_non_srgb_view"
        );
        let mut enc = device.create_command_encoder(&Default::default());
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear snow srgb bridge"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &bridge_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: snow_lin,
                        g: snow_lin,
                        b: snow_lin,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        srgb_comp.encode(&device, &mut enc, &bridge_view, &src_view);
        queue.submit([enc.finish()]);
        let bridge_px = read_center_rgba(&bridge_tex);
        assert!(
            bridge_px[0] <= 16 && bridge_px[1] <= 16 && bridge_px[2] <= 16,
            "COPY_SRC sRGB bridge blend must produce <= 16/255 jet-black (expected ~13/255), got {bridge_px:?}"
        );
        assert_eq!(
            bridge_px, direct_px,
            "capture bridge sRGB blend must match direct non-sRGB view pixel-for-pixel"
        );

        // Case 3: Native non-sRGB `Rgba8Unorm` target.
        let unorm_comp = UiCompositor::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(unorm_comp.composite_format(), wgpu::TextureFormat::Rgba8Unorm);
        assert!(unorm_comp.uses_direct_srgb_blend());
        let unorm_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("native unorm target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let unorm_view = unorm_tex.create_view(&Default::default());
        let mut enc = device.create_command_encoder(&Default::default());
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear snow unorm"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &unorm_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: snow_srgb,
                        g: snow_srgb,
                        b: snow_srgb,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        unorm_comp.encode(&device, &mut enc, &unorm_view, &src_view);
        queue.submit([enc.finish()]);
        let unorm_px = read_center_rgba(&unorm_tex);
        assert!(
            unorm_px[0] <= 16 && unorm_px[1] <= 16 && unorm_px[2] <= 16,
            "native Rgba8Unorm sRGB blend must produce <= 16/255 jet-black, got {unorm_px:?}"
        );

        // Case 4: Legacy `Rgba8UnormSrgb` without `view_formats` or `COPY_SRC` falls back cleanly.
        let legacy_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("legacy srgb target without view_formats or copy_src"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let legacy_view = legacy_tex.create_view(&Default::default());
        let mut enc = device.create_command_encoder(&Default::default());
        srgb_comp.encode(&device, &mut enc, &legacy_view, &src_view);
        queue.submit([enc.finish()]);

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let validation_err = block_on(validation_scope.pop());
        assert!(
            validation_err.is_none(),
            "unexpected wgpu validation error across sRGB/non-sRGB compositor paths: {validation_err:?}"
        );
    }

    #[test]
    fn lift_swf_small_dark_glow_filters_lifts_dark_outer_2px_glows_only() {
        use ruffle_core::swf::{
            self, Color, FileAttributes, Filter, Fixed16, Fixed8, GlowFilter, GlowFilterFlags,
            PlaceObject, PlaceObjectAction, Sprite, Tag,
        };

        let dark_outline = GlowFilter {
            color: Color::BLACK,
            blur_x: Fixed16::from_f64(2.0),
            blur_y: Fixed16::from_f64(2.0),
            strength: Fixed8::from_f64(5.0),
            flags: GlowFilterFlags::from_passes(1),
        };
        let bright_cyan_glow = GlowFilter {
            color: Color {
                r: 0,
                g: 220,
                b: 255,
                a: 255,
            },
            blur_x: Fixed16::from_f64(2.0),
            blur_y: Fixed16::from_f64(2.0),
            strength: Fixed8::from_f64(5.0),
            flags: GlowFilterFlags::from_passes(1),
        };
        let sprite = Sprite {
            id: 1,
            num_frames: 1,
            tags: vec![Tag::PlaceObject(Box::new(PlaceObject {
                version: 3,
                action: PlaceObjectAction::Place(2),
                depth: 1,
                matrix: None,
                color_transform: None,
                ratio: None,
                name: None,
                clip_depth: None,
                class_name: None,
                filters: Some(vec![
                    Filter::GlowFilter(Box::new(dark_outline)),
                    Filter::GlowFilter(Box::new(bright_cyan_glow)),
                ]),
                background_color: None,
                blend_mode: None,
                clip_actions: None,
                has_image: false,
                is_bitmap_cached: None,
                is_visible: None,
                amf_data: None,
            }))],
        };
        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(30.0),
            num_frames: 1,
        };
        let tags = [
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DefineSprite(sprite),
            Tag::ShowFrame,
        ];
        let mut raw = Vec::new();
        swf::write_swf(&header, &tags, &mut raw).expect("write synthetic glow SWF");

        let (rewritten, lifted) =
            lift_swf_small_dark_glow_filters(&raw, HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX)
                .expect("lift glow filters");
        assert_eq!(lifted, 1, "must lift only the dark outer 2px outline glow");

        let parsed = swf_read::decompress_swf(&rewritten[..]).expect("decompress rewritten");
        let swf_parsed = swf_read::parse_swf(&parsed).expect("parse rewritten");
        let mut saw_dark = false;
        let mut saw_cyan = false;
        for tag in swf_parsed.tags {
            if let Tag::DefineSprite(s) = tag {
                for sub in s.tags {
                    if let Tag::PlaceObject(po) = sub
                        && let Some(filters) = po.filters
                    {
                        for f in filters {
                            if let Filter::GlowFilter(g) = f {
                                if g.color == Color::BLACK {
                                    assert!(
                                        (g.blur_x.to_f64() - HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX)
                                            .abs()
                                            < 0.01
                                    );
                                    assert!(
                                        (g.blur_y.to_f64() - HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX)
                                            .abs()
                                            < 0.01
                                    );
                                    saw_dark = true;
                                } else {
                                    assert!((g.blur_x.to_f64() - 2.0).abs() < 0.01);
                                    saw_cyan = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(saw_dark && saw_cyan);
        assert!(lift_swf_small_dark_glow_filters(&raw, 0.0).is_err());
    }
}
