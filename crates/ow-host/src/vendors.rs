//! Owner: lane I2 (`lane/i2-sanctuary-loot-vendors`). Interactive Sanctuary vending machines (Marcus Munitions,
//! Ammo Dump, Dr. Zed's Meds, and Crazy Earl's Black Market) backed by `ow_mission::vendors` (`MapView::machines`,
//! `Markup::SANCTUARY_LIVE`, `shop_price`, `sell_price`, `capped_currency_amount`, `reset_interval_seconds`,
//! `tick_shop_reset`) and `ow_host::loadout` rolled weapons.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-08-13-sanctuary-chests-loot-and-vendors.md`.
//!
//! **Verification status:**
//! - Machine locations, shop kinds, and 20-minute `MinutesBetweenShopResets` come from installed Sanctuary package
//!   data (`ow_mission::vendors::MapView`, `docs/verification/VENDORS.md` §§1-2).
//! - Shop buy price formula `trunc(monetary_value * (item_level * 0.14 + 4.1))` is confirmed live on 79/79 rows in
//!   `VENDORS.md` §3 (`Markup::SANCTUARY_LIVE`).
//! - Non-weapon base monetary values (`1.12^level * base_cost * part_total`) and ammo pack amounts (`Pistol 54`,
//!   `SMG 72`, `AR 54`, `Shotgun 24`, `Sniper 18`, `Launcher 12`, `Grenades 3`) match package data confirmed on
//!   63/63 rows in `VENDORS.md` §6.
//! - Overlay layout, keyboard navigation (`W/S`, `Up/Down`, `Tab`, `A/D`, `Left/Right`, `Enter/E`, `Esc`),
//!   machine interaction AABB, stock restock roll order, sell refusal on last weapon, and Black Market SDU preview
//!   are clean-room host stand-ins (**UNVERIFIED** in the running game; `AGENTS.md` rule 7).

use ow_assets::movement::collide::CollisionWorld;
use ow_assets::movement::geom::V3;
use ow_core::num::{pow_f64, sqrt_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_mission::vendors::{
    Machine, MachineRead, MapView, Markup, ShopKind, ShopResetState, capped_currency_amount,
    reset_interval_seconds, sell_price, shop_price, tick_shop_reset,
};

use crate::doors::transform_aabb;
use crate::frame::{Placement as FramePlacement, rotator_axes};
use crate::inventory::{
    BackpackItem, GearSlotKind, InventoryAddResult, InventoryState, ItemMark, MAX_BACKPACK_CAPACITY,
    gear_item_from_vendor,
};
use crate::loadout::{LoadoutSlot, MAX_LOADOUT_SLOTS, WeaponFamily, rarity_color_for_band};
use crate::loot::{facing_toward, is_occluded_by_wall, ray_aabb_distance, read_pv_location, read_pv_rotation};
use crate::sim::WorldAudioCue;

#[cfg(test)]
mod tests;

/// Maximum interaction distance (uu), matching `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`).
pub const VENDOR_INTERACT_DISTANCE: f64 = PLAYER_INTERACTION_DISTANCE as f64;

/// Default Sanctuary shop reset interval in minutes (`GlobalsDefinition.MinutesBetweenShopResets`, `VENDORS.md` §2).
pub const DEFAULT_RESET_MINUTES: f32 = 20.0;

/// Default item level used when stocking Sanctuary machines (player arrival level 8; **UNVERIFIED** host choice).
pub const DEFAULT_VENDOR_LEVEL: i32 = 8;

/// Minimum cosine between camera forward and vector to vendor bounds for narrow-cone aim fallback (~20 deg).
const AIM_CONE_COS_MIN: f64 = 0.94;

/// Padding (uu) around vendor world AABBs for forgiving aim ray intersection.
const VENDOR_AIM_PAD: f64 = 12.0;

/// Local vending machine bounding box `(min, max)` in uu (**UNVERIFIED** host stand-in).
const VENDOR_LOCAL_MIN: [f32; 3] = [-46.0, -46.0, 0.0];
const VENDOR_LOCAL_MAX: [f32; 3] = [46.0, 46.0, 128.0];

/// Active tab inside the interactive vendor overlay.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorTab {
    Buy,
    Sell,
}

/// Currency type for a vendor stock row.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorCurrency {
    Credits,
    Eridium,
}

impl VendorCurrency {
    pub const fn symbol(self) -> &'static str {
        match self {
            VendorCurrency::Credits => "$",
            VendorCurrency::Eridium => "ERID ",
        }
    }
}

/// What a vendor stock item delivers when purchased.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum VendorItemKind {
    Weapon { slot: Box<LoadoutSlot> },
    Ammo { family: WeaponFamily, amount: i32 },
    Health { heal_fraction: f32 },
    Gear { category: String, description: String },
    BackpackSdu { extra_slots: usize, description: String },
    EridiumPreview { description: String },
}

/// One item offered on a vending machine's shelf (or as Item of the Day).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorStockItem {
    pub title: String,
    pub subtitle: String,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub item_level: i32,
    pub monetary_value: i32,
    pub price: i32,
    pub currency: VendorCurrency,
    pub featured: bool,
    pub infinite_stock: bool,
    pub sold_out: bool,
    pub kind: VendorItemKind,
}

/// One placed Sanctuary vending machine tracked by [`VendorsState`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorMachine {
    pub id: String,
    pub point: String,
    pub kind: ShopKind,
    pub display_name: String,
    pub location: [f32; 3],
    pub rotation: Rotator,
    pub world_min: [f32; 3],
    pub world_max: [f32; 3],
    pub stock: Vec<VendorStockItem>,
    pub restock_count: u32,
}

impl VendorMachine {
    pub fn prompt_text(&self) -> String {
        format!("[E] {}", self.display_name)
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            ShopKind::Weapons => "WEAPONS",
            ShopKind::Items => "AMMO & GRENADES",
            ShopKind::Health => "HEALTH & SHIELDS",
            ShopKind::BlackMarket => "BLACK MARKET (ERIDIUM)",
            _ => "VENDING MACHINE",
        }
    }
}

/// Plain-data row rendered in the vendor overlay (`Snapshot::vendor_ui`, strictly `Send`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorRowView {
    pub title: String,
    pub subtitle: String,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub price: i32,
    pub currency_symbol: String,
    pub featured: bool,
    pub sold_out: bool,
    pub affordable: bool,
}

/// Plain-data view of the open vendor overlay sent over [`crate::sim::Snapshot::vendor_ui`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorOverlayView {
    pub vendor_name: String,
    pub shop_kind_label: String,
    pub tab: VendorTab,
    pub selected_index: usize,
    pub player_money: u32,
    pub countdown_text: String,
    pub featured: Option<VendorRowView>,
    pub rows: Vec<VendorRowView>,
    pub toast: Option<String>,
    pub toast_is_error: bool,
}

/// Player context passed into vendor buy/sell confirmation so transactions validate live wallet, Eridium, ammo,
/// health, Maya's 4-slot loadout, and backpack inventory cleanly.
pub struct VendorTransactionContext<'a> {
    pub player_money: &'a mut u32,
    pub player_eridium: &'a mut u32,
    pub player_health: &'a mut f32,
    pub player_max_health: f32,
    pub ammo_reserves: &'a mut [i32; 6],
    pub ammo_caps: &'a [i32; 6],
    pub loadout: Option<&'a mut crate::loadout::PlayLoadout>,
    pub inventory: Option<&'a mut InventoryState>,
}

/// Outcome of confirming a buy or sell action inside the open vendor overlay.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VendorConfirmOutcome {
    pub audio_cue: WorldAudioCue,
    pub toast: String,
    pub succeeded: bool,
    /// True when Maya's 4-slot loadout changed (bought weapon equipped or weapon sold) and 3D visuals must sync.
    pub loadout_changed: bool,
    /// Optional newly equipped active weapon family when ammo/weapon changed.
    pub ammo_family_refilled: Option<WeaponFamily>,
    /// True when player health was restored.
    pub health_changed: bool,
}

/// Interactive Sanctuary vending machine controller owned by [`crate::play::PlayWorld`].
#[derive(Debug, Clone)]
pub struct VendorsState {
    machines: Vec<VendorMachine>,
    weapon_pool: Vec<LoadoutSlot>,
    minutes_between_resets: f32,
    reset_state: ShopResetState,
    item_level: i32,
    aimed: Option<usize>,
    active_prompt: Option<String>,
    open_machine: Option<usize>,
    tab: VendorTab,
    selected_index: usize,
    toast: Option<(String, bool, f32)>,
}

impl Default for VendorsState {
    fn default() -> Self {
        Self::empty()
    }
}

impl VendorsState {
    pub fn empty() -> Self {
        Self {
            machines: Vec::new(),
            weapon_pool: Vec::new(),
            minutes_between_resets: DEFAULT_RESET_MINUTES,
            reset_state: ShopResetState::new(DEFAULT_RESET_MINUTES),
            item_level: DEFAULT_VENDOR_LEVEL,
            aimed: None,
            active_prompt: None,
            open_machine: None,
            tab: VendorTab::Buy,
            selected_index: 0,
            toast: None,
        }
    }

    /// Loads every vending machine from `map_view.machines()` (`ow_mission::vendors::MapView`), reads
    /// `MinutesBetweenShopResets`, and rolls initial BL2 stock for each machine using `Markup::SANCTUARY_LIVE`
    /// and rolled BL2 weapons from `weapon_pool`.
    pub fn from_map_view(map_view: &MapView, item_level: i32, weapon_pool: Vec<LoadoutSlot>) -> Self {
        let minutes = map_view
            .minutes_between_resets()
            .ok()
            .filter(|m| m.is_finite() && *m > 0.0)
            .map(|m| m as f32)
            .unwrap_or(DEFAULT_RESET_MINUTES);
        let level = item_level.clamp(1, 80);
        let mut machines = Vec::new();
        for (lvl_idx, mread) in map_view.machines() {
            let MachineRead::Machine(m) = mread else {
                continue;
            };
            let Some(lvl) = map_view.levels.get(lvl_idx) else {
                continue;
            };
            let Ok(Some(pv)) = lvl.props(&m.point) else {
                continue;
            };
            let Some(location) = read_pv_location(&pv) else {
                continue;
            };
            let rotation = read_pv_rotation(&pv);
            let machine = build_vendor_machine(&m, location, rotation, level, 0, &weapon_pool);
            machines.push(machine);
        }
        Self {
            machines,
            weapon_pool,
            minutes_between_resets: minutes,
            reset_state: ShopResetState::new(minutes),
            item_level: level,
            aimed: None,
            active_prompt: None,
            open_machine: None,
            tab: VendorTab::Buy,
            selected_index: 0,
            toast: None,
        }
    }

    /// Constructs a vendor state directly from caller-supplied machines (for deterministic synthetic tests).
    pub fn from_machines(
        machines: Vec<VendorMachine>,
        minutes_between_resets: f32,
        item_level: i32,
        weapon_pool: Vec<LoadoutSlot>,
    ) -> Self {
        let minutes = if minutes_between_resets.is_finite() && minutes_between_resets > 0.0 {
            minutes_between_resets
        } else {
            DEFAULT_RESET_MINUTES
        };
        Self {
            machines,
            weapon_pool,
            minutes_between_resets: minutes,
            reset_state: ShopResetState::new(minutes),
            item_level: item_level.clamp(1, 80),
            aimed: None,
            active_prompt: None,
            open_machine: None,
            tab: VendorTab::Buy,
            selected_index: 0,
            toast: None,
        }
    }

    pub fn len(&self) -> usize {
        self.machines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.machines.is_empty()
    }

    pub fn machines(&self) -> &[VendorMachine] {
        &self.machines
    }

    pub fn aimed_index(&self) -> Option<usize> {
        self.aimed
    }

    pub fn active_prompt(&self) -> Option<&str> {
        self.active_prompt.as_deref()
    }

    pub fn is_open(&self) -> bool {
        self.open_machine.is_some()
    }

    pub fn open_machine_index(&self) -> Option<usize> {
        self.open_machine
    }

    pub fn tab(&self) -> VendorTab {
        self.tab
    }

    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    pub fn seconds_until_reset(&self) -> f32 {
        self.reset_state.seconds_until_reset
    }

    pub fn reset_interval_seconds(&self) -> f32 {
        reset_interval_seconds(self.minutes_between_resets)
    }

    /// Updates wall-occluded aim targeting within [`VENDOR_INTERACT_DISTANCE`] (`350 uu`), returning the aimed
    /// machine index and `[E] <Vendor Name>` prompt.
    pub fn update_aim(
        &mut self,
        world: &CollisionWorld,
        eye: V3,
        rotation: Rotator,
    ) -> Option<(usize, String)> {
        if self.machines.is_empty() || !eye.iter().all(|c| c.is_finite()) {
            self.aimed = None;
            self.active_prompt = None;
            return None;
        }
        let [fwd, _, _] = rotator_axes(rotation);
        let mut best_ray: Option<(f64, usize)> = None;
        let mut best_cone: Option<(f64, usize)> = None;

        for (idx, m) in self.machines.iter().enumerate() {
            let min_b = [
                f64::from(m.world_min[0].min(m.world_max[0])),
                f64::from(m.world_min[1].min(m.world_max[1])),
                f64::from(m.world_min[2].min(m.world_max[2])),
            ];
            let max_b = [
                f64::from(m.world_min[0].max(m.world_max[0])),
                f64::from(m.world_min[1].max(m.world_max[1])),
                f64::from(m.world_min[2].max(m.world_max[2])),
            ];
            let lo = [
                min_b[0] - VENDOR_AIM_PAD,
                min_b[1] - VENDOR_AIM_PAD,
                min_b[2] - VENDOR_AIM_PAD,
            ];
            let hi = [
                max_b[0] + VENDOR_AIM_PAD,
                max_b[1] + VENDOR_AIM_PAD,
                max_b[2] + VENDOR_AIM_PAD,
            ];
            let center = [
                0.5 * (min_b[0] + max_b[0]),
                0.5 * (min_b[1] + max_b[1]),
                0.5 * (min_b[2] + max_b[2]),
            ];

            if let Some(dist) = ray_aabb_distance(eye, fwd, lo, hi, VENDOR_INTERACT_DISTANCE) {
                let inside_ok = if dist <= 1e-4 {
                    facing_toward(eye, fwd, center)
                } else {
                    true
                };
                if inside_ok {
                    let target_pt = if dist > 1e-4 {
                        [eye[0] + fwd[0] * dist, eye[1] + fwd[1] * dist, eye[2] + fwd[2] * dist]
                    } else {
                        center
                    };
                    if !is_occluded_by_wall(world, eye, target_pt, None)
                        && best_ray.is_none_or(|(best_d, _)| dist < best_d)
                    {
                        best_ray = Some((dist, idx));
                    }
                    continue;
                }
            }

            let closest = [
                eye[0].clamp(min_b[0], max_b[0]),
                eye[1].clamp(min_b[1], max_b[1]),
                eye[2].clamp(min_b[2], max_b[2]),
            ];
            let dx = closest[0] - eye[0];
            let dy = closest[1] - eye[1];
            let dz = closest[2] - eye[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq <= VENDOR_INTERACT_DISTANCE * VENDOR_INTERACT_DISTANCE && dist_sq > 1e-6 {
                let dist = sqrt_f64(dist_sq);
                let cos_angle = (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist;
                if cos_angle >= AIM_CONE_COS_MIN
                    && !is_occluded_by_wall(world, eye, closest, None)
                    && best_cone.is_none_or(|(best_d, _)| dist < best_d)
                {
                    best_cone = Some((dist, idx));
                }
            }
        }

        let winner = best_ray.or(best_cone).map(|(_, idx)| idx);
        self.aimed = winner;
        self.active_prompt = winner.map(|idx| self.machines[idx].prompt_text());
        winner.map(|idx| (idx, self.machines[idx].prompt_text()))
    }

    /// Opens the currently aimed vending machine overlay, resetting cursor & tab to BUY.
    pub fn open_aimed(&mut self) -> Option<WorldAudioCue> {
        let idx = self.aimed?;
        self.open_index(idx)
    }

    /// Opens vending machine `idx`.
    pub fn open_index(&mut self, idx: usize) -> Option<WorldAudioCue> {
        if idx >= self.machines.len() {
            return None;
        }
        self.open_machine = Some(idx);
        self.tab = VendorTab::Buy;
        self.selected_index = 0;
        self.toast = None;
        Some(WorldAudioCue::VendorOpen)
    }

    /// Closes the open vending machine overlay.
    pub fn close(&mut self) -> Option<WorldAudioCue> {
        if self.open_machine.take().is_some() {
            self.toast = None;
            Some(WorldAudioCue::VendorClose)
        } else {
            None
        }
    }

    /// Toggles between BUY and SELL tabs while the overlay is open, resetting cursor to row 0.
    pub fn toggle_tab(&mut self) {
        if !self.is_open() {
            return;
        }
        self.tab = match self.tab {
            VendorTab::Buy => VendorTab::Sell,
            VendorTab::Sell => VendorTab::Buy,
        };
        self.selected_index = 0;
    }

    /// Moves the selection cursor by `delta` (`-1` up, `+1` down) with wrap-around across active tab rows.
    pub fn move_selection(&mut self, delta: i32, loadout_len: usize) {
        let count = self.active_row_count(loadout_len);
        if count == 0 || delta == 0 {
            self.selected_index = 0;
            return;
        }
        let n = count as i64;
        let next = (self.selected_index as i64 + i64::from(delta)).rem_euclid(n) as usize;
        self.selected_index = next;
    }

    fn active_row_count(&self, loadout_len: usize) -> usize {
        let Some(idx) = self.open_machine else {
            return 0;
        };
        match self.tab {
            VendorTab::Buy => self.machines.get(idx).map_or(0, |m| m.stock.len()),
            VendorTab::Sell => loadout_len,
        }
    }

    /// Confirms the selected BUY or SELL action, mutating wallet, ammo, health, or Maya's 4-slot loadout.
    pub fn confirm(&mut self, ctx: &mut VendorTransactionContext<'_>) -> Option<VendorConfirmOutcome> {
        let m_idx = self.open_machine?;
        if m_idx >= self.machines.len() {
            return None;
        }
        match self.tab {
            VendorTab::Buy => self.confirm_buy(m_idx, ctx),
            VendorTab::Sell => self.confirm_sell(ctx),
        }
    }

    fn confirm_buy(
        &mut self,
        m_idx: usize,
        ctx: &mut VendorTransactionContext<'_>,
    ) -> Option<VendorConfirmOutcome> {
        let machine = self.machines.get_mut(m_idx)?;
        if machine.stock.is_empty() {
            return None;
        }
        let idx = self.selected_index.min(machine.stock.len() - 1);
        let item = &mut machine.stock[idx];

        if item.sold_out {
            let msg = "SOLD OUT".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        if let VendorItemKind::EridiumPreview { .. } = &item.kind {
            let msg = "NEED ERIDIUM (SDU PREVIEW)".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        if let VendorItemKind::BackpackSdu { extra_slots, .. } = &item.kind {
            let cost = u32::try_from(item.price.max(0)).unwrap_or(u32::MAX);
            let Some(inv) = ctx.inventory.as_mut() else {
                let msg = "INVENTORY UNAVAILABLE".to_string();
                self.set_toast(&msg, true);
                return Some(VendorConfirmOutcome {
                    audio_cue: WorldAudioCue::VendorDenied,
                    toast: msg,
                    succeeded: false,
                    loadout_changed: false,
                    ammo_family_refilled: None,
                    health_changed: false,
                });
            };
            if inv.capacity() >= MAX_BACKPACK_CAPACITY {
                item.sold_out = true;
                let msg = "MAX BACKPACK CAPACITY".to_string();
                self.set_toast(&msg, true);
                return Some(VendorConfirmOutcome {
                    audio_cue: WorldAudioCue::VendorDenied,
                    toast: msg,
                    succeeded: false,
                    loadout_changed: false,
                    ammo_family_refilled: None,
                    health_changed: false,
                });
            }
            if *ctx.player_eridium < cost {
                let msg = "INSUFFICIENT ERIDIUM".to_string();
                self.set_toast(&msg, true);
                return Some(VendorConfirmOutcome {
                    audio_cue: WorldAudioCue::VendorDenied,
                    toast: msg,
                    succeeded: false,
                    loadout_changed: false,
                    ammo_family_refilled: None,
                    health_changed: false,
                });
            }
            *ctx.player_eridium -= cost;
            let gained = inv.upgrade_capacity(*extra_slots);
            let new_cap = inv.capacity();
            if new_cap >= MAX_BACKPACK_CAPACITY {
                item.sold_out = true;
            }
            let msg = format!("BACKPACK UPGRADED +{gained} (CAP {new_cap})");
            self.set_toast(&msg, false);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorBuy,
                toast: msg,
                succeeded: true,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        // Pre-validate item-specific constraints (ammo full, health full, backpack full) before taking funds.
        match &item.kind {
            VendorItemKind::Ammo { family, .. } => {
                let fi = family_index(*family);
                if ctx.ammo_reserves[fi] >= ctx.ammo_caps[fi] {
                    let msg = "AMMO FULL".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
            }
            VendorItemKind::Health { .. } => {
                if *ctx.player_health >= ctx.player_max_health - 0.5 {
                    let msg = "HEALTH FULL".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
            }
            VendorItemKind::Weapon { .. } => {
                if let Some(inv) = ctx.inventory.as_ref() {
                    let lo_len = ctx.loadout.as_ref().map_or(0, |lo| lo.slots.len());
                    if lo_len >= MAX_LOADOUT_SLOTS && inv.is_full() {
                        let msg = "BACKPACK FULL".to_string();
                        self.set_toast(&msg, true);
                        return Some(VendorConfirmOutcome {
                            audio_cue: WorldAudioCue::VendorDenied,
                            toast: msg,
                            succeeded: false,
                            loadout_changed: false,
                            ammo_family_refilled: None,
                            health_changed: false,
                        });
                    }
                }
            }
            VendorItemKind::Gear { category, .. } => {
                if let Some(inv) = ctx.inventory.as_ref()
                    && GearSlotKind::from_category_hint(category).is_some()
                    && inv.is_full()
                {
                    let msg = "BACKPACK FULL".to_string();
                    self.set_toast(&msg, true);
                    return Some(VendorConfirmOutcome {
                        audio_cue: WorldAudioCue::VendorDenied,
                        toast: msg,
                        succeeded: false,
                        loadout_changed: false,
                        ammo_family_refilled: None,
                        health_changed: false,
                    });
                }
            }
            _ => {}
        }

        let price_u32 = u32::try_from(item.price.max(0)).unwrap_or(u32::MAX);
        if *ctx.player_money < price_u32 {
            let msg = "INSUFFICIENT FUNDS".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        // Deduct funds and deliver the item!
        *ctx.player_money -= price_u32;
        let title = item.title.clone();
        let rarity_name = item.rarity_name.clone();
        let item_level = u32::try_from(item.item_level.max(1)).unwrap_or(1);
        let monetary_value = item.monetary_value;
        let mut loadout_changed = false;
        let mut ammo_family_refilled = None;
        let mut health_changed = false;
        let msg = match &item.kind {
            VendorItemKind::Ammo { family, amount } => {
                let fi = family_index(*family);
                ctx.ammo_reserves[fi] = ctx.ammo_reserves[fi].saturating_add(*amount).min(ctx.ammo_caps[fi]);
                ammo_family_refilled = Some(*family);
                format!("BOUGHT {title}")
            }
            VendorItemKind::Health { heal_fraction } => {
                let heal = (ctx.player_max_health * (*heal_fraction).clamp(0.05, 1.0)).max(1.0);
                *ctx.player_health = (*ctx.player_health + heal).min(ctx.player_max_health);
                health_changed = true;
                format!("HEALED +{} HP", heal.round() as i32)
            }
            VendorItemKind::Weapon { slot } => {
                let purchased = (**slot).clone();
                let delivered_to_backpack = if let Some(inv) = ctx.inventory.as_mut() {
                    if let Some(lo) = ctx.loadout.as_mut() {
                        if lo.slots.len() < MAX_LOADOUT_SLOTS {
                            let new_idx = lo.slots.len();
                            lo.slots.push(purchased);
                            lo.select_slot(new_idx);
                            loadout_changed = true;
                            false
                        } else {
                            // All 4 weapon slots occupied -> store in backpack without overwriting active gun!
                            let id = inv.alloc_id();
                            inv.backpack.push(BackpackItem::Weapon {
                                id,
                                slot: Box::new(purchased),
                                mark: ItemMark::None,
                            });
                            true
                        }
                    } else {
                        let mut temp_lo = None;
                        match inv.add_weapon(purchased, &mut temp_lo) {
                            Ok(InventoryAddResult::Backpack { .. }) => true,
                            _ => false,
                        }
                    }
                } else {
                    if let Some(loadout) = ctx.loadout.as_mut() {
                        if loadout.slots.len() < MAX_LOADOUT_SLOTS {
                            loadout.slots.push(purchased);
                            let new_idx = loadout.slots.len() - 1;
                            loadout.select_slot(new_idx);
                        } else {
                            let active = loadout.active_index().min(loadout.slots.len() - 1);
                            loadout.slots[active] = purchased;
                        }
                        loadout_changed = true;
                    }
                    false
                };
                if !item.infinite_stock {
                    item.sold_out = true;
                }
                if delivered_to_backpack {
                    format!("ADDED TO BACKPACK: {title}")
                } else {
                    format!("EQUIPPED {title}")
                }
            }
            VendorItemKind::Gear { category, description } => {
                let stored = if let Some(inv) = ctx.inventory.as_mut()
                    && let Some(slot_kind) = GearSlotKind::from_category_hint(category)
                {
                    let id = inv.alloc_id();
                    let gear = gear_item_from_vendor(
                        id,
                        slot_kind,
                        &title,
                        &rarity_name,
                        item_level,
                        monetary_value,
                        description,
                    );
                    inv.add_gear_to_backpack(gear).is_ok()
                } else {
                    false
                };
                if !item.infinite_stock {
                    item.sold_out = true;
                }
                if stored {
                    format!("ADDED TO BACKPACK: {title}")
                } else {
                    format!("BOUGHT {title}")
                }
            }
            VendorItemKind::BackpackSdu { .. } | VendorItemKind::EridiumPreview { .. } => unreachable!(),
        };

        self.set_toast(&msg, false);
        Some(VendorConfirmOutcome {
            audio_cue: WorldAudioCue::VendorBuy,
            toast: msg,
            succeeded: true,
            loadout_changed,
            ammo_family_refilled,
            health_changed,
        })
    }

    fn confirm_sell(&mut self, ctx: &mut VendorTransactionContext<'_>) -> Option<VendorConfirmOutcome> {
        let bp_len = ctx.inventory.as_ref().map_or(0, |inv| inv.backpack.len());
        let lo_len = ctx.loadout.as_ref().map_or(0, |lo| lo.slots.len());
        let total_rows = bp_len + lo_len;
        if total_rows == 0 {
            let msg = "NO ITEMS TO SELL".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        let idx = self.selected_index.min(total_rows - 1);
        if idx < bp_len {
            let inv = ctx.inventory.as_mut()?;
            let removed = inv.remove_backpack_at(idx)?;
            let payout = sell_price(removed.monetary_value().max(1), removed.level() as i32).unwrap_or(1);
            let new_money = capped_currency_amount(0, (*ctx.player_money as i32).saturating_add(payout));
            *ctx.player_money = u32::try_from(new_money.max(0)).unwrap_or(*ctx.player_money);
            let remaining = inv.backpack.len() + lo_len;
            if self.selected_index >= remaining {
                self.selected_index = remaining.saturating_sub(1);
            }
            let msg = format!("SOLD {} (+${payout})", removed.title());
            self.set_toast(&msg, false);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorSell,
                toast: msg,
                succeeded: true,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }

        let eq_idx = idx - bp_len;
        let Some(loadout) = ctx.loadout.as_mut() else {
            let msg = "NO WEAPONS TO SELL".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        };
        if loadout.slots.len() <= 1 {
            let msg = "CANNOT SELL LAST WEAPON".to_string();
            self.set_toast(&msg, true);
            return Some(VendorConfirmOutcome {
                audio_cue: WorldAudioCue::VendorDenied,
                toast: msg,
                succeeded: false,
                loadout_changed: false,
                ammo_family_refilled: None,
                health_changed: false,
            });
        }
        let eq_clamped = eq_idx.min(loadout.slots.len() - 1);
        let removed = loadout.slots.remove(eq_clamped);
        if let Some(inv) = ctx.inventory.as_mut() {
            inv.remove_equipped_weapon_mark(eq_clamped);
        }
        if eq_clamped < loadout.active {
            loadout.active = loadout.active.saturating_sub(1);
        } else if loadout.active >= loadout.slots.len() {
            loadout.active = loadout.slots.len().saturating_sub(1);
        }
        let payout = sell_price(removed.monetary_value.max(1), removed.level as i32).unwrap_or(1);
        let new_money = capped_currency_amount(0, (*ctx.player_money as i32).saturating_add(payout));
        *ctx.player_money = u32::try_from(new_money.max(0)).unwrap_or(*ctx.player_money);
        let remaining = bp_len + loadout.slots.len();
        if self.selected_index >= remaining {
            self.selected_index = remaining.saturating_sub(1);
        }
        let msg = format!("SOLD {} (+${payout})", removed.formatted_title());
        self.set_toast(&msg, false);
        Some(VendorConfirmOutcome {
            audio_cue: WorldAudioCue::VendorSell,
            toast: msg,
            succeeded: true,
            loadout_changed: true,
            ammo_family_refilled: None,
            health_changed: false,
        })
    }

    fn set_toast(&mut self, message: &str, is_error: bool) {
        self.toast = Some((message.to_string(), is_error, 3.0));
    }

    /// Ticks the 20-minute shop restock countdown (`ow_mission::vendors::tick_shop_reset`) and toast timer.
    /// Restocks every machine cleanly when the timer expires (deferred while the player is actively shopping).
    pub fn step(&mut self, dt: f32) -> bool {
        if !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        if let Some((_, _, rem)) = self.toast.as_mut() {
            *rem -= dt;
            if *rem <= 0.0 {
                self.toast = None;
            }
        }
        if self.machines.is_empty() {
            return false;
        }
        let Ok(tick) = tick_shop_reset(
            self.reset_state,
            1.0,
            dt,
            self.minutes_between_resets,
            self.is_open(),
        ) else {
            return false;
        };
        self.reset_state = tick.state;
        if tick.reset_fired {
            let level = self.item_level;
            for (i, m) in self.machines.iter_mut().enumerate() {
                m.restock_count = m.restock_count.saturating_add(1);
                m.stock = roll_stock_for_kind(m.kind, level, m.restock_count.wrapping_add(i as u32), &self.weapon_pool);
            }
            return true;
        }
        false
    }

    /// Builds the `Send` [`VendorOverlayView`] snapshot for [`crate::overlay::rects_vendor_overlay`], or `None` when
    /// no vendor menu is open.
    pub fn overlay_view(
        &self,
        player_money: u32,
        loadout: Option<&crate::loadout::PlayLoadout>,
    ) -> Option<VendorOverlayView> {
        self.overlay_view_with_inventory(player_money, 0, loadout, None)
    }

    /// Builds [`VendorOverlayView`] including Eridium affordability for Backpack SDUs and Backpack + Equipped rows
    /// on the SELL tab.
    pub fn overlay_view_with_inventory(
        &self,
        player_money: u32,
        player_eridium: u32,
        loadout: Option<&crate::loadout::PlayLoadout>,
        inventory: Option<&InventoryState>,
    ) -> Option<VendorOverlayView> {
        let m_idx = self.open_machine?;
        let machine = self.machines.get(m_idx)?;
        let countdown_text = format_countdown_mm_ss(self.reset_state.seconds_until_reset);
        let (rows, featured) = match self.tab {
            VendorTab::Buy => {
                let mut featured_row = None;
                let mut list = Vec::with_capacity(machine.stock.len());
                for item in &machine.stock {
                    let affordable = match (&item.kind, item.currency) {
                        (VendorItemKind::BackpackSdu { .. }, VendorCurrency::Eridium) => {
                            !item.sold_out
                                && inventory.is_some_and(|inv| inv.capacity() < MAX_BACKPACK_CAPACITY)
                                && i64::from(player_eridium) >= i64::from(item.price.max(0))
                        }
                        (_, VendorCurrency::Credits) => {
                            i64::from(player_money) >= i64::from(item.price.max(0))
                        }
                        (_, VendorCurrency::Eridium) => false,
                    };
                    let row = VendorRowView {
                        title: item.title.clone(),
                        subtitle: item.subtitle.clone(),
                        rarity_name: item.rarity_name.clone(),
                        rarity_color: item.rarity_color,
                        price: item.price,
                        currency_symbol: item.currency.symbol().to_string(),
                        featured: item.featured,
                        sold_out: item.sold_out,
                        affordable,
                    };
                    if item.featured && featured_row.is_none() {
                        featured_row = Some(row.clone());
                    }
                    list.push(row);
                }
                (list, featured_row)
            }
            VendorTab::Sell => {
                let mut list: Vec<VendorRowView> = Vec::new();
                if let Some(inv) = inventory {
                    for item in &inv.backpack {
                        let val = sell_price(item.monetary_value().max(1), item.level() as i32).unwrap_or(1);
                        let tag = match item.mark() {
                            ItemMark::Junk => "[BP/JUNK]",
                            ItemMark::Favorite => "[BP/FAV]",
                            ItemMark::None => "[BP]",
                        };
                        list.push(VendorRowView {
                            title: format!("{tag} {}", item.title()),
                            subtitle: format!("LV {} {} {}", item.level(), item.manufacturer(), item.category_label()),
                            rarity_name: item.rarity_name().to_string(),
                            rarity_color: item.rarity_color(),
                            price: val,
                            currency_symbol: "$".to_string(),
                            featured: false,
                            sold_out: false,
                            affordable: true,
                        });
                    }
                }
                if let Some(lo) = loadout {
                    for (i, s) in lo.slots.iter().enumerate() {
                        let val = sell_price(s.monetary_value.max(1), s.level as i32).unwrap_or(1);
                        list.push(VendorRowView {
                            title: format!("[{}] {}", i + 1, s.formatted_title()),
                            subtitle: format!("LV {} {} {}", s.level, s.manufacturer, s.weapon_type.label()),
                            rarity_name: s.rarity_name.clone(),
                            rarity_color: s.rarity_color,
                            price: val,
                            currency_symbol: "$".to_string(),
                            featured: false,
                            sold_out: false,
                            affordable: true,
                        });
                    }
                }
                (list, None)
            }
        };
        let selected_index = if rows.is_empty() {
            0
        } else {
            self.selected_index.min(rows.len() - 1)
        };
        Some(VendorOverlayView {
            vendor_name: machine.display_name.clone(),
            shop_kind_label: machine.kind_label().to_string(),
            tab: self.tab,
            selected_index,
            player_money,
            countdown_text,
            featured,
            rows,
            toast: self.toast.as_ref().map(|(msg, _, _)| msg.clone()),
            toast_is_error: self.toast.as_ref().is_some_and(|(_, err, _)| *err),
        })
    }
}

/// Maps a [`WeaponFamily`] to its fixed index (`0..6`) in host reserve ammo arrays.
pub const fn family_index(family: WeaponFamily) -> usize {
    match family {
        WeaponFamily::Pistol => 0,
        WeaponFamily::Smg => 1,
        WeaponFamily::AssaultRifle => 2,
        WeaponFamily::Shotgun => 3,
        WeaponFamily::SniperRifle => 4,
        WeaponFamily::Launcher => 5,
    }
}

/// Formats seconds remaining until shop restock as `MM:SS`.
pub fn format_countdown_mm_ss(seconds: f32) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        trunc_i32_f64(f64::from(seconds))
    } else {
        0
    };
    let mins = total / 60;
    let secs = total % 60;
    format!("{mins:02}:{secs:02}")
}

/// Computes the exact BL2 non-weapon item `MonetaryValue` (`VENDORS.md` §6: `trunc(part_total * 1.12^level * base_cost)`).
pub fn bl2_non_weapon_monetary_value(level: i32, base_cost: f64, part_total: f64) -> i32 {
    let lvl = f64::from(level.clamp(1, 80));
    let val = trunc_i32_f64(part_total * pow_f64(1.12, lvl) * base_cost);
    val.max(1)
}

/// Computes the exact BL2 Sanctuary shop buy price (`VENDORS.md` §3: `trunc(monetary_value * (level * 0.14 + 4.1))`,
/// capped at `99_999_999` Credits).
pub fn bl2_sanctuary_buy_price(monetary_value: i32, item_level: i32) -> i32 {
    let factor = Markup::SANCTUARY_LIVE.at(item_level.clamp(1, 80));
    let raw = shop_price(monetary_value.max(1), factor).unwrap_or(monetary_value.max(1));
    capped_currency_amount(0, raw).max(1)
}

/// Human-readable Sanctuary vending machine name for each [`ShopKind`].
pub const fn vendor_display_name(kind: ShopKind) -> &'static str {
    match kind {
        ShopKind::Weapons => "Marcus Munitions",
        ShopKind::Items => "Ammo Dump",
        ShopKind::Health => "Dr. Zed's Meds",
        ShopKind::BlackMarket => "Crazy Earl's Black Market",
        _ => "Vending Machine",
    }
}

fn build_vendor_machine(
    machine: &Machine,
    location: [f32; 3],
    rotation: Rotator,
    item_level: i32,
    restock_seed: u32,
    weapon_pool: &[LoadoutSlot],
) -> VendorMachine {
    let affine = FramePlacement::new(location, rotation, 1.0, [1.0; 3])
        .affine()
        .unwrap_or(crate::frame::Affine::IDENTITY);
    let (world_min, world_max) = transform_aabb(VENDOR_LOCAL_MIN, VENDOR_LOCAL_MAX, &affine);
    let id_seed = hash_u32(&machine.id).wrapping_add(restock_seed);
    let stock = roll_stock_for_kind(machine.kind, item_level, id_seed, weapon_pool);
    VendorMachine {
        id: machine.id.clone(),
        point: machine.point.clone(),
        kind: machine.kind,
        display_name: vendor_display_name(machine.kind).to_string(),
        location,
        rotation,
        world_min,
        world_max,
        stock,
        restock_count: 0,
    }
}

/// Rolls authentic BL2 shelf + Item of the Day stock for one machine kind using `Markup::SANCTUARY_LIVE` and
/// `VENDORS.md` §§2, 3, 6 formulas (**UNVERIFIED** roll order).
pub fn roll_stock_for_kind(
    kind: ShopKind,
    item_level: i32,
    seed: u32,
    weapon_pool: &[LoadoutSlot],
) -> Vec<VendorStockItem> {
    let lvl = item_level.clamp(1, 80);
    match kind {
        ShopKind::Weapons => {
            let mut stock = Vec::new();
            let count = 8usize.min(weapon_pool.len());
            if count > 0 {
                let start = (seed as usize) % weapon_pool.len();
                for i in 0..count {
                    let slot = weapon_pool[(start + i) % weapon_pool.len()].clone();
                    let w_lvl = i32::try_from(slot.level).unwrap_or(lvl).clamp(1, 80);
                    let mv = slot.monetary_value.max(1);
                    let price = bl2_sanctuary_buy_price(mv, w_lvl);
                    let dmg = slot.stats.damage.round() as i32;
                    let clip = slot.stats.clip_size.unwrap_or(0);
                    stock.push(VendorStockItem {
                        title: slot.formatted_title(),
                        subtitle: format!(
                            "LV {} {} {} | DMG {} MAG {}",
                            slot.level,
                            slot.manufacturer,
                            slot.weapon_type.label(),
                            dmg,
                            clip
                        ),
                        rarity_name: slot.rarity_name.clone(),
                        rarity_color: slot.rarity_color,
                        item_level: w_lvl,
                        monetary_value: mv,
                        price,
                        currency: VendorCurrency::Credits,
                        featured: i == 0,
                        infinite_stock: false,
                        sold_out: false,
                        kind: VendorItemKind::Weapon { slot: Box::new(slot) },
                    });
                }
            }
            stock
        }
        ShopKind::Items => {
            let mut stock = Vec::new();
            // Item of the Day: Uncommon Grenade Mod (VENDORS.md §6: base_cost 25, part_total 1.536).
            let gm_mv = bl2_non_weapon_monetary_value(lvl, 25.0, 1.536);
            stock.push(VendorStockItem {
                title: "Lobbed Explosive Grenade".to_string(),
                subtitle: format!("LV {lvl} GRENADE MOD | ITEM OF THE DAY"),
                rarity_name: "Uncommon".to_string(),
                rarity_color: rarity_color_for_band("Uncommon"),
                item_level: lvl,
                monetary_value: gm_mv,
                price: bl2_sanctuary_buy_price(gm_mv, lvl),
                currency: VendorCurrency::Credits,
                featured: true,
                infinite_stock: false,
                sold_out: false,
                kind: VendorItemKind::Gear {
                    category: "Grenade Mod".to_string(),
                    description: "Standard explosive grenade mod".to_string(),
                },
            });
            // Exact BL2 shop ammo rows (VENDORS.md §6: Pistol 54, SMG 72, AR 54, Shotgun 24, Sniper 18, Launcher 12).
            let ammo_rows: [(WeaponFamily, &str, i32, f64); 6] = [
                (WeaponFamily::Pistol, "Pistol Ammo", 54, 0.9),
                (WeaponFamily::Smg, "SMG Ammo", 72, 0.9),
                (WeaponFamily::AssaultRifle, "Assault Rifle Ammo", 54, 0.9),
                (WeaponFamily::Shotgun, "Shotgun Shells", 24, 0.9),
                (WeaponFamily::SniperRifle, "Sniper Ammo", 18, 0.9),
                (WeaponFamily::Launcher, "Rocket Ammo", 12, 10.0),
            ];
            for (family, name, amount, base_cost) in ammo_rows {
                let mv = bl2_non_weapon_monetary_value(lvl, base_cost, 1.0);
                stock.push(VendorStockItem {
                    title: format!("{name} (+{amount})"),
                    subtitle: format!("REFILLS {amount} {} ROUNDS", family.label().to_ascii_uppercase()),
                    rarity_name: "Common".to_string(),
                    rarity_color: [0.20, 0.96, 0.35],
                    item_level: lvl,
                    monetary_value: mv,
                    price: bl2_sanctuary_buy_price(mv, lvl),
                    currency: VendorCurrency::Credits,
                    featured: false,
                    infinite_stock: true,
                    sold_out: false,
                    kind: VendorItemKind::Ammo { family, amount },
                });
            }
            // Additional shelf grenade mods (Common, base_cost 25, part_total 0.9216).
            let common_gm_mv = bl2_non_weapon_monetary_value(lvl, 25.0, 0.9216);
            for name in ["Longbow Grenade", "Homing Grenade", "Rubberized Grenade"] {
                stock.push(VendorStockItem {
                    title: name.to_string(),
                    subtitle: format!("LV {lvl} GRENADE MOD"),
                    rarity_name: "Common".to_string(),
                    rarity_color: rarity_color_for_band("Common"),
                    item_level: lvl,
                    monetary_value: common_gm_mv,
                    price: bl2_sanctuary_buy_price(common_gm_mv, lvl),
                    currency: VendorCurrency::Credits,
                    featured: false,
                    infinite_stock: false,
                    sold_out: false,
                    kind: VendorItemKind::Gear {
                        category: "Grenade Mod".to_string(),
                        description: name.to_string(),
                    },
                });
            }
            stock
        }
        ShopKind::Health => {
            let mut stock = Vec::new();
            // Item of the Day: Rare Shield (VENDORS.md §6: base_cost 28, part_total 2.6).
            let rare_sh_mv = bl2_non_weapon_monetary_value(lvl, 28.0, 2.6);
            stock.push(VendorStockItem {
                title: "Pangolin Turtle Shield".to_string(),
                subtitle: format!("LV {lvl} SHIELD | ITEM OF THE DAY"),
                rarity_name: "Rare".to_string(),
                rarity_color: rarity_color_for_band("Rare"),
                item_level: lvl,
                monetary_value: rare_sh_mv,
                price: bl2_sanctuary_buy_price(rare_sh_mv, lvl),
                currency: VendorCurrency::Credits,
                featured: true,
                infinite_stock: false,
                sold_out: false,
                kind: VendorItemKind::Gear {
                    category: "Shield".to_string(),
                    description: "High-capacity shield".to_string(),
                },
            });
            // Health Now! (VENDORS.md §6: base_cost 3, heals 25% of Max Health, infinite stock).
            let hp_mv = bl2_non_weapon_monetary_value(lvl, 3.0, 1.0);
            stock.push(VendorStockItem {
                title: "Health Now!".to_string(),
                subtitle: "INSTANTLY HEALS 25% OF MAX HEALTH".to_string(),
                rarity_name: "Health".to_string(),
                rarity_color: [0.98, 0.24, 0.28],
                item_level: lvl,
                monetary_value: hp_mv,
                price: bl2_sanctuary_buy_price(hp_mv, lvl),
                currency: VendorCurrency::Credits,
                featured: false,
                infinite_stock: true,
                sold_out: false,
                kind: VendorItemKind::Health { heal_fraction: 0.25 },
            });
            // Shelf shields (VENDORS.md §6: base_cost 28, part_total 0.96 Common / 1.6 Uncommon).
            let shields: [(&str, &str, f64); 6] = [
                ("Anshin Adaptive Shield", "Uncommon", 1.6),
                ("Tediore Quick Shield", "Common", 0.96),
                ("Dahl Booster Shield", "Common", 0.96),
                ("Maliwan Spike Shield", "Uncommon", 1.6),
                ("Bandit Roid Shield", "Common", 0.96),
                ("Vladof Absorb Shield", "Uncommon", 1.6),
            ];
            for (name, rarity, part_total) in shields {
                let mv = bl2_non_weapon_monetary_value(lvl, 28.0, part_total);
                stock.push(VendorStockItem {
                    title: name.to_string(),
                    subtitle: format!("LV {lvl} SHIELD"),
                    rarity_name: rarity.to_string(),
                    rarity_color: rarity_color_for_band(rarity),
                    item_level: lvl,
                    monetary_value: mv,
                    price: bl2_sanctuary_buy_price(mv, lvl),
                    currency: VendorCurrency::Credits,
                    featured: false,
                    infinite_stock: false,
                    sold_out: false,
                    kind: VendorItemKind::Gear {
                        category: "Shield".to_string(),
                        description: name.to_string(),
                    },
                });
            }
            stock
        }
        ShopKind::BlackMarket => {
            let sdus: [(&str, &str, i32, bool); 6] = [
                ("Backpack SDU", "+3 BACKPACK INVENTORY SLOTS (4 ERIDIUM)", 4, true),
                ("Pistol Ammo SDU", "+100 MAX PISTOL AMMO (ERIDIUM PREVIEW)", 4, false),
                ("SMG Ammo SDU", "+120 MAX SMG AMMO (ERIDIUM PREVIEW)", 4, false),
                ("Assault Rifle Ammo SDU", "+140 MAX AR AMMO (ERIDIUM PREVIEW)", 4, false),
                ("Shotgun Ammo SDU", "+20 MAX SHOTGUN SHELLS (ERIDIUM PREVIEW)", 4, false),
                ("Bank Vault SDU", "+2 SANCTUARY BANK SLOTS (ERIDIUM PREVIEW)", 4, false),
            ];
            sdus.into_iter()
                .enumerate()
                .map(|(i, (title, subtitle, eridium_cost, is_backpack))| VendorStockItem {
                    title: title.to_string(),
                    subtitle: subtitle.to_string(),
                    rarity_name: "Eridium".to_string(),
                    rarity_color: [0.76, 0.34, 0.98],
                    item_level: lvl,
                    monetary_value: eridium_cost,
                    price: eridium_cost,
                    currency: VendorCurrency::Eridium,
                    featured: i == 0,
                    infinite_stock: false,
                    sold_out: false,
                    kind: if is_backpack {
                        VendorItemKind::BackpackSdu {
                            extra_slots: 3,
                            description: subtitle.to_string(),
                        }
                    } else {
                        VendorItemKind::EridiumPreview {
                            description: subtitle.to_string(),
                        }
                    },
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

fn hash_u32(s: &str) -> u32 {
    let mut h = 2_166_136_261u32;
    for b in s.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16_777_619);
    }
    h
}
