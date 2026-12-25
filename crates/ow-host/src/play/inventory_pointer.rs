//! Inventory presentation tweening and stage pointer hit-testing.
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

/// Pointer drag distance threshold in `1280x720` stage pixels before a press becomes a drag-and-drop.
pub(super) const INVENTORY_DRAG_THRESHOLD_PX: f32 = 8.0;
/// Centered horizontal/vertical NDC offset for the 3D Inspect item so it clears the top-left `mainCard`
/// (`x <= 362` at `1280x720`) and nudges slightly up away from the bottom hint strip (`UNVERIFIED` host fit).
pub(super) const INSPECT_WEAPON_CENTER_OFFSET_NDC: [f32; 2] = [0.24, 0.01];
/// Base zoom scale applied to 3D weapons in Inspect mode so long rifles/pistols frame cleanly clear of `mainCard`
/// (`x ≈ 410..1185` at `1280x720`) at `zoom = 1.0` (`UNVERIFIED` host fit).
pub(super) const INSPECT_WEAPON_BASE_ZOOM: f32 = 0.72;
/// Base zoom scale applied to non-weapon 3D gear (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`) in Inspect mode
/// so tall items sit centered with generous vertical margin above the bottom hint strip (`UNVERIFIED` host fit).
pub(super) const INSPECT_GEAR_BASE_ZOOM: f32 = 0.74;

/// Pure GPU-presentation state machine driving the 200 ms open / 140 ms close holographic tween and
/// smoothly damped `±1.5°` yaw / `±0.9°` pitch mouse-parallax sway on [`PlayDrawer`] (lane T1-WIRE; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InventoryPresentationController {
    pub(super) transition_t: f32,
    pub(super) sway_yaw_deg: f32,
    pub(super) sway_pitch_deg: f32,
    pub(super) last_backdrop: InventoryBackdropParams,
}

impl Default for InventoryPresentationController {
    fn default() -> Self {
        Self {
            transition_t: 0.0,
            sway_yaw_deg: 0.0,
            sway_pitch_deg: 0.0,
            last_backdrop: InventoryBackdropParams::inventory(),
        }
    }
}

impl InventoryPresentationController {
    /// Current open/close holographic transition progress in `0.0..=1.0`.
    pub fn transition_t(&self) -> f32 {
        self.transition_t
    }

    /// Current damped horizontal mouse-parallax sway in degrees (`[-1.5, +1.5]`).
    pub fn sway_yaw_deg(&self) -> f32 {
        self.sway_yaw_deg
    }

    /// Current damped vertical mouse-parallax sway in degrees (`[-0.9, +0.9]`).
    pub fn sway_pitch_deg(&self) -> f32 {
        self.sway_pitch_deg
    }

    /// True while a closing fade-out (`inventory_ui.is_none() && transition_t > 0.001`) is active.
    pub fn is_closing_fade(&self, open: bool) -> bool {
        !open && self.transition_t > 0.001
    }

    /// Advances `transition_t` (`0.20 s` open / `0.14 s` close) and exponentially damps mouse sway
    /// toward the normalized cursor offset `(nx, ny) ∈ [-1, 1]` (or `0.0` in Inspect / closed / no cursor).
    pub fn step(
        &mut self,
        dt_secs: f32,
        view: Option<&InventoryOverlayView>,
        cursor_stage_pos: Option<(f32, f32)>,
    ) {
        self.step_with_tab(dt_secs, view, true, cursor_stage_pos);
    }

    /// Tab-aware variant of [`Self::step`]: uses [`inventory_backdrop_for_tab`] so non-Inventory
    /// tabs (`Skills`, `Map`, `MissionLog`, `BadassRank`) keep curved ECHO glass + dim/DOF without
    /// Inspect backdrop lingering (lane A6).
    pub fn step_with_tab(
        &mut self,
        dt_secs: f32,
        view: Option<&InventoryOverlayView>,
        wants_inventory_3d_overlay: bool,
        cursor_stage_pos: Option<(f32, f32)>,
    ) {
        let step_dt = if dt_secs.is_finite() && dt_secs > 0.0 {
            dt_secs.min(0.05)
        } else {
            0.0
        };

        let (target_yaw, target_pitch) = if let Some(inv) = view {
            self.last_backdrop = inventory_backdrop_for_tab(Some(inv), wants_inventory_3d_overlay);
            if step_dt > 0.0 {
                self.transition_t = (self.transition_t + step_dt / INVENTORY_OPEN_TWEEN_SECS).min(1.0);
            }
            let inspect_active = wants_inventory_3d_overlay && inv.inspect_open;
            if !inspect_active
                && let Some((sx, sy)) = cursor_stage_pos
                && sx.is_finite()
                && sy.is_finite()
            {
                let nx = ((sx / STATUS_MENU_STAGE_WIDTH as f32) * 2.0 - 1.0).clamp(-1.0, 1.0);
                let ny = ((sy / STATUS_MENU_STAGE_HEIGHT as f32) * 2.0 - 1.0).clamp(-1.0, 1.0);
                (
                    nx * INVENTORY_SWAY_MAX_YAW_DEG,
                    -ny * INVENTORY_SWAY_MAX_PITCH_DEG,
                )
            } else {
                (0.0, 0.0)
            }
        } else {
            if step_dt > 0.0 && self.transition_t > 0.0 {
                self.transition_t = (self.transition_t - step_dt / INVENTORY_CLOSE_TWEEN_SECS).max(0.0);
            }
            (0.0, 0.0)
        };

        if step_dt > 0.0 {
            let alpha = (1.0 - exp_f64(-f64::from(INVENTORY_SWAY_DAMP_RATE) * f64::from(step_dt))) as f32;
            self.sway_yaw_deg += (target_yaw - self.sway_yaw_deg) * alpha;
            self.sway_pitch_deg += (target_pitch - self.sway_pitch_deg) * alpha;
            if self.sway_yaw_deg.abs() < 1.0e-4 && target_yaw == 0.0 {
                self.sway_yaw_deg = 0.0;
            }
            if self.sway_pitch_deg.abs() < 1.0e-4 && target_pitch == 0.0 {
                self.sway_pitch_deg = 0.0;
            }
        }
        self.sway_yaw_deg = self
            .sway_yaw_deg
            .clamp(-INVENTORY_SWAY_MAX_YAW_DEG, INVENTORY_SWAY_MAX_YAW_DEG);
        self.sway_pitch_deg = self
            .sway_pitch_deg
            .clamp(-INVENTORY_SWAY_MAX_PITCH_DEG, INVENTORY_SWAY_MAX_PITCH_DEG);
    }

    /// Computes the live [`InventoryBackdropParams`] smoothly ramped by `transition_t` (`disabled()` at `t <= 0.001`).
    pub fn backdrop(&self, view: Option<&InventoryOverlayView>) -> InventoryBackdropParams {
        self.backdrop_for_tab(view, true)
    }

    /// Tab-aware variant of [`Self::backdrop`] keeping curved ECHO glass + dim/DOF across all 5 tabs
    /// and forcing [`InventoryBackdropParams::inventory()`] on non-Inventory tabs.
    pub fn backdrop_for_tab(
        &self,
        view: Option<&InventoryOverlayView>,
        wants_inventory_3d_overlay: bool,
    ) -> InventoryBackdropParams {
        if let Some(inv) = view {
            inventory_backdrop_for_tab(Some(inv), wants_inventory_3d_overlay)
                .with_transition(self.transition_t)
        } else if self.transition_t > 0.001 {
            self.last_backdrop.with_transition(self.transition_t)
        } else {
            InventoryBackdropParams::disabled()
        }
    }
}

/// Normalizes physical window pointer coordinates `(px, py)` into `1280x720` `StatusMenu` stage coordinates.
pub fn normalize_pointer_to_stage(pos: (f64, f64), viewport: (u32, u32)) -> Option<(f32, f32)> {
    if viewport.0 == 0 || viewport.1 == 0 || !pos.0.is_finite() || !pos.1.is_finite() {
        return None;
    }
    let sx = ((pos.0 / f64::from(viewport.0)) * f64::from(STATUS_MENU_STAGE_WIDTH)) as f32;
    let sy = ((pos.1 / f64::from(viewport.1)) * f64::from(STATUS_MENU_STAGE_HEIGHT)) as f32;
    if sx.is_finite() && sy.is_finite() {
        Some((sx, sy))
    } else {
        None
    }
}

pub(super) fn point_in_rect(x: f32, y: f32, rect: [f32; 4]) -> bool {
    if !rect.iter().all(|c| c.is_finite()) {
        return false;
    }
    let x0 = rect[0].min(rect[2]);
    let y0 = rect[1].min(rect[3]);
    let x1 = rect[0].max(rect[2]);
    let y1 = rect[1].max(rect[3]);
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    x >= x0 && x <= x1 && y >= y0 && y <= y1
}

/// Result of hit-testing normalized `1280x720` stage coordinates against [`InventoryVisualLayout`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryHit {
    CloseButton,
    NavTab(usize),
    SortButton,
    ScrollUp,
    ScrollDown,
    EquippedFavorite { slot: usize, item_id: u64 },
    EquippedTrash { slot: usize, item_id: u64 },
    EquippedCell { slot: usize, item_id: Option<u64>, locked: bool },
    BackpackFavorite { visible_idx: usize, row_idx: usize, item_id: u64 },
    BackpackTrash { visible_idx: usize, row_idx: usize, item_id: u64 },
    BackpackCell { visible_idx: usize, row_idx: usize, item_id: Option<u64> },
    BackpackZone,
}

impl InventoryHit {
    pub(super) fn as_drag_source(self) -> Option<InventoryDragTarget> {
        match self {
            InventoryHit::EquippedCell {
                slot,
                item_id: Some(_),
                locked: false,
            } => {
                if slot < MAX_LOADOUT_SLOTS {
                    Some(InventoryDragTarget::EquippedWeapon(slot))
                } else {
                    GearSlotKind::from_index(slot - MAX_LOADOUT_SLOTS)
                        .map(InventoryDragTarget::EquippedGear)
                }
            }
            InventoryHit::BackpackCell {
                item_id: Some(id), ..
            } => Some(InventoryDragTarget::BackpackItem(id)),
            _ => None,
        }
    }

    pub(super) fn as_drag_dest(self) -> Option<InventoryDragTarget> {
        match self {
            InventoryHit::EquippedCell {
                slot,
                locked: false,
                ..
            }
            | InventoryHit::EquippedFavorite { slot, .. }
            | InventoryHit::EquippedTrash { slot, .. } => {
                if slot < MAX_LOADOUT_SLOTS {
                    Some(InventoryDragTarget::EquippedWeapon(slot))
                } else {
                    GearSlotKind::from_index(slot - MAX_LOADOUT_SLOTS)
                        .map(InventoryDragTarget::EquippedGear)
                }
            }
            InventoryHit::BackpackCell {
                item_id: Some(id), ..
            }
            | InventoryHit::BackpackFavorite { item_id: id, .. }
            | InventoryHit::BackpackTrash { item_id: id, .. } => {
                Some(InventoryDragTarget::BackpackItem(id))
            }
            InventoryHit::BackpackZone | InventoryHit::BackpackCell { item_id: None, .. } => {
                Some(InventoryDragTarget::BackpackZone)
            }
            _ => None,
        }
    }
}

/// Hit-tests `1280x720` stage coordinates `(sx, sy)` against all exported [`InventoryVisualLayout`] hitboxes.
pub fn hit_test_inventory(
    sx: f32,
    sy: f32,
    layout: &InventoryVisualLayout,
    view: &InventoryOverlayView,
) -> Option<InventoryHit> {
    if !sx.is_finite() || !sy.is_finite() || view.inspect_open {
        return None;
    }
    if layout
        .close_button_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::CloseButton);
    }
    for (idx, rect_opt) in layout.nav_tab_rects.iter().enumerate() {
        if rect_opt.is_some_and(|r| point_in_rect(sx, sy, r)) {
            return Some(InventoryHit::NavTab(idx));
        }
    }
    if layout
        .sort_button_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::SortButton);
    }
    if layout
        .scroll_up_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::ScrollUp);
    }
    if layout
        .scroll_down_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::ScrollDown);
    }

    let occluded_by_card = layout
        .card_occluders
        .iter()
        .any(|&r| point_in_rect(sx, sy, r));

    if !occluded_by_card {
        for (slot, cell_opt) in layout.equipped_cells.iter().enumerate() {
            let Some(cell) = cell_opt.as_ref() else {
                continue;
            };
            if let Some(item_id) = cell.item_id
                && !cell.locked
            {
                if cell
                    .favorite_rect
                    .is_some_and(|r| point_in_rect(sx, sy, r))
                {
                    return Some(InventoryHit::EquippedFavorite { slot, item_id });
                }
                if cell.trash_rect.is_some_and(|r| point_in_rect(sx, sy, r)) {
                    return Some(InventoryHit::EquippedTrash { slot, item_id });
                }
            }
            if point_in_rect(sx, sy, cell.screen_rect) {
                return Some(InventoryHit::EquippedCell {
                    slot,
                    item_id: cell.item_id,
                    locked: cell.locked,
                });
            }
        }
    }

    let in_backpack_clip = layout
        .backpack_clip_rect
        .is_none_or(|r| point_in_rect(sx, sy, r));
    let compare_or_swap = view.compare_active || view.pending_swap_label.is_some();
    if in_backpack_clip && !(compare_or_swap && occluded_by_card) {
        for (visible_idx, cell) in layout.backpack_cells.iter().enumerate() {
            let row_idx = cell
                .item_id
                .and_then(|id| view.backpack_rows.iter().position(|r| r.id == id))
                .unwrap_or_else(|| view.backpack_scroll.saturating_add(visible_idx));
            if let Some(item_id) = cell.item_id {
                if cell
                    .favorite_rect
                    .is_some_and(|r| point_in_rect(sx, sy, r))
                {
                    return Some(InventoryHit::BackpackFavorite {
                        visible_idx,
                        row_idx,
                        item_id,
                    });
                }
                if cell.trash_rect.is_some_and(|r| point_in_rect(sx, sy, r)) {
                    return Some(InventoryHit::BackpackTrash {
                        visible_idx,
                        row_idx,
                        item_id,
                    });
                }
            }
            if point_in_rect(sx, sy, cell.screen_rect) {
                return Some(InventoryHit::BackpackCell {
                    visible_idx,
                    row_idx,
                    item_id: cell.item_id,
                });
            }
        }
    }

    if layout
        .backpack_clip_rect
        .is_some_and(|r| point_in_rect(sx, sy, r))
    {
        return Some(InventoryHit::BackpackZone);
    }
    None
}

/// Output produced by [`InventoryPointerState`] for one pointer event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryPointerOutput {
    pub commands: Vec<InventoryMouseCommand>,
    /// Desired Flash hovered cell target (`None` = clear hover) when hover should be updated.
    pub hover_update: Option<(Option<InventoryHoverTarget>, Option<usize>)>,
}

/// Identifies which Flash clip should receive `onRollOver` / `onRollOut` hover feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryHoverTarget {
    EquippedCell(usize),
    BackpackVisible(usize),
}

/// Pure pointer state machine tracking hover, LMB click/double-click (`<= 350ms`), LMB drag-and-drop,
/// RMB compare/cancel, mouse-wheel scroll, and Inspect LMB drag-orbit / wheel-zoom (lane P5; **UNVERIFIED**).
#[derive(Debug, Default)]
pub struct InventoryPointerState {
    pub(super) last_pos_stage: Option<(f32, f32)>,
    pub(super) lmb_down: bool,
    pub(super) lmb_press_pos_stage: Option<(f32, f32)>,
    pub(super) lmb_press_hit: Option<InventoryHit>,
    pub(super) dragging: bool,
    pub(super) last_click: Option<(InventoryHit, Instant)>,
}

impl InventoryPointerState {
    pub fn reset(&mut self) {
        self.last_pos_stage = None;
        self.lmb_down = false;
        self.lmb_press_pos_stage = None;
        self.lmb_press_hit = None;
        self.dragging = false;
        self.last_click = None;
    }

    pub fn last_pos_stage(&self) -> Option<(f32, f32)> {
        self.last_pos_stage
    }

    /// Updates cached stage pointer coordinates without running Inventory cell hit-testing (for non-Inventory tabs).
    pub fn set_last_pos_stage(&mut self, stage_pos: (f32, f32)) {
        self.last_pos_stage = Some(stage_pos);
    }

    /// Clears active drag/press/double-click state while keeping `last_pos_stage` intact for smooth ECHO sway.
    pub fn reset_interaction(&mut self) {
        self.lmb_down = false;
        self.lmb_press_pos_stage = None;
        self.lmb_press_hit = None;
        self.dragging = false;
        self.last_click = None;
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub fn on_cursor_moved(
        &mut self,
        stage_pos: (f32, f32),
        layout: Option<&InventoryVisualLayout>,
        view: &InventoryOverlayView,
    ) -> InventoryPointerOutput {
        let mut out = InventoryPointerOutput::default();
        let prev = self.last_pos_stage.replace(stage_pos);

        if view.inspect_open {
            if self.lmb_down
                && let Some((px, py)) = prev
            {
                let dx = stage_pos.0 - px;
                let dy = stage_pos.1 - py;
                let dyaw_tenths = (dx * 5.0).round() as i32;
                let dpitch_tenths = (dy * 4.0).round() as i32;
                if dyaw_tenths != 0 || dpitch_tenths != 0 {
                    out.commands.push(InventoryMouseCommand::InspectOrbit {
                        dyaw_tenths,
                        dpitch_tenths,
                    });
                }
            }
            out.hover_update = Some((None, None));
            return out;
        }

        if self.lmb_down
            && !self.dragging
            && let (Some((px, py)), Some(press_hit)) = (self.lmb_press_pos_stage, self.lmb_press_hit)
            && press_hit.as_drag_source().is_some()
        {
            let dx = stage_pos.0 - px;
            let dy = stage_pos.1 - py;
            if dx * dx + dy * dy >= INVENTORY_DRAG_THRESHOLD_PX * INVENTORY_DRAG_THRESHOLD_PX {
                self.dragging = true;
            }
        }

        let Some(layout) = layout else {
            return out;
        };
        let hit = hit_test_inventory(stage_pos.0, stage_pos.1, layout, view);
        if !self.dragging {
            let mut hover_cell = None;
            let mut hover_tab = None;
            match hit {
                Some(
                    InventoryHit::EquippedCell {
                        slot,
                        locked: false,
                        ..
                    }
                    | InventoryHit::EquippedFavorite { slot, .. }
                    | InventoryHit::EquippedTrash { slot, .. },
                ) => {
                    hover_cell = Some(InventoryHoverTarget::EquippedCell(slot));
                    out.commands.push(InventoryMouseCommand::HoverEquipped(slot));
                }
                Some(
                    InventoryHit::BackpackCell {
                        visible_idx,
                        row_idx,
                        ..
                    }
                    | InventoryHit::BackpackFavorite {
                        visible_idx,
                        row_idx,
                        ..
                    }
                    | InventoryHit::BackpackTrash {
                        visible_idx,
                        row_idx,
                        ..
                    },
                ) => {
                    hover_cell = Some(InventoryHoverTarget::BackpackVisible(visible_idx));
                    out.commands.push(InventoryMouseCommand::HoverBackpackRow(row_idx));
                }
                Some(InventoryHit::NavTab(idx)) => {
                    hover_tab = Some(idx);
                }
                _ => {}
            }
            out.hover_update = Some((hover_cell, hover_tab));
        }
        out
    }

    pub fn on_left_button(
        &mut self,
        down: bool,
        now: Instant,
        layout: Option<&InventoryVisualLayout>,
        view: &InventoryOverlayView,
    ) -> InventoryPointerOutput {
        let mut out = InventoryPointerOutput::default();
        if view.inspect_open {
            self.lmb_down = down;
            self.dragging = false;
            self.lmb_press_hit = None;
            self.lmb_press_pos_stage = None;
            return out;
        }
        let hit = self
            .last_pos_stage
            .and_then(|(sx, sy)| layout.and_then(|l| hit_test_inventory(sx, sy, l, view)));

        if down {
            self.lmb_down = true;
            self.dragging = false;
            self.lmb_press_pos_stage = self.last_pos_stage;
            self.lmb_press_hit = hit;
            match hit {
                Some(InventoryHit::CloseButton) => {
                    out.commands.push(InventoryMouseCommand::Close);
                    self.lmb_press_hit = None;
                }
                Some(InventoryHit::SortButton) => {
                    out.commands.push(InventoryMouseCommand::SortCycle(1));
                    self.lmb_press_hit = None;
                }
                Some(InventoryHit::ScrollUp) => {
                    out.commands.push(InventoryMouseCommand::ScrollBackpack(-1));
                    self.lmb_press_hit = None;
                }
                Some(InventoryHit::ScrollDown) => {
                    out.commands.push(InventoryMouseCommand::ScrollBackpack(1));
                    self.lmb_press_hit = None;
                }
                Some(
                    InventoryHit::EquippedFavorite { item_id, .. }
                    | InventoryHit::BackpackFavorite { item_id, .. },
                ) => {
                    out.commands
                        .push(InventoryMouseCommand::ToggleFavorite(item_id));
                    self.lmb_press_hit = None;
                }
                Some(
                    InventoryHit::EquippedTrash { item_id, .. }
                    | InventoryHit::BackpackTrash { item_id, .. },
                ) => {
                    out.commands
                        .push(InventoryMouseCommand::ToggleJunk(item_id));
                    self.lmb_press_hit = None;
                }
                _ => {}
            }
            return out;
        }

        let was_dragging = self.dragging;
        let press_hit = self.lmb_press_hit.take();
        self.lmb_down = false;
        self.dragging = false;
        self.lmb_press_pos_stage = None;

        if was_dragging {
            if let (Some(src), Some(dst)) = (
                press_hit.and_then(InventoryHit::as_drag_source),
                hit.and_then(InventoryHit::as_drag_dest),
            ) && src != dst
            {
                out.commands
                    .push(InventoryMouseCommand::DragDrop { source: src, dest: dst });
            }
            self.last_click = None;
            return out;
        }

        if let Some(target_hit) = hit.filter(|h| press_hit == Some(*h)) {
            let double_click = self.last_click.is_some_and(|(prev, prev_t)| {
                prev == target_hit
                    && now.saturating_duration_since(prev_t)
                        <= Duration::from_millis(INVENTORY_DOUBLE_CLICK_MS)
            });
            self.last_click = if double_click {
                None
            } else {
                Some((target_hit, now))
            };
            match target_hit {
                InventoryHit::EquippedCell {
                    slot,
                    locked: false,
                    ..
                } => {
                    out.commands.push(InventoryMouseCommand::ClickEquipped {
                        slot,
                        double_click,
                    });
                }
                InventoryHit::BackpackCell { row_idx, .. } => {
                    out.commands.push(InventoryMouseCommand::ClickBackpackRow {
                        row_idx,
                        double_click,
                    });
                }
                _ => {}
            }
        }
        out
    }

    pub fn on_right_button(
        &mut self,
        down: bool,
        view: &InventoryOverlayView,
    ) -> InventoryPointerOutput {
        let mut out = InventoryPointerOutput::default();
        if down && !view.inspect_open {
            out.commands.push(InventoryMouseCommand::RightClick);
        }
        out
    }

    pub fn on_wheel(&mut self, delta_y: f64, view: &InventoryOverlayView) -> InventoryPointerOutput {
        let mut out = InventoryPointerOutput::default();
        if !delta_y.is_finite() || delta_y.abs() <= 1e-4 {
            return out;
        }
        if view.inspect_open {
            let delta_thousandths = if delta_y > 0.0 { 120 } else { -120 };
            out.commands
                .push(InventoryMouseCommand::InspectZoom { delta_thousandths });
        } else {
            let delta_rows = if delta_y > 0.0 { -1 } else { 1 };
            out.commands
                .push(InventoryMouseCommand::ScrollBackpack(delta_rows));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory_movie::CellVisualSlot;

    #[test]
    fn pointer_hit_testing_rejects_zero_area_hidden_tabs_and_scales_across_four_resolutions() {
        let mut inv = InventoryState::new();
        let _ = inv.open(Some(0));
        let ammo = [0; 6];
        let caps = [100; 6];
        let view = inv
            .build_overlay_view(None, 0, 0, 4, &ammo, &caps)
            .expect("open overlay view");

        let mut layout = InventoryVisualLayout::default();
        layout.close_button_rect = Some([1180.0, 24.0, 1244.0, 64.0]);
        layout.nav_tab_rects[0] = Some([220.0, 28.0, 340.0, 68.0]);
        // Zero-area collapsed/hidden tab must never register phantom clicks.
        layout.nav_tab_rects[1] = Some([400.0, 48.0, 400.0, 48.0]);
        layout.nav_tab_rects[2] = Some([450.0, 28.0, 450.0, 68.0]);
        layout.backpack_clip_rect = Some([520.0, 140.0, 960.0, 620.0]);
        layout.equipped_cells[0] = Some(CellVisualSlot {
            screen_rect: [120.0, 160.0, 320.0, 240.0],
            item_id: Some(77),
            is_weapon: true,
            weapon_family: Some(WeaponFamily::Pistol),
            gear_slot: None,
            rarity_color: [1.0, 1.0, 1.0],
            selected: false,
            empty: false,
            locked: false,
            favorite_rect: None,
            trash_rect: None,
        });
        layout.backpack_cells.push(CellVisualSlot {
            screen_rect: [540.0, 160.0, 780.0, 230.0],
            item_id: Some(99),
            is_weapon: true,
            weapon_family: Some(WeaponFamily::Smg),
            gear_slot: None,
            rarity_color: [0.3, 0.9, 0.4],
            selected: false,
            empty: false,
            locked: false,
            favorite_rect: None,
            trash_rect: None,
        });

        for (w, h) in [(1280u32, 720u32), (1920, 1080), (2560, 1440), (3840, 2160)] {
            let px = |sx: f32| (f64::from(sx) / f64::from(STATUS_MENU_STAGE_WIDTH)) * f64::from(w);
            let py = |sy: f32| (f64::from(sy) / f64::from(STATUS_MENU_STAGE_HEIGHT)) * f64::from(h);

            let p_eq = normalize_pointer_to_stage((px(220.0), py(200.0)), (w, h)).expect("pos");
            assert_eq!(
                hit_test_inventory(p_eq.0, p_eq.1, &layout, &view),
                Some(InventoryHit::EquippedCell {
                    slot: 0,
                    item_id: Some(77),
                    locked: false,
                })
            );

            let p_bp = normalize_pointer_to_stage((px(660.0), py(195.0)), (w, h)).expect("pos");
            assert_eq!(
                hit_test_inventory(p_bp.0, p_bp.1, &layout, &view),
                Some(InventoryHit::BackpackCell {
                    visible_idx: 0,
                    row_idx: 0,
                    item_id: Some(99),
                })
            );

            let p_hidden1 = normalize_pointer_to_stage((px(400.0), py(48.0)), (w, h)).expect("pos");
            assert_eq!(hit_test_inventory(p_hidden1.0, p_hidden1.1, &layout, &view), None);
            let p_hidden2 = normalize_pointer_to_stage((px(450.0), py(48.0)), (w, h)).expect("pos");
            assert_eq!(hit_test_inventory(p_hidden2.0, p_hidden2.1, &layout, &view), None);
        }

        let mut ptr = InventoryPointerState::default();
        let t0 = Instant::now();
        let _ = ptr.on_cursor_moved((660.0, 195.0), Some(&layout), &view);
        let _ = ptr.on_left_button(true, t0, Some(&layout), &view);
        let c1 = ptr.on_left_button(false, t0 + Duration::from_millis(20), Some(&layout), &view);
        assert_eq!(c1.commands.len(), 1);
        let _ = ptr.on_left_button(true, t0 + Duration::from_millis(120), Some(&layout), &view);
        let c2 = ptr.on_left_button(false, t0 + Duration::from_millis(140), Some(&layout), &view);
        assert_eq!(c2.commands.len(), 1);
        assert!(!ptr.on_wheel(1.0, &view).commands.is_empty());
        assert!(!ptr.on_wheel(-1.0, &view).commands.is_empty());
    }
}

