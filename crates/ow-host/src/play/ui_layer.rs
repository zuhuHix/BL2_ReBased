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
use crate::hud_movie::{Bl2HudDriver, Bl2HudState, HUD_PREWARM_FRAMES};
use crate::sim::{HudSnapshot, MovieStatus, UiSnapshot};
use crate::ui::{DEFAULT_VIEWPORT_SIZE, RuffleMoviePlayer, UiCompositor, UiScaleMode};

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
        self.pending_movies.push(descriptor);
    }

    pub fn player(&self) -> Option<&RuffleMoviePlayer> {
        self.player.as_ref()
    }

    pub fn player_mut(&mut self) -> Option<&mut RuffleMoviePlayer> {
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
            return Ok(Some(collect_ui_snapshot(
                player,
                &self.watched_vars,
                self.total_callbacks,
                self.last_step_callbacks,
                self.post_widget_init_due,
                self.last_error.clone(),
            )));
        }

        self.last_error = None;
        if size != self.last_size {
            if let Err(e) = player.resize_all(size.0, size.1) {
                self.last_error = Some(e.to_string());
            } else {
                self.last_size = size;
            }
        }

        let bl2_movie = self.bl2_hud.as_ref().map(Bl2HudDriver::movie);
        if let (Some(hud_handle), Some(hud)) = (self.hud_movie, hud)
            && bl2_movie != Some(hud_handle)
            && player.is_loaded(hud_handle)
            && let Err(e) = sync_hud_variables(player, hud_handle, hud)
        {
            self.last_error.get_or_insert_with(|| e.to_string());
        }

        let step_dt = if dt.is_finite() && dt >= 0.0 { dt } else { 0.0 };
        let mut step_callbacks = 0u64;
        let mut widget_init = false;
        let mut views = Vec::new();
        for handle in player.active_handles() {
            match player.advance(handle, step_dt) {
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
                && let Err(e) = driver.sync_after_advance(player, state, step_dt)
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

        Ok(Some(collect_ui_snapshot(
            player,
            &self.watched_vars,
            self.total_callbacks,
            self.last_step_callbacks,
            self.post_widget_init_due,
            self.last_error.clone(),
        )))
    }
}
