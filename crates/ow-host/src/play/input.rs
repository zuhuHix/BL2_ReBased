//! Host input collection (`InputCollector`) and cross-thread `ActionBridge` for play mode.
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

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
    pub(super) pending_front_end_actions: Arc<Mutex<Vec<FrontEndMenuAction>>>,
    pub(super) pending_front_end_hover: Arc<Mutex<Option<usize>>>,
    pub(super) pending_fast_travel_actions: Arc<Mutex<Vec<FastTravelAction>>>,
    pub(super) pending_fast_travel_hover: Arc<Mutex<Option<usize>>>,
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
    pub(super) interact_held: Arc<AtomicBool>,
    pub(super) crouch_held: Arc<AtomicBool>,
    pub(super) crouch_toggled: Arc<AtomicBool>,
    pub(super) crouch_toggle_clear_requested: Arc<AtomicBool>,
    pub(super) restore_grab_requested: Arc<AtomicBool>,
    pub(super) projectile_visuals: Arc<Mutex<ProjectileVisualFrame>>,
}

impl ActionBridge {
    /// Records whether a modal overlay (Vendor, Inventory, or Pause Menu) is currently open so
    /// [`InputCollector`] releases cursor grab smoothly while the menu is open and restores play on close.
    pub fn set_modal_open(&self, open: bool) {
        self.modal_open.store(open, Ordering::Relaxed);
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

    /// Publishes whether the interact key (`[E]`) is currently held (used for FFYL Give Up hold).
    pub fn set_interact_held(&self, held: bool) {
        self.interact_held.store(held, Ordering::Relaxed);
    }

    /// True while the interact key (`[E]`) is held.
    pub fn is_interact_held(&self) -> bool {
        self.interact_held.load(Ordering::Relaxed)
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

    /// Publishes whether the player is currently holding right mouse button to aim down sights (lane W2B).
    pub fn set_ads_held(&self, held: bool) {
        self.ads_held.store(held, Ordering::Relaxed);
    }

    /// True while right mouse button ADS is held during interactive play.
    pub fn is_ads_held(&self) -> bool {
        self.ads_held.load(Ordering::Relaxed)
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
#[derive(Debug, Clone, Default)]
pub struct InputCollector {
    /// The player drives the pawn (not a scripted run): movement keys count and the cursor is wanted at start.
    pub(super) interactive: bool,
    pub(super) held: PlayInput,
    pub(super) jump: bool,
    pub(super) toggle_fly: bool,
    /// Turn not yet sent, rotator units (yaw, pitch), with the fraction kept.
    pub(super) turn: [f64; 2],
    pub(super) want_grab: bool,
    /// Whether mouse motion turns the view: set by the host from the grab it got.
    pub(super) look: bool,
    /// Temporary drag-look while holding right mouse button with the cursor ungrabbed (`!self.look`).
    pub(super) drag_look: bool,
    /// Aim-down-sights held (right mouse button while cursor is grabbed in interactive play; lane W2B).
    pub(super) ads_held: bool,
    /// Tracks whether `take_actions()` last emitted `ads_held: Some(true)` so release emits `Some(false)` once.
    pub(super) ads_held_sent: bool,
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
    /// Interact (`E`) held state for FFYL Give Up hold progression (Wave 2).
    pub(super) interact_held: bool,
    /// Hold-to-crouch (`ControlLeft` / `ControlRight`) held state (lanes P3-MOVEMENT / WA-9; UNVERIFIED).
    pub(super) crouch_held: bool,
    /// Per-side hold-crouch tracking so releasing one Control key while holding the other stays crouched (lane WA-9).
    pub(super) crouch_left_held: bool,
    pub(super) crouch_right_held: bool,
    /// Toggle-to-crouch (`KeyC`) latched state; cleared by Sprint, Jump, modal open, or focus loss (lane WA-9; UNVERIFIED).
    pub(super) crouch_toggled: bool,
    /// Interact (`E`), reload (`R`), and Phaselock (`F`) presses latched since the last message (lane H-PLAY-SYNC).
    pub(super) interact: bool,
    pub(super) reload: bool,
    pub(super) phaselock: bool,
    /// Direct 1-based weapon slot press (`1`..`4`) and mouse-wheel scroll cycle delta latched since last message (G4).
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
    /// Direct StatusMenu tab hotkeys (`K`/`M`/`L`/`B`), tab cycling (`[`/`]`, `,`/`.`), and Skills Space confirm (lane A6).
    pub(super) ui_status_tab_hotkey: Option<StatusMenuTab>,
    pub(super) ui_status_tab_cycle: i32,
    pub(super) ui_skill_confirm: bool,
    pub(super) ui_skill_overview: bool,
    /// Optional bridge delivering one-shot action presses to `PlayWorld` during `take()`.
    pub(super) action_bridge: Option<ActionBridge>,
}

impl InputCollector {
    /// A collector for an interactive run (it wants the cursor at once) or a scripted one (keys other than Escape and
    /// F1 do nothing, and the cursor is left alone).
    pub fn new(interactive: bool) -> InputCollector {
        InputCollector { interactive, want_grab: interactive, ..InputCollector::default() }
    }

    /// Connects an [`ActionBridge`] so [`InputCollector::take`] forwards `E`/`R`/`F` and weapon-slot inputs to [`PlayWorld`].
    pub fn with_action_bridge(mut self, bridge: ActionBridge) -> InputCollector {
        self.action_bridge = Some(bridge);
        self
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
                self.drag_look = false;
            }
            if !self.drag_look {
                self.turn = [0.0; 2];
            }
            self.held.fire = false;
            self.fire_press = false;
            self.ads_held = false;
            self.interact_held = false;
            self.crouch_left_held = false;
            self.crouch_right_held = false;
            self.crouch_held = false;
            self.crouch_toggled = false;
            self.grenade_throw = false;
            self.melee = false;
            if let Some(bridge) = &self.action_bridge {
                bridge.set_ads_held(false);
                bridge.set_interact_held(false);
                let _ = bridge.take_crouch_toggle_clear();
                bridge.set_crouch_held(false);
                bridge.set_crouch_toggled(false);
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
            WindowEvent::MouseWheel { delta, .. } if self.interactive && self.look => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                    MouseScrollDelta::PixelDelta(pos) => pos.y,
                };
                if y.is_finite() && y.abs() > 1e-4 {
                    // Scroll up -> previous slot (-1), scroll down -> next slot (+1).
                    let step = if y > 0.0 { -1 } else { 1 };
                    self.slot_cycle = self.slot_cycle.saturating_add(step);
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
        let press = down && !repeat;
        let nav_fire = press || (self.wants_cursor_released() && down && repeat);
        match code {
            KeyCode::Escape if press => {
                if !self.wants_cursor_released() {
                    self.want_grab = false;
                }
                if self.interactive {
                    self.ui_cancel = true;
                }
            }
            KeyCode::F1 if press => self.toggle_fly = true,
            _ if !self.interactive => {}
            KeyCode::KeyW => {
                self.held.forward = down;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_sub(1);
                }
            }
            KeyCode::KeyS => {
                self.held.back = down;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_add(1);
                }
            }
            KeyCode::KeyA => {
                self.held.left = down;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_sub(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::KeyD => {
                self.held.right = down;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_add(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::ArrowUp => {
                self.arrow_up = down;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_sub(1);
                }
            }
            KeyCode::ArrowDown => {
                self.arrow_down = down;
                if nav_fire {
                    self.ui_nav = self.ui_nav.saturating_add(1);
                }
            }
            KeyCode::ArrowLeft => {
                self.arrow_left = down;
                if nav_fire {
                    self.ui_nav_x = self.ui_nav_x.saturating_sub(1);
                    self.ui_tab_toggle = true;
                    self.ui_panel_switch = true;
                }
            }
            KeyCode::ArrowRight => {
                self.arrow_right = down;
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
            KeyCode::KeyL if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::MissionLog),
            KeyCode::KeyB if press => self.ui_status_tab_hotkey = Some(StatusMenuTab::BadassRank),
            KeyCode::BracketLeft | KeyCode::Comma if press => {
                self.ui_status_tab_cycle = self.ui_status_tab_cycle.saturating_sub(1);
            }
            KeyCode::BracketRight | KeyCode::Period if press => {
                self.ui_status_tab_cycle = self.ui_status_tab_cycle.saturating_add(1);
            }
            KeyCode::KeyC if press => {
                self.ui_compare = true;
                if !self.wants_cursor_released() {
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
                if !self.wants_cursor_released() {
                    self.grenade_throw = true;
                }
            }
            KeyCode::KeyU | KeyCode::Backspace | KeyCode::Delete if press => self.ui_unequip = true,
            KeyCode::KeyV if press => {
                self.ui_mark_fav = true;
                if !self.wants_cursor_released() {
                    self.melee = true;
                }
            }
            KeyCode::KeyT | KeyCode::KeyX if press => self.ui_mark_junk = true,
            KeyCode::Equal | KeyCode::NumpadAdd if nav_fire => {
                self.ui_zoom = self.ui_zoom.saturating_add(1);
            }
            KeyCode::Minus | KeyCode::NumpadSubtract if nav_fire => {
                self.ui_zoom = self.ui_zoom.saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::NumpadEnter if press => self.ui_confirm = true,
            KeyCode::KeyE => {
                self.held.up = down;
                self.interact_held = down;
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_interact_held(down);
                }
                if press {
                    self.interact = true;
                }
            }
            KeyCode::KeyQ => {
                self.held.down = down;
                if press {
                    self.ui_drop = true;
                    self.ui_skill_overview = true;
                }
            }
            KeyCode::KeyR if press => self.reload = true,
            KeyCode::KeyF if press => {
                self.phaselock = true;
                self.ui_inspect = true;
            }
            KeyCode::Digit1 if press => self.slot_select = Some(1),
            KeyCode::Digit2 if press => self.slot_select = Some(2),
            KeyCode::Digit3 if press => self.slot_select = Some(3),
            KeyCode::Digit4 if press => self.slot_select = Some(4),
            KeyCode::ShiftLeft | KeyCode::ShiftRight => {
                self.held.fast = down;
                if press {
                    self.crouch_toggled = false;
                    if let Some(bridge) = &self.action_bridge {
                        let _ = bridge.take_crouch_toggle_clear();
                        bridge.set_crouch_toggled(false);
                    }
                }
            }
            KeyCode::ControlLeft => {
                self.crouch_left_held = down && !self.wants_cursor_released();
                self.crouch_held = self.crouch_left_held || self.crouch_right_held;
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_crouch_held(self.crouch_held);
                }
            }
            KeyCode::ControlRight => {
                self.crouch_right_held = down && !self.wants_cursor_released();
                self.crouch_held = self.crouch_left_held || self.crouch_right_held;
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_crouch_held(self.crouch_held);
                }
            }
            KeyCode::Space if press => {
                self.jump = true;
                self.ui_skill_confirm = true;
                self.crouch_toggled = false;
                if let Some(bridge) = &self.action_bridge {
                    let _ = bridge.take_crouch_toggle_clear();
                    bridge.set_crouch_toggled(false);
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
        if !down {
            self.held.fire = false;
        } else if self.wants_cursor_released() {
            // Modal menu (Inventory / Vendor) is open: pointer clicks are routed to UI hit-testing, never weapon fire.
            self.held.fire = false;
            self.fire_press = false;
        } else if self.look && self.interactive {
            self.held.fire = true;
            self.fire_press = true;
        } else {
            self.click();
        }
    }

    /// The right mouse button: while grabbed (`self.look`), holding it engages Aim Down Sights (ADS, driving Dahl
    /// burst mode and tightened weapon bob; lane W2B). While ungrabbed (`!self.look`), holding it temporarily enables
    /// drag-look without needing cursor grab or confinement.
    pub fn right_button(&mut self, down: bool) {
        if !down {
            self.ads_held = false;
            if let Some(bridge) = &self.action_bridge {
                bridge.set_ads_held(false);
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
                self.ads_held = true;
                if let Some(bridge) = &self.action_bridge {
                    bridge.set_ads_held(true);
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

    /// The window lost focus: every key counts as released, a pending jump is dropped, the cursor is let go.
    pub fn focus_lost(&mut self) {
        self.held = PlayInput::default();
        self.jump = false;
        self.arrow_left = false;
        self.arrow_right = false;
        self.arrow_up = false;
        self.arrow_down = false;
        self.drag_look = false;
        self.ads_held = false;
        self.interact_held = false;
        self.crouch_left_held = false;
        self.crouch_right_held = false;
        self.crouch_held = false;
        self.crouch_toggled = false;
        self.grenade_throw = false;
        self.melee = false;
        if let Some(bridge) = &self.action_bridge {
            bridge.set_ads_held(false);
            bridge.set_interact_held(false);
            let _ = bridge.take_crouch_toggle_clear();
            bridge.set_crouch_held(false);
            bridge.set_crouch_toggled(false);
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
    /// temporary right-click drag-look.
    pub fn mouse_motion(&mut self, dx: f64, dy: f64) {
        if (!self.look && !self.drag_look) || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let clamp = |v: f64| v.clamp(-MAX_TURN_PER_FRAME, MAX_TURN_PER_FRAME);
        self.turn[0] = clamp(self.turn[0] + dx * TURN_PER_PIXEL);
        // Mouse down is positive; pitch up is positive.
        self.turn[1] = clamp(self.turn[1] - dy * TURN_PER_PIXEL);
    }

    /// This frame's message: the held keys, the presses since the last one, and the whole rotator units turned (the
    /// fraction stays for the next frame). Uses a nominal 1/60 s step for held arrow-key look; windowed callers with
    /// a measured frame duration should use [`Self::take_with_dt`].
    pub fn take(&mut self) -> PlayInput {
        self.take_with_dt(Duration::from_secs_f64(step_seconds()))
    }

    /// Like [`Self::take`], scaling held keyboard arrow-key look by the measured frame duration `dt` (clamped to
    /// `0.1 s` so a stall frame cannot spin the view).
    pub fn take_with_dt(&mut self, dt: Duration) -> PlayInput {
        if self.interactive && self.look {
            let secs = dt.as_secs_f64().clamp(0.0, MAX_KEY_TURN_DT_SECS);
            let yaw_axis = i32::from(self.arrow_right) - i32::from(self.arrow_left);
            let pitch_axis = i32::from(self.arrow_up) - i32::from(self.arrow_down);
            let clamp = |v: f64| v.clamp(-MAX_TURN_PER_FRAME, MAX_TURN_PER_FRAME);
            if yaw_axis != 0 {
                self.turn[0] = clamp(self.turn[0] + f64::from(yaw_axis) * KEY_TURN_PER_SECOND * secs);
            }
            if pitch_axis != 0 {
                self.turn[1] = clamp(self.turn[1] + f64::from(pitch_axis) * KEY_TURN_PER_SECOND * secs);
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
            if self.wants_cursor_released() {
                self.ads_held = false;
                self.drag_look = false;
                self.interact_held = false;
                self.crouch_left_held = false;
                self.crouch_right_held = false;
                self.crouch_held = false;
                self.crouch_toggled = false;
                self.grenade_throw = false;
                self.melee = false;
            }
            bridge.set_ads_held(self.ads_held);
            bridge.set_interact_held(self.interact_held);
            bridge.set_crouch_held(self.crouch_held);
            bridge.set_crouch_toggled(self.crouch_toggled);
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
            bridge.push(actions);
        }
        out.toggle_fly = std::mem::take(&mut self.toggle_fly);
        out.yaw = yaw;
        out.pitch = pitch;
        out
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

// ------------------------------------------------------------------------------------------------- simulation

