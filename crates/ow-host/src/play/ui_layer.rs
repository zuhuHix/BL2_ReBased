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

use ow_assets::swf_movie::{HudSwfBundle, StatusMenuSwfBundle};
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
use crate::inventory::{
    CompareArrow, InventoryAmmoView, InventoryItemCardView, InventoryOverlayView,
    InventoryPanelFocus, InventorySortMode, ItemMark,
};
use crate::inventory_movie::{
    Bl2InventoryDriver, INVENTORY_PREWARM_FRAMES, InventoryVisualLayout,
    STATUS_MENU_STAGE_HEIGHT, STATUS_MENU_STAGE_WIDTH,
};
use crate::loadout::WeaponFamily;
use crate::sim::{HudSnapshot, MovieStatus, UiSnapshot};
use crate::ui::{
    DEFAULT_VIEWPORT_SIZE, Menu3dTilt, RuffleMoviePlayer, UiCompositor, UiScaleMode,
    rewrite_swf_stage_rect,
};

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

/// Queued native BL2 `UI_StatusMenu/StatusMenu.swf` movie + virtual asset table kept completely
/// dormant until the player opens Inventory for the first time (zero gameplay FPS overhead when closed).
struct PendingBl2Inventory {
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiscreteSlotKey {
    id: u64,
    title: String,
    color_bits: [u32; 3],
    mark: ItemMark,
    category_header: Option<String>,
}

impl DiscreteSlotKey {
    fn from_card(c: &InventoryItemCardView) -> Self {
        Self {
            id: c.id,
            title: c.title.clone(),
            color_bits: [
                c.rarity_color[0].to_bits(),
                c.rarity_color[1].to_bits(),
                c.rarity_color[2].to_bits(),
            ],
            mark: c.mark,
            category_header: c.category_header.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiscreteStatKey {
    key: String,
    label: String,
    display: String,
    compare: CompareArrow,
    icon: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiscreteCardKey {
    id: u64,
    title: String,
    manufacturer: String,
    movie_type_icon: String,
    color_bits: [u32; 3],
    level: u32,
    monetary_value: i32,
    mark: ItemMark,
    equipped: bool,
    flavor: Option<String>,
    stats: Vec<DiscreteStatKey>,
}

impl DiscreteCardKey {
    fn from_card(c: &InventoryItemCardView) -> Self {
        Self {
            id: c.id,
            title: c.title.clone(),
            manufacturer: c.manufacturer.clone(),
            movie_type_icon: c.movie_type_icon.clone(),
            color_bits: [
                c.rarity_color[0].to_bits(),
                c.rarity_color[1].to_bits(),
                c.rarity_color[2].to_bits(),
            ],
            level: c.level,
            monetary_value: c.monetary_value,
            mark: c.mark,
            equipped: c.equipped,
            flavor: c.flavor.clone(),
            stats: c
                .stats
                .iter()
                .map(|s| DiscreteStatKey {
                    key: s.key.clone(),
                    label: s.label.clone(),
                    display: s.display.clone(),
                    compare: s.compare,
                    icon: s.icon.clone(),
                })
                .collect(),
        }
    }
}

/// Quantized discrete Inventory fields whose change triggers an immediate Ruffle `StatusMenu`
/// re-render instead of waiting for the next [`HUD_STEP_INTERVAL_SECS`] tick.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DiscreteInventoryKey {
    focus: InventoryPanelFocus,
    equipped_cursor: usize,
    backpack_cursor: usize,
    backpack_scroll: usize,
    sort_mode: InventorySortMode,
    compare_active: bool,
    pending_swap_label: Option<String>,
    backpack_used: usize,
    backpack_capacity: usize,
    money: u32,
    eridium: u32,
    player_level: u32,
    selected_card: Option<DiscreteCardKey>,
    compare_card: Option<DiscreteCardKey>,
    equipped_weapons: [Option<DiscreteSlotKey>; 4],
    equipped_gear: [Option<DiscreteSlotKey>; 4],
    backpack_rows: Vec<DiscreteSlotKey>,
    ammo_pools: Vec<InventoryAmmoView>,
}

impl DiscreteInventoryKey {
    fn from_view(view: &InventoryOverlayView) -> Self {
        Self {
            focus: view.focus,
            equipped_cursor: view.equipped_cursor,
            backpack_cursor: view.backpack_cursor,
            backpack_scroll: view.backpack_scroll,
            sort_mode: view.sort_mode,
            compare_active: view.compare_active,
            pending_swap_label: view.pending_swap_label.clone(),
            backpack_used: view.backpack_used,
            backpack_capacity: view.backpack_capacity,
            money: view.money,
            eridium: view.eridium,
            player_level: view.player_level,
            selected_card: view.selected_card.as_ref().map(DiscreteCardKey::from_card),
            compare_card: view.compare_card.as_ref().map(DiscreteCardKey::from_card),
            equipped_weapons: std::array::from_fn(|i| {
                view.equipped_weapons[i].as_ref().map(DiscreteSlotKey::from_card)
            }),
            equipped_gear: std::array::from_fn(|i| {
                view.equipped_gear[i].as_ref().map(DiscreteSlotKey::from_card)
            }),
            backpack_rows: view
                .backpack_rows
                .iter()
                .map(DiscreteSlotKey::from_card)
                .collect(),
            ammo_pools: view.ammo_pools.clone(),
        }
    }
}

/// Unified discrete UI cache key switching cleanly between gameplay HUD and open Inventory modes
/// so open/close transitions always invalidate the cached GPU texture immediately.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DiscreteUiKey {
    Hud(Option<DiscreteHudKey>),
    Inventory(DiscreteInventoryKey),
}

/// Decision produced by [`HudCadence::decide`] for one [`WindowedUiLayer::encode_with_bl2_ui`] frame.
#[derive(Debug, Clone, Copy, PartialEq)]
enum HudFrameAction {
    /// Advance Ruffle movies by `advance_dt`, sync the active driver, rasterize offscreen textures,
    /// and refresh the cached [`UiSnapshot`].
    Render { advance_dt: f32 },
    /// Composite the previously cached offscreen UI texture views directly, skipping Ruffle work.
    ReuseCache,
}

/// Scheduling policy for [`HudCadence::decide`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CadenceMode {
    /// Non-BL2 synthetic movies (`--ui-swf`, `--slice-gate --windowed`): advance and render every frame.
    EveryFrame,
    /// Gameplay BL2 HUD (`UI_HUD.HUD`): 60 Hz periodic timer + immediate render on discrete change.
    Periodic60Hz,
    /// Open BL2 Inventory (`UI_StatusMenu.StatusMenu`): strictly event-driven (NO 60 Hz timer);
    /// advances/renders ONLY on dirty, invalid cache, resize, discrete state change, or active settle frames.
    EventDriven { needs_settle: bool },
}

/// Pure, GPU-free cadence and dirty-state tracker for [`WindowedUiLayer`].
#[derive(Debug, Clone)]
struct HudCadence {
    dt_accum: f32,
    dirty: bool,
    last_discrete_key: Option<DiscreteUiKey>,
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
        mode: CadenceMode,
        has_valid_cache: bool,
        size_changed: bool,
        discrete_key: Option<DiscreteUiKey>,
    ) -> HudFrameAction {
        let clean_dt = if step_dt.is_finite() && step_dt >= 0.0 {
            step_dt
        } else {
            0.0
        };
        match mode {
            CadenceMode::EveryFrame => {
                self.dt_accum = 0.0;
                self.dirty = false;
                self.last_discrete_key = discrete_key;
                HudFrameAction::Render { advance_dt: clean_dt }
            }
            CadenceMode::Periodic60Hz => {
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
            CadenceMode::EventDriven { needs_settle } => {
                let discrete_changed = discrete_key != self.last_discrete_key;
                let needs_render = self.dirty
                    || !has_valid_cache
                    || size_changed
                    || discrete_changed
                    || needs_settle;

                if needs_render {
                    let advance_dt = if needs_settle && clean_dt < 1.0 / 30.0 {
                        1.0 / 30.0
                    } else {
                        clean_dt.min(MAX_HUD_ADVANCE_DT_SECS)
                    };
                    self.dt_accum = 0.0;
                    self.dirty = false;
                    self.last_discrete_key = discrete_key;
                    HudFrameAction::Render { advance_dt }
                } else {
                    self.dt_accum = 0.0;
                    HudFrameAction::ReuseCache
                }
            }
        }
    }
}

/// Cached GPU bind groups and tilt/fade parameters for one composited UI movie handle.
struct CachedLayerEntry {
    handle: MovieHandle,
    texture_gen: u64,
    flat_bind_group: wgpu::BindGroup,
    tilted_bind_group: wgpu::BindGroup,
    tilt: Option<Menu3dTilt>,
    right_fade: bool,
}

impl CachedLayerEntry {
    fn uses_tilted_pipeline(&self) -> bool {
        self.tilt.is_some_and(|t| t.is_active()) || self.right_fade
    }

    fn active_bind_group(&self) -> (&wgpu::BindGroup, bool) {
        if self.uses_tilted_pipeline() {
            (&self.tilted_bind_group, true)
        } else {
            (&self.flat_bind_group, false)
        }
    }
}

/// Cached GPU bind groups, optional per-layer 3D tilts/fades, and [`UiSnapshot`] for [`WindowedUiLayer`].
#[derive(Default)]
struct HudTextureCache {
    cadence: HudCadence,
    entries: Vec<CachedLayerEntry>,
    last_snapshot: Option<UiSnapshot>,
}

impl HudTextureCache {
    fn invalidate(&mut self) {
        self.entries.clear();
        self.last_snapshot = None;
        self.cadence.invalidate();
    }

    fn reset(&mut self) {
        self.entries.clear();
        self.last_snapshot = None;
        self.cadence.reset();
    }

    fn has_valid_cache(&self, active_handles: &[MovieHandle]) -> bool {
        !self.entries.is_empty()
            && self.entries.len() == active_handles.len()
            && self
                .entries
                .iter()
                .zip(active_handles)
                .all(|(entry, handle)| entry.handle == *handle)
            && self.last_snapshot.is_some()
    }
}

/// Windowed Ruffle GPU UI layer owned by [`crate::play::PlayDrawer`]: manages [`RuffleMoviePlayer`]
/// (via `new_wgpu`), optional native [`Bl2HudDriver`] (`UI_HUD.HUD`), lazy native
/// [`Bl2InventoryDriver`] (`UI_StatusMenu.StatusMenu`), and [`UiCompositor`]
/// (`LoadOp::Load` premultiplied-alpha pass over the 3D scene).
pub struct WindowedUiLayer {
    compositor: Option<UiCompositor>,
    queue: Option<wgpu::Queue>,
    player: Option<RuffleMoviePlayer>,
    pending_movies: Vec<MovieDescriptor>,
    pending_bl2_hud: Option<PendingBl2Hud>,
    bl2_hud: Option<Bl2HudDriver>,
    pending_bl2_inventory: Option<PendingBl2Inventory>,
    bl2_inventory: Option<Bl2InventoryDriver>,
    inventory_movie: Option<MovieHandle>,
    inventory_boot_failed: bool,
    last_inventory_open: bool,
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
            queue: None,
            player: None,
            pending_movies: Vec::new(),
            pending_bl2_hud: None,
            bl2_hud: None,
            pending_bl2_inventory: None,
            bl2_inventory: None,
            inventory_movie: None,
            inventory_boot_failed: false,
            last_inventory_open: false,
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

    /// Attaches a converted Borderlands 2 `UI_StatusMenu.StatusMenu` bundle
    /// (`ow_assets::swf_movie::convert_status_menu_bundle`), kept dormant until Inventory is first
    /// opened so normal gameplay pays zero FPS overhead.
    pub fn with_bl2_inventory(mut self, bundle: StatusMenuSwfBundle) -> Self {
        self.set_bl2_inventory(bundle);
        self
    }

    /// Sets or replaces the queued native `UI_StatusMenu.StatusMenu` bundle (loaded lazily on first open).
    pub fn set_bl2_inventory(&mut self, bundle: StatusMenuSwfBundle) {
        let descriptor = MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", bundle.status_menu_swf);
        self.set_bl2_inventory_movie(descriptor, bundle.virtual_assets);
    }

    /// Builder variant of [`Self::set_bl2_inventory_movie`] (usable with synthetic fixtures in tests).
    pub fn with_bl2_inventory_movie(
        mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) -> Self {
        self.set_bl2_inventory_movie(descriptor, virtual_assets);
        self
    }

    /// Queues a caller-supplied `StatusMenu` movie descriptor and virtual asset table for lazy first-open load.
    pub fn set_bl2_inventory_movie(
        &mut self,
        descriptor: MovieDescriptor,
        virtual_assets: BTreeMap<String, Vec<u8>>,
    ) {
        self.pending_bl2_inventory = Some(PendingBl2Inventory { descriptor, virtual_assets });
        self.inventory_boot_failed = false;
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

    pub fn bl2_inventory_driver(&self) -> Option<&Bl2InventoryDriver> {
        self.bl2_inventory.as_ref()
    }

    /// Projected `1280x720` visual layout (3D tilt, equipped/backpack cell rects, scroll clip rect,
    /// and card occluders) exported by the booted [`Bl2InventoryDriver`] for thumbnail compositing.
    pub fn inventory_visual_layout(&self) -> Option<&InventoryVisualLayout> {
        self.bl2_inventory
            .as_ref()
            .filter(|d| d.is_booted())
            .map(Bl2InventoryDriver::visual_layout)
    }

    /// True when this UI layer owns a queued or attached [`Bl2HudDriver`].
    pub fn has_bl2_hud(&self) -> bool {
        self.bl2_hud.is_some() || self.pending_bl2_hud.is_some()
    }

    /// True when this UI layer owns a queued (dormant) or attached [`Bl2InventoryDriver`].
    pub fn has_bl2_inventory(&self) -> bool {
        self.bl2_inventory.is_some() || self.pending_bl2_inventory.is_some()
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

    /// True when the native BL2 `UI_StatusMenu.StatusMenu` movie is lazily loaded on `wgpu` and
    /// [`Bl2InventoryDriver`] has booted into `"inventory"`.
    pub fn is_bl2_inventory_ready(&self) -> bool {
        self.bl2_inventory.as_ref().is_some_and(Bl2InventoryDriver::is_booted)
            && self.player.as_ref().is_some_and(|p| {
                p.is_wgpu() && self.inventory_movie.is_some_and(|h| p.is_loaded(h))
            })
    }

    /// True when any gameplay HUD / non-inventory UI movie is loaded or queued (ignoring a dormant
    /// or loaded `StatusMenu` inventory movie so fallback HUD status bars are never suppressed when
    /// `UI_HUD` is absent).
    pub fn has_active_hud_movies(&self) -> bool {
        let loaded_non_inventory = self.player.as_ref().is_some_and(|p| {
            p.active_handles()
                .into_iter()
                .any(|h| Some(h) != self.inventory_movie)
        });
        loaded_non_inventory
            || !self.pending_movies.is_empty()
            || self.pending_bl2_hud.is_some()
            || self.bl2_hud.is_some()
    }

    pub fn has_active_movies(&self) -> bool {
        self.has_active_hud_movies()
            || self.pending_bl2_inventory.is_some()
            || self.inventory_movie.is_some()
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
        self.queue = Some(queue.clone());
        let size = (initial_size.0.max(1), initial_size.1.max(1));
        self.last_size = size;

        if self.player.is_none()
            && (!self.pending_movies.is_empty()
                || self.pending_bl2_hud.is_some()
                || self.pending_bl2_inventory.is_some())
        {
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
        self.encode_with_bl2_ui(device, encoder, target, size, dt, hud, bl2_state, None)
    }

    /// Lazily loads and boots `pending_bl2_inventory` on the first open frame (never called while
    /// Inventory is closed, so normal gameplay pays zero memory/CPU/GPU overhead).
    fn ensure_inventory_loaded(
        &mut self,
        view: &InventoryOverlayView,
        size: (u32, u32),
    ) {
        if self.bl2_inventory.is_some() || self.inventory_boot_failed {
            return;
        }
        let (Some(player), Some(mut pending)) = (self.player.as_mut(), self.pending_bl2_inventory.take()) else {
            return;
        };
        // Rewrite BL2's `990x665` StatusMenu SWF header stage RECT to native `1280x720`
        // (`0..25600, 0..14400` twips, matching `tools/hud_harness_swf.py:157-169`) so `_root`
        // renders with 1:1 square pixels and zero horizontal aspect distortion.
        if let Ok(rewritten) = rewrite_swf_stage_rect(
            &pending.descriptor.bytes,
            STATUS_MENU_STAGE_WIDTH as u32,
            STATUS_MENU_STAGE_HEIGHT as u32,
        ) {
            pending.descriptor.bytes = rewritten;
        }
        match player.load_with_virtual_assets(&pending.descriptor, pending.virtual_assets) {
            Ok(handle) => {
                let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);
                if size.0 > 0 && size.1 > 0 {
                    let _ = player.resize(handle, size.0, size.1);
                }
                let mut driver = Bl2InventoryDriver::new(handle);
                for _ in 0..INVENTORY_PREWARM_FRAMES {
                    if driver.tick(player, view, 1.0 / 30.0).is_err() {
                        break;
                    }
                    if driver.is_booted() && !driver.needs_settle_frames() {
                        break;
                    }
                }
                self.inventory_movie = Some(handle);
                self.bl2_inventory = Some(driver);
                self.hud_cache.invalidate();
            }
            Err(e) => {
                self.inventory_boot_failed = true;
                self.last_error = Some(format!(
                    "loading native BL2 StatusMenu {}: {e}",
                    pending.descriptor.path
                ));
            }
        }
    }

    /// Drives the windowed Ruffle UI layer with both gameplay HUD (`UI_HUD.HUD`) and optional open
    /// Inventory (`UI_StatusMenu.StatusMenu`):
    /// - When `inventory_ui.is_none()`: never loads, advances, renders, or composites `StatusMenu`,
    ///   preserving 100% gameplay FPS and the 60 Hz HUD texture cache.
    /// - When `inventory_ui.is_some()`: lazily boots `StatusMenu` on first open, suppresses `UI_HUD`
    ///   so the gameplay HUD never bleeds behind the ECHO menu, and caches `StatusMenu` at 60 Hz
    ///   with immediate invalidation on discrete state changes.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_bl2_ui(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: f32,
        hud: Option<&HudSnapshot>,
        bl2_state: Option<&Bl2HudState>,
        inventory_ui: Option<&InventoryOverlayView>,
    ) -> Result<Option<UiSnapshot>, String> {
        let inventory_open = inventory_ui.is_some();
        if inventory_open != self.last_inventory_open {
            self.hud_cache.invalidate();
            self.last_inventory_open = inventory_open;
        }
        if let Some(inv_view) = inventory_ui {
            self.ensure_inventory_loaded(inv_view, size);
        }

        let (Some(compositor), Some(player)) = (self.compositor.as_mut(), self.player.as_mut()) else {
            return Ok(None);
        };
        let queue = self.queue.as_ref();
        if !player.is_wgpu() || size.0 == 0 || size.1 == 0 {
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

        // Select ONLY the handles active for the current screen mode:
        // - Inventory open: only `inventory_movie` (suppress `bl2_hud` so HUD never bleeds behind ECHO menu).
        // - Inventory closed: every movie EXCEPT `inventory_movie` (zero FPS cost from dormant StatusMenu!).
        let active_handles: Vec<MovieHandle> = if inventory_open {
            self.inventory_movie
                .filter(|&h| player.is_loaded(h))
                .into_iter()
                .collect()
        } else {
            player
                .active_handles()
                .into_iter()
                .filter(|&h| Some(h) != self.inventory_movie)
                .collect()
        };

        if active_handles.is_empty() {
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

        let cadence_mode = if inventory_open {
            if let Some(driver) = self.bl2_inventory.as_ref() {
                CadenceMode::EventDriven {
                    needs_settle: driver.needs_settle_frames(),
                }
            } else {
                CadenceMode::EveryFrame
            }
        } else if self.bl2_hud.is_some() {
            CadenceMode::Periodic60Hz
        } else {
            CadenceMode::EveryFrame
        };
        let cache_enabled = !matches!(cadence_mode, CadenceMode::EveryFrame);
        let has_valid_cache = self.hud_cache.has_valid_cache(&active_handles);
        let discrete_key = if !cache_enabled {
            None
        } else if let Some(inv_view) = inventory_ui {
            Some(DiscreteUiKey::Inventory(DiscreteInventoryKey::from_view(inv_view)))
        } else {
            Some(DiscreteUiKey::Hud(
                bl2_state.map(|state| DiscreteHudKey::from_state(state, hud)),
            ))
        };

        let advance_dt = match self.hud_cache.cadence.decide(
            dt,
            cadence_mode,
            has_valid_cache,
            size_changed,
            discrete_key,
        ) {
            HudFrameAction::ReuseCache => {
                if let Some(q) = queue
                    && let Some(tilted_entry) = self
                        .hud_cache
                        .entries
                        .iter()
                        .find(|e| e.uses_tilted_pipeline())
                {
                    let tilt = tilted_entry.tilt.unwrap_or_else(Menu3dTilt::identity);
                    let _ = compositor.update_tilt_uniform(q, tilt, tilted_entry.right_fade);
                }
                let cached_refs: Vec<(&wgpu::BindGroup, bool)> = self
                    .hud_cache
                    .entries
                    .iter()
                    .map(CachedLayerEntry::active_bind_group)
                    .collect();
                compositor.encode_cached_layers(encoder, target, &cached_refs);
                return Ok(self.hud_cache.last_snapshot.clone());
            }
            HudFrameAction::Render { advance_dt } => advance_dt,
        };

        self.last_error = resize_error;
        let bl2_movie = self.bl2_hud.as_ref().map(Bl2HudDriver::movie);
        if !inventory_open
            && let (Some(hud_handle), Some(hud)) = (self.hud_movie, hud)
            && bl2_movie != Some(hud_handle)
            && player.is_loaded(hud_handle)
            && let Err(e) = sync_hud_variables(player, hud_handle, hud)
        {
            self.last_error.get_or_insert_with(|| e.to_string());
        }

        let prev_entries = std::mem::take(&mut self.hud_cache.entries);
        let mut prev_by_handle: BTreeMap<MovieHandle, CachedLayerEntry> = prev_entries
            .into_iter()
            .map(|e| (e.handle, e))
            .collect();

        let mut step_callbacks = 0u64;
        let mut widget_init = false;
        let mut next_entries = Vec::with_capacity(active_handles.len());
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
            let mut layer_tilt = None;
            let mut layer_right_fade = false;
            if inventory_open {
                if let (Some(driver), Some(inv_view)) = (self.bl2_inventory.as_mut(), inventory_ui)
                    && driver.movie() == handle
                {
                    if let Err(e) = driver.sync_after_advance(player, inv_view) {
                        self.last_error.get_or_insert_with(|| e.to_string());
                    }
                    if driver.is_booted() {
                        let tilt = driver.menu_tilt();
                        if tilt.is_active() {
                            layer_tilt = Some(tilt);
                        }
                        // Normal Inventory fades out cleanly across `x = 0.73..0.77` (`inventory.html:10-13`)
                        // to reveal 3rd-person Maya on the right; Compare/Inspect disables the fade.
                        layer_right_fade = !driver.is_compare_or_inspect();
                    }
                }
            } else if let Some(driver) = self.bl2_hud.as_mut()
                && driver.movie() == handle
                && let Some(state) = bl2_state
                && let Err(e) = driver.sync_after_advance(player, state, advance_dt)
            {
                self.last_error.get_or_insert_with(|| e.to_string());
            }
            match player.render_to_texture_with_generation(handle) {
                Ok((texture, texture_gen)) => {
                    let entry = match prev_by_handle.remove(&handle) {
                        Some(mut existing) if existing.texture_gen == texture_gen => {
                            existing.tilt = layer_tilt;
                            existing.right_fade = layer_right_fade;
                            existing
                        }
                        _ => {
                            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let flat_bind_group = compositor.create_bind_group(device, &view);
                            let tilted_bind_group = compositor.create_tilted_bind_group(device, &view);
                            CachedLayerEntry {
                                handle,
                                texture_gen,
                                flat_bind_group,
                                tilted_bind_group,
                                tilt: layer_tilt,
                                right_fade: layer_right_fade,
                            }
                        }
                    };
                    next_entries.push(entry);
                }
                Err(e) => {
                    self.last_error.get_or_insert_with(|| e.to_string());
                }
            }
        }
        self.last_step_callbacks = step_callbacks;
        self.total_callbacks = self.total_callbacks.saturating_add(step_callbacks);
        self.post_widget_init_due = widget_init;

        if !next_entries.is_empty() {
            if let Some(q) = queue
                && let Some(tilted_entry) = next_entries.iter().find(|e| e.uses_tilted_pipeline())
            {
                let tilt = tilted_entry.tilt.unwrap_or_else(Menu3dTilt::identity);
                let _ = compositor.update_tilt_uniform(q, tilt, tilted_entry.right_fade);
            }
            let layer_refs: Vec<(&wgpu::BindGroup, bool)> = next_entries
                .iter()
                .map(CachedLayerEntry::active_bind_group)
                .collect();
            compositor.encode_cached_layers(encoder, target, &layer_refs);
        }

        let snapshot = collect_ui_snapshot(
            player,
            &self.watched_vars,
            self.total_callbacks,
            self.last_step_callbacks,
            self.post_widget_init_due,
            self.last_error.clone(),
        );

        if cache_enabled && next_entries.len() == active_handles.len() && self.last_error.is_none() {
            self.hud_cache.entries = next_entries;
            self.hud_cache.last_snapshot = Some(snapshot.clone());
        } else {
            self.hud_cache.entries.clear();
            self.hud_cache.last_snapshot = None;
            if cache_enabled {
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

    fn hud_key(state: &Bl2HudState, hud: Option<&HudSnapshot>) -> Option<DiscreteUiKey> {
        Some(DiscreteUiKey::Hud(Some(DiscreteHudKey::from_state(state, hud))))
    }

    #[test]
    fn hud_cadence_renders_first_frame_and_reuses_cache_until_60hz_interval() {
        let mut cadence = HudCadence::default();
        let mut state = sample_state();
        let key0 = hud_key(&state, None);

        // First frame must render immediately even with dt = 0.0.
        assert_eq!(
            cadence.decide(0.0, CadenceMode::Periodic60Hz, false, false, key0.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );

        // Fast 2 ms intermediate frames with unchanged discrete state reuse the cached GPU texture,
        // even while crosshair_bloom smoothly decays between frames.
        for i in 1..=8 {
            state.crosshair_bloom = (i as f32) * 0.05;
            let key = hud_key(&state, None);
            assert_eq!(
                cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, key),
                HudFrameAction::ReuseCache,
                "frame {i} should reuse cache before 60 Hz threshold"
            );
        }

        // 9th 2 ms frame reaches 18 ms >= 1/60 s and triggers an advance with full accumulated dt.
        match cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, key0.clone()) {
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
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, key0),
            HudFrameAction::ReuseCache
        );
    }

    #[test]
    fn hud_cadence_rerenders_immediately_on_discrete_hud_changes() {
        let mut cadence = HudCadence::default();
        let mut state = sample_state();
        let mut hud = HudSnapshot::default();

        // Prime first frame.
        let key0 = hud_key(&state, Some(&hud));
        assert_eq!(
            cadence.decide(0.0, CadenceMode::Periodic60Hz, false, false, key0.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        // Unchanged 2 ms frame reuses cache.
        assert_eq!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, key0),
            HudFrameAction::ReuseCache
        );

        // Firing decrements ammo_in_clip -> immediate re-render consuming accumulated 4 ms.
        state.ammo_in_clip -= 1;
        match cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_key(&state, Some(&hud))) {
            HudFrameAction::Render { advance_dt } => assert!((advance_dt - 0.004).abs() < 1e-5),
            HudFrameAction::ReuseCache => panic!("ammo change must trigger immediate render"),
        }

        // Taking health damage -> immediate re-render.
        state.health = 150.0;
        assert!(matches!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Activating Phaselock (None -> Some) -> immediate re-render.
        state.skill_active_remaining = Some(1.0);
        state.skill_cooldown_remaining = 1.0;
        assert!(matches!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Smooth Phaselock active timer tick (Some(1.0) -> Some(0.99)) within 2 ms stays cached until 60 Hz.
        state.skill_active_remaining = Some(0.99);
        assert_eq!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::ReuseCache
        );

        // Phaselock ending (Some -> None) -> immediate re-render.
        state.skill_active_remaining = None;
        assert!(matches!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Reloading flag toggle -> immediate re-render.
        hud.reloading = true;
        assert!(matches!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Entering Fight For Your Life -> immediate re-render.
        state.down_phase = DownPhase::Downed;
        assert!(matches!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));

        // Weapon title swap -> immediate re-render.
        state.weapon_title = Some("Vladof Resolute Dart".to_string());
        assert!(matches!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_key(&state, Some(&hud))),
            HudFrameAction::Render { .. }
        ));
    }

    #[test]
    fn hud_cadence_invalidates_on_resize_and_clamps_stall_dt() {
        let mut cadence = HudCadence::default();
        let state = sample_state();
        let key = hud_key(&state, None);

        assert_eq!(
            cadence.decide(0.0, CadenceMode::Periodic60Hz, false, false, key.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );

        // Resize forces immediate re-render and consumes accumulated 4 ms.
        match cadence.decide(0.002, CadenceMode::Periodic60Hz, false, true, key.clone()) {
            HudFrameAction::Render { advance_dt } => assert!((advance_dt - 0.004).abs() < 1e-5),
            HudFrameAction::ReuseCache => panic!("resize must force immediate render"),
        }

        // Explicit invalidate forces immediate re-render even when cache flag is still true.
        cadence.invalidate();
        assert!(matches!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, key.clone()),
            HudFrameAction::Render { .. }
        ));

        // Non-finite and negative dt are sanitized cleanly without poisoning accumulator.
        assert_eq!(
            cadence.decide(f32::NAN, CadenceMode::Periodic60Hz, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );
        assert_eq!(
            cadence.decide(-1.0, CadenceMode::Periodic60Hz, true, false, key.clone()),
            HudFrameAction::ReuseCache
        );

        // Large stall dt is clamped to MAX_HUD_ADVANCE_DT_SECS.
        assert_eq!(
            cadence.decide(2.5, CadenceMode::Periodic60Hz, true, false, key),
            HudFrameAction::Render { advance_dt: MAX_HUD_ADVANCE_DT_SECS }
        );
    }

    #[test]
    fn hud_cadence_invalidates_on_inventory_open_close_and_state_changes() {
        use crate::inventory::InventoryState;

        let mut cadence = HudCadence::default();
        let hud_state = sample_state();
        let hud_k = hud_key(&hud_state, None);

        let mut inv = InventoryState::with_starter_items(8, Vec::new());
        let _ = inv.open(Some(0));
        let view_a = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .unwrap();
        let inv_k_a = Some(DiscreteUiKey::Inventory(DiscreteInventoryKey::from_view(&view_a)));

        // Prime HUD frame, then verify cached reuse.
        assert_eq!(
            cadence.decide(0.0, CadenceMode::Periodic60Hz, false, false, hud_k.clone()),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_k.clone()),
            HudFrameAction::ReuseCache
        );

        // Opening Inventory immediately invalidates cache and renders (event-driven mode).
        assert!(matches!(
            cadence.decide(
                0.002,
                CadenceMode::EventDriven { needs_settle: true },
                true,
                false,
                inv_k_a.clone()
            ),
            HudFrameAction::Render { .. }
        ));
        // Settle frame renders while needs_settle == true.
        assert!(matches!(
            cadence.decide(
                0.002,
                CadenceMode::EventDriven { needs_settle: true },
                true,
                false,
                inv_k_a.clone()
            ),
            HudFrameAction::Render { .. }
        ));
        // Once settled (needs_settle == false), idle Inventory frames MUST return ReuseCache
        // indefinitely even with dt > 16.67ms (60 Hz timer NEVER fires for StatusMenu!).
        for step in 0..60 {
            assert_eq!(
                cadence.decide(
                    0.050,
                    CadenceMode::EventDriven { needs_settle: false },
                    true,
                    false,
                    inv_k_a.clone()
                ),
                HudFrameAction::ReuseCache,
                "settled idle inventory frame {step} with dt=50ms (>16.67ms) must reuse cache"
            );
        }

        // Moving cursor / switching panel immediately triggers a fresh render.
        inv.switch_panel();
        let view_b = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .unwrap();
        let inv_k_b = Some(DiscreteUiKey::Inventory(DiscreteInventoryKey::from_view(&view_b)));
        assert!(matches!(
            cadence.decide(
                0.002,
                CadenceMode::EventDriven { needs_settle: false },
                true,
                false,
                inv_k_b
            ),
            HudFrameAction::Render { .. }
        ));

        // Closing Inventory (back to HUD key) immediately invalidates cache and renders HUD.
        assert!(matches!(
            cadence.decide(0.002, CadenceMode::Periodic60Hz, true, false, hud_k),
            HudFrameAction::Render { .. }
        ));
    }

    #[test]
    fn discrete_inventory_key_invalidates_on_backpack_rows_titles_colors_and_stat_deltas() {
        use crate::inventory::InventoryState;

        let mut inv = InventoryState::with_starter_items(8, Vec::new());
        let _ = inv.open(Some(0));
        inv.switch_panel();
        let base = inv
            .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
            .unwrap();
        assert!(base.selected_card.is_some());
        let k0 = DiscreteInventoryKey::from_view(&base);

        // Mutating a backpack row title invalidates key.
        let mut mod_bp = base.clone();
        mod_bp.backpack_rows[0].title.push_str(" Mk2");
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_bp));

        // Mutating a card stat compare arrow invalidates key.
        let mut mod_stat = base.clone();
        mod_stat
            .selected_card
            .as_mut()
            .unwrap()
            .stats
            .first_mut()
            .unwrap()
            .compare = CompareArrow::Better;
        assert_ne!(k0, DiscreteInventoryKey::from_view(&mod_stat));

        // WindowedUiLayer with only StatusMenu queued must NOT report active gameplay HUD movies.
        let mut layer = WindowedUiLayer::new();
        assert!(!layer.has_active_hud_movies());
        layer.set_bl2_inventory_movie(
            MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", vec![b'F', b'W', b'S', 9]),
            BTreeMap::new(),
        );
        assert!(layer.has_active_movies());
        assert!(!layer.has_active_hud_movies());
    }

    #[test]
    fn hud_cadence_never_throttles_non_bl2_movies() {
        let mut cadence = HudCadence::default();

        // Synthetic `--ui-swf` / `--slice-gate --windowed` movies (`CadenceMode::EveryFrame`) step every frame.
        assert_eq!(
            cadence.decide(0.0, CadenceMode::EveryFrame, false, false, None),
            HudFrameAction::Render { advance_dt: 0.0 }
        );
        assert_eq!(
            cadence.decide(0.002, CadenceMode::EveryFrame, true, false, None),
            HudFrameAction::Render { advance_dt: 0.002 }
        );
        assert_eq!(
            cadence.decide(0.002, CadenceMode::EveryFrame, true, false, None),
            HudFrameAction::Render { advance_dt: 0.002 }
        );
    }
}
