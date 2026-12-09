//! Owner: lane H-PLAY-SYNC. Headless and windowed Ruffle UI layers bridging [`crate::ui::RuffleMoviePlayer`],
//! [`crate::ui::UiCompositor`], and [`ow_ui::movie`] into `PlayWorld` and `PlayDrawer`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Host integration over the clean-room GFx bridge contract
//! (`docs/verification/NATIVE_GFX_BRIDGE.md`); HUD variable names pushed by [`sync_hud_variables`] are
//! host stand-ins (**UNVERIFIED** in the running game).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use ow_assets::swf_movie::HudSwfBundle;
use ow_core::{DetMap, ParityMode};
use ow_ui::movie::{
    AsValue, MovieDescriptor, MovieError, MovieHandle, MoviePlayer, MovieService, Pack,
    install_movie_service,
};
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

use crate::down::DownPhase;
use crate::executor::block_on;
use crate::hud_movie::{
    Bl2HudDriver, Bl2HudState, HUD_PREWARM_FRAMES, MissionTrackerState, UsePromptState,
    bar_frame_down, xp_frame,
};
use crate::loadout::WeaponFamily;
use crate::sim::{HudSnapshot, MovieStatus, UiSnapshot};
use crate::ui::{DEFAULT_VIEWPORT_SIZE, RuffleMoviePlayer, UiCompositor, UiScaleMode};

/// Target cadence for advancing and rasterizing Borderlands 2's Scaleform `UI_HUD.HUD` movie
/// (`1 / 60 s` = 60 Hz; `UI_HUD.HUD` is authored at 30 fps, so 60 Hz is 2x its native rate).
/// Intermediate uncapped frames composite the cached offscreen GPU texture directly (**UNVERIFIED**
/// host cadence).
pub const HUD_STEP_INTERVAL_SECS: f32 = 1.0 / 60.0;

/// Upper bound on accumulated `dt` passed into a single Ruffle HUD advance after a frame stall.
const MAX_HUD_ADVANCE_DT_SECS: f32 = 0.25;

/// Reads an SWF / Scaleform GFX file from disk into a [`MovieDescriptor`] (used by `--ui-swf`).
pub fn load_movie_descriptor(path: &Path) -> Result<MovieDescriptor, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("reading UI SWF {}: {e}", path.display()))?;
    let label = path.to_string_lossy().into_owned();
    let desc = MovieDescriptor::new(label, bytes);
    desc.validate().map_err(|e| format!("invalid UI SWF {}: {e}", path.display()))?;
    Ok(desc)
}

/// Registers `ow_ui::movie::Pack` and installs a headless [`RuffleMoviePlayer`] as the VM's [`MovieService`]
/// in `ParityMode::Off`. Under `ParityMode::Reference`, performs zero mutations and returns `Ok(None)`.
pub fn install_headless_movie_service(
    vm: &mut Vm,
) -> Result<Option<Rc<RefCell<MovieService>>>, VmError> {
    if vm.parity == ParityMode::Reference {
        return Ok(None);
    }
    Pack.register(vm)?;
    install_movie_service(vm, Box::new(RuffleMoviePlayer::new_headless()))
}

fn down_phase_label(phase: DownPhase) -> &'static str {
    match phase {
        DownPhase::Alive => "Alive",
        DownPhase::Downed => "Downed",
        DownPhase::BleedingOut => "BleedingOut",
        DownPhase::Respawning => "Respawning",
    }
}

/// Pushes host stand-in gameplay HUD variables into `movie` on `player` (**UNVERIFIED** in the running game).
/// Non-finite floats are skipped cleanly so ActionScript never receives NaN/Inf.
pub fn sync_hud_variables(
    player: &mut RuffleMoviePlayer,
    movie: MovieHandle,
    hud: &HudSnapshot,
) -> Result<(), MovieError> {
    if !player.is_loaded(movie) {
        return Err(MovieError::InvalidMovie(movie));
    }
    let mut set_opt_f32 = |path: &str, val: Option<f32>| -> Result<(), MovieError> {
        let as_val = match val {
            Some(v) if v.is_finite() => AsValue::Number(f64::from(v)),
            _ => AsValue::Null,
        };
        player.set_variable(movie, path, as_val)
    };
    set_opt_f32("ow_hud.health", hud.health)?;
    set_opt_f32("ow_hud.max_health", hud.max_health)?;
    set_opt_f32("ow_hud.shield", hud.shield)?;
    set_opt_f32("ow_hud.max_shield", hud.max_shield)?;

    let mut set_opt_i32 = |path: &str, val: Option<i32>| -> Result<(), MovieError> {
        let as_val = match val {
            Some(v) => AsValue::Number(f64::from(v)),
            None => AsValue::Null,
        };
        player.set_variable(movie, path, as_val)
    };
    set_opt_i32("ow_hud.ammo_in_clip", hud.ammo_in_clip)?;
    set_opt_i32("ow_hud.ammo_clip_size", hud.ammo_clip_size)?;
    set_opt_i32("ow_hud.ammo_total", hud.ammo_total)?;

    player.set_variable(movie, "ow_hud.reloading", AsValue::Bool(hud.reloading))?;
    player.set_variable(
        movie,
        "ow_hud.down_phase",
        AsValue::String(down_phase_label(hud.down_phase).to_string()),
    )?;
    let bleedout = if hud.bleedout_remaining.is_finite() {
        f64::from(hud.bleedout_remaining.max(0.0))
    } else {
        0.0
    };
    player.set_variable(movie, "ow_hud.bleedout_remaining", AsValue::Number(bleedout))?;
    player.set_variable(
        movie,
        "ow_hud.target_prompt",
        match &hud.target_prompt {
            Some(p) => AsValue::String(p.clone()),
            None => AsValue::Null,
        },
    )?;
    player.set_variable(
        movie,
        "ow_hud.mission_status",
        match &hud.mission_status {
            Some(m) => AsValue::String(m.clone()),
            None => AsValue::Null,
        },
    )?;
    let phaselock_lifted = hud.phaselock.as_ref().is_some_and(|p| p.lifted);
    player.set_variable(movie, "ow_hud.phaselock_active", AsValue::Bool(phaselock_lifted))?;
    player.set_variable(
        movie,
        "ow_hud.world_ticks",
        AsValue::Number(hud.world_ticks as f64),
    )?;
    Ok(())
}

/// Captures a [`UiSnapshot`] from `player` across all active handles and `watched_vars`.
fn collect_ui_snapshot(
    player: &mut RuffleMoviePlayer,
    watched_vars: &[(MovieHandle, String)],
    total_callbacks: u64,
    last_step_callbacks: u64,
    post_widget_init_due: bool,
    last_error: Option<String>,
) -> UiSnapshot {
    let mut movies = Vec::new();
    for handle in player.active_handles() {
        let path = player.movie_path(handle).unwrap_or_default().to_string();
        let paused = player.is_paused(handle).unwrap_or(false);
        let frames_stepped = player.frames_stepped(handle).unwrap_or(0);
        movies.push(MovieStatus {
            handle: handle.raw(),
            path,
            paused,
            frames_stepped,
        });
    }
    let mut variables: DetMap<String, AsValue> = DetMap::new();
    let mut err = last_error;
    for (handle, var_path) in watched_vars {
        if !player.is_loaded(*handle) {
            continue;
        }
        match player.get_variable(*handle, var_path) {
            Ok(val) => {
                variables.insert(var_path.clone(), val);
            }
            Err(e) => {
                err.get_or_insert_with(|| e.to_string());
            }
        }
    }
    UiSnapshot {
        backend_wgpu: player.is_wgpu(),
        movies,
        total_callbacks,
        last_step_callbacks,
        post_widget_init_due,
        variables,
        last_error: err,
    }
}

/// Headless Ruffle movie host owned by `PlayWorld` / `GameplayWorld` for scripted and headless runs.
pub struct HeadlessUiHost {
    player: RuffleMoviePlayer,
    hud_movie: Option<MovieHandle>,
    watched_vars: Vec<(MovieHandle, String)>,
    total_callbacks: u64,
    last_step_callbacks: u64,
    post_widget_init_due: bool,
    last_error: Option<String>,
}

impl Default for HeadlessUiHost {
    fn default() -> Self {
        Self::new()
    }
}

impl HeadlessUiHost {
    pub fn new() -> Self {
        Self {
            player: RuffleMoviePlayer::new_headless(),
            hud_movie: None,
            watched_vars: Vec::new(),
            total_callbacks: 0,
            last_step_callbacks: 0,
            post_widget_init_due: false,
            last_error: None,
        }
    }

    pub fn player(&self) -> &RuffleMoviePlayer {
        &self.player
    }

    pub fn player_mut(&mut self) -> &mut RuffleMoviePlayer {
        &mut self.player
    }

    /// Loads `descriptor` into the headless Ruffle player. The first loaded movie becomes the default HUD movie
    /// unless overridden via [`HeadlessUiHost::set_hud_movie`].
    pub fn load_movie(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
        let handle = self.player.load(descriptor)?;
        if self.hud_movie.is_none() {
            self.hud_movie = Some(handle);
        }
        Ok(handle)
    }

    pub fn close_movie(&mut self, handle: MovieHandle, unload: bool) -> Result<(), MovieError> {
        self.player.close(handle, unload)?;
        if unload {
            if self.hud_movie == Some(handle) {
                self.hud_movie = self.player.active_handles().first().copied();
            }
            self.watched_vars.retain(|(h, _)| *h != handle);
        }
        Ok(())
    }

    pub fn set_hud_movie(&mut self, handle: Option<MovieHandle>) {
        self.hud_movie = handle;
    }

    pub fn hud_movie(&self) -> Option<MovieHandle> {
        self.hud_movie
    }

    pub fn watch_variable(&mut self, handle: MovieHandle, path: impl Into<String>) {
        let path = path.into();
        if !self.watched_vars.iter().any(|(h, p)| *h == handle && p == &path) {
            self.watched_vars.push((handle, path));
        }
    }

    pub fn set_variable(
        &mut self,
        handle: MovieHandle,
        path: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        self.player.set_variable(handle, path, value)
    }

    pub fn get_variable(&mut self, handle: MovieHandle, path: &str) -> Result<AsValue, MovieError> {
        self.player.get_variable(handle, path)
    }

    pub fn invoke(
        &mut self,
        handle: MovieHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        self.player.invoke(handle, method, args)
    }

    /// Syncs `hud` into the HUD movie (when present), advances every active movie by `dt` seconds,
    /// counts ActionScript callbacks, and returns a `Send` [`UiSnapshot`].
    pub fn step(&mut self, dt: f32, hud: Option<&HudSnapshot>) -> UiSnapshot {
        self.last_error = None;
        if let (Some(hud_handle), Some(hud)) = (self.hud_movie, hud)
            && self.player.is_loaded(hud_handle)
            && let Err(e) = sync_hud_variables(&mut self.player, hud_handle, hud)
        {
            self.last_error = Some(e.to_string());
        }
        let step_dt = if dt.is_finite() && dt >= 0.0 { dt } else { 0.0 };
        let mut step_callbacks = 0u64;
        let mut widget_init = false;
        for handle in self.player.active_handles() {
            match self.player.advance(handle, step_dt) {
                Ok(report) => {
                    step_callbacks = step_callbacks.saturating_add(report.callbacks.len() as u64);
                    widget_init |= report.post_widget_init_due;
                }
                Err(e) => {
                    self.last_error.get_or_insert_with(|| e.to_string());
                }
            }
        }
        self.last_step_callbacks = step_callbacks;
        self.total_callbacks = self.total_callbacks.saturating_add(step_callbacks);
        self.post_widget_init_due = widget_init;
        self.snapshot()
    }

    pub fn snapshot(&mut self) -> UiSnapshot {
        collect_ui_snapshot(
            &mut self.player,
            &self.watched_vars,
            self.total_callbacks,
            self.last_step_callbacks,
            self.post_widget_init_due,
            self.last_error.clone(),
        )
    }
}

/// Queued native BL2 `UI_HUD/HUD.swf` movie + virtual asset table awaiting GPU [`WindowedUiLayer::attach`].
struct PendingBl2Hud {
    descriptor: MovieDescriptor,
    virtual_assets: BTreeMap<String, Vec<u8>>,
}

fn round_pool_key(value: f32) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else {
        value.round() as u64
    }
}

/// Quantized discrete HUD fields whose change triggers an immediate Ruffle HUD re-render instead of
/// waiting for the next [`HUD_STEP_INTERVAL_SECS`] tick. Smoothly-decaying floats (`crosshair_bloom`,
/// active Phaselock countdown fraction, cooldown drain fraction, FFYL bleed-out fraction) animate at
/// 60 Hz while discrete state transitions still update on the exact frame they occur.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DiscreteHudKey {
    health_rounded: u64,
    health_bar_frame: u32,
    shield: Option<(u64, u32)>,
    weapon_out: bool,
    weapon_family: WeaponFamily,
    ammo_in_clip: i32,
    ammo_clip_size: i32,
    ammo_reserve: Option<i32>,
    weapon_title: Option<String>,
    reloading: bool,
    grenades: u32,
    grenades_max: u32,
    character_frame: u32,
    skill_icon_path: Option<String>,
    level: u32,
    xp_bar_frame: u32,
    class_mod_text: String,
    skill_active: bool,
    skill_on_cooldown: bool,
    down_phase: DownPhase,
    injured_title: Option<String>,
    injured_tip: Option<String>,
    second_wind_count: u32,
    second_wind_text: Option<String>,
    mission_tracker: Option<MissionTrackerState>,
    use_prompt: Option<UsePromptState>,
    hit_count: u32,
    hit_side: Option<char>,
    level_up_count: u32,
    show_minimap: bool,
}

impl DiscreteHudKey {
    fn from_state(state: &Bl2HudState, hud: Option<&HudSnapshot>) -> Self {
        let hp_fill = if state.max_health.is_finite() && state.max_health > 0.0 {
            state.health / state.max_health
        } else {
            0.0
        };
        let shield = match (state.shield, state.max_shield) {
            (Some(sh), Some(max_sh)) if max_sh.is_finite() && max_sh > 0.0 => {
                Some((round_pool_key(sh), bar_frame_down(sh / max_sh)))
            }
            _ => None,
        };
        Self {
            health_rounded: round_pool_key(state.health),
            health_bar_frame: bar_frame_down(hp_fill),
            shield,
            weapon_out: state.weapon_out,
            weapon_family: state.weapon_family,
            ammo_in_clip: state.ammo_in_clip,
            ammo_clip_size: state.ammo_clip_size,
            ammo_reserve: state.ammo_reserve,
            weapon_title: state.weapon_title.clone(),
            reloading: hud.is_some_and(|h| h.reloading),
            grenades: state.grenades,
            grenades_max: state.grenades_max,
            character_frame: state.character_frame,
            skill_icon_path: state.skill_icon_path.clone(),
            level: state.level,
            xp_bar_frame: xp_frame(state.xp_fraction),
            class_mod_text: state.class_mod_text.clone(),
            skill_active: state.skill_active_remaining.is_some(),
            skill_on_cooldown: state.skill_cooldown_remaining.is_finite()
                && state.skill_cooldown_remaining > 0.0,
            down_phase: state.down_phase,
            injured_title: state.injured_title.clone(),
            injured_tip: state.injured_tip.clone(),
            second_wind_count: state.second_wind_count,
            second_wind_text: state.second_wind_text.clone(),
            mission_tracker: state.mission_tracker.clone(),
            use_prompt: state.use_prompt.clone(),
            hit_count: state.hit_count,
            hit_side: state.hit_side,
            level_up_count: state.level_up_count,
            show_minimap: state.show_minimap,
        }
    }
}

/// Decision produced by [`HudCadence::decide`] for one [`WindowedUiLayer::encode_with_bl2_hud`] frame.
#[derive(Debug, Clone, Copy, PartialEq)]
enum HudFrameAction {
    /// Advance Ruffle movies by `advance_dt`, sync [`Bl2HudDriver`], rasterize offscreen textures,
    /// and refresh the cached [`UiSnapshot`].
    Render { advance_dt: f32 },
    /// Composite the previously cached offscreen HUD texture views directly, skipping Ruffle work.
    ReuseCache,
}

/// Pure, GPU-free 60 Hz cadence and dirty-state tracker for [`WindowedUiLayer`].
#[derive(Debug, Clone)]
struct HudCadence {
    dt_accum: f32,
    dirty: bool,
    last_discrete_key: Option<DiscreteHudKey>,
}

impl Default for HudCadence {
    fn default() -> Self {
        Self {
            dt_accum: 0.0,
            dirty: true,
            last_discrete_key: None,
        }
    }
}

impl HudCadence {
    fn invalidate(&mut self) {
        self.dirty = true;
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn decide(
        &mut self,
        step_dt: f32,
        throttle_enabled: bool,
        has_valid_cache: bool,
        size_changed: bool,
        discrete_key: Option<DiscreteHudKey>,
    ) -> HudFrameAction {
        let clean_dt = if step_dt.is_finite() && step_dt >= 0.0 {
            step_dt
        } else {
            0.0
        };
        if !throttle_enabled {
            self.dt_accum = 0.0;
            self.dirty = false;
            self.last_discrete_key = discrete_key;
            return HudFrameAction::Render { advance_dt: clean_dt };
        }

        let clamped_dt = clean_dt.min(MAX_HUD_ADVANCE_DT_SECS);
        self.dt_accum = (self.dt_accum + clamped_dt).min(MAX_HUD_ADVANCE_DT_SECS);
        let discrete_changed = discrete_key != self.last_discrete_key;
        let needs_render = self.dirty
            || !has_valid_cache
            || size_changed
            || discrete_changed
            || self.dt_accum >= HUD_STEP_INTERVAL_SECS;

        if needs_render {
            let advance_dt = self.dt_accum;
            self.dt_accum = 0.0;
            self.dirty = false;
            self.last_discrete_key = discrete_key;
            HudFrameAction::Render { advance_dt }
        } else {
            HudFrameAction::ReuseCache
        }
    }
}

/// Cached GPU texture views and [`UiSnapshot`] for [`WindowedUiLayer`].
#[derive(Default)]
struct HudTextureCache {
    cadence: HudCadence,
    handles: Vec<MovieHandle>,
    views: Vec<wgpu::TextureView>,
    last_snapshot: Option<UiSnapshot>,
}

impl HudTextureCache {
    fn invalidate(&mut self) {
        self.views.clear();
        self.handles.clear();
        self.last_snapshot = None;
        self.cadence.invalidate();
    }

    fn reset(&mut self) {
        self.views.clear();
        self.handles.clear();
        self.last_snapshot = None;
        self.cadence.reset();
    }

    fn has_valid_cache(&self, active_handles: &[MovieHandle]) -> bool {
        !self.views.is_empty()
            && self.views.len() == active_handles.len()
            && self.handles == active_handles
            && self.last_snapshot.is_some()
    }
}

/// Windowed Ruffle GPU UI layer owned by [`crate::play::PlayDrawer`]: manages [`RuffleMoviePlayer`]
/// (via `new_wgpu`), optional native [`Bl2HudDriver`] (`UI_HUD.HUD`), and [`UiCompositor`]
/// (`LoadOp::Load` premultiplied-alpha pass over the 3D scene).
pub struct WindowedUiLayer {
    compositor: Option<UiCompositor>,
    player: Option<RuffleMoviePlayer>,
    pending_movies: Vec<MovieDescriptor>,
    pending_bl2_hud: Option<PendingBl2Hud>,
    bl2_hud: Option<Bl2HudDriver>,
    hud_movie: Option<MovieHandle>,
    watched_vars: Vec<(MovieHandle, String)>,
    last_size: (u32, u32),
    total_callbacks: u64,
    last_step_callbacks: u64,
    post_widget_init_due: bool,
    last_error: Option<String>,
    hud_cache: HudTextureCache,
}

impl Default for WindowedUiLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowedUiLayer {
    pub fn new() -> Self {
        Self {
            compositor: None,
            player: None,
            pending_movies: Vec::new(),
            pending_bl2_hud: None,
            bl2_hud: None,
            hud_movie: None,
            watched_vars: Vec::new(),
            last_size: DEFAULT_VIEWPORT_SIZE,
            total_callbacks: 0,
            last_step_callbacks: 0,
            post_widget_init_due: false,
            last_error: None,
            hud_cache: HudTextureCache::default(),
        }
    }

    /// Creates a windowed UI layer pre-populated with movie descriptors to load on [`WindowedUiLayer::attach`].
    pub fn with_movies(movies: Vec<MovieDescriptor>) -> Self {
        let mut layer = Self::new();
        layer.pending_movies = movies;
        layer
    }

    /// Creates a windowed UI layer pre-populated with a converted Borderlands 2 `UI_HUD.HUD` bundle
    /// (`ow_assets::swf_movie::convert_hud_bundle`) driven by [`Bl2HudDriver`] on [`WindowedUiLayer::attach`].
    pub fn with_bl2_hud(bundle: HudSwfBundle) -> Self {
        let descriptor = MovieDescriptor::new("UI_HUD/HUD.swf", bundle.hud_swf);
        Self::with_bl2_hud_movie(descriptor, bundle.virtual_assets)
    }

    /// Creates a windowed UI layer for a caller-supplied HUD movie descriptor and virtual asset table
    /// driven by [`Bl2HudDriver`] (also usable with synthetic fixtures in unit tests).
    pub fn with_bl2_hud_movie(
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) -> Self {
        let mut layer = Self::new();
        layer.pending_bl2_hud = Some(PendingBl2Hud { descriptor, virtual_assets });
        layer
    }

    /// Creates a windowed UI layer around a caller-constructed [`RuffleMoviePlayer`] (e.g. from tests or
    /// `SLICE-GATE-HOST` with a shared `wgpu::Instance` / `wgpu::Adapter`).
    pub fn with_player(player: RuffleMoviePlayer) -> Self {
        let hud_movie = player.active_handles().first().copied();
        let mut layer = Self::new();
        layer.player = Some(player);
        layer.hud_movie = hud_movie;
        layer
    }

    pub fn queue_movie(&mut self, descriptor: MovieDescriptor) {
        self.hud_cache.invalidate();
        self.pending_movies.push(descriptor);
    }

    pub fn player(&self) -> Option<&RuffleMoviePlayer> {
        self.player.as_ref()
    }

    pub fn player_mut(&mut self) -> Option<&mut RuffleMoviePlayer> {
        // Direct mutation (load/close/resize) may replace underlying movie textures, so drop cached views first.
        self.hud_cache.invalidate();
        self.player.as_mut()
    }

    pub fn compositor(&self) -> Option<&UiCompositor> {
        self.compositor.as_ref()
    }

    pub fn bl2_hud_driver(&self) -> Option<&Bl2HudDriver> {
        self.bl2_hud.as_ref()
    }

    /// True when this UI layer owns a queued or attached [`Bl2HudDriver`].
    pub fn has_bl2_hud(&self) -> bool {
        self.bl2_hud.is_some() || self.pending_bl2_hud.is_some()
    }

    /// True when the native BL2 `UI_HUD.HUD` movie is loaded on the `wgpu` backend and [`Bl2HudDriver`]
    /// has booted to `"16_9"` / `p1`, so the legacy `overlay.rs` fallback HUD should be suppressed.
    pub fn is_bl2_hud_ready(&self) -> bool {
        self.bl2_hud.as_ref().is_some_and(Bl2HudDriver::is_booted)
            && self
                .player
                .as_ref()
                .is_some_and(|p| p.is_wgpu() && p.movie_count() > 0)
    }

    pub fn has_active_movies(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.movie_count() > 0)
            || !self.pending_movies.is_empty()
            || self.pending_bl2_hud.is_some()
    }

    pub fn watch_variable(&mut self, handle: MovieHandle, path: impl Into<String>) {
        let path = path.into();
        if !self.watched_vars.iter().any(|(h, p)| *h == handle && p == &path) {
            self.watched_vars.push((handle, path));
            self.hud_cache.last_snapshot = None;
            self.hud_cache.cadence.invalidate();
        }
    }

    /// Attaches [`UiCompositor`] on `device` for `format`, initializes [`RuffleMoviePlayer::new_wgpu`] when
    /// movies are queued (or keeps a caller-provided player), and loads queued SWF descriptors.
    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        initial_size: (u32, u32),
    ) -> Result<(), String> {
        self.hud_cache.reset();
        self.compositor = Some(UiCompositor::new(device, format));
        let size = (initial_size.0.max(1), initial_size.1.max(1));
        self.last_size = size;

        if self.player.is_none() && (!self.pending_movies.is_empty() || self.pending_bl2_hud.is_some()) {
            let instance = wgpu::Instance::new(
                wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
            );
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
            })
            .ok_or_else(|| "no GPU or fallback adapter available for Ruffle wgpu UI".to_string())?;
            let player = RuffleMoviePlayer::new_wgpu(
                instance,
                adapter,
                device.clone(),
                queue.clone(),
                size,
            )
            .map_err(|e| format!("creating wgpu Ruffle movie player: {e}"))?;
            self.player = Some(player);
        }

        if let Some(player) = self.player.as_mut() {
            if let Some(pending) = self.pending_bl2_hud.take() {
                let handle = player
                    .load_with_virtual_assets(&pending.descriptor, pending.virtual_assets)
                    .map_err(|e| format!("loading native BL2 HUD movie {}: {e}", pending.descriptor.path))?;
                let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                let mut driver = Bl2HudDriver::new(handle);
                // Pre-warm `UI_HUD.HUD` past its `"INITIALIZING..."` + `p1.character` boot-in flare so
                // `AA-Siren.swf` loads and `apply_hud_3d_turn` reads steady-state bounds before frame 1.
                let initial_state = Bl2HudState::from_play_snapshots(None, None);
                for _ in 0..HUD_PREWARM_FRAMES {
                    if driver.tick(player, &initial_state, 1.0 / 30.0).is_err() {
                        break;
                    }
                }
                self.bl2_hud = Some(driver);
                if self.hud_movie.is_none() {
                    self.hud_movie = Some(handle);
                }
            }
            let queued = std::mem::take(&mut self.pending_movies);
            for desc in queued {
                let handle = player
                    .load(&desc)
                    .map_err(|e| format!("loading UI movie {}: {e}", desc.path))?;
                if self.hud_movie.is_none() {
                    self.hud_movie = Some(handle);
                }
            }
        }
        Ok(())
    }

    /// Syncs `hud`, advances active Ruffle movies by `dt`, renders each movie into its offscreen `wgpu::Texture`,
    /// and composites them over `target` (`LoadOp::Load`, premultiplied alpha) in ascending handle order.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: f32,
        hud: Option<&HudSnapshot>,
    ) -> Result<Option<UiSnapshot>, String> {
        self.encode_with_bl2_hud(device, encoder, target, size, dt, hud, None)
    }

    /// Like [`WindowedUiLayer::encode`], additionally driving an attached [`Bl2HudDriver`] with `bl2_state`
    /// after advancing the movie once per frame.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_bl2_hud(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: f32,
        hud: Option<&HudSnapshot>,
        bl2_state: Option<&Bl2HudState>,
    ) -> Result<Option<UiSnapshot>, String> {
        let (Some(compositor), Some(player)) = (&self.compositor, self.player.as_mut()) else {
            return Ok(None);
        };
        if !player.is_wgpu() || player.movie_count() == 0 || size.0 == 0 || size.1 == 0 {
            self.hud_cache.invalidate();
            return Ok(Some(collect_ui_snapshot(
                player,
                &self.watched_vars,
                self.total_callbacks,
                self.last_step_callbacks,
                self.post_widget_init_due,
                self.last_error.clone(),
            )));
        }

        let size_changed = size != self.last_size;
        let mut resize_error = None;
        if size_changed {
            // Release cached TextureViews BEFORE resizing Ruffle's offscreen targets.
            self.hud_cache.invalidate();
            if let Err(e) = player.resize_all(size.0, size.1) {
                resize_error = Some(e.to_string());
            } else {
                self.last_size = size;
            }
        }

        let active_handles = player.active_handles();
        let throttle_enabled = self.bl2_hud.is_some();
        let has_valid_cache = self.hud_cache.has_valid_cache(&active_handles);
        let discrete_key = throttle_enabled
            .then(|| bl2_state.map(|state| DiscreteHudKey::from_state(state, hud)))
            .flatten();

        let advance_dt = match self.hud_cache.cadence.decide(
            dt,
            throttle_enabled,
            has_valid_cache,
            size_changed,
            discrete_key,
        ) {
            HudFrameAction::ReuseCache => {
                let view_refs: Vec<&wgpu::TextureView> = self.hud_cache.views.iter().collect();
                compositor.encode_many(device, encoder, target, &view_refs);
                return Ok(self.hud_cache.last_snapshot.clone());
            }
            HudFrameAction::Render { advance_dt } => advance_dt,
        };

        self.last_error = resize_error;
        let bl2_movie = self.bl2_hud.as_ref().map(Bl2HudDriver::movie);
        if let (Some(hud_handle), Some(hud)) = (self.hud_movie, hud)
            && bl2_movie != Some(hud_handle)
            && player.is_loaded(hud_handle)
            && let Err(e) = sync_hud_variables(player, hud_handle, hud)
        {
            self.last_error.get_or_insert_with(|| e.to_string());
        }

        let mut step_callbacks = 0u64;
        let mut widget_init = false;
        let mut views = Vec::with_capacity(active_handles.len());
        for &handle in &active_handles {
            match player.advance(handle, advance_dt) {
                Ok(report) => {
                    step_callbacks = step_callbacks.saturating_add(report.callbacks.len() as u64);
                    widget_init |= report.post_widget_init_due;
                }
                Err(e) => {
                    self.last_error.get_or_insert_with(|| e.to_string());
                }
            }
            if let Some(driver) = self.bl2_hud.as_mut()
                && driver.movie() == handle
                && let Some(state) = bl2_state
                && let Err(e) = driver.sync_after_advance(player, state, advance_dt)
            {
                self.last_error.get_or_insert_with(|| e.to_string());
            }
            match player.render_to_texture_view(handle) {
                Ok(view) => views.push(view),
                Err(e) => {
                    self.last_error.get_or_insert_with(|| e.to_string());
                }
            }
        }
        self.last_step_callbacks = step_callbacks;
        self.total_callbacks = self.total_callbacks.saturating_add(step_callbacks);
        self.post_widget_init_due = widget_init;

        if !views.is_empty() {
            let view_refs: Vec<&wgpu::TextureView> = views.iter().collect();
            compositor.encode_many(device, encoder, target, &view_refs);
        }

        let snapshot = collect_ui_snapshot(
            player,
            &self.watched_vars,
            self.total_callbacks,
            self.last_step_callbacks,
            self.post_widget_init_due,
            self.last_error.clone(),
        );

        if throttle_enabled && views.len() == active_handles.len() && self.last_error.is_none() {
            self.hud_cache.handles = active_handles;
            self.hud_cache.views = views;
            self.hud_cache.last_snapshot = Some(snapshot.clone());
        } else {
            self.hud_cache.views.clear();
            self.hud_cache.handles.clear();
            self.hud_cache.last_snapshot = None;
            if throttle_enabled {
                self.hud_cache.cadence.invalidate();
            }
        }

        Ok(Some(snapshot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state() -> Bl2HudState {
        Bl2HudState::from_play_snapshots(None, None)
    }

    #[test]
    fn hud_cadence_renders_first_frame_and_reuses_cache_until_60hz_interval() {
        let mut cadence = HudCadence::default();
        let mut state = sample_state();
        let key0 = Some(DiscreteHudKey::from_state(&state, None));

        // First frame must render immediately even with dt = 0.0.
        assert_eq!(
            cadence.decide(0.0, true, false, false, key0.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );

        // Fast 2 ms intermediate frames with unchanged discrete state reuse the cached GPU texture,
        // even while crosshair_bloom smoothly decays between frames.
        for i in 1..=8 {
            state.crosshair_bloom = (i as f32) * 0.05;
            let key = Some(DiscreteHudKey::from_state(&state, None));
            assert_eq!(
                cadence.decide(0.002, true, true, false, key),
                HudFrameAction::ReuseCache,
                "frame {i} should reuse cache before 60 Hz threshold"
            );
        }

        // 9th 2 ms frame reaches 18 ms >= 1/60 s and triggers an advance with full accumulated dt.
        match cadence.decide(0.002, true, true, false, key0.clone()) {
            HudFrameAction::Render { advance_dt } => {
                assert!(
                    (advance_dt - 0.018).abs() < 1e-5,
                    "expected accumulated advance_dt ~0.018, got {advance_dt}"
                );
            }
            HudFrameAction::ReuseCache => panic!("expected Render once accumulated dt >= 1/60s"),
        }

        // Accumulator reset cleanly: the next 2 ms frame reuses cache again.
        assert_eq!(
            cadence.decide(0.002, true, true, false, key0),
            HudFrameAction::ReuseCache
        );
    }

    #[test]
    fn hud_cadence_rerenders_immediately_on_discrete_hud_changes() {
        let mut cadence = HudCadence::default();
        let mut state = sample_state();
        let mut hud = HudSnapshot::default();

        // Prime first frame.
        let key0 = Some(DiscreteHudKey::from_state(&state, Some(&hud)));
        assert_eq!(
            cadence.decide(0.0, true, false, false, key0.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        // Unchanged 2 ms frame reuses cache.
        assert_eq!(
            cadence.decide(0.002, true, true, false, key0),
            HudFrameAction::ReuseCache
        );

        // Firing decrements ammo_in_clip -> immediate re-render consuming accumulated 4 ms.
        state.ammo_in_clip -= 1;
        match cadence.decide(
            0.002,
            true,
            true,
            false,
            Some(DiscreteHudKey::from_state(&state, Some(&hud))),
        ) {
            HudFrameAction::Render { advance_dt } => assert!((advance_dt - 0.004).abs() < 1e-5),
            HudFrameAction::ReuseCache => panic!("ammo change must trigger immediate render"),
        }

        // Taking health damage -> immediate re-render.
        state.health = 150.0;
        assert!(matches!(
            cadence.decide(
                0.002,
                true,
                true,
                false,
                Some(DiscreteHudKey::from_state(&state, Some(&hud)))
            ),
            HudFrameAction::Render { .. }
        ));

        // Activating Phaselock (None -> Some) -> immediate re-render.
        state.skill_active_remaining = Some(1.0);
        state.skill_cooldown_remaining = 1.0;
        assert!(matches!(
            cadence.decide(
                0.002,
                true,
                true,
                false,
                Some(DiscreteHudKey::from_state(&state, Some(&hud)))
            ),
            HudFrameAction::Render { .. }
        ));

        // Smooth Phaselock active timer tick (Some(1.0) -> Some(0.99)) within 2 ms stays cached until 60 Hz.
        state.skill_active_remaining = Some(0.99);
        assert_eq!(
            cadence.decide(
                0.002,
                true,
                true,
                false,
                Some(DiscreteHudKey::from_state(&state, Some(&hud)))
            ),
            HudFrameAction::ReuseCache
        );

        // Phaselock ending (Some -> None) -> immediate re-render.
        state.skill_active_remaining = None;
        assert!(matches!(
            cadence.decide(
                0.002,
                true,
                true,
                false,
                Some(DiscreteHudKey::from_state(&state, Some(&hud)))
            ),
            HudFrameAction::Render { .. }
        ));

        // Reloading flag toggle -> immediate re-render.
        hud.reloading = true;
        assert!(matches!(
            cadence.decide(
                0.002,
                true,
                true,
                false,
                Some(DiscreteHudKey::from_state(&state, Some(&hud)))
            ),
            HudFrameAction::Render { .. }
        ));

        // Entering Fight For Your Life -> immediate re-render.
        state.down_phase = DownPhase::Downed;
        assert!(matches!(
            cadence.decide(
                0.002,
                true,
                true,
                false,
                Some(DiscreteHudKey::from_state(&state, Some(&hud)))
            ),
            HudFrameAction::Render { .. }
        ));

        // Weapon title swap -> immediate re-render.
        state.weapon_title = Some("Vladof Resolute Dart".to_string());
        assert!(matches!(
            cadence.decide(
                0.002,
                true,
                true,
                false,
                Some(DiscreteHudKey::from_state(&state, Some(&hud)))
            ),
            HudFrameAction::Render { .. }
        ));
    }

    #[test]
    fn hud_cadence_invalidates_on_resize_and_clamps_stall_dt() {
        let mut cadence = HudCadence::default();
        let state = sample_state();
        let key = Some(DiscreteHudKey::from_state(&state, None));

        assert_eq!(
            cadence.decide(0.0, true, false, false, key.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(0.002, true, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );

        // Resize forces immediate re-render and consumes accumulated 4 ms.
        match cadence.decide(0.002, true, false, true, key.clone()) {
            HudFrameAction::Render { advance_dt } => assert!((advance_dt - 0.004).abs() < 1e-5),
            HudFrameAction::ReuseCache => panic!("resize must force immediate render"),
        }

        // Explicit invalidate forces immediate re-render even when cache flag is still true.
        cadence.invalidate();
        assert!(matches!(
            cadence.decide(0.002, true, true, false, key.clone()),
            HudFrameAction::Render { .. }
        ));

        // Non-finite and negative dt are sanitized cleanly without poisoning accumulator.
        assert_eq!(
            cadence.decide(f32::NAN, true, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );
        assert_eq!(
            cadence.decide(-1.0, true, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );

        // Large stall dt is clamped to MAX_HUD_ADVANCE_DT_SECS.
        assert_eq!(
            cadence.decide(2.5, true, true, false, key),
            HudFrameAction::Render { advance_dt: MAX_HUD_ADVANCE_DT_SECS }
        );
    }

    #[test]
    fn hud_cadence_never_throttles_non_bl2_movies() {
        let mut cadence = HudCadence::default();

        // Synthetic `--ui-swf` / `--slice-gate --windowed` movies (`throttle_enabled = false`) step every frame.
        assert_eq!(
            cadence.decide(0.0, false, false, false, None),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(0.002, false, true, false, None),
            HudFrameAction::Render { advance_dt: 0.002 }
        );
        assert_eq!(
            cadence.decide(0.002, false, true, false, None),
            HudFrameAction::Render { advance_dt: 0.002 }
        );
    }
}
