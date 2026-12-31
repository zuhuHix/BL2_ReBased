//! Host input collection (`InputCollector`) and cross-thread `ActionBridge` for play mode.
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)),
//! upgraded in lane P5-04 with real-game BL2 default bindings (`Q` cycle, `J` Mission Log, `T`
//! weapon inspect, hold-`E` vacuum timing), timed jump/fire/reload/use input buffering,
//! toggle-vs-hold crouch & ADS state transitions, mouse sensitivity / Invert-Y scaling, and
//! stuck-key elimination across modal open/close and focus loss.

use std::sync::atomic::AtomicU32;

use super::*;
use crate::interact::HOLD_VACUUM_THRESHOLD_SEC;
use crate::pause_movie::{
    HOST_OPTION_SENSITIVITY_DEFAULT, HOST_OPTION_SENSITIVITY_MAX, HOST_OPTION_SENSITIVITY_MIN,
    HostUserOptions,
};

/// Default input buffer window (seconds) for Jump, Fire, Reload, and Use presses (`120 ms`;
/// **UNVERIFIED** host responsiveness tuning).
pub const DEFAULT_INPUT_BUFFER_WINDOW_SECS: f32 = 0.12;

/// Maximum configurable input buffer window (seconds) (**UNVERIFIED** host safety bound).
pub const MAX_INPUT_BUFFER_WINDOW_SECS: f32 = 0.50;

/// Maximum tracked hold-`[E]` duration in seconds (**UNVERIFIED** safety clamp).
const MAX_INTERACT_HOLD_TRACKED_SECS: f32 = 3600.0;

/// Floating-point tolerance (seconds) so accumulated frame steps never miss
/// [`HOLD_VACUUM_THRESHOLD_SEC`] by rounding error.
const INTERACT_HOLD_EPSILON_SECS: f32 = 1e-6;

/// Sanitized mouse sensitivity helper matching [`HostUserOptions`] bounds (`0.2..=3.0`,
/// `NaN`/`±Inf` -> `1.0`).
fn sanitize_mouse_sensitivity(sens: f32) -> f32 {
    if sens.is_finite() {
        sens.clamp(HOST_OPTION_SENSITIVITY_MIN, HOST_OPTION_SENSITIVITY_MAX)
    } else {
        HOST_OPTION_SENSITIVITY_DEFAULT
    }
}

fn sanitize_buffer_window(window_secs: f32) -> f32 {
    if window_secs.is_finite() {
        window_secs.clamp(0.0, MAX_INPUT_BUFFER_WINDOW_SECS)
    } else {
        DEFAULT_INPUT_BUFFER_WINDOW_SECS
    }
}

/// Action kinds supported by [`InputBuffer`] (`Jump`, `Fire`, `Reload`, `Use`; **UNVERIFIED**
/// host input-buffering helper).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BufferedAction {
    Jump,
    Fire,
    Reload,
    Use,
}

impl BufferedAction {
    /// All buffered action kinds in fixed index order.
    pub const ALL: [Self; 4] = [Self::Jump, Self::Fire, Self::Reload, Self::Use];

    /// Fixed slot index in `0..4`.
    pub const fn index(self) -> usize {
        match self {
            Self::Jump => 0,
            Self::Fire => 1,
            Self::Reload => 2,
            Self::Use => 3,
        }
    }
}

/// Zero-allocation fixed-size input buffer tracking remaining buffer windows (seconds) for
/// `Jump`, `Fire`, `Reload`, and `Use` presses (**UNVERIFIED** host helper).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputBuffer {
    window_secs: f32,
    remaining: [f32; 4],
}

impl Default for InputBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_INPUT_BUFFER_WINDOW_SECS)
    }
}

impl InputBuffer {
    /// Creates an empty buffer with the given clamped window duration (`0.0..=0.50 s`).
    pub fn new(window_secs: f32) -> Self {
        Self {
            window_secs: sanitize_buffer_window(window_secs),
            remaining: [0.0; 4],
        }
    }

    /// Configured buffer window duration in seconds.
    pub const fn window_secs(&self) -> f32 {
        self.window_secs
    }

    /// Updates the buffer window duration (`NaN`/`±Inf` falls back to default, clamped to
    /// `0.0..=0.50 s`) and clamps any currently active timers to the new window.
    pub fn set_window_secs(&mut self, window_secs: f32) {
        self.window_secs = sanitize_buffer_window(window_secs);
        for rem in &mut self.remaining {
            *rem = rem.min(self.window_secs);
        }
    }

    /// Records a fresh press of `action`, arming its countdown to [`Self::window_secs`].
    pub fn record(&mut self, action: BufferedAction) {
        self.remaining[action.index()] = self.window_secs;
    }

    /// Advances active countdowns by `dt_secs` (ignoring negative/non-finite deltas and skipping
    /// slots marked `skip_mask[idx] == true` so same-frame presses are never expired before read).
    pub fn advance_with_skip(&mut self, dt_secs: f32, skip_mask: [bool; 4]) {
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return;
        }
        let step = dt_secs.min(MAX_KEY_TURN_DT_SECS as f32);
        for (idx, rem) in self.remaining.iter_mut().enumerate() {
            if !skip_mask[idx] && *rem > 0.0 {
                *rem = (*rem - step).max(0.0);
            }
        }
    }

    /// Advances all active countdowns by `dt_secs`.
    pub fn advance(&mut self, dt_secs: f32) {
        self.advance_with_skip(dt_secs, [false; 4]);
    }

    /// True while `action` still has remaining buffer time (`> 0.0`).
    pub fn is_active(&self, action: BufferedAction) -> bool {
        self.remaining[action.index()] > 0.0
    }

    /// Remaining buffer time in seconds for `action` (`0.0` when inactive).
    pub fn remaining_secs(&self, action: BufferedAction) -> f32 {
        self.remaining[action.index()]
    }

    /// Consumes a buffered `action`, returning `true` once if it was active and clearing it.
    pub fn consume(&mut self, action: BufferedAction) -> bool {
        let slot = &mut self.remaining[action.index()];
        if *slot > 0.0 {
            *slot = 0.0;
            true
        } else {
            false
        }
    }

    /// Clears all buffered actions immediately (e.g. on modal menu open or focus loss).
    pub fn clear(&mut self) {
        self.remaining = [0.0; 4];
    }

    /// True if any action is currently buffered.
    pub fn any_active(&self) -> bool {
        self.remaining.iter().any(|&r| r > 0.0)
    }
}

/// Plain-data look and toggle-mode settings synchronized from [`HostUserOptions`] into
/// [`InputCollector`] (**UNVERIFIED** host helper).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputUserSettings {
    pub mouse_sensitivity: f32,
    pub invert_y: bool,
    pub toggle_crouch: bool,
    pub toggle_ads: bool,
}

impl Default for InputUserSettings {
    fn default() -> Self {
        Self {
            mouse_sensitivity: HOST_OPTION_SENSITIVITY_DEFAULT,
            invert_y: false,
            toggle_crouch: false,
            toggle_ads: false,
        }
    }
}

impl InputUserSettings {
    /// Extracts sanitized input settings from [`HostUserOptions`].
    pub fn from_host_options(opts: &HostUserOptions) -> Self {
        let s = opts.sanitized();
        Self {
            mouse_sensitivity: s.mouse_sensitivity,
            invert_y: s.invert_y,
            toggle_crouch: s.toggle_crouch,
            toggle_ads: s.toggle_ads,
        }
    }

    /// Returns a strictly sanitized copy with finite clamped `mouse_sensitivity`.
    pub fn sanitized(self) -> Self {
        Self {
            mouse_sensitivity: sanitize_mouse_sensitivity(self.mouse_sensitivity),
            invert_y: self.invert_y,
            toggle_crouch: self.toggle_crouch,
            toggle_ads: self.toggle_ads,
        }
    }
}

// ------------------------------------------------------------------------------------------------------ input

/// Bridge carrying one-shot `E`/`R`/`F`, `1`..`4` slot selection, mouse-wheel slot cycle presses,
/// World-space 3rd-person Maya materialization state bridged from [`PlayWorld`] to [`PlayDrawer`]
/// during [`RespawnStage::ReMaterializing`] (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host visual framing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RerezMayaVisual {
    /// Pawn center location in uu (already includes smooth levitation lift during `progress` `0.15..0.85`).
    pub location: [f32; 3],
    /// Facing yaw in radians (outward from the Fast Travel station).
    pub yaw_rad: f32,
    /// Normalized `Player_ReRez` materialization progress in `0.0..=1.0`.
    pub progress: f32,
    /// Smooth zoom-in blend in `0.0..=1.0` over the final `0.5 s`.
    pub camera_zoom_blend: f32,
}

/// One 3D thumbnail descriptor for a Vending Machine stock cell or `ITEM OF THE DAY` box
/// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub enum VendorThumbItem {
    Weapon {
        item_id: u64,
        slot: LoadoutSlot,
    },
    Gear {
        item_id: u64,
        kind: GearSlotKind,
        spec: GearVisualSpec,
        rarity_color: [f32; 3],
    },
}

/// Per-frame 3D thumbnail payload for an open Vending Machine bridged from [`PlayWorld`] to
/// [`PlayDrawer`] (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VendorThumbPayload {
    /// Per-row 3D thumbnail item keyed by index into `VendorOverlayView::rows`.
    pub rows: BTreeMap<usize, VendorThumbItem>,
    /// Optional 3D thumbnail item for `VendorOverlayView::featured` (`ITEM OF THE DAY`).
    pub featured: Option<VendorThumbItem>,
    /// Optional Scaleform tab override (`Some(VendorMovieTab::BuyBack)` when on [`VendorPage::BuyBack`])
    /// pushed into `WindowedUiLayer::set_vendor_tab_override` (Wave 2 Q4, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub tab_override: Option<VendorMovieTab>,
}

/// Shared one-shot action bridge delivering `E` (interact), `R` (reload), `F` (Phaselock), weapon-slot inputs,
/// modal-menu cursor release state, ADS hold state, live projectile visuals, Fast Travel / Vendor / ReRez visuals,
/// and Inventory mouse commands between [`InputCollector`], [`PlayDrawer`], and [`PlayWorld::step`] without altering
/// `PlayInput`, `Snapshot`, or `app.rs` (lanes H-PLAY-SYNC, G4, INV3, P5, W2B, Wave 2).
#[derive(Debug, Clone, Default)]
pub struct ActionBridge {
    pub(super) pending: Arc<Mutex<PlayActions>>,
    pub(super) pending_inv_mouse: Arc<Mutex<Vec<InventoryMouseCommand>>>,
    pub(super) pending_status_actions: Arc<Mutex<Vec<StatusMenuAction>>>,
    pub(super) pending_skill_modifiers: Arc<Mutex<Option<LiveMayaSkillModifiers>>>,
    pub(super) pending_vendor_clicks: Arc<Mutex<Vec<VendorClickAction>>>,
    pub(super) pending_pause_clicks: Arc<Mutex<Vec<usize>>>,
    pub(super) pending_pause_hover: Arc<Mutex<Option<usize>>>,
    pub(super) pending_front_end_actions: Arc<Mutex<Vec<FrontEndMenuAction>>>,
    pub(super) pending_front_end_hover: Arc<Mutex<Option<usize>>>,
    pub(super) pending_fast_travel_actions: Arc<Mutex<Vec<FastTravelAction>>>,
    pub(super) pending_fast_travel_hover: Arc<Mutex<Option<usize>>>,
    pub(super) pending_quick_change_actions:
        Arc<Mutex<Vec<crate::play::ui_layer::QuickChangeMenuAction>>>,
    pub(super) fast_travel_menu: Arc<Mutex<Option<FastTravelMenuState>>>,
    pub(super) vendor_details: Arc<Mutex<Option<VendorMovieDetails>>>,
    pub(super) vendor_thumbs: Arc<Mutex<Option<VendorThumbPayload>>>,
    pub(super) rerez_visual: Arc<Mutex<Option<RerezMayaVisual>>>,
    pub(super) pending_respawn_notice: Arc<Mutex<Option<RespawnCostNotice>>>,
    pub(super) skill_allocations_from_ui: Arc<Mutex<Option<(u32, Vec<SaveSkillAllocation>)>>>,
    pub(super) skill_allocations_to_ui: Arc<Mutex<Option<(u32, Vec<SaveSkillAllocation>)>>>,
    pub(super) session_save_out: Arc<Mutex<Option<PlayerSaveGame>>>,
    pub(super) map_transition_out: Arc<Mutex<Option<MapTransitionRequest>>>,
    pub(super) selected_vault_hunter: Arc<Mutex<Option<VaultHunterId>>>,
    pub(super) modal_open: Arc<AtomicBool>,
    pub(super) ads_held: Arc<AtomicBool>,
    pub(super) ads_toggle_clear_requested: Arc<AtomicBool>,
    pub(super) interact_held: Arc<AtomicBool>,
    pub(super) interact_hold_millis: Arc<AtomicU32>,
    pub(super) weapon_inspect_requested: Arc<AtomicBool>,
    pub(super) crouch_held: Arc<AtomicBool>,
    pub(super) crouch_toggled: Arc<AtomicBool>,
    pub(super) crouch_toggle_clear_requested: Arc<AtomicBool>,
    pub(super) restore_grab_requested: Arc<AtomicBool>,
    pub(super) desired_borderless_fullscreen: Arc<AtomicBool>,
    pub(super) pending_user_options: Arc<Mutex<Option<InputUserSettings>>>,
    pub(super) buffered_actions: Arc<Mutex<InputBuffer>>,
    pub(super) projectile_visuals: Arc<Mutex<ProjectileVisualFrame>>,
}

impl ActionBridge {
    /// Records whether a modal overlay (Vendor, Inventory, or Pause Menu) is currently open so
    /// [`InputCollector`] releases cursor grab smoothly while the menu is open and restores play on close.
    pub fn set_modal_open(&self, open: bool) {
        self.modal_open.store(open, Ordering::Relaxed);
        if open {
            self.interact_held.store(false, Ordering::Relaxed);
            self.interact_hold_millis.store(0, Ordering::Relaxed);
        }
    }

    /// True when a modal overlay (Vendor, Inventory, or Pause Menu) is open and wants the cursor released.
    pub fn is_modal_open(&self) -> bool {
        self.modal_open.load(Ordering::Relaxed)
    }

    /// Requests that [`InputCollector`] re-capture the cursor once modal menus close (e.g. Pause -> Resume).
    pub fn request_grab_restore(&self) {
        self.restore_grab_requested.store(true, Ordering::Relaxed);
    }

    /// True if a cursor grab restore was requested by a resumed modal menu.
    pub fn is_grab_restore_requested(&self) -> bool {
        self.restore_grab_requested.load(Ordering::Relaxed)
    }

    /// Consumes a pending cursor grab restore request.
    pub fn take_grab_restore(&self) -> bool {
        self.restore_grab_requested.swap(false, Ordering::Relaxed)
    }

    /// Clears any pending cursor grab restore request (e.g. on focus loss).
    pub fn clear_grab_restore(&self) {
        self.restore_grab_requested.store(false, Ordering::Relaxed);
    }

    /// Publishes whether the interact key (`[E]`) is currently held (used for FFYL Give Up hold and
    /// hold-`[E]` consumable loot vacuum).
    pub fn set_interact_held(&self, held: bool) {
        self.interact_held.store(held, Ordering::Relaxed);
        if !held {
            self.interact_hold_millis.store(0, Ordering::Relaxed);
        }
    }

    /// True while the interact key (`[E]`) is held.
    pub fn is_interact_held(&self) -> bool {
        self.interact_held.load(Ordering::Relaxed)
    }

    /// Publishes continuous hold-`[E]` duration in seconds for hold-`[E]` vacuum / direct-equip
    /// (`interact::HoldInteractTracker`; **UNVERIFIED**).
    pub fn set_interact_hold_secs(&self, secs: f32) {
        let clamped = if secs.is_finite() && secs > 0.0 {
            secs.min(MAX_INTERACT_HOLD_TRACKED_SECS)
        } else {
            0.0
        };
        let millis = (clamped * 1000.0).round() as u32;
        self.interact_hold_millis.store(millis, Ordering::Relaxed);
    }

    /// Continuous hold-`[E]` duration in seconds (`0.0` when released or modal open).
    pub fn interact_hold_secs(&self) -> f32 {
        if !self.is_interact_held() || self.is_modal_open() {
            return 0.0;
        }
        (self.interact_hold_millis.load(Ordering::Relaxed) as f32) * 0.001
    }

    /// True once `[E]` has been continuously held past [`HOLD_VACUUM_THRESHOLD_SEC`] (`0.28 s`)
    /// with no modal menu open (**UNVERIFIED**).
    pub fn is_interact_vacuum_held(&self) -> bool {
        self.is_interact_held()
            && !self.is_modal_open()
            && self.interact_hold_secs() + INTERACT_HOLD_EPSILON_SECS >= HOLD_VACUUM_THRESHOLD_SEC
    }

    /// Normalized `[E]` hold progress in `0.0..=1.0` toward [`HOLD_VACUUM_THRESHOLD_SEC`] (`0.28 s`),
    /// clamped and finite (`0.0` when released or modal open; **UNVERIFIED**).
    pub fn interact_hold_progress(&self) -> f32 {
        if !self.is_interact_held() || self.is_modal_open() {
            return 0.0;
        }
        let secs = self.interact_hold_secs();
        if !secs.is_finite() || secs <= 0.0 || HOLD_VACUUM_THRESHOLD_SEC <= 0.0 {
            return 0.0;
        }
        (secs / HOLD_VACUUM_THRESHOLD_SEC).clamp(0.0, 1.0)
    }

    /// Queues a live gameplay `[T]` weapon-inspect request (**UNVERIFIED**).
    pub fn request_weapon_inspect(&self) {
        self.weapon_inspect_requested.store(true, Ordering::Relaxed);
    }

    /// Consumes a pending live gameplay `[T]` weapon-inspect request.
    pub fn take_weapon_inspect(&self) -> bool {
        self.weapon_inspect_requested.swap(false, Ordering::Relaxed)
    }

    /// Clears any pending live gameplay `[T]` weapon-inspect request.
    pub fn clear_weapon_inspect(&self) {
        self.weapon_inspect_requested.store(false, Ordering::Relaxed);
    }

    /// Publishes live [`HostUserOptions`] (`mouse_sensitivity`, `invert_y`, `toggle_crouch`,
    /// `toggle_ads`) so [`InputCollector::take_with_dt`] applies them cleanly on the host thread
    /// (**UNVERIFIED**).
    pub fn set_user_options(&self, opts: &HostUserOptions) {
        self.desired_borderless_fullscreen
            .store(opts.borderless_fullscreen, Ordering::Relaxed);
        if let Ok(mut slot) = self.pending_user_options.lock() {
            *slot = Some(InputUserSettings::from_host_options(opts));
        }
    }

    /// True when the latest [`HostUserOptions`] requested Borderless Fullscreen display mode.
    pub fn desired_borderless_fullscreen(&self) -> bool {
        self.desired_borderless_fullscreen.load(Ordering::Relaxed)
    }

    pub(super) fn take_user_options(&self) -> Option<InputUserSettings> {
        self.pending_user_options.lock().ok()?.take()
    }

    /// Records a buffered gameplay action (`Jump`, `Fire`, `Reload`, or `Use`) on the bridge.
    pub fn record_buffered(&self, action: BufferedAction) {
        if let Ok(mut buf) = self.buffered_actions.lock() {
            buf.record(action);
        }
    }

    /// Sets the bridge's input buffer window duration in seconds (`0.0..=0.50 s`).
    pub fn set_buffer_window_secs(&self, window_secs: f32) {
        if let Ok(mut buf) = self.buffered_actions.lock() {
            buf.set_window_secs(window_secs);
        }
    }

    pub(super) fn advance_buffered_with_skip(&self, dt_secs: f32, skip_mask: [bool; 4]) {
        if let Ok(mut buf) = self.buffered_actions.lock() {
            buf.advance_with_skip(dt_secs, skip_mask);
        }
    }

    /// True while `action` is buffered and no modal menu is open.
    pub fn has_buffered(&self, action: BufferedAction) -> bool {
        if self.is_modal_open() {
            return false;
        }
        self.buffered_actions
            .lock()
            .ok()
            .is_some_and(|buf| buf.is_active(action))
    }

    /// Atomically consumes a buffered `action` if active and no modal menu is open.
    pub fn consume_buffered(&self, action: BufferedAction) -> bool {
        if self.is_modal_open() {
            return false;
        }
        self.buffered_actions
            .lock()
            .ok()
            .is_some_and(|mut buf| buf.consume(action))
    }

    /// Clears all buffered actions on the bridge immediately.
    pub fn clear_buffers(&self) {
        if let Ok(mut buf) = self.buffered_actions.lock() {
            buf.clear();
        }
    }

    /// Convenience queries/consumers for buffered Jump, Fire, Reload, and Use actions.
    pub fn has_buffered_jump(&self) -> bool {
        self.has_buffered(BufferedAction::Jump)
    }

    pub fn consume_buffered_jump(&self) -> bool {
        self.consume_buffered(BufferedAction::Jump)
    }

    pub fn has_buffered_fire(&self) -> bool {
        self.has_buffered(BufferedAction::Fire)
    }

    pub fn consume_buffered_fire(&self) -> bool {
        self.consume_buffered(BufferedAction::Fire)
    }

    pub fn has_buffered_reload(&self) -> bool {
        self.has_buffered(BufferedAction::Reload)
    }

    pub fn consume_buffered_reload(&self) -> bool {
        self.consume_buffered(BufferedAction::Reload)
    }

    pub fn has_buffered_use(&self) -> bool {
        self.has_buffered(BufferedAction::Use)
    }

    pub fn consume_buffered_use(&self) -> bool {
        self.consume_buffered(BufferedAction::Use)
    }

    /// Publishes whether hold-to-crouch (`Left Ctrl` / `Right Ctrl`) is currently held (lanes P3-MOVEMENT / WA-9; UNVERIFIED).
    pub fn set_crouch_held(&self, held: bool) {
        self.crouch_held.store(held, Ordering::Relaxed);
    }

    /// True while hold-to-crouch (`Left Ctrl` / `Right Ctrl`) is held during interactive play (lanes P3-MOVEMENT / WA-9; UNVERIFIED).
    pub fn is_crouch_held(&self) -> bool {
        self.crouch_held.load(Ordering::Relaxed)
    }

    /// Publishes whether toggle-to-crouch (`C`) is currently latched (lane WA-9; UNVERIFIED).
    pub fn set_crouch_toggled(&self, toggled: bool) {
        self.crouch_toggled.store(toggled, Ordering::Relaxed);
    }

    /// True while toggle-to-crouch (`C`) is latched during interactive play (lane WA-9; UNVERIFIED).
    pub fn is_crouch_toggled(&self) -> bool {
        self.crouch_toggled.load(Ordering::Relaxed)
    }

    /// True while crouch is wanted via hold (`Left Ctrl` / `Right Ctrl`) or toggle (`C`) and no modal menu is open
    /// (lane WA-9; UNVERIFIED).
    pub fn crouch_wanted(&self) -> bool {
        (self.is_crouch_held() || self.is_crouch_toggled()) && !self.is_modal_open()
    }

    /// Clears latched toggle-crouch (e.g. on respawn, FFYL, or vehicle entry) and signals [`InputCollector`]
    /// so it does not re-publish stale toggle state on the next frame (lane WA-9; UNVERIFIED).
    pub fn clear_crouch_toggle(&self) {
        self.crouch_toggled.store(false, Ordering::Relaxed);
        self.crouch_toggle_clear_requested.store(true, Ordering::Relaxed);
    }

    pub(super) fn is_crouch_toggle_clear_requested(&self) -> bool {
        self.crouch_toggle_clear_requested.load(Ordering::Relaxed)
    }

    pub(super) fn take_crouch_toggle_clear(&self) -> bool {
        self.crouch_toggle_clear_requested.swap(false, Ordering::Relaxed)
    }

    /// Queues a native Scaleform Vending Machine mouse click action for [`PlayWorld::step`].
    pub fn push_vendor_click(&self, action: VendorClickAction) {
        if let Ok(mut queue) = self.pending_vendor_clicks.lock()
            && queue.len() < 64
        {
            queue.push(action);
        }
    }

    /// Drains queued native Scaleform Vending Machine mouse click actions.
    pub fn take_vendor_clicks(&self) -> Vec<VendorClickAction> {
        match self.pending_vendor_clicks.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Queues a Pause Menu entry index click for [`PlayWorld::step`].
    pub fn push_pause_click(&self, index: usize) {
        if let Ok(mut queue) = self.pending_pause_clicks.lock()
            && queue.len() < 64
        {
            queue.push(index);
        }
    }

    /// Drains queued Pause Menu entry index clicks.
    pub fn take_pause_clicks(&self) -> Vec<usize> {
        match self.pending_pause_clicks.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Updates hovered row index inside the open Pause Menu from pointer motion.
    pub fn set_pause_hover(&self, selected: usize) {
        if let Ok(mut slot) = self.pending_pause_hover.lock() {
            *slot = Some(selected);
        }
    }

    /// Consumes the latest hovered row index for the Pause Menu, if any.
    pub fn take_pause_hover(&self) -> Option<usize> {
        self.pending_pause_hover.lock().ok()?.take()
    }

    /// Queues a Quick-Change Station modal action for [`PlayWorld::step`] (Wave 36; **UNVERIFIED**).
    pub fn push_quick_change_action(&self, action: crate::play::ui_layer::QuickChangeMenuAction) {
        if let Ok(mut queue) = self.pending_quick_change_actions.lock()
            && queue.len() < 64
        {
            queue.push(action);
        }
    }

    /// Drains queued Quick-Change Station modal actions in FIFO order (Wave 36; **UNVERIFIED**).
    pub fn take_quick_change_actions(&self) -> Vec<crate::play::ui_layer::QuickChangeMenuAction> {
        match self.pending_quick_change_actions.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Publishes whether the player is currently holding right mouse button to aim down sights (lane W2B).
    pub fn set_ads_held(&self, held: bool) {
        self.ads_held.store(held, Ordering::Relaxed);
    }

    /// True while right mouse button ADS is held or toggled active during interactive play.
    pub fn is_ads_held(&self) -> bool {
        self.ads_held.load(Ordering::Relaxed)
    }

    /// Clears latched toggle-ADS from the simulation side (e.g. on reload, respawn, FFYL, or
    /// vehicle entry) so [`InputCollector`] does not re-publish stale toggle-ADS on the next frame
    /// (**UNVERIFIED**).
    pub fn clear_ads_toggle(&self) {
        self.ads_held.store(false, Ordering::Relaxed);
        self.ads_toggle_clear_requested
            .store(true, Ordering::Relaxed);
    }

    pub(super) fn take_ads_toggle_clear(&self) -> bool {
        self.ads_toggle_clear_requested
            .swap(false, Ordering::Relaxed)
    }

    /// Publishes a Vault Hunter class switch so [`PlayDrawer`] can update [`WindowedUiLayer`]'s Skills tab
    /// when installed class packages exist (lane WD-INT; **UNVERIFIED**).
    pub fn set_selected_vault_hunter(&self, hunter: VaultHunterId) {
        if let Ok(mut slot) = self.selected_vault_hunter.lock() {
            *slot = Some(hunter);
        }
    }

    /// Consumes a pending Vault Hunter class switch for [`PlayDrawer`] (lane WD-INT; **UNVERIFIED**).
    pub fn take_selected_vault_hunter(&self) -> Option<VaultHunterId> {
        self.selected_vault_hunter.lock().ok()?.take()
    }

    /// Publishes this frame's active projectile samples, explosions, and elemental tracers for [`PlayDrawer`].
    ///
    /// Always replaces `samples` (so expired projectiles clear immediately rather than lingering stale) and caps
    /// transient event queues so skipped/minimized frames never grow unbounded.
    pub fn push_projectile_visuals(&self, frame: ProjectileVisualFrame) {
        const MAX_QUEUED_EXPLOSIONS: usize = 64;
        const MAX_QUEUED_IMPACTS: usize = 256;
        const MAX_QUEUED_TRACERS: usize = 256;
        fn extend_capped<T>(dst: &mut Vec<T>, src: Vec<T>, cap: usize) {
            if src.is_empty() {
                return;
            }
            dst.extend(src);
            if dst.len() > cap {
                let drop = dst.len() - cap;
                dst.drain(0..drop);
            }
        }
        if let Ok(mut slot) = self.projectile_visuals.lock() {
            slot.samples = frame.samples;
            slot.thrown_rocks = frame.thrown_rocks;
            extend_capped(&mut slot.explosions, frame.explosions, MAX_QUEUED_EXPLOSIONS);
            extend_capped(&mut slot.impacts, frame.impacts, MAX_QUEUED_IMPACTS);
            extend_capped(&mut slot.elemental_tracers, frame.elemental_tracers, MAX_QUEUED_TRACERS);
        }
    }

    /// Drains any pending projectile/explosion visual frame queued by [`PlayWorld`].
    pub fn take_projectile_visuals(&self) -> Option<ProjectileVisualFrame> {
        let mut slot = self.projectile_visuals.lock().ok()?;
        if slot.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut *slot))
        }
    }

    /// Records any pressed flags and slot-selection changes from `actions`.
    pub fn push(&self, actions: PlayActions) {
        if !actions.any() {
            return;
        }
        if let Ok(mut pending) = self.pending.lock() {
            pending.interact |= actions.interact;
            pending.reload |= actions.reload;
            pending.phaselock |= actions.phaselock;
            if let Some(slot) = actions.slot_select {
                pending.slot_select = Some(slot);
                pending.slot_cycle = 0;
            }
            if actions.slot_cycle != 0 {
                pending.slot_cycle = pending.slot_cycle.saturating_add(actions.slot_cycle);
            }
            if actions.ui_nav != 0 {
                pending.ui_nav = pending.ui_nav.saturating_add(actions.ui_nav);
            }
            if actions.ui_nav_x != 0 {
                pending.ui_nav_x = pending.ui_nav_x.saturating_add(actions.ui_nav_x);
            }
            pending.ui_tab_toggle |= actions.ui_tab_toggle;
            pending.ui_confirm |= actions.ui_confirm;
            pending.ui_cancel |= actions.ui_cancel;
            pending.ui_inventory_toggle |= actions.ui_inventory_toggle;
            pending.ui_panel_switch |= actions.ui_panel_switch;
            pending.ui_compare |= actions.ui_compare;
            if actions.ui_sort != 0 {
                pending.ui_sort = pending.ui_sort.saturating_add(actions.ui_sort);
            }
            pending.ui_drop |= actions.ui_drop;
            pending.ui_unequip |= actions.ui_unequip;
            pending.ui_inspect |= actions.ui_inspect;
            if actions.ui_zoom != 0 {
                pending.ui_zoom = pending.ui_zoom.saturating_add(actions.ui_zoom);
            }
            pending.ui_mark_fav |= actions.ui_mark_fav;
            pending.ui_mark_junk |= actions.ui_mark_junk;
            if let Some(tab) = actions.ui_status_tab_hotkey {
                pending.ui_status_tab_hotkey = Some(tab);
            }
            if actions.ui_status_tab_cycle != 0 {
                pending.ui_status_tab_cycle = pending
                    .ui_status_tab_cycle
                    .saturating_add(actions.ui_status_tab_cycle);
            }
            pending.ui_skill_confirm |= actions.ui_skill_confirm;
            pending.ui_skill_overview |= actions.ui_skill_overview;
            pending.grenade_throw |= actions.grenade_throw;
            pending.melee |= actions.melee;
            if let Some(ads) = actions.ads_held {
                pending.ads_held = Some(ads);
            }
        }
    }

    /// Drains all recorded action flags and slot changes since the previous take.
    pub fn take(&self) -> PlayActions {
        match self.pending.lock() {
            Ok(mut pending) => std::mem::take(&mut *pending),
            Err(_) => PlayActions::default(),
        }
    }

    /// Queues one typed Inventory mouse interaction command from [`PlayDrawer`] for [`PlayWorld::step`].
    pub fn push_inventory_mouse(&self, cmd: InventoryMouseCommand) {
        if let Ok(mut queue) = self.pending_inv_mouse.lock() {
            // Coalesce consecutive InspectOrbit or Hover commands so rapid pointer motion stays O(1).
            match (queue.last_mut(), cmd) {
                (
                    Some(InventoryMouseCommand::InspectOrbit {
                        dyaw_tenths: py,
                        dpitch_tenths: pp,
                    }),
                    InventoryMouseCommand::InspectOrbit {
                        dyaw_tenths,
                        dpitch_tenths,
                    },
                ) => {
                    *py = py.saturating_add(dyaw_tenths);
                    *pp = pp.saturating_add(dpitch_tenths);
                }
                (
                    Some(InventoryMouseCommand::HoverEquipped(prev)),
                    InventoryMouseCommand::HoverEquipped(next),
                ) => {
                    *prev = next;
                }
                (
                    Some(InventoryMouseCommand::HoverBackpackRow(prev)),
                    InventoryMouseCommand::HoverBackpackRow(next),
                ) => {
                    *prev = next;
                }
                _ => queue.push(cmd),
            }
        }
    }

    /// Drains all queued Inventory mouse interaction commands in FIFO order.
    pub fn take_inventory_mouse(&self) -> Vec<InventoryMouseCommand> {
        match self.pending_inv_mouse.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Publishes ordered [`StatusMenuAction`] commands emitted by [`PlayWorld`] for [`PlayDrawer`]
    /// (capped at 256 queued commands so minimized frames never grow unbounded; lane A6).
    pub fn push_status_menu_actions(&self, actions: Vec<StatusMenuAction>) {
        const MAX_QUEUED_STATUS_ACTIONS: usize = 256;
        if actions.is_empty() {
            return;
        }
        if let Ok(mut queue) = self.pending_status_actions.lock() {
            queue.extend(actions);
            if queue.len() > MAX_QUEUED_STATUS_ACTIONS {
                let drop = queue.len() - MAX_QUEUED_STATUS_ACTIONS;
                queue.drain(0..drop);
            }
        }
    }

    /// Drains all queued [`StatusMenuAction`] commands in FIFO order for [`WindowedUiLayer`].
    pub fn take_status_menu_actions(&self) -> Vec<StatusMenuAction> {
        match self.pending_status_actions.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Publishes updated [`LiveMayaSkillModifiers`] from [`PlayDrawer`] whenever
    /// `MayaSkillTreeState::revision()` changes (O(1) event-driven, 0 idle work; lane SM2).
    pub fn push_skill_modifiers(&self, mods: LiveMayaSkillModifiers) {
        if let Ok(mut slot) = self.pending_skill_modifiers.lock() {
            *slot = Some(mods);
        }
    }

    /// Drains the latest published [`LiveMayaSkillModifiers`] for [`PlayWorld::step`], if updated.
    pub fn take_skill_modifiers(&self) -> Option<LiveMayaSkillModifiers> {
        self.pending_skill_modifiers.lock().ok()?.take()
    }

    /// Publishes the live Fast Travel menu snapshot (`Some` when open, `None` when closed) for [`PlayDrawer`].
    pub fn set_fast_travel_menu(&self, state: Option<FastTravelMenuState>) {
        if let Ok(mut slot) = self.fast_travel_menu.lock() {
            *slot = state;
        }
    }

    /// Reads the latest Fast Travel menu snapshot for [`PlayDrawer`].
    pub fn get_fast_travel_menu(&self) -> Option<FastTravelMenuState> {
        self.fast_travel_menu.lock().ok()?.clone()
    }

    /// Queues a native Scaleform Fast Travel click action from [`PlayDrawer`] for [`PlayWorld::step`].
    pub fn push_fast_travel_action(&self, action: FastTravelAction) {
        if let Ok(mut queue) = self.pending_fast_travel_actions.lock()
            && queue.len() < 64
        {
            queue.push(action);
        }
    }

    /// Drains queued Fast Travel mouse click actions.
    pub fn take_fast_travel_actions(&self) -> Vec<FastTravelAction> {
        match self.pending_fast_travel_actions.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Publishes a hovered location index from [`Bl2FastTravelMovieDriver::pointer_move`].
    pub fn set_fast_travel_hover(&self, selected: usize) {
        if let Ok(mut slot) = self.pending_fast_travel_hover.lock() {
            *slot = Some(selected);
        }
    }

    /// Drains the latest Fast Travel hover location index, if updated.
    pub fn take_fast_travel_hover(&self) -> Option<usize> {
        self.pending_fast_travel_hover.lock().ok()?.take()
    }

    /// Publishes rich [`VendorMovieDetails`] for [`PlayDrawer`] / [`WindowedUiLayer`].
    pub fn set_vendor_details(&self, details: Option<VendorMovieDetails>) {
        if let Ok(mut slot) = self.vendor_details.lock() {
            *slot = details;
        }
    }

    /// Reads the latest [`VendorMovieDetails`] snapshot.
    pub fn get_vendor_details(&self) -> Option<VendorMovieDetails> {
        self.vendor_details.lock().ok()?.clone()
    }

    /// Publishes the open Vending Machine's 3D thumbnail payload for [`PlayDrawer`].
    pub fn set_vendor_thumbs(&self, payload: Option<VendorThumbPayload>) {
        if let Ok(mut slot) = self.vendor_thumbs.lock() {
            *slot = payload;
        }
    }

    /// Reads the open Vending Machine's 3D thumbnail payload.
    pub fn get_vendor_thumbs(&self) -> Option<VendorThumbPayload> {
        self.vendor_thumbs.lock().ok()?.clone()
    }

    /// Publishes the live 3rd-person `Player_ReRez` Maya visual state (`None` outside `ReMaterializing`).
    pub fn set_rerez_visual(&self, visual: Option<RerezMayaVisual>) {
        if let Ok(mut slot) = self.rerez_visual.lock() {
            *slot = visual;
        }
    }

    /// Reads the live 3rd-person `Player_ReRez` Maya visual state.
    pub fn get_rerez_visual(&self) -> Option<RerezMayaVisual> {
        *self.rerez_visual.lock().ok()?
    }

    /// Queues the one-shot post-respawn `Reconstruction` cost notice for [`PlayDrawer`] / [`Bl2HudDriver`].
    pub fn push_respawn_cost_notice(&self, notice: RespawnCostNotice) {
        if let Ok(mut slot) = self.pending_respawn_notice.lock() {
            *slot = Some(notice);
        }
    }

    /// Drains any pending post-respawn `Reconstruction` cost notice.
    pub fn take_respawn_cost_notice(&self) -> Option<RespawnCostNotice> {
        self.pending_respawn_notice.lock().ok()?.take()
    }

    /// Queues a Front-End Title Menu mouse click action from [`PlayDrawer`] for [`PlayWorld::step`].
    pub fn push_front_end_action(&self, action: FrontEndMenuAction) {
        if let Ok(mut queue) = self.pending_front_end_actions.lock()
            && queue.len() < 64
        {
            queue.push(action);
        }
    }

    /// Drains queued Front-End Title Menu click actions.
    pub fn take_front_end_actions(&self) -> Vec<FrontEndMenuAction> {
        match self.pending_front_end_actions.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Updates hovered row index inside the open Front-End Title Menu from pointer motion.
    pub fn set_front_end_hover(&self, selected: usize) {
        if let Ok(mut slot) = self.pending_front_end_hover.lock() {
            *slot = Some(selected);
        }
    }

    /// Consumes the latest hovered row index for the Front-End Title Menu, if any.
    pub fn take_front_end_hover(&self) -> Option<usize> {
        self.pending_front_end_hover.lock().ok()?.take()
    }

    /// Publishes `(unspent_points, allocations)` from `WindowedUiLayer::skill_tree()` into `PlayWorld`
    /// so `export_host_save` captures live skill allocations.
    pub fn set_skill_allocations_from_ui(&self, unspent: u32, allocations: Vec<SaveSkillAllocation>) {
        if let Ok(mut slot) = self.skill_allocations_from_ui.lock() {
            *slot = Some((unspent, allocations));
        }
    }

    /// Drains the latest skill allocations published by `PlayDrawer`.
    pub fn take_skill_allocations_from_ui(&self) -> Option<(u32, Vec<SaveSkillAllocation>)> {
        self.skill_allocations_from_ui.lock().ok()?.take()
    }

    /// Queues restored `(level, allocations)` from `PlayWorld::import_host_save` for `PlayDrawer`
    /// to replay onto `WindowedUiLayer::skill_tree_mut()`.
    pub fn set_skill_allocations_to_ui(&self, level: u32, allocations: Vec<SaveSkillAllocation>) {
        if let Ok(mut slot) = self.skill_allocations_to_ui.lock() {
            *slot = Some((level, allocations));
        }
    }

    /// Drains restored skill allocations for `PlayDrawer`.
    pub fn take_skill_allocations_to_ui(&self) -> Option<(u32, Vec<SaveSkillAllocation>)> {
        self.skill_allocations_to_ui.lock().ok()?.take()
    }

    /// Stores the final exported `PlayerSaveGame` snapshot when a play session exits or transitions maps.
    pub fn set_session_save(&self, save: PlayerSaveGame) {
        if let Ok(mut slot) = self.session_save_out.lock() {
            *slot = Some(save);
        }
    }

    /// Reads and takes the final exported `PlayerSaveGame` snapshot after `app::run_play` returns.
    pub fn take_session_save(&self) -> Option<PlayerSaveGame> {
        self.session_save_out.lock().ok()?.take()
    }

    /// Stores a pending cross-map [`MapTransitionRequest`] once the New-U travel wormhole finishes.
    pub fn set_map_transition(&self, req: MapTransitionRequest) {
        if let Ok(mut slot) = self.map_transition_out.lock() {
            *slot = Some(req);
        }
    }

    /// Reads and takes any pending cross-map [`MapTransitionRequest`] after `app::run_play` returns.
    pub fn take_map_transition(&self) -> Option<MapTransitionRequest> {
        self.map_transition_out.lock().ok()?.take()
    }
}

/// Host-side input: winit events in, one [`PlayInput`] per frame out (module documentation).
#[derive(Debug, Clone)]
pub struct InputCollector {
    /// The player drives the pawn (not a scripted run): movement keys count and the cursor is wanted at start.
    pub(super) interactive: bool,
    pub(super) held: PlayInput,
    pub(super) jump: bool,
    pub(super) toggle_fly: bool,
    /// Turn not yet sent, rotator units (yaw, pitch), with the fraction kept.
    pub(super) turn: [f64; 2],
    /// Mouse look sensitivity multiplier (`0.2..=3.0`, default `1.0`; lane P5-04, UNVERIFIED).
    pub(super) mouse_sensitivity: f32,
    /// Invert vertical mouse look axis (default `false`; lane P5-04, UNVERIFIED).
    pub(super) invert_y: bool,
    /// Toggle-crouch option (`false` = Ctrl hold + C toggle; `true` = Ctrl and C both toggle; lane P5-04, UNVERIFIED).
    pub(super) toggle_crouch_mode: bool,
    /// Toggle-ADS option (`false` = RMB hold; `true` = RMB click toggles ADS; lane P5-04, UNVERIFIED).
    pub(super) toggle_ads_mode: bool,
    pub(super) want_grab: bool,
    /// Whether mouse motion turns the view: set by the host from the grab it got.
    pub(super) look: bool,
    /// Temporary drag-look while holding right mouse button with the cursor ungrabbed (`!self.look`).
    pub(super) drag_look: bool,
    /// Aim-down-sights held or toggled active (right mouse button while cursor is grabbed in interactive play; lane W2B/P5-04).
    pub(super) ads_held: bool,
    /// Tracks whether `take_actions()` last emitted `ads_held: Some(true)` so release emits `Some(false)` once.
    pub(super) ads_held_sent: bool,
    /// Tracks previous modal-open state so open/close transitions purge residual gameplay keys cleanly.
    pub(super) modal_was_open: bool,
    /// Held arrow keys for keyboard look backup (yaw left/right, pitch up/down).
    pub(super) arrow_left: bool,
    pub(super) arrow_right: bool,
    pub(super) arrow_up: bool,
    pub(super) arrow_down: bool,
    /// The trigger was pressed since the last message (a click shorter than a frame still counts).
    pub(super) fire_press: bool,
    /// Grenade throw (`G`) pressed since the last message when no modal menu is open (lane WD-INT; UNVERIFIED).
    pub(super) grenade_throw: bool,
    /// Melee strike (`V`) pressed since the last message when no modal menu is open (lane WD-INT; UNVERIFIED).
    pub(super) melee: bool,
    /// Live gameplay weapon inspect (`T`) pressed since the last message when no modal menu is open (lane P5-04; UNVERIFIED).
    pub(super) weapon_inspect: bool,
    /// Interact (`E`) held state for FFYL Give Up hold and hold-`[E]` loot vacuum progression (Wave 2 / P5-04).
    pub(super) interact_held: bool,
    /// Continuous `[E]` hold duration in seconds while `interact_held && !modal_open` (lane P5-04; UNVERIFIED).
    pub(super) interact_hold_secs: f32,
    /// Hold-to-crouch (`ControlLeft` / `ControlRight`) held state (lanes P3-MOVEMENT / WA-9; UNVERIFIED).
    pub(super) crouch_held: bool,
    /// Per-side hold-crouch tracking so releasing one Control key while holding the other stays crouched (lane WA-9).
    pub(super) crouch_left_held: bool,
    pub(super) crouch_right_held: bool,
    /// Toggle-to-crouch (`KeyC`, or `Ctrl` when `toggle_crouch_mode`) latched state; cleared by Sprint, Jump, modal open, or focus loss (lane WA-9/P5-04; UNVERIFIED).
    pub(super) crouch_toggled: bool,
    /// Timed input buffer for Jump, Fire, Reload, and Use presses (lane P5-04; UNVERIFIED).
    pub(super) input_buffer: InputBuffer,
    /// Tracks which buffer slots were armed during the current frame so `take_with_dt` does not decay a brand-new press immediately.
    pub(super) buffer_armed_this_frame: [bool; 4],
    /// Interact (`E`), reload (`R`), and Phaselock (`F`) presses latched since the last message (lane H-PLAY-SYNC).
    pub(super) interact: bool,
    pub(super) reload: bool,
    pub(super) phaselock: bool,
    /// Direct 1-based weapon slot press (`1`..`4`) and mouse-wheel / `Q` scroll cycle delta latched since last message (G4/P5-04).
    pub(super) slot_select: Option<u8>,
    pub(super) slot_cycle: i32,
    /// Vendor/Inventory overlay navigation/confirm/cancel presses latched since the last message (lanes I2/P5).
    pub(super) ui_nav: i32,
    pub(super) ui_nav_x: i32,
    pub(super) ui_tab_toggle: bool,
    pub(super) ui_confirm: bool,
    pub(super) ui_cancel: bool,
    /// Inventory overlay toggle/panel/compare/sort/drop/unequip/inspect/zoom/mark presses latched since last message.
    pub(super) ui_inventory_toggle: bool,
    pub(super) ui_panel_switch: bool,
    pub(super) ui_compare: bool,
    pub(super) ui_sort: i32,
    pub(super) ui_drop: bool,
    pub(super) ui_unequip: bool,
    pub(super) ui_inspect: bool,
    pub(super) ui_zoom: i32,
    pub(super) ui_mark_fav: bool,
    pub(super) ui_mark_junk: bool,
    /// Direct StatusMenu tab hotkeys (`K`/`M`/`L`/`J`/`B`), tab cycling (`[`/`]`, `,`/`.`), and Skills Space confirm (lane A6/P5-04).
    pub(super) ui_status_tab_hotkey: Option<StatusMenuTab>,
    pub(super) ui_status_tab_cycle: i32,
    pub(super) ui_skill_confirm: bool,
    pub(super) ui_skill_overview: bool,
    /// Optional bridge delivering one-shot action presses to `PlayWorld` during `take()`.
    pub(super) action_bridge: Option<ActionBridge>,
}

impl Default for InputCollector {
    fn default() -> Self {
        Self {
            interactive: false,
            held: PlayInput::default(),
            jump: false,
            toggle_fly: false,
            turn: [0.0; 2],
            mouse_sensitivity: HOST_OPTION_SENSITIVITY_DEFAULT,
            invert_y: false,
            toggle_crouch_mode: false,
            toggle_ads_mode: false,
            want_grab: false,
            look: false,
            drag_look: false,
            ads_held: false,
            ads_held_sent: false,
            modal_was_open: false,
            arrow_left: false,
            arrow_right: false,
            arrow_up: false,
            arrow_down: false,
            fire_press: false,
            grenade_throw: false,
            melee: false,
            weapon_inspect: false,
            interact_held: false,
            interact_hold_secs: 0.0,
            crouch_held: false,
            crouch_left_held: false,
            crouch_right_held: false,
            crouch_toggled: false,
            input_buffer: InputBuffer::default(),
            buffer_armed_this_frame: [false; 4],
            interact: false,
            reload: false,
            phaselock: false,
            slot_select: None,
            slot_cycle: 0,
            ui_nav: 0,
            ui_nav_x: 0,
            ui_tab_toggle: false,
            ui_confirm: false,
            ui_cancel: false,
            ui_inventory_toggle: false,
            ui_panel_switch: false,
            ui_compare: false,
            ui_sort: 0,
            ui_drop: false,
            ui_unequip: false,
            ui_inspect: false,
            ui_zoom: 0,
            ui_mark_fav: false,
            ui_mark_junk: false,
            ui_status_tab_hotkey: None,
            ui_status_tab_cycle: 0,
            ui_skill_confirm: false,
            ui_skill_overview: false,
            action_bridge: None,
        }
    }
}

impl InputCollector {
    /// A collector for an interactive run (it wants the cursor at once) or a scripted one (keys other than Escape and
    /// F1 do nothing, and the cursor is left alone).
    pub fn new(interactive: bool) -> InputCollector {
        InputCollector { interactive, want_grab: interactive, ..InputCollector::default() }
    }

    /// Connects an [`ActionBridge`] so [`InputCollector::take`] forwards `E`/`R`/`F` and weapon-slot inputs to [`PlayWorld`].
    pub fn with_action_bridge(mut self, bridge: ActionBridge) -> InputCollector {
        bridge.set_buffer_window_secs(self.input_buffer.window_secs());
        self.action_bridge = Some(bridge);
        self
    }

    /// Applies mouse sensitivity, Invert-Y, toggle-crouch, and toggle-ADS preferences from
    /// [`HostUserOptions`] cleanly (clearing any stale hold/toggle latches on mode changes;
    /// lane P5-04, **UNVERIFIED**).
    pub fn apply_user_options(&mut self, opts: &HostUserOptions) {
        self.apply_user_settings(InputUserSettings::from_host_options(opts));
    }

    fn apply_user_settings(&mut self, settings: InputUserSettings) {
        let s = settings.sanitized();
        self.mouse_sensitivity = s.mouse_sensitivity;
        self.invert_y = s.invert_y;
        self.set_toggle_crouch_mode(s.toggle_crouch);
        self.set_toggle_ads_mode(s.toggle_ads);
    }

    /// Sets mouse look sensitivity multiplier (`0.2..=3.0`; `NaN`/`±Inf` -> `1.0`).
    pub fn set_mouse_sensitivity(&mut self, sens: f32) {
        self.mouse_sensitivity = sanitize_mouse_sensitivity(sens);
    }

    /// Current mouse look sensitivity multiplier (`0.2..=3.0`).
    pub const fn mouse_sensitivity(&self) -> f32 {
        self.mouse_sensitivity
    }

    /// Sets whether vertical mouse look pitch is inverted.
    pub fn set_invert_y(&mut self, invert: bool) {
        self.invert_y = invert;
    }

    /// Whether vertical mouse look pitch is inverted.
    pub const fn invert_y(&self) -> bool {
        self.invert_y
    }

    /// Configures toggle-vs-hold crouch mode (`false` = Ctrl holds crouch, C toggles; `true` =
    /// both Ctrl and C toggle crouch). Clears held crouch flags on mode switch so crouch never sticks.
    pub fn set_toggle_crouch_mode(&mut self, toggle: bool) {
        if self.toggle_crouch_mode != toggle {
            self.toggle_crouch_mode = toggle;
            self.crouch_left_held = false;
            self.crouch_right_held = false;
            self.crouch_held = false;
            self.sync_crouch_bridge();
        }
    }

    /// Whether Ctrl uses toggle-crouch mode instead of hold-crouch.
    pub const fn is_toggle_crouch_mode(&self) -> bool {
        self.toggle_crouch_mode
    }

    /// Configures toggle-vs-hold ADS mode (`false` = hold RMB; `true` = click RMB toggles ADS).
    /// Clears active ADS on mode switch so ADS never sticks.
    pub fn set_toggle_ads_mode(&mut self, toggle: bool) {
        if self.toggle_ads_mode != toggle {
            self.toggle_ads_mode = toggle;
            self.ads_held = false;
            if let Some(bridge) = &self.action_bridge {
                let _ = bridge.take_ads_toggle_clear();
                bridge.set_ads_held(false);
            }
        }
    }

    /// Whether RMB uses toggle-ADS mode instead of hold-ADS.
    pub const fn is_toggle_ads_mode(&self) -> bool {
        self.toggle_ads_mode
    }

    /// Clears latched toggle-ADS cleanly on both collector and bridge.
    pub fn clear_ads_toggle(&mut self) {
        self.ads_held = false;
        if let Some(bridge) = &self.action_bridge {
            let _ = bridge.take_ads_toggle_clear();
            bridge.set_ads_held(false);
        }
    }

    fn cancel_toggled_ads(&mut self) {
        if self.toggle_ads_mode && self.ads_held {
            self.clear_ads_toggle();
        }
    }

    /// Configures the input buffer window (seconds) for Jump, Fire, Reload, and Use presses
    /// (clamped to `0.0..=0.50 s`, `NaN`/`±Inf` -> `0.12 s`).
    pub fn set_input_buffer_window_secs(&mut self, window_secs: f32) {
        self.input_buffer.set_window_secs(window_secs);
        if let Some(bridge) = &self.action_bridge {
            bridge.set_buffer_window_secs(self.input_buffer.window_secs());
        }
    }

    /// Current input buffer window in seconds.
    pub const fn input_buffer_window_secs(&self) -> f32 {
        self.input_buffer.window_secs()
    }

    /// Read-only access to the collector's [`InputBuffer`].
    pub const fn input_buffer(&self) -> &InputBuffer {
        &self.input_buffer
    }

    /// True while `action` is buffered and no modal menu is open.
    pub fn is_buffered(&self, action: BufferedAction) -> bool {
        if self.wants_cursor_released() {
            return false;
        }
        if let Some(bridge) = &self.action_bridge {
            bridge.has_buffered(action)
        } else {
            self.input_buffer.is_active(action)
        }
    }

    /// Atomically consumes a buffered `action` on both collector and bridge.
    pub fn consume_buffered(&mut self, action: BufferedAction) -> bool {
        if self.wants_cursor_released() {
            return false;
        }
        let local = self.input_buffer.consume(action);
        let bridged = self
            .action_bridge
            .as_ref()
            .is_some_and(|b| b.consume_buffered(action));
        local || bridged
    }

    /// Clears all buffered actions immediately on both collector and bridge.
    pub fn clear_input_buffer(&mut self) {
        self.input_buffer.clear();
        self.buffer_armed_this_frame = [false; 4];
        if let Some(bridge) = &self.action_bridge {
            bridge.clear_buffers();
        }
    }

    pub fn has_buffered_jump(&self) -> bool {
        self.is_buffered(BufferedAction::Jump)
    }

    pub fn consume_buffered_jump(&mut self) -> bool {
        self.consume_buffered(BufferedAction::Jump)
    }

    pub fn has_buffered_fire(&self) -> bool {
        self.is_buffered(BufferedAction::Fire)
    }

    pub fn consume_buffered_fire(&mut self) -> bool {
        self.consume_buffered(BufferedAction::Fire)
    }

    pub fn has_buffered_reload(&self) -> bool {
        self.is_buffered(BufferedAction::Reload)
    }

    pub fn consume_buffered_reload(&mut self) -> bool {
        self.consume_buffered(BufferedAction::Reload)
    }

    pub fn has_buffered_use(&self) -> bool {
        self.is_buffered(BufferedAction::Use)
    }

    pub fn consume_buffered_use(&mut self) -> bool {
        self.consume_buffered(BufferedAction::Use)
    }

    fn record_buffered(&mut self, action: BufferedAction) {
        self.input_buffer.record(action);
        self.buffer_armed_this_frame[action.index()] = true;
        if let Some(bridge) = &self.action_bridge {
            bridge.record_buffered(action);
        }
    }

    /// Continuous hold-`[E]` duration in seconds while held outside modal menus.
    pub fn interact_hold_secs(&self) -> f32 {
        if self.interact_held && !self.wants_cursor_released() {
            self.interact_hold_secs
        } else {
            0.0
        }
    }

    /// True once `[E]` has been held continuously past [`HOLD_VACUUM_THRESHOLD_SEC`] (`0.28 s`)
    /// outside modal menus (**UNVERIFIED**).
    pub fn is_interact_vacuum_active(&self) -> bool {
        self.interact_held
            && !self.wants_cursor_released()
            && self.interact_hold_secs + INTERACT_HOLD_EPSILON_SECS >= HOLD_VACUUM_THRESHOLD_SEC
    }

    /// Normalized `[E]` hold progress in `0.0..=1.0` toward [`HOLD_VACUUM_THRESHOLD_SEC`] (`0.28 s`),
    /// clamped and finite (`0.0` when released, unfocused, or modal open; **UNVERIFIED**).
    pub fn interact_hold_progress(&self) -> f32 {
        if !self.interact_held || self.wants_cursor_released() {
            return 0.0;
        }
        if !self.interact_hold_secs.is_finite()
            || self.interact_hold_secs <= 0.0
            || HOLD_VACUUM_THRESHOLD_SEC <= 0.0
        {
            return 0.0;
        }
        (self.interact_hold_secs / HOLD_VACUUM_THRESHOLD_SEC).clamp(0.0, 1.0)
    }

    /// True if a live gameplay `[T]` weapon-inspect press is pending outside modal menus.
    pub fn weapon_inspect_pending(&self) -> bool {
        self.weapon_inspect && !self.wants_cursor_released()
    }

    /// Consumes a pending live gameplay `[T]` weapon-inspect press.
    pub fn take_weapon_inspect(&mut self) -> bool {
        let pending = std::mem::take(&mut self.weapon_inspect) && !self.wants_cursor_released();
        if let Some(bridge) = &self.action_bridge {
            let _ = bridge.take_weapon_inspect();
        }
        pending
    }

    /// Purges all held/latched/buffered gameplay controls without touching UI navigation queues,
    /// guaranteeing zero stuck movement/combat keys when modal menus open or close.
    fn clear_gameplay_held_state(&mut self) {
        self.held = PlayInput::default();
        self.jump = false;
        self.fire_press = false;
        self.arrow_left = false;
        self.arrow_right = false;
        self.arrow_up = false;
        self.arrow_down = false;
        self.turn = [0.0; 2];
        self.drag_look = false;
        self.ads_held = false;
        self.interact_held = false;
        self.interact_hold_secs = 0.0;
        self.crouch_left_held = false;
        self.crouch_right_held = false;
        self.crouch_held = false;
        self.crouch_toggled = false;
        self.grenade_throw = false;
        self.melee = false;
        self.weapon_inspect = false;
        self.slot_select = None;
        self.slot_cycle = 0;
        self.input_buffer.clear();
        self.buffer_armed_this_frame = [false; 4];
        if let Some(bridge) = &self.action_bridge {
            let _ = bridge.take_ads_toggle_clear();
            bridge.set_ads_held(false);
            bridge.set_interact_held(false);
            bridge.set_interact_hold_secs(0.0);
            bridge.clear_weapon_inspect();
            let _ = bridge.take_crouch_toggle_clear();
            bridge.set_crouch_held(false);
            bridge.set_crouch_toggled(false);
            bridge.clear_buffers();
        }
    }

    fn clear_stale_ui_nav_latches(&mut self) {
        self.ui_nav = 0;
        self.ui_nav_x = 0;
        self.ui_tab_toggle = false;
        self.ui_confirm = false;
        self.ui_cancel = false;
        self.ui_panel_switch = false;
        self.ui_compare = false;
        self.ui_sort = 0;
        self.ui_drop = false;
        self.ui_unequip = false;
        self.ui_inspect = false;
        self.ui_zoom = 0;
        self.ui_mark_fav = false;
        self.ui_mark_junk = false;
        self.ui_skill_confirm = false;
        self.ui_skill_overview = false;
    }

    fn sync_modal_transition(&mut self) {
        let modal_now = self.wants_cursor_released();
        if modal_now {
            if !self.modal_was_open {
                // Drop any UI-nav latches accumulated from gameplay keys (`W/A/S/D/Space/G/V`)
                // pressed BEFORE the modal opened so the menu never opens with a phantom move.
                self.clear_stale_ui_nav_latches();
            }
            self.clear_gameplay_held_state();
            self.modal_was_open = true;
        } else if self.modal_was_open {
            self.clear_gameplay_held_state();
            self.modal_was_open = false;
        }
    }

    /// Drains pending `E` (interact), `R` (reload), `F` (Phaselock), weapon-slot, and vendor-UI inputs directly.
    pub fn take_actions(&mut self) -> PlayActions {
        let mut actions = PlayActions::new(
            std::mem::take(&mut self.interact),
            std::mem::take(&mut self.reload),
            std::mem::take(&mut self.phaselock),
        );
        actions.slot_select = self.slot_select.take();
        actions.slot_cycle = std::mem::take(&mut self.slot_cycle);
        actions.ui_nav = std::mem::take(&mut self.ui_nav);
        actions.ui_nav_x = std::mem::take(&mut self.ui_nav_x);
        actions.ui_tab_toggle = std::mem::take(&mut self.ui_tab_toggle);
        actions.ui_confirm = std::mem::take(&mut self.ui_confirm);
        actions.ui_cancel = std::mem::take(&mut self.ui_cancel);
        actions.ui_inventory_toggle = std::mem::take(&mut self.ui_inventory_toggle);
        actions.ui_panel_switch = std::mem::take(&mut self.ui_panel_switch);
        actions.ui_compare = std::mem::take(&mut self.ui_compare);
        actions.ui_sort = std::mem::take(&mut self.ui_sort);
        actions.ui_drop = std::mem::take(&mut self.ui_drop);
        actions.ui_unequip = std::mem::take(&mut self.ui_unequip);
        actions.ui_inspect = std::mem::take(&mut self.ui_inspect);
        actions.ui_zoom = std::mem::take(&mut self.ui_zoom);
        actions.ui_mark_fav = std::mem::take(&mut self.ui_mark_fav);
        actions.ui_mark_junk = std::mem::take(&mut self.ui_mark_junk);
        actions.ui_status_tab_hotkey = self.ui_status_tab_hotkey.take();
        actions.ui_status_tab_cycle = std::mem::take(&mut self.ui_status_tab_cycle);
        actions.ui_skill_confirm = std::mem::take(&mut self.ui_skill_confirm);
        actions.ui_skill_overview = std::mem::take(&mut self.ui_skill_overview);
        actions.grenade_throw =
            std::mem::take(&mut self.grenade_throw) && !self.wants_cursor_released();
        actions.melee = std::mem::take(&mut self.melee) && !self.wants_cursor_released();
        let ads_now = self.ads_held && !self.wants_cursor_released();
        actions.ads_held = if ads_now {
            self.ads_held_sent = true;
            Some(true)
        } else if self.ads_held_sent {
            self.ads_held_sent = false;
            Some(false)
        } else {
            None
        };
        actions
    }

    /// True when an open modal menu (Inventory, Vendor, or Pause Menu) wants cursor grab released (lanes INV3/Wave 2).
    pub fn wants_cursor_released(&self) -> bool {
        self.action_bridge.as_ref().is_some_and(ActionBridge::is_modal_open)
    }

    pub fn wants_grab(&self) -> bool {
        let want = self.want_grab
            || (self.interactive
                && self
                    .action_bridge
                    .as_ref()
                    .is_some_and(ActionBridge::is_grab_restore_requested));
        want && !self.wants_cursor_released()
    }

    /// Whether temporary right-click drag-look is active while the cursor is ungrabbed.
    pub fn is_drag_looking(&self) -> bool {
        self.drag_look
    }

    /// Whether right-mouse Aim Down Sights (ADS) is currently held while cursor-grabbed (lane W2B).
    pub fn is_ads_held(&self) -> bool {
        self.ads_held
    }

    /// Whether hold-to-crouch (`ControlLeft` / `ControlRight`) is currently held during interactive play
    /// (lanes P3-MOVEMENT / WA-9; UNVERIFIED).
    pub fn crouch_held(&self) -> bool {
        self.crouch_held
    }

    /// Whether toggle-to-crouch (`KeyC`) is currently latched during interactive play (lane WA-9; UNVERIFIED).
    pub fn crouch_toggled(&self) -> bool {
        let cleared_by_bridge = self
            .action_bridge
            .as_ref()
            .is_some_and(ActionBridge::is_crouch_toggle_clear_requested);
        self.crouch_toggled && !cleared_by_bridge
    }

    /// True when crouch is requested via hold (`ControlLeft` / `ControlRight`) or toggle (`KeyC`)
    /// and no modal menu is open (lane WA-9; UNVERIFIED).
    pub fn crouch_wanted(&self) -> bool {
        (self.crouch_held || self.crouch_toggled()) && !self.wants_cursor_released()
    }

    /// Clears latched toggle-crouch on both the collector and its connected [`ActionBridge`] (lane WA-9; UNVERIFIED).
    pub fn clear_crouch_toggle(&mut self) {
        self.crouch_toggled = false;
        if let Some(bridge) = &self.action_bridge {
            let _ = bridge.take_crouch_toggle_clear();
            bridge.set_crouch_toggled(false);
        }
    }

    fn sync_crouch_bridge(&self) {
        if let Some(bridge) = &self.action_bridge {
            bridge.set_crouch_held(self.crouch_held);
            bridge.set_crouch_toggled(self.crouch_toggled);
        }
    }

    /// The host says whether mouse motion should turn the view (the cursor is grabbed, or grabbing was refused and
    /// the raw motion is used with a visible cursor).
    /// With the cursor let go (Escape, focus lost, a refused grab with no fallback) the trigger is let go too, so a
    /// held button does not keep firing behind the menu-less cursor (review r1 of PR #366).
    pub fn set_look(&mut self, look: bool) {
        self.look = look;
        if look {
            self.drag_look = false;
        } else {
            if self.wants_cursor_released() {
                self.sync_modal_transition();
                return;
            }
            if !self.drag_look {
                self.turn = [0.0; 2];
            }
            self.held.fire = false;
            self.fire_press = false;
            self.ads_held = false;
            self.interact_held = false;
            self.interact_hold_secs = 0.0;
            self.crouch_left_held = false;
            self.crouch_right_held = false;
            self.crouch_held = false;
            self.crouch_toggled = false;
            self.grenade_throw = false;
            self.melee = false;
            self.weapon_inspect = false;
            self.input_buffer.clear();
            self.buffer_armed_this_frame = [false; 4];
            if let Some(bridge) = &self.action_bridge {
                let _ = bridge.take_ads_toggle_clear();
                bridge.set_ads_held(false);
                bridge.set_interact_held(false);
                bridge.set_interact_hold_secs(0.0);
                bridge.clear_weapon_inspect();
                let _ = bridge.take_crouch_toggle_clear();
                bridge.set_crouch_held(false);
                bridge.set_crouch_toggled(false);
                bridge.clear_buffers();
            }
        }
    }

    pub fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
        use winit::keyboard::PhysicalKey;
        match event {
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key(code, event.state == ElementState::Pressed, event.repeat, *is_synthetic);
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                self.left_button(*state == ElementState::Pressed);
            }
            WindowEvent::MouseInput { state, button: MouseButton::Right, .. } => {
                self.right_button(*state == ElementState::Pressed);
            }
            WindowEvent::MouseWheel { delta, .. }
                if self.interactive && self.look && !self.wants_cursor_released() =>
            {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                    MouseScrollDelta::PixelDelta(pos) => pos.y,
                };
                if y.is_finite() && y.abs() > 1e-4 {
                    // Scroll up -> previous slot (-1), scroll down -> next slot (+1).
                    let step = if y > 0.0 { -1 } else { 1 };
                    self.slot_cycle = self.slot_cycle.saturating_add(step);
                    self.cancel_toggled_ads();
                }
            }
            WindowEvent::Focused(false) => self.focus_lost(),
            _ => {}
        }
    }

    /// A key went down (`down`) or up; `repeat` for the system's auto-repeat of a held key; `synthetic` for the
    /// presses and releases winit makes up when the window gains or loses focus with keys held. A made-up press is
    /// ignored, so coming back to the window with W or space held neither walks nor jumps (review r1 of PR #355);
    /// a made-up release still releases.
    pub fn key(&mut self, code: winit::keyboard::KeyCode, down: bool, repeat: bool, synthetic: bool) {
        use winit::keyboard::KeyCode;
        if down && synthetic {
            return;
        }
        self.sync_modal_transition();
        let modal_open = self.wants_cursor_released();
        let press = down && !repeat;
        let nav_fire = press || (modal_open && down && repeat);
        match code {
            KeyCode::Escape if press => {
                if !modal_open {
                    self.want_grab = false;
                }
                if self.interactive {
                    self.ui_cancel = true;
                }
            }
            KeyCode::F1 if press => self.toggle_fly = true,
            _ if !self.interactive => {}
            KeyCode::KeyW => {
                self.held.forward = down && !modal_open;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_sub(1);
                }
            }
            KeyCode::KeyS => {
                self.held.back = down && !modal_open;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_add(1);
                }
            }
            KeyCode::KeyA => {
                self.held.left = down && !modal_open;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_sub(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::KeyD => {
                self.held.right = down && !modal_open;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_add(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::ArrowUp => {
                self.arrow_up = down && !modal_open;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_sub(1);
                }
            }
            KeyCode::ArrowDown => {
                self.arrow_down = down && !modal_open;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_add(1);
                }
            }
            KeyCode::ArrowLeft => {
                self.arrow_left = down && !modal_open;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_sub(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::ArrowRight => {
                self.arrow_right = down && !modal_open;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_add(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::Tab if press => {
                self.ui_tab_toggle = true;
                self.ui_inventory_toggle = true;
            }
            KeyCode::KeyI if press => self.ui_inventory_toggle = true,
            KeyCode::KeyK if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::Skills),
            KeyCode::KeyM if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::Map),
            KeyCode::KeyL | KeyCode::KeyJ if press => {
                self.ui_status_tab_hotkey = Some(StatusMenuTab::MissionLog);
            }
            KeyCode::KeyB if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::BadassRank),
            KeyCode::BracketLeft | KeyCode::Comma if press => {
                self.ui_status_tab_cycle = self.ui_status_tab_cycle.saturating_sub(1);
            }
            KeyCode::BracketRight | KeyCode::Period if press => {
                self.ui_status_tab_cycle = self.ui_status_tab_cycle.saturating_add(1);
            }
            KeyCode::KeyC if press => {
                self.ui_compare = true;
                if !modal_open {
                    if let Some(bridge) = &self.action_bridge
                        && bridge.take_crouch_toggle_clear()
                    {
                        self.crouch_toggled = false;
                    }
                    self.crouch_toggled = !self.crouch_toggled;
                    self.sync_crouch_bridge();
                }
            }
            KeyCode::PageDown if press => self.ui_sort = self.ui_sort.saturating_add(1),
            KeyCode::PageUp if press => self.ui_sort = self.ui_sort.saturating_sub(1),
            KeyCode::KeyG if press => {
                self.ui_drop = true;
                if !modal_open {
                    self.grenade_throw = true;
                    self.cancel_toggled_ads();
                }
            }
            KeyCode::KeyU | KeyCode::Backspace | KeyCode::Delete if press => self.ui_unequip = true,
            KeyCode::KeyV if press => {
                self.ui_mark_fav = true;
                if !modal_open {
                    self.melee = true;
                    self.cancel_toggled_ads();
                }
            }
            KeyCode::KeyT if press => {
                self.ui_mark_junk = true;
                if !modal_open {
                    self.weapon_inspect = true;
                    if let Some(bridge) = &self.action_bridge {
                        bridge.request_weapon_inspect();
                    }
                }
            }
            KeyCode::KeyX if press => self.ui_mark_junk = true,
            KeyCode::Equal | KeyCode::NumpadAdd if nav_fire => {
                self.ui_zoom = self.ui_zoom.saturating_add(1);
            }
            KeyCode::Minus | KeyCode::NumpadSubtract if nav_fire => {
                self.ui_zoom = self.ui_zoom.saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::NumpadEnter if press => self.ui_confirm = true,
            KeyCode::KeyE => {
                if !modal_open {
                    self.held.up = down;
                    if press {
                        self.interact_hold_secs = 0.0;
                    }
                    self.interact_held = down;
                    if !down {
                        self.interact_hold_secs = 0.0;
                    }
                    if let Some(bridge) = &self.action_bridge {
                        bridge.set_interact_held(down);
                        if !down || press {
                            bridge.set_interact_hold_secs(0.0);
                        }
                    }
                    if press {
                        self.interact = true;
                        self.record_buffered(BufferedAction::Use);
                    }
                } else {
                    self.held.up = false;
                    self.interact_held = false;
                    self.interact_hold_secs = 0.0;
                    if press {
                        self.interact = true;
                    }
                }
            }
            KeyCode::KeyQ => {
                self.held.down = down && !modal_open;
                if press {
                    self.ui_drop = true;
                    self.ui_skill_overview = true;
                    if !modal_open {
                        self.slot_cycle = self.slot_cycle.saturating_add(1);
                        self.cancel_toggled_ads();
                    }
                }
            }
            KeyCode::KeyR if press => {
                self.reload = true;
                if !modal_open {
                    self.record_buffered(BufferedAction::Reload);
                    self.cancel_toggled_ads();
                }
            }
            KeyCode::KeyF if press => {
                self.phaselock = true;
                self.ui_inspect = true;
                if !modal_open {
                    self.cancel_toggled_ads();
                }
            }
            KeyCode::Digit1 if press && !modal_open => {
                self.slot_select = Some(1);
                self.cancel_toggled_ads();
            }
            KeyCode::Digit2 if press && !modal_open => {
                self.slot_select = Some(2);
                self.cancel_toggled_ads();
            }
            KeyCode::Digit3 if press && !modal_open => {
                self.slot_select = Some(3);
                self.cancel_toggled_ads();
            }
            KeyCode::Digit4 if press && !modal_open => {
                self.slot_select = Some(4);
                self.cancel_toggled_ads();
            }
            KeyCode::ShiftLeft | KeyCode::ShiftRight => {
                self.held.fast = down && !modal_open;
                if press && !modal_open {
                    self.crouch_toggled = false;
                    if let Some(bridge) = &self.action_bridge {
                        let _ = bridge.take_crouch_toggle_clear();
                        bridge.set_crouch_toggled(false);
                    }
                    self.cancel_toggled_ads();
                }
            }
            KeyCode::ControlLeft => {
                if self.toggle_crouch_mode {
                    if press && !modal_open {
                        if let Some(bridge) = &self.action_bridge
                            && bridge.take_crouch_toggle_clear()
                        {
                            self.crouch_toggled = false;
                        }
                        self.crouch_toggled = !self.crouch_toggled;
                        self.sync_crouch_bridge();
                    }
                } else {
                    self.crouch_left_held = down && !modal_open;
                    self.crouch_held = self.crouch_left_held || self.crouch_right_held;
                    if let Some(bridge) = &self.action_bridge {
                        bridge.set_crouch_held(self.crouch_held);
                    }
                }
            }
            KeyCode::ControlRight => {
                if self.toggle_crouch_mode {
                    if press && !modal_open {
                        if let Some(bridge) = &self.action_bridge
                            && bridge.take_crouch_toggle_clear()
                        {
                            self.crouch_toggled = false;
                        }
                        self.crouch_toggled = !self.crouch_toggled;
                        self.sync_crouch_bridge();
                    }
                } else {
                    self.crouch_right_held = down && !modal_open;
                    self.crouch_held = self.crouch_left_held || self.crouch_right_held;
                    if let Some(bridge) = &self.action_bridge {
                        bridge.set_crouch_held(self.crouch_held);
                    }
                }
            }
            KeyCode::Space if press => {
                self.ui_skill_confirm = true;
                if !modal_open {
                    self.jump = true;
                    self.record_buffered(BufferedAction::Jump);
                    self.crouch_toggled = false;
                    if let Some(bridge) = &self.action_bridge {
                        let _ = bridge.take_crouch_toggle_clear();
                        bridge.set_crouch_toggled(false);
                    }
                }
            }
            _ => {}
        }
    }

    /// A left click in the window: an interactive run takes the cursor again.
    pub fn click(&mut self) {
        self.want_grab = self.interactive;
    }

    /// The left mouse button (lane H4-WEAPON): while the cursor is held (the view turns) it is the trigger; else a
    /// press only takes the cursor, so the click that takes it does not fire. A release always lets go of the
    /// trigger.
    pub fn left_button(&mut self, down: bool) {
        self.sync_modal_transition();
        if !down {
            self.held.fire = false;
        } else if self.wants_cursor_released() {
            // Modal menu (Inventory / Vendor) is open: pointer clicks are routed to UI hit-testing, never weapon fire.
            self.held.fire = false;
            self.fire_press = false;
        } else if self.look && self.interactive {
            self.held.fire = true;
            self.fire_press = true;
            self.record_buffered(BufferedAction::Fire);
        } else {
            self.click();
        }
    }

    /// The right mouse button: while grabbed (`self.look`), engages Aim Down Sights (either hold-to-ADS
    /// or toggle-ADS per [`Self::is_toggle_ads_mode`]; lanes W2B/P5-04). While ungrabbed (`!self.look`),
    /// holding it temporarily enables drag-look without needing cursor grab or confinement.
    pub fn right_button(&mut self, down: bool) {
        self.sync_modal_transition();
        if !down {
            if !self.toggle_ads_mode || !self.look {
                self.ads_held = false;
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_ads_held(false);
                }
            }
            if self.drag_look {
                self.drag_look = false;
                if !self.look {
                    self.turn = [0.0; 2];
                }
            }
        } else if self.wants_cursor_released() {
            self.ads_held = false;
            self.drag_look = false;
            if let Some(bridge) = &self.action_bridge {
                bridge.set_ads_held(false);
            }
        } else if self.interactive {
            if self.look {
                self.drag_look = false;
                if self.toggle_ads_mode {
                    if let Some(bridge) = &self.action_bridge
                        && bridge.take_ads_toggle_clear()
                    {
                        self.ads_held = false;
                    }
                    self.ads_held = !self.ads_held;
                } else {
                    self.ads_held = true;
                }
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_ads_held(self.ads_held);
                }
            } else {
                self.ads_held = false;
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_ads_held(false);
                }
                self.drag_look = true;
            }
        }
    }

    /// The window lost focus: every key counts as released, pending presses and buffers are dropped, and the cursor is let go.
    pub fn focus_lost(&mut self) {
        self.held = PlayInput::default();
        self.jump = false;
        self.fire_press = false;
        self.toggle_fly = false;
        self.arrow_left = false;
        self.arrow_right = false;
        self.arrow_up = false;
        self.arrow_down = false;
        self.drag_look = false;
        self.ads_held = false;
        self.interact_held = false;
        self.interact_hold_secs = 0.0;
        self.crouch_left_held = false;
        self.crouch_right_held = false;
        self.crouch_held = false;
        self.crouch_toggled = false;
        self.grenade_throw = false;
        self.melee = false;
        self.weapon_inspect = false;
        self.input_buffer.clear();
        self.buffer_armed_this_frame = [false; 4];
        if let Some(bridge) = &self.action_bridge {
            let _ = bridge.take_ads_toggle_clear();
            bridge.set_ads_held(false);
            bridge.set_interact_held(false);
            bridge.set_interact_hold_secs(0.0);
            bridge.clear_weapon_inspect();
            let _ = bridge.take_crouch_toggle_clear();
            bridge.set_crouch_held(false);
            bridge.set_crouch_toggled(false);
            bridge.clear_buffers();
            bridge.clear_grab_restore();
        }
        self.turn = [0.0; 2];
        self.interact = false;
        self.reload = false;
        self.phaselock = false;
        self.slot_select = None;
        self.slot_cycle = 0;
        self.ui_nav = 0;
        self.ui_nav_x = 0;
        self.ui_tab_toggle = false;
        self.ui_confirm = false;
        self.ui_cancel = false;
        self.ui_inventory_toggle = false;
        self.ui_panel_switch = false;
        self.ui_compare = false;
        self.ui_sort = 0;
        self.ui_drop = false;
        self.ui_unequip = false;
        self.ui_inspect = false;
        self.ui_zoom = 0;
        self.ui_mark_fav = false;
        self.ui_mark_junk = false;
        self.ui_status_tab_hotkey = None;
        self.ui_status_tab_cycle = 0;
        self.ui_skill_confirm = false;
        self.ui_skill_overview = false;
        self.want_grab = false;
    }

    /// Mouse motion, pixels (right and down positive); counted while the host says the view turns or during
    /// temporary right-click drag-look, scaled by [`Self::mouse_sensitivity`] and [`Self::invert_y`].
    pub fn mouse_motion(&mut self, dx: f64, dy: f64) {
        if (!self.look && !self.drag_look)
            || self.wants_cursor_released()
            || !dx.is_finite()
            || !dy.is_finite()
        {
            return;
        }
        let scale = f64::from(sanitize_mouse_sensitivity(self.mouse_sensitivity)) * TURN_PER_PIXEL;
        // Mouse down is positive; standard pitch up is positive (`-dy`), inverted Y flips sign (`+dy`).
        let y_sign = if self.invert_y { 1.0 } else { -1.0 };
        let clamp = |v: f64| v.clamp(-MAX_TURN_PER_FRAME, MAX_TURN_PER_FRAME);
        self.turn[0] = clamp(self.turn[0] + dx * scale);
        self.turn[1] = clamp(self.turn[1] + dy * y_sign * scale);
    }

    /// This frame's message: the held keys, the presses since the last one, and the whole rotator units turned (the
    /// fraction stays for the next frame). Uses a nominal 1/60 s step for held arrow-key look; windowed callers with
    /// a measured frame duration should use [`Self::take_with_dt`].
    pub fn take(&mut self) -> PlayInput {
        self.take_with_dt(Duration::from_secs_f64(step_seconds()))
    }

    /// Like [`Self::take`], scaling held keyboard arrow-key look, hold-`[E]` vacuum tracking, and
    /// [`InputBuffer`] decay by the measured frame duration `dt` (clamped to `0.1 s` so a stall
    /// frame cannot spin the view or expire buffered inputs prematurely).
    pub fn take_with_dt(&mut self, dt: Duration) -> PlayInput {
        if let Some(opts) = self.action_bridge.as_ref().and_then(ActionBridge::take_user_options) {
            self.apply_user_settings(opts);
        }
        if let Some(bridge) = &self.action_bridge {
            if bridge.take_grab_restore() && self.interactive {
                self.want_grab = true;
            }
            if self.look {
                self.drag_look = false;
            }
            if bridge.take_crouch_toggle_clear() {
                self.crouch_toggled = false;
            }
            if bridge.take_ads_toggle_clear() {
                self.ads_held = false;
            }
        }
        self.sync_modal_transition();

        let modal_open = self.wants_cursor_released();
        let secs_f64 = dt.as_secs_f64().clamp(0.0, MAX_KEY_TURN_DT_SECS);
        let secs_f32 = secs_f64 as f32;

        if self.interactive && self.look && !modal_open {
            let yaw_axis = i32::from(self.arrow_right) - i32::from(self.arrow_left);
            let pitch_axis = i32::from(self.arrow_up) - i32::from(self.arrow_down);
            let clamp = |v: f64| v.clamp(-MAX_TURN_PER_FRAME, MAX_TURN_PER_FRAME);
            if yaw_axis != 0 {
                self.turn[0] = clamp(self.turn[0] + f64::from(yaw_axis) * KEY_TURN_PER_SECOND * secs_f64);
            }
            if pitch_axis != 0 {
                self.turn[1] = clamp(self.turn[1] + f64::from(pitch_axis) * KEY_TURN_PER_SECOND * secs_f64);
            }
        }

        if self.interact_held && !modal_open {
            let base = if self.interact_hold_secs.is_finite() && self.interact_hold_secs >= 0.0 {
                self.interact_hold_secs
            } else {
                0.0
            };
            self.interact_hold_secs = (base + secs_f32).min(MAX_INTERACT_HOLD_TRACKED_SECS);
        } else {
            self.interact_hold_secs = 0.0;
        }

        let armed_this_frame = std::mem::take(&mut self.buffer_armed_this_frame);
        if !modal_open {
            self.input_buffer.advance_with_skip(secs_f32, armed_this_frame);
            if let Some(bridge) = &self.action_bridge {
                bridge.advance_buffered_with_skip(secs_f32, armed_this_frame);
            }
        }

        let whole = |v: f64| trunc_i32_f64(v.trunc());
        let (yaw, pitch) = (whole(self.turn[0]), whole(self.turn[1]));
        self.turn[0] -= f64::from(yaw);
        self.turn[1] -= f64::from(pitch);
        let mut out = self.held;
        // Held now, or pressed since the last message (review r1 of PR #366: a click shorter than a frame).
        // The latch is taken first: `held || take(..)` would skip the take while held and fire again next frame.
        let pressed = std::mem::take(&mut self.fire_press);
        out.fire = self.held.fire || pressed;
        out.jump = std::mem::take(&mut self.jump);
        if self.action_bridge.is_some() {
            if let Some(bridge) = &self.action_bridge {
                bridge.set_ads_held(self.ads_held && !modal_open);
                bridge.set_interact_held(self.interact_held && !modal_open);
                bridge.set_interact_hold_secs(if self.interact_held && !modal_open {
                    self.interact_hold_secs
                } else {
                    0.0
                });
                bridge.set_crouch_held(self.crouch_held && !modal_open);
                bridge.set_crouch_toggled(self.crouch_toggled && !modal_open);
            }
            let actions = self.take_actions();
            if let Some(bridge) = &self.action_bridge {
                bridge.push(actions);
            }
        }
        out.toggle_fly = std::mem::take(&mut self.toggle_fly);
        out.yaw = yaw;
        out.pitch = pitch;
        out
    }
}

/// Quick-Change Station modal keyboard routing helpers on [`InputCollector`] (Wave 36;
/// **UNVERIFIED** host key routing).
impl InputCollector {
    /// Maps a physical keyboard press to a [`crate::play::ui_layer::QuickChangeMenuAction`] while
    /// the Quick-Change Station modal is open (Wave 36; **UNVERIFIED** host key routing).
    ///
    /// While `respec_confirm_pending` is `true`, only `[Enter]`/`[E]` (confirm) and `[Esc]` (cancel)
    /// are accepted so accidental navigation keys cannot mutate customization previews mid-confirmation.
    pub fn map_quick_change_key(
        code: winit::keyboard::KeyCode,
        active_tab: crate::char_select_movie::QuickChangeTab,
        respec_confirm_pending: bool,
    ) -> Option<crate::play::ui_layer::QuickChangeMenuAction> {
        use crate::char_select_movie::QuickChangeTab;
        use crate::play::ui_layer::QuickChangeMenuAction;
        use winit::keyboard::KeyCode;

        if code == KeyCode::Escape {
            return Some(QuickChangeMenuAction::Escape);
        }
        if respec_confirm_pending {
            return match code {
                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::KeyE => {
                    Some(QuickChangeMenuAction::ConfirmRespec)
                }
                _ => None,
            };
        }
        match code {
            KeyCode::Tab | KeyCode::BracketRight | KeyCode::Period => {
                Some(QuickChangeMenuAction::CycleTab(1))
            }
            KeyCode::BracketLeft | KeyCode::Comma => Some(QuickChangeMenuAction::CycleTab(-1)),
            KeyCode::KeyA | KeyCode::ArrowLeft | KeyCode::KeyW | KeyCode::ArrowUp => {
                match active_tab {
                    QuickChangeTab::Head => Some(QuickChangeMenuAction::CycleHead(-1)),
                    QuickChangeTab::Skin => Some(QuickChangeMenuAction::CycleSkin(-1)),
                    QuickChangeTab::Rename | QuickChangeTab::RespecSkills => {
                        Some(QuickChangeMenuAction::CycleTab(-1))
                    }
                }
            }
            KeyCode::KeyD | KeyCode::ArrowRight | KeyCode::KeyS | KeyCode::ArrowDown => {
                match active_tab {
                    QuickChangeTab::Head => Some(QuickChangeMenuAction::CycleHead(1)),
                    QuickChangeTab::Skin => Some(QuickChangeMenuAction::CycleSkin(1)),
                    QuickChangeTab::Rename | QuickChangeTab::RespecSkills => {
                        Some(QuickChangeMenuAction::CycleTab(1))
                    }
                }
            }
            KeyCode::KeyR | KeyCode::KeyQ => Some(QuickChangeMenuAction::RequestRespec),
            KeyCode::Backspace | KeyCode::Delete | KeyCode::KeyU => match active_tab {
                QuickChangeTab::Rename => Some(QuickChangeMenuAction::BackspaceName),
                _ => Some(QuickChangeMenuAction::RevertPreview),
            },
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::KeyE => match active_tab {
                QuickChangeTab::RespecSkills => Some(QuickChangeMenuAction::RequestRespec),
                _ => Some(QuickChangeMenuAction::Apply),
            },
            _ => None,
        }
    }

    /// Routes drained `PlayActions` modal-navigation flags from [`PlayWorld::step`] into one
    /// deterministic [`crate::play::ui_layer::QuickChangeMenuAction`] (Wave 36; **UNVERIFIED**).
    ///
    /// Checks `ui_nav_x` before `ui_tab_toggle` because `A`/`D`/`ArrowLeft`/`ArrowRight` set both
    /// `ui_nav_x` and `ui_tab_toggle` in [`InputCollector::key`].
    #[allow(clippy::too_many_arguments)]
    pub fn route_quick_change_modal_inputs(
        active_tab: crate::char_select_movie::QuickChangeTab,
        respec_confirm_pending: bool,
        ui_nav: i32,
        ui_nav_x: i32,
        ui_tab_toggle: bool,
        ui_status_tab_cycle: i32,
        ui_confirm: bool,
        ui_cancel: bool,
        ui_interact: bool,
        ui_respec_key: bool,
        ui_revert_key: bool,
    ) -> Option<crate::play::ui_layer::QuickChangeMenuAction> {
        use crate::char_select_movie::QuickChangeTab;
        use crate::play::ui_layer::QuickChangeMenuAction;

        if ui_cancel {
            return Some(QuickChangeMenuAction::Escape);
        }
        if respec_confirm_pending {
            return (ui_confirm || ui_interact).then_some(QuickChangeMenuAction::ConfirmRespec);
        }
        if ui_nav_x != 0 {
            let delta = ui_nav_x.signum();
            return Some(match active_tab {
                QuickChangeTab::Head => QuickChangeMenuAction::CycleHead(delta),
                QuickChangeTab::Skin => QuickChangeMenuAction::CycleSkin(delta),
                QuickChangeTab::Rename | QuickChangeTab::RespecSkills => {
                    QuickChangeMenuAction::CycleTab(delta)
                }
            });
        }
        if ui_nav != 0 {
            let delta = ui_nav.signum();
            return Some(match active_tab {
                QuickChangeTab::Head => QuickChangeMenuAction::CycleHead(delta),
                QuickChangeTab::Skin => QuickChangeMenuAction::CycleSkin(delta),
                QuickChangeTab::Rename | QuickChangeTab::RespecSkills => {
                    QuickChangeMenuAction::CycleTab(delta)
                }
            });
        }
        if ui_status_tab_cycle != 0 {
            return Some(QuickChangeMenuAction::CycleTab(ui_status_tab_cycle.signum()));
        }
        if ui_tab_toggle {
            return Some(QuickChangeMenuAction::CycleTab(1));
        }
        if ui_respec_key {
            return Some(QuickChangeMenuAction::RequestRespec);
        }
        if ui_revert_key {
            return Some(match active_tab {
                QuickChangeTab::Rename => QuickChangeMenuAction::BackspaceName,
                _ => QuickChangeMenuAction::RevertPreview,
            });
        }
        if ui_confirm || ui_interact {
            return Some(match active_tab {
                QuickChangeTab::RespecSkills => QuickChangeMenuAction::RequestRespec,
                _ => QuickChangeMenuAction::Apply,
            });
        }
        None
    }
}

#[cfg(test)]
mod p3_crouch_input_tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn control_left_hold_crouch_tracks_press_release_focus_loss_and_leaves_key_c_intact() {
        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        assert!(!input.crouch_held());
        assert!(!bridge.is_crouch_held());

        // Press ControlLeft -> crouch held on collector and bridge.
        input.key(KeyCode::ControlLeft, true, false, false);
        assert!(input.crouch_held());
        assert!(bridge.is_crouch_held());

        // Release ControlLeft -> crouch released.
        input.key(KeyCode::ControlLeft, false, false, false);
        assert!(!input.crouch_held());
        assert!(!bridge.is_crouch_held());

        // Synthetic press on focus regain is ignored; real press then focus_lost resets crouch.
        input.key(KeyCode::ControlLeft, true, false, true);
        assert!(!input.crouch_held());
        input.key(KeyCode::ControlLeft, true, false, false);
        assert!(input.crouch_held());
        assert!(bridge.is_crouch_held());
        input.focus_lost();
        assert!(!input.crouch_held());
        assert!(!bridge.is_crouch_held());

        // KeyC stays bound to ui_compare and does not affect crouch_held.
        input.key(KeyCode::KeyC, true, false, false);
        assert!(!input.crouch_held());
        let actions = input.take_actions();
        assert!(actions.ui_compare);

        // Modal open clears held crouch on take() and blocks new ControlLeft presses while open.
        input.key(KeyCode::ControlLeft, true, false, false);
        assert!(input.crouch_held());
        bridge.set_modal_open(true);
        let _ = input.take();
        assert!(!input.crouch_held());
        assert!(!bridge.is_crouch_held());
        input.key(KeyCode::ControlLeft, true, false, false);
        assert!(!input.crouch_held());

        // Non-interactive (scripted) collector ignores ControlLeft.
        let mut scripted = InputCollector::new(false);
        scripted.key(KeyCode::ControlLeft, true, false, false);
        assert!(!scripted.crouch_held());
    }

    #[test]
    fn hold_and_toggle_crouch_ctrl_c_sprint_jump_cancel_and_clear() {
        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        assert!(!input.crouch_wanted());
        assert!(!input.crouch_toggled());
        assert!(!bridge.crouch_wanted());

        // 1. ControlLeft + ControlRight hold crouch: releasing one while holding the other stays crouched.
        input.key(KeyCode::ControlLeft, true, false, false);
        assert!(input.crouch_held());
        assert!(input.crouch_wanted());
        assert!(bridge.crouch_wanted());
        input.key(KeyCode::ControlRight, true, false, false);
        input.key(KeyCode::ControlLeft, false, false, false);
        assert!(input.crouch_held(), "releasing ControlLeft while ControlRight is held must keep crouch");
        assert!(input.crouch_wanted());
        assert!(bridge.crouch_wanted());
        input.key(KeyCode::ControlRight, false, false, false);
        assert!(!input.crouch_held());
        assert!(!input.crouch_wanted());
        assert!(!bridge.crouch_wanted());

        // 2. KeyC toggles latched crouch on initial press only (auto-repeat and release do not flip it).
        input.key(KeyCode::KeyC, true, false, false);
        assert!(input.crouch_toggled());
        assert!(!input.crouch_held());
        assert!(input.crouch_wanted());
        assert!(bridge.is_crouch_toggled());
        assert!(bridge.crouch_wanted());
        input.key(KeyCode::KeyC, true, true, false); // repeat ignored
        input.key(KeyCode::KeyC, false, false, false); // release keeps toggle latched
        assert!(input.crouch_toggled());
        assert!(input.crouch_wanted());
        assert!(bridge.crouch_wanted());

        // Second KeyC press toggles crouch back off.
        input.key(KeyCode::KeyC, true, false, false);
        assert!(!input.crouch_toggled());
        assert!(!input.crouch_wanted());
        assert!(!bridge.crouch_wanted());

        // 3. Pressing Sprint (ShiftLeft / ShiftRight) cleanly cancels toggled crouch.
        input.key(KeyCode::KeyC, true, false, false);
        assert!(input.crouch_wanted());
        input.key(KeyCode::ShiftLeft, true, false, false);
        assert!(!input.crouch_toggled());
        assert!(!input.crouch_wanted());
        assert!(!bridge.crouch_wanted());
        input.key(KeyCode::ShiftLeft, false, false, false);

        input.key(KeyCode::KeyC, true, false, false);
        assert!(input.crouch_wanted());
        input.key(KeyCode::ShiftRight, true, false, false);
        assert!(!input.crouch_toggled());
        assert!(!input.crouch_wanted());
        assert!(!bridge.crouch_wanted());
        input.key(KeyCode::ShiftRight, false, false, false);

        // 4. Pressing Jump (Space) cleanly cancels toggled crouch while still latching jump.
        input.key(KeyCode::KeyC, true, false, false);
        assert!(input.crouch_wanted());
        input.key(KeyCode::Space, true, false, false);
        assert!(!input.crouch_toggled());
        assert!(!input.crouch_wanted());
        assert!(!bridge.crouch_wanted());
        let out = input.take();
        assert!(out.jump);
        assert!(!bridge.crouch_wanted());

        // 5. Explicit clear_crouch_toggle() works from both InputCollector and ActionBridge (sim side).
        input.key(KeyCode::KeyC, true, false, false);
        assert!(input.crouch_wanted());
        input.clear_crouch_toggle();
        assert!(!input.crouch_toggled());
        assert!(!input.crouch_wanted());
        assert!(!bridge.crouch_wanted());

        input.key(KeyCode::KeyC, true, false, false);
        assert!(bridge.crouch_wanted());
        bridge.clear_crouch_toggle();
        assert!(!bridge.crouch_wanted());
        assert!(!input.crouch_wanted());
        let _ = input.take();
        assert!(!bridge.crouch_wanted(), "take() must not re-publish cleared toggle crouch");
        // Fresh KeyC press toggles crouch back on cleanly after bridge clear.
        input.key(KeyCode::KeyC, true, false, false);
        assert!(input.crouch_wanted());
        assert!(bridge.crouch_wanted());

        // 6. Modal menu open suppresses crouch_wanted() and ignores KeyC toggle while keeping ui_compare.
        bridge.set_modal_open(true);
        assert!(!input.crouch_wanted());
        assert!(!bridge.crouch_wanted());
        let _ = input.take();
        input.key(KeyCode::KeyC, true, false, false);
        assert!(!input.crouch_toggled());
        assert!(input.take_actions().ui_compare);
        bridge.set_modal_open(false);
        assert!(!input.crouch_wanted());
    }

    #[test]
    fn rmb_take_with_dt_populates_ads_held_and_never_sticks_drag_look_across_toggles() {
        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());

        // Grabbed RMB press -> take_with_dt populates actions.ads_held = Some(true) AND bridge.is_ads_held().
        input.set_look(true);
        input.right_button(true);
        assert!(input.is_ads_held());
        assert!(!input.is_drag_looking());
        let _ = input.take_with_dt(Duration::from_secs_f64(1.0 / 60.0));
        let drained = bridge.take();
        assert_eq!(drained.ads_held, Some(true));
        assert!(bridge.is_ads_held());

        // Grabbed RMB release -> take_with_dt populates actions.ads_held = Some(false).
        input.right_button(false);
        let _ = input.take_with_dt(Duration::from_secs_f64(1.0 / 60.0));
        let drained_rel = bridge.take();
        assert_eq!(drained_rel.ads_held, Some(false));
        assert!(!bridge.is_ads_held());

        // Ungrabbed RMB enters drag_look, and opening modal or regaining grab clears drag_look cleanly.
        input.set_look(false);
        input.right_button(true);
        assert!(input.is_drag_looking());
        assert!(!input.is_ads_held());
        bridge.set_modal_open(true);
        let _ = input.take_with_dt(Duration::from_secs_f64(1.0 / 60.0));
        assert!(!input.is_drag_looking(), "modal open must clear drag_look");
        assert!(!input.is_ads_held());
        assert_eq!(bridge.take().ads_held, None);

        // Closing modal and grabbing lets RMB engage ADS immediately without stale drag_look.
        bridge.set_modal_open(false);
        input.set_look(true);
        input.right_button(true);
        assert!(input.is_ads_held());
        assert!(!input.is_drag_looking());
    }
}

#[cfg(test)]
mod p5_04_input_parity_tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn default_bl2_bindings_cover_q_cycle_j_mission_log_t_inspect_and_hold_e_vacuum() {
        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        input.set_look(true);

        // W/A/S/D, Shift, Space, R, F, G, V, 1..4, Q, T, Tab/I/K/M/L/J, Esc.
        input.key(KeyCode::KeyW, true, false, false);
        input.key(KeyCode::KeyA, true, false, false);
        input.key(KeyCode::ShiftLeft, true, false, false);
        input.key(KeyCode::Space, true, false, false);
        input.key(KeyCode::KeyR, true, false, false);
        input.key(KeyCode::KeyF, true, false, false);
        input.key(KeyCode::KeyG, true, false, false);
        input.key(KeyCode::KeyV, true, false, false);
        input.key(KeyCode::Digit2, true, false, false);
        input.key(KeyCode::KeyT, true, false, false);
        let msg = input.take();
        assert!(msg.forward && msg.left && msg.fast && msg.jump);
        let act = bridge.take();
        assert!(act.reload && act.phaselock && act.grenade_throw && act.melee);
        assert_eq!(act.slot_select, Some(2));
        assert!(act.ui_mark_junk, "T stays backwards-compatible with Inventory junk mark");
        assert!(input.weapon_inspect_pending());
        assert!(bridge.take_weapon_inspect(), "live gameplay T requests weapon inspect");
        assert!(!bridge.take_weapon_inspect());
        assert!(input.take_weapon_inspect());
        assert!(!input.take_weapon_inspect());

        // Q cycles weapon during live play (slot_cycle += 1) and keeps ui_drop/ui_skill_overview.
        input.key(KeyCode::KeyQ, true, false, false);
        let _ = input.take();
        let q_act = bridge.take();
        assert_eq!(q_act.slot_cycle, 1, "Q must cycle weapon in live play");
        assert!(q_act.ui_drop && q_act.ui_skill_overview);

        // When modal is open, Q must NOT cycle weapons and T must NOT queue live weapon inspect.
        bridge.set_modal_open(true);
        input.key(KeyCode::KeyQ, true, false, false);
        input.key(KeyCode::KeyT, true, false, false);
        let _ = input.take();
        let modal_act = bridge.take();
        assert_eq!(modal_act.slot_cycle, 0);
        assert!(modal_act.ui_drop && modal_act.ui_skill_overview && modal_act.ui_mark_junk);
        assert!(!bridge.take_weapon_inspect());
        bridge.set_modal_open(false);
        let _ = input.take();
        let _ = bridge.take();

        // ECHO tabs: Tab, I, K, M, L, J (Journal -> MissionLog), B.
        for (code, expected_tab) in [
            (KeyCode::KeyK, StatusMenuTab::Skills),
            (KeyCode::KeyM, StatusMenuTab::Map),
            (KeyCode::KeyL, StatusMenuTab::MissionLog),
            (KeyCode::KeyJ, StatusMenuTab::MissionLog),
            (KeyCode::KeyB, StatusMenuTab::BadassRank),
        ] {
            input.key(code, true, false, false);
            let _ = input.take();
            let a = bridge.take();
            assert_eq!(a.ui_status_tab_hotkey, Some(expected_tab), "key {code:?}");
        }
        input.key(KeyCode::Tab, true, false, false);
        let _ = input.take();
        let tab_a = bridge.take();
        assert!(tab_a.ui_inventory_toggle && tab_a.ui_tab_toggle);
        input.key(KeyCode::KeyI, true, false, false);
        let _ = input.take();
        assert!(bridge.take().ui_inventory_toggle);

        // Hold-E vacuum duration: tap (< 0.28s) is NOT vacuum, holding >= 0.28s activates vacuum,
        // release resets duration cleanly to 0.
        input.key(KeyCode::KeyE, true, false, false);
        let _ = input.take_with_dt(Duration::from_millis(50));
        assert!(bridge.is_interact_held());
        assert!(!input.is_interact_vacuum_active());
        assert!(!bridge.is_interact_vacuum_held());
        for _ in 0..5 {
            let _ = input.take_with_dt(Duration::from_millis(50));
        }
        assert!(
            input.interact_hold_secs() >= HOLD_VACUUM_THRESHOLD_SEC,
            "hold_secs={}",
            input.interact_hold_secs()
        );
        assert!(input.is_interact_vacuum_active());
        assert!(bridge.is_interact_vacuum_held());
        input.key(KeyCode::KeyE, false, false, false);
        let _ = input.take_with_dt(Duration::from_millis(16));
        assert!(!bridge.is_interact_held());
        assert!(!input.is_interact_vacuum_active());
        assert!(!bridge.is_interact_vacuum_held());
        assert_eq!(input.interact_hold_secs(), 0.0);

        // Escape cancels / releases grab.
        input.key(KeyCode::Escape, true, false, false);
        assert!(!input.wants_grab());
        let _ = input.take();
        assert!(bridge.take().ui_cancel);
    }

    #[test]
    fn input_buffering_for_jump_fire_reload_and_use_decays_consumes_and_clears_cleanly() {
        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        input.set_look(true);

        assert!((input.input_buffer_window_secs() - DEFAULT_INPUT_BUFFER_WINDOW_SECS).abs() < 1e-6);
        input.set_input_buffer_window_secs(f32::NAN);
        assert!((input.input_buffer_window_secs() - DEFAULT_INPUT_BUFFER_WINDOW_SECS).abs() < 1e-6);
        input.set_input_buffer_window_secs(99.0);
        assert!((input.input_buffer_window_secs() - MAX_INPUT_BUFFER_WINDOW_SECS).abs() < 1e-6);
        input.set_input_buffer_window_secs(DEFAULT_INPUT_BUFFER_WINDOW_SECS);

        // Arm all 4 buffered actions: Jump (Space), Fire (LMB), Reload (R), Use (E).
        input.key(KeyCode::Space, true, false, false);
        input.left_button(true);
        input.key(KeyCode::KeyR, true, false, false);
        input.key(KeyCode::KeyE, true, false, false);
        assert!(input.has_buffered_jump() && bridge.has_buffered_jump());
        assert!(input.has_buffered_fire() && bridge.has_buffered_fire());
        assert!(input.has_buffered_reload() && bridge.has_buffered_reload());
        assert!(input.has_buffered_use() && bridge.has_buffered_use());

        // Frame 1: brand-new presses are NOT expired even on a 100 ms hitch frame.
        let out1 = input.take_with_dt(Duration::from_millis(100));
        assert!(out1.jump && out1.fire);
        assert!(input.has_buffered_jump());
        assert!(bridge.has_buffered_reload());

        // Frame 2: one-shot flags do NOT double-fire, while buffered actions stay queryable
        // until consumed or expired!
        let out2 = input.take_with_dt(Duration::from_millis(60));
        assert!(!out2.jump, "one-shot PlayInput::jump must not double-fire");
        assert!(input.has_buffered_jump());
        assert!(bridge.consume_buffered_jump(), "sim side consumes buffered jump once");
        assert!(!bridge.consume_buffered_jump());
        assert!(!input.has_buffered_jump());
        assert!(input.consume_buffered_fire());
        assert!(!bridge.has_buffered_fire());

        // Advance another 80 ms -> remaining Reload and Use buffers expire cleanly (60 + 80 >= 120 ms).
        let _ = input.take_with_dt(Duration::from_millis(80));
        assert!(!input.has_buffered_reload());
        assert!(!bridge.has_buffered_reload());
        assert!(!input.has_buffered_use());
        assert!(!bridge.has_buffered_use());

        // Auto-repeat and synthetic presses never arm buffers.
        input.key(KeyCode::Space, true, true, false);
        input.key(KeyCode::KeyR, true, false, true);
        assert!(!input.has_buffered_jump());
        assert!(!input.has_buffered_reload());

        // Modal open and focus loss immediately purge every buffered action.
        input.key(KeyCode::Space, true, false, false);
        input.key(KeyCode::KeyE, true, false, false);
        assert!(bridge.has_buffered_jump() && bridge.has_buffered_use());
        bridge.set_modal_open(true);
        let _ = input.take();
        assert!(!bridge.has_buffered_jump());
        assert!(!bridge.has_buffered_use());
        bridge.set_modal_open(false);
        let _ = input.take();

        input.key(KeyCode::KeyR, true, false, false);
        assert!(input.has_buffered_reload());
        input.focus_lost();
        assert!(!input.has_buffered_reload());
        assert!(!bridge.has_buffered_reload());
    }

    #[test]
    fn toggle_vs_hold_crouch_and_ads_state_transitions_never_stick() {
        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        input.set_look(true);

        // 1. Toggle-crouch mode: Ctrl toggles on initial press, release stays crouched, second press un-crouches.
        input.set_toggle_crouch_mode(true);
        assert!(input.is_toggle_crouch_mode());
        input.key(KeyCode::ControlLeft, true, false, false);
        assert!(input.crouch_wanted() && input.crouch_toggled() && !input.crouch_held());
        input.key(KeyCode::ControlLeft, true, true, false); // repeat ignored
        input.key(KeyCode::ControlLeft, false, false, false); // release keeps toggle
        assert!(input.crouch_wanted() && bridge.crouch_wanted());
        input.key(KeyCode::ControlRight, true, false, false); // second Ctrl press toggles off
        assert!(!input.crouch_wanted() && !bridge.crouch_wanted());

        // Switching back to hold mode clears cleanly.
        input.key(KeyCode::ControlLeft, true, false, false);
        assert!(input.crouch_wanted());
        input.set_toggle_crouch_mode(false);
        input.clear_crouch_toggle();
        assert!(!input.crouch_wanted());

        // 2. Toggle-ADS mode: RMB click latches ADS, release keeps ADS, second click releases ADS.
        input.set_toggle_ads_mode(true);
        assert!(input.is_toggle_ads_mode());
        input.right_button(true);
        assert!(input.is_ads_held() && bridge.is_ads_held());
        input.right_button(false);
        assert!(input.is_ads_held(), "releasing RMB in toggle-ADS mode must keep ADS latched");
        let _ = input.take();
        assert_eq!(bridge.take().ads_held, Some(true));

        // Second RMB click toggles ADS off and emits Some(false).
        input.right_button(true);
        assert!(!input.is_ads_held() && !bridge.is_ads_held());
        input.right_button(false);
        let _ = input.take();
        assert_eq!(bridge.take().ads_held, Some(false));

        // Sprint, Reload, Melee, Grenade, Action Skill, Weapon Switch, Q, Wheel, and bridge clear all cancel toggle-ADS.
        for trigger in [
            KeyCode::ShiftLeft,
            KeyCode::KeyR,
            KeyCode::KeyV,
            KeyCode::KeyG,
            KeyCode::KeyF,
            KeyCode::Digit1,
            KeyCode::KeyQ,
        ] {
            input.right_button(true);
            input.right_button(false);
            assert!(input.is_ads_held());
            input.key(trigger, true, false, false);
            assert!(!input.is_ads_held(), "key {trigger:?} must cancel toggle-ADS");
            input.key(trigger, false, false, false);
            let _ = input.take();
            let _ = bridge.take();
        }

        // Mouse wheel cancels toggle-ADS too.
        input.right_button(true);
        input.right_button(false);
        assert!(input.is_ads_held());
        input.window_event(&winit::event::WindowEvent::MouseWheel {
            device_id: winit::event::DeviceId::dummy(),
            delta: winit::event::MouseScrollDelta::LineDelta(0.0, 1.0),
            phase: winit::event::TouchPhase::Moved,
        });
        assert!(!input.is_ads_held(), "mouse wheel weapon cycle must cancel toggle-ADS");

        // Sim-side bridge.clear_ads_toggle() clears toggle-ADS cleanly.
        input.right_button(true);
        input.right_button(false);
        assert!(input.is_ads_held());
        bridge.clear_ads_toggle();
        let _ = input.take();
        assert!(!input.is_ads_held());
        assert!(!bridge.is_ads_held());

        // Switching from toggle-ADS back to hold-ADS cancels active ADS cleanly.
        input.right_button(true);
        input.right_button(false);
        assert!(input.is_ads_held());
        input.set_toggle_ads_mode(false);
        assert!(!input.is_ads_held() && !bridge.is_ads_held());
    }

    #[test]
    fn mouse_sensitivity_scaling_invert_y_and_host_user_options_bridge() {
        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        input.set_look(true);

        // Default sensitivity 1.0, non-inverted Y: 2 px right -> +40 yaw, 1 px down -> -20 pitch.
        assert_eq!(input.mouse_sensitivity(), 1.0);
        assert!(!input.invert_y());
        input.mouse_motion(2.0, 1.0);
        let d = input.take();
        assert_eq!((d.yaw, d.pitch), (40, -20));

        // 2.0x sensitivity + invert_y = true via ActionBridge::set_user_options().
        let custom_opts = HostUserOptions {
            mouse_sensitivity: 2.0,
            invert_y: true,
            toggle_crouch: true,
            toggle_ads: true,
            ..HostUserOptions::default()
        };
        bridge.set_user_options(&custom_opts);
        let _ = input.take(); // drains bridged user options
        assert_eq!(input.mouse_sensitivity(), 2.0);
        assert!(input.invert_y());
        assert!(input.is_toggle_crouch_mode());
        assert!(input.is_toggle_ads_mode());

        // 2 px right -> +80 yaw; 1 px down with invert_y -> +40 pitch!
        input.mouse_motion(2.0, 1.0);
        let scaled = input.take();
        assert_eq!((scaled.yaw, scaled.pitch), (80, 40));

        // Out-of-range and NaN/Inf sensitivities are clamped / sanitized cleanly.
        input.set_mouse_sensitivity(f32::NAN);
        assert_eq!(input.mouse_sensitivity(), HOST_OPTION_SENSITIVITY_DEFAULT);
        input.set_mouse_sensitivity(99.0);
        assert_eq!(input.mouse_sensitivity(), HOST_OPTION_SENSITIVITY_MAX);
        input.set_mouse_sensitivity(-5.0);
        assert_eq!(input.mouse_sensitivity(), HOST_OPTION_SENSITIVITY_MIN);
    }

    #[test]
    fn zero_stuck_keys_across_modal_open_close_and_focus_loss() {
        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        input.set_look(true);

        // Hold movement, sprint, crouch, interact, fire, ADS, arrow look, and arm buffers.
        input.key(KeyCode::KeyW, true, false, false);
        input.key(KeyCode::KeyD, true, false, false);
        input.key(KeyCode::ShiftLeft, true, false, false);
        input.key(KeyCode::ControlLeft, true, false, false);
        input.key(KeyCode::KeyE, true, false, false);
        input.key(KeyCode::ArrowRight, true, false, false);
        input.key(KeyCode::Space, true, false, false);
        input.left_button(true);
        input.right_button(true);
        assert!(input.is_ads_held() && input.crouch_wanted() && input.has_buffered_jump());

        // Modal opens (e.g. Pause / Inventory): immediately clears ALL gameplay held/buffered state
        // AND drops pre-modal gameplay W/D/Space UI-nav noise so menus never open with a phantom move!
        bridge.set_modal_open(true);
        let during_modal = input.take();
        assert!(!during_modal.forward && !during_modal.right && !during_modal.fast);
        assert!(!during_modal.fire && !during_modal.jump && !during_modal.up);
        assert_eq!((during_modal.yaw, during_modal.pitch), (0, 0));
        assert!(!input.is_ads_held() && !input.crouch_wanted() && !bridge.is_interact_held());
        assert!(!input.has_buffered_jump() && !input.has_buffered_fire());
        let pre_modal_drained = bridge.take();
        assert_eq!(pre_modal_drained.ui_nav, 0);
        assert_eq!(pre_modal_drained.ui_nav_x, 0);
        assert!(!pre_modal_drained.ui_skill_confirm);

        // Pressing W/S/A/D/Space/Enter while modal is open drives UI nav WITHOUT sticking gameplay keys!
        input.key(KeyCode::KeyW, true, false, false);
        input.key(KeyCode::KeyD, true, false, false);
        input.key(KeyCode::Space, true, false, false);
        input.key(KeyCode::Enter, true, false, false);
        let nav_play = input.take();
        assert!(!nav_play.forward && !nav_play.right && !nav_play.jump);
        let nav_actions = bridge.take();
        assert_eq!(nav_actions.ui_nav, -1);
        assert_eq!(nav_actions.ui_nav_x, 1);
        assert!(nav_actions.ui_skill_confirm && nav_actions.ui_confirm);

        // Close modal without ever receiving KeyW/KeyD release events -> ZERO stuck keys!
        bridge.set_modal_open(false);
        let after_close = input.take();
        assert!(!after_close.forward && !after_close.right && !after_close.fast);
        assert!(!after_close.fire && !after_close.jump);
        assert!(!input.crouch_wanted() && !input.is_ads_held());

        // Focus loss clears even single-frame click `fire_press`, `toggle_fly`, and pending buffers!
        input.left_button(true);
        input.left_button(false); // fire_press latched while held.fire is false
        input.key(KeyCode::F1, true, false, false);
        input.key(KeyCode::Space, true, false, false);
        input.focus_lost();
        let after_focus = input.take();
        assert!(!after_focus.fire, "focus_lost must clear pending fire_press");
        assert!(!after_focus.toggle_fly, "focus_lost must clear pending toggle_fly");
        assert!(!after_focus.jump, "focus_lost must clear pending jump");
        assert!(!input.has_buffered_jump() && !input.has_buffered_fire());
    }

    #[test]
    fn action_bridge_pause_hover_and_borderless_fullscreen_roundtrip() {
        let bridge = ActionBridge::default();
        assert_eq!(bridge.take_pause_hover(), None);
        bridge.set_pause_hover(2);
        assert_eq!(bridge.take_pause_hover(), Some(2));
        assert_eq!(bridge.take_pause_hover(), None);

        assert!(!bridge.desired_borderless_fullscreen());
        let mut opts = HostUserOptions::default();
        opts.borderless_fullscreen = true;
        bridge.set_user_options(&opts);
        assert!(bridge.desired_borderless_fullscreen());
    }
}

// ------------------------------------------------------------------------------------------------- simulation

