use super::*;

/// Root MovieClip name for the host Full-Backpack / Ammo-Full pickup-denied HUD banner
/// (`_root.__ow_denied_toast`, Wave 8A #5; **UNVERIFIED** live in-game).
pub(super) const HUD_DENIED_TOAST_ROOT_CLIP: &str = "__ow_denied_toast";
/// Depth on `_root` for `_root.__ow_denied_toast` (above `__ow_weapon_card` at `19_100`,
/// below `__ow_xp_popups` at `19_200` and `__ow_boss_card` at `19_500`; **UNVERIFIED**).
pub(super) const HUD_DENIED_TOAST_ROOT_DEPTH: f64 = 19_150.0;
/// Default display lifetime in seconds for pickup-denied HUD banners (**UNVERIFIED** host tuning).
pub(super) const HUD_DENIED_TOAST_DEFAULT_DURATION_SEC: f32 = 2.6;
/// Minimum clamped display lifetime in seconds for pickup-denied HUD banners (**UNVERIFIED**).
pub(super) const HUD_DENIED_TOAST_MIN_DURATION_SEC: f32 = 0.5;
/// Maximum clamped display lifetime in seconds for pickup-denied HUD banners (**UNVERIFIED**).
pub(super) const HUD_DENIED_TOAST_MAX_DURATION_SEC: f32 = 8.0;
/// Trailing smooth alpha fade-out window in seconds before hiding (**UNVERIFIED** host tuning).
pub(super) const HUD_DENIED_TOAST_FADE_OUT_SEC: f32 = 0.35;
/// Reference `1280x720` stage bounds `[x_min, y_min, x_max, y_max]` for `_root.__ow_denied_toast`
/// (centered above crosshair and clear of `_root.__ow_weapon_card`; **UNVERIFIED** host layout).
pub(super) const HUD_DENIED_TOAST_STAGE_RECT: [f64; 4] = [430.0, 128.0, 850.0, 186.0];
/// Root MovieClip name for the bounded priority HUD toast banner
/// (`_root.__ow_hud_toast`, Wave 13 #5; **UNVERIFIED** live in-game).
pub(super) const HUD_TOAST_ROOT_CLIP: &str = "__ow_hud_toast";
/// Depth on `_root` for `_root.__ow_hud_toast` (above `__ow_denied_toast` at `19_150`,
/// below `__ow_xp_popups` at `19_200` and `__ow_boss_card` at `19_500`; **UNVERIFIED**).
pub(super) const HUD_TOAST_ROOT_DEPTH: f64 = 19_175.0;
/// Reference `1280x720` stage bounds `[x_min, y_min, x_max, y_max]` for `_root.__ow_hud_toast`
/// (top-center banner clear of `_root.__ow_denied_toast` and `_root.__ow_weapon_card`; **UNVERIFIED**).
pub(super) const HUD_TOAST_STAGE_RECT: [f64; 4] = [410.0, 58.0, 870.0, 118.0];
/// Maximum sanitized Unicode scalar count rendered in a single `_root.__ow_hud_toast` line.
pub(super) const HUD_TOAST_MAX_TEXT_CHARS: usize = 96;
/// Reference `1280x720` stage bounds `[x_min, y_min, x_max, y_max]` for `_root.__ow_weapon_card`
/// (**UNVERIFIED** host layout).
pub(super) const HUD_WEAPON_CARD_STAGE_RECT: [f64; 4] = [716.0, 200.0, 1060.0, 520.0];
/// Root MovieClip name for the bounded top-center dual boss health/shield/status bar
/// (`_root.__ow_boss_bar`, Wave 20 #3; **UNVERIFIED** live in-game).
pub(super) const HUD_BOSS_BAR_ROOT_CLIP: &str = "__ow_boss_bar";
/// Depth on `_root` for `_root.__ow_boss_bar` (above `__ow_mission_markers` at `19_260`,
/// below `__ow_boss_card` at `19_500`; **UNVERIFIED**).
pub(super) const HUD_BOSS_BAR_ROOT_DEPTH: f64 = 19_280.0;
/// Reference `1280x720` stage bounds `[x_min, y_min, x_max, y_max]` for `_root.__ow_boss_bar`
/// (top-center, clear of reticle and minimap; **UNVERIFIED** host layout).
pub(super) const HUD_BOSS_BAR_STAGE_RECT: [f64; 4] = [220.0, 12.0, 1060.0, 62.0];

fn is_non_finite_numeric_token(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if matches!(lower.as_str(), "nan" | "inf" | "infinity" | "nans" | "infs") {
        return true;
    }
    if let Some((left, right)) = lower.split_once('x')
        && (!left.is_empty() || !right.is_empty())
        && (matches!(left, "nan" | "inf" | "infinity")
            || matches!(right, "nan" | "inf" | "infinity"))
    {
        return true;
    }
    false
}

/// Scrubs non-finite float strings (`"NaN"`, `"inf"`, `"-inf"`, `"Infinity"`, `"NaNx6"`, etc.)
/// out of HUD ground-loot card stat values so cards never print `"NaN"` or `"inf"`, while leaving
/// ordinary words (`"Info"`, `"Reinforced"`) and finite numbers intact (**UNVERIFIED** host guard).
pub(super) fn scrub_hud_stat_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "--".to_string();
    }
    let has_bad_token = trimmed
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .any(is_non_finite_numeric_token);
    if has_bad_token {
        "--".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Formats a finite stat value using pure integer math (N6 clean, zero float format specs),
/// returning `"--"` for any `NaN`/`Inf` input (**UNVERIFIED** host formatter).
pub(super) fn format_scrubbed_hud_stat_value(
    value: f64,
    pellets: Option<u32>,
    decimals: u8,
    suffix: &str,
) -> String {
    if !value.is_finite() {
        return "--".to_string();
    }
    let dec = decimals.min(2);
    let scale: u64 = match dec {
        0 => 1,
        1 => 10,
        _ => 100,
    };
    let clamped = value.clamp(-1.0e12, 1.0e12);
    let scaled_f = (clamped * scale as f64).round();
    if !scaled_f.is_finite() {
        return "--".to_string();
    }
    let signed = scaled_f as i64;
    let sign = if signed < 0 { "-" } else { "" };
    let mag = signed.unsigned_abs();
    let whole = mag / scale;
    let frac = mag % scale;
    let mut out = match dec {
        0 => format!("{sign}{whole}"),
        1 => format!("{sign}{whole}.{frac}"),
        _ => format!("{sign}{whole}.{frac:02}"),
    };
    if let Some(p) = pellets.filter(|&p| p > 1) {
        let _ = write!(out, "x{p}");
    }
    let clean_suffix = suffix.trim();
    if !clean_suffix.is_empty() {
        out.push_str(clean_suffix);
    }
    out
}

fn compact_stat_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Resolves whether a higher numeric value is better (`Some(true)`) or lower is better
/// (`Some(false)`) across all weapon, shield, grenade, and class mod stats (**UNVERIFIED**).
///
/// Strictly treats `ReloadTime` / `ReloadSpeed`, `RechargeDelay` / `ShieldRechargeDelay`, and
/// `FuseTime` / `GrenadeFuseTime` as lower-is-better (`Some(false)`).
pub(super) fn stat_polarity_higher_is_better(stat_name: &str) -> Option<bool> {
    let key = compact_stat_key(stat_name);
    if key.is_empty() {
        return None;
    }
    match key.as_str() {
        "reloadtime"
        | "reloadspeed"
        | "reload"
        | "rechargedelay"
        | "shieldrechargedelay"
        | "delay"
        | "fusetime"
        | "grenadefusetime"
        | "fuse" => Some(false),
        "damage"
        | "dmg"
        | "weapondamage"
        | "grenadedamage"
        | "gundamage"
        | "smgdamage"
        | "pistoldamage"
        | "shotgundamage"
        | "sniperdamage"
        | "assaultrifledamage"
        | "launcherdamage"
        | "meleedamage"
        | "critdamage"
        | "criticaldamage"
        | "criticalhitdamage"
        | "elementaldamage"
        | "burndamage"
        | "shockdamage"
        | "corrosivedamage"
        | "explosivedamage"
        | "ampdamage"
        | "novadamage"
        | "roiddamage"
        | "spikedamage"
        | "accuracy"
        | "acc"
        | "firerate"
        | "rateoffire"
        | "magazinesize"
        | "magsize"
        | "magazine"
        | "clipsize"
        | "clip"
        | "capacity"
        | "shieldcapacity"
        | "rechargerate"
        | "shieldrechargerate"
        | "blastradius"
        | "grenadeblastradius"
        | "radius"
        | "elementalchance"
        | "effectchance"
        | "ignitechance"
        | "electrocutechance"
        | "corrodechance"
        | "slagchance"
        | "absorbchance"
        | "maxhealth"
        | "healthregen"
        | "teamhealthregen"
        | "cooldownrate"
        | "actionskillcooldownrate"
        | "actionskillcooldown"
        | "elementalresistance"
        | "shieldcapacitybonus"
        | "reloadspeedbonus" => Some(true),
        _ => {
            if key.contains("delay") || key.contains("fusetime") || key.contains("reloadtime") {
                Some(false)
            } else if key.contains("damage")
                || key.contains("capacity")
                || key.contains("accuracy")
                || key.contains("firerate")
                || key.contains("recharge")
                || key.contains("radius")
                || key.contains("chance")
                || key.contains("health")
                || key.contains("regen")
                || key.contains("cooldown")
                || key.contains("resist")
                || key.contains("crit")
                || key.contains("bonus")
                || key.contains("shield")
            {
                Some(true)
            } else {
                None
            }
        }
    }
}

/// Classifies a [`Bl2HudState::status_toast`] string into `(dedupe_key, header, detail)` when it
/// represents a Full-Backpack or Ammo-Full pickup refusal; returns `None` for normal status toasts
/// so mission/Second Wind toasts remain untouched (**UNVERIFIED** host classifier).
pub(super) fn parse_pickup_denied_status_toast(raw: &str) -> Option<(String, String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("backpack") && lower.contains("full") {
        let detail = if trimmed.eq_ignore_ascii_case("backpack full") {
            "Backpack FULL — Hold [E] to Equip".to_string()
        } else {
            trimmed.to_string()
        };
        return Some((
            "backpack_full".to_string(),
            "BACKPACK FULL".to_string(),
            detail,
        ));
    }
    if lower.contains("ammo") && lower.contains("full") {
        let family_slug = if lower.contains("pistol") {
            "pistol"
        } else if lower.contains("smg") {
            "smg"
        } else if lower.contains("shotgun") {
            "shotgun"
        } else if lower.contains("sniper") {
            "sniper"
        } else if lower.contains("rocket") || lower.contains("launcher") {
            "launcher"
        } else if lower.contains("assault") || lower.contains("rifle") {
            "ar"
        } else if lower.contains("grenade") {
            "grenade"
        } else {
            "all"
        };
        let header = trimmed.to_ascii_uppercase();
        let detail = if family_slug == "all" {
            "All Ammo reserves at maximum capacity".to_string()
        } else {
            format!("{trimmed} — at maximum capacity")
        };
        return Some((format!("ammo_full:{family_slug}"), header, detail));
    }
    None
}

impl HudLootCompareArrow {
    /// Crisp Unicode delta glyph (`"▲"` upgrade, `"▼"` downgrade, `"="` equal, `""` none;
    /// **UNVERIFIED** host presentation).
    pub const fn delta_glyph(self) -> &'static str {
        match self {
            Self::Better => "▲",
            Self::Worse => "▼",
            Self::Equal => "=",
            Self::None => "",
        }
    }

    /// Accent color hex for ground-loot compare card stat deltas (`#68FF82` green upgrade,
    /// `#FF6E6E` red downgrade, `#B8C8D8` equal, `#FFFFFF` none; **UNVERIFIED**).
    pub const fn color_hex(self) -> &'static str {
        match self {
            Self::Better => "#68FF82",
            Self::Worse => "#FF6E6E",
            Self::Equal => "#B8C8D8",
            Self::None => "#FFFFFF",
        }
    }

    /// Compares a candidate stat value against an optional equipped baseline across ALL weapon,
    /// shield, grenade, and class mod stats, strictly respecting lower-is-better stats
    /// (`ReloadTime`, `RechargeDelay`, `FuseTime`) and scrubbing `NaN`/`Inf` inputs
    /// (**UNVERIFIED**).
    pub fn compare_stat_values(stat_name: &str, candidate: f64, equipped: Option<f64>) -> Self {
        if !candidate.is_finite() {
            return Self::None;
        }
        let Some(eq_val) = equipped.filter(|v| v.is_finite()) else {
            return Self::None;
        };
        let Some(higher_is_better) = stat_polarity_higher_is_better(stat_name) else {
            return Self::None;
        };
        let delta = candidate - eq_val;
        if !delta.is_finite() {
            return Self::None;
        }
        if delta.abs() <= 1.0e-3 {
            Self::Equal
        } else if (higher_is_better && delta > 0.0) || (!higher_is_better && delta < 0.0) {
            Self::Better
        } else {
            Self::Worse
        }
    }
}

impl HudGroundLootStatRow {
    /// Builds a scrubbed, polarity-aware [`HudGroundLootStatRow`] from numeric `candidate` and
    /// `equipped` values across weapon/shield/grenade/classmod stats. Non-finite inputs never
    /// format `"NaN"` or `"inf"` (formatting `"--"` with [`HudLootCompareArrow::None`]; **UNVERIFIED**).
    pub fn from_compared_stat(
        label: &str,
        candidate: f64,
        equipped: Option<f64>,
        pellets: Option<u32>,
        decimals: u8,
        suffix: &str,
    ) -> Self {
        let mult = f64::from(pellets.unwrap_or(1).max(1));
        let cand_total = if candidate.is_finite() {
            candidate * mult
        } else {
            f64::NAN
        };
        let value = format_scrubbed_hud_stat_value(candidate, pellets, decimals, suffix);
        let compare = HudLootCompareArrow::compare_stat_values(label, cand_total, equipped);
        Self::new(label.trim(), value, compare)
    }

    /// Returns a copy whose display `value` is scrubbed of `"NaN"` / `"inf"` tokens.
    pub fn scrubbed(&self) -> Self {
        let mut clean = self.sanitized();
        clean.value = scrub_hud_stat_text(&clean.value);
        clean
    }

    /// Formats the scrubbed stat value paired with its `▲` / `▼` / `=` comparison glyph
    /// (**UNVERIFIED** host readability helper).
    pub fn formatted_value_with_arrow(&self) -> String {
        let val = scrub_hud_stat_text(&self.value);
        let glyph = self.compare.delta_glyph();
        if glyph.is_empty() {
            val
        } else {
            format!("{val} {glyph}")
        }
    }
}

impl HudGroundLootCardView {
    /// Returns a sanitized copy with every stat row's text scrubbed so `"NaN"` / `"inf"` never
    /// reach `p1.outerequip.equipcard` (**UNVERIFIED** host guard).
    pub fn with_scrubbed_stats(&self) -> Self {
        let mut clean = self.sanitized();
        for row in &mut clean.stat_rows {
            row.value = scrub_hud_stat_text(&row.value);
        }
        clean
    }

    /// Updates `action_prompt` with the live backpack slot counter (`"Backpack 12/12 — FULL"` when
    /// at capacity) plus `Hold [E] Equip` guidance when direct-swap is available (**UNVERIFIED**).
    pub fn with_backpack_capacity_prompt(
        mut self,
        used: usize,
        capacity: usize,
        can_direct_equip: bool,
    ) -> Self {
        let prompt = if capacity > 0 && used >= capacity {
            if can_direct_equip {
                format!("Backpack {used}/{capacity} — FULL  |  Hold [E] Equip")
            } else {
                format!("Backpack {used}/{capacity} — FULL")
            }
        } else if capacity > 0 {
            if can_direct_equip {
                format!("[E] Pick Up ({used}/{capacity})  |  Hold [E] Equip")
            } else {
                format!("[E] Pick Up ({used}/{capacity})")
            }
        } else if can_direct_equip {
            "[E] Pick Up  |  Hold [E] Equip".to_string()
        } else {
            "[E] Pick Up".to_string()
        };
        self.action_prompt = Some(prompt);
        self
    }
}

impl GroundLootStatRow {
    /// Builds a scrubbed, polarity-aware [`GroundLootStatRow`] for `_root.__ow_weapon_card` across
    /// all weapon, shield, grenade, and class mod stats. Respects lower-is-better stats
    /// (`ReloadTime`, `RechargeDelay`, `FuseTime`) and scrubs `NaN`/`Inf` to `"--"` (**UNVERIFIED**).
    pub fn from_compared_stat(
        label: &str,
        candidate: f64,
        equipped: Option<f64>,
        pellets: Option<u32>,
        decimals: u8,
        suffix: &str,
    ) -> Self {
        let mult = f64::from(pellets.unwrap_or(1).max(1));
        let cand_total = if candidate.is_finite() {
            candidate * mult
        } else {
            f64::NAN
        };
        let value_text = format_scrubbed_hud_stat_value(candidate, pellets, decimals, suffix);
        let arrow = HudLootCompareArrow::compare_stat_values(label, cand_total, equipped);
        let delta = match arrow {
            HudLootCompareArrow::Better => 1_i8,
            HudLootCompareArrow::Worse => -1_i8,
            HudLootCompareArrow::Equal | HudLootCompareArrow::None => 0_i8,
        };
        Self::new(label.trim(), value_text, delta)
    }

    /// Returns a sanitized copy with `value_text` scrubbed of `"NaN"` / `"inf"` tokens.
    pub fn scrubbed(&self) -> Self {
        let mut clean = self.sanitized();
        clean.value_text = scrub_hud_stat_text(&clean.value_text);
        clean
    }

    /// Crisp delta glyph (`"▲"` upgrade, `"▼"` downgrade, `"="` equal; **UNVERIFIED**).
    pub const fn arrow_glyph(&self) -> &'static str {
        if self.compare_delta > 0 {
            "▲"
        } else if self.compare_delta < 0 {
            "▼"
        } else {
            "="
        }
    }
}

impl GroundLootCardSnapshot {
    /// Returns a sanitized copy with every stat row scrubbed of `"NaN"` / `"inf"` tokens.
    pub fn with_scrubbed_stats(&self) -> Self {
        let mut clean = self.sanitized();
        for row in &mut clean.stat_rows {
            row.value_text = scrub_hud_stat_text(&row.value_text);
        }
        clean
    }

    /// Formats the backpack slot counter shown on full/active ground-loot cards
    /// (`"Backpack 12/12 — FULL"` when at capacity, `"Backpack 5/12"` when open; **UNVERIFIED**).
    pub fn format_backpack_slot_header(used: usize, capacity: usize) -> String {
        if capacity > 0 && used >= capacity {
            format!("Backpack {used}/{capacity} — FULL")
        } else if capacity > 0 {
            format!("Backpack {used}/{capacity}")
        } else {
            format!("Backpack {used}")
        }
    }

    /// Formats the `Hold [E] Equip` / `Hold [E] Take All` action label with NaN-safe progress
    /// percentage when a hold is actively charging (**UNVERIFIED** host prompt).
    pub fn format_hold_action_prompt(
        can_direct_equip: bool,
        take_all_available: bool,
        hold_progress: f32,
    ) -> Option<String> {
        let base = match (can_direct_equip, take_all_available) {
            (true, true) => "Hold [E] Equip / Take All",
            (true, false) => "Hold [E] Equip",
            (false, true) => "Hold [E] Take All",
            (false, false) => return None,
        };
        let progress = sanitize_unit_frac(hold_progress);
        let pct = (f64::from(progress) * 100.0).round().clamp(0.0, 100.0) as u32;
        if pct == 0 {
            Some(base.to_string())
        } else {
            Some(format!("{base} ({pct}%)"))
        }
    }

    /// Surfaces backpack slot capacity (`"Backpack 12/12 — FULL"` when at capacity) and
    /// `Hold [E] Equip` / `Hold [E] Take All` progress directly on this ground-loot card so the
    /// player instantly knows why normal `[E]` pickup failed or that Hold-`[E]` can direct-swap
    /// (**UNVERIFIED** host UX polish).
    pub fn apply_backpack_capacity_prompts(
        &mut self,
        used: usize,
        capacity: usize,
        can_direct_equip: bool,
        take_all_available: bool,
        hold_progress: f32,
    ) {
        let clamped_progress = sanitize_unit_frac(hold_progress);
        self.hold_progress_0_to_1 = clamped_progress;
        self.primary_prompt = if capacity > 0 && used >= capacity {
            Self::format_backpack_slot_header(used, capacity)
        } else if capacity > 0 {
            format!("[E] Pick Up  ({used}/{capacity})")
        } else {
            "[E] Pick Up".to_string()
        };
        self.hold_prompt =
            Self::format_hold_action_prompt(can_direct_equip, take_all_available, clamped_progress);
    }
}

impl HudViewportLayout {
    /// Projects a `1280x720` stage rect `[x_min, y_min, x_max, y_max]` into target viewport
    /// pixels, clamping strictly inside `[0, viewport_width] x [0, viewport_height]` with finite
    /// ordered bounds (`x0 <= x1`, `y0 <= y1`) and zero panics on degenerate viewports
    /// (**UNVERIFIED** host helper).
    pub fn project_stage_rect_clamped(&self, stage_rect: [f64; 4]) -> [f64; 4] {
        let sx0 = if stage_rect[0].is_finite() {
            stage_rect[0].clamp(0.0, HUD_STAGE_WIDTH)
        } else {
            0.0
        };
        let sy0 = if stage_rect[1].is_finite() {
            stage_rect[1].clamp(0.0, HUD_STAGE_HEIGHT)
        } else {
            0.0
        };
        let sx1 = if stage_rect[2].is_finite() {
            stage_rect[2].clamp(sx0, HUD_STAGE_WIDTH)
        } else {
            sx0
        };
        let sy1 = if stage_rect[3].is_finite() {
            stage_rect[3].clamp(sy0, HUD_STAGE_HEIGHT)
        } else {
            sy0
        };
        let p0 = self.project_stage_to_viewport(sx0, sy0);
        let p1 = self.project_stage_to_viewport(sx1, sy1);
        let max_w = if self.viewport_width.is_finite() && self.viewport_width > 0.0 {
            self.viewport_width
        } else {
            HUD_STAGE_WIDTH
        };
        let max_h = if self.viewport_height.is_finite() && self.viewport_height > 0.0 {
            self.viewport_height
        } else {
            HUD_STAGE_HEIGHT
        };
        let x0 = p0[0].clamp(0.0, max_w);
        let y0 = p0[1].clamp(0.0, max_h);
        let x1 = p1[0].clamp(x0, max_w);
        let y1 = p1[1].clamp(y0, max_h);
        [x0, y0, x1, y1]
    }
}

/// Computed native Scaleform `"objective clip"` sub-clip state (`above`, `below`, `edgeArrow`,
/// `edgeArrow._rotation`, `objective.optional`) derived from player-relative minimap coordinates
/// and optional elevation / optionality metadata (`±180 uu` threshold, **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapObjectiveClipState {
    pub above: bool,
    pub below: bool,
    pub edge_arrow: bool,
    pub edge_arrow_rotation_deg: f64,
    pub optional: bool,
    pub clamped_x: f64,
    pub clamped_y: f64,
}

/// Evaluates native minimap `"objective clip"` sub-clip visibility and edge-arrow rotation from
/// unclamped yaw-rotated minimap coordinates `(raw_x, raw_y)`, optional vertical delta
/// `dz_uu = target_z - player_z` (`±MINIMAP_ELEVATION_THRESHOLD_UU` = `±180.0 uu`), and `optional`
/// flag (**UNVERIFIED** live).
pub fn compute_minimap_objective_clip_state(
    raw_x: f64,
    raw_y: f64,
    dz_uu: Option<f64>,
    optional: bool,
) -> MinimapObjectiveClipState {
    let finite = raw_x.is_finite() && raw_y.is_finite();
    let (clamped_x, clamped_y, edge_arrow, edge_arrow_rotation_deg) = if finite {
        let f = minimap_edge_factor(raw_x, raw_y);
        let off_radar = (f - 1.0).abs() > 1e-9;
        if off_radar {
            let rot = minimap_wrap180(atan2_f64(raw_y, raw_x).to_degrees());
            (minimap_twip(raw_x * f), minimap_twip(raw_y * f), true, rot)
        } else {
            (minimap_twip(raw_x), minimap_twip(raw_y), false, 0.0)
        }
    } else {
        (0.0, 0.0, false, 0.0)
    };
    let elev = dz_uu
        .map(classify_minimap_elevation)
        .unwrap_or(MinimapElevation::Level);
    MinimapObjectiveClipState {
        above: elev == MinimapElevation::Above,
        below: elev == MinimapElevation::Below,
        edge_arrow,
        edge_arrow_rotation_deg,
        optional,
        clamped_x,
        clamped_y,
    }
}

impl Bl2HudDriver {
    /// Creates a new driver bound to a loaded `UI_HUD/HUD.swf` [`MovieHandle`].
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            layout_3d_applied: false,
            apply_3d_turn: true,
            use_gpu_hud_warp: false,
            post_boot_seconds: 0.0,
            p1_keys: BTreeSet::new(),
            last: AppliedHudCache::default(),
            skill_class_overlay: None,
            active_training: None,
            training_closing: false,
            active_cash_delta: None,
            cash_closing: false,
            desired_ground_loot_card: None,
            applied_ground_loot_card: None,
            desired_weapon_card: None,
            minimap_meta: None,
            minimap_extra_markers: None,
            minimap_movie_sent: None,
            minimap_fog_applied: false,
            minimap_fog_wait_ticks: 0,
            minimap_fog_states: BTreeMap::new(),
            minimap_scale_sent: false,
            minimap_attached_icons: BTreeSet::new(),
            last_minimap_pose: None,
            last_minimap_icons: BTreeMap::new(),
            played_init_frames: BTreeSet::new(),
            last_bootup_trigger_sec: None,
            active_bootup_playing: None,
            active_bootup_elapsed_sec: 0.0,
            bootup_saw_frame_gt_1: false,
            bootup_frame1_retried: false,
            bootup_auto_dismissed: None,
            inspected_init_instances: BTreeSet::new(),
            bootup_subclip_scan_due: false,
            active_subtitle: None,
            use_ring_transitions: false,
            ring_fade_remaining_sec: 0.0,
            ring_fading_out: false,
            reload_strings: HudReloadPromptStrings::default(),
            reload_prompt_reapply_ticks: 0,
            reload_prompt_check_due: false,
            mission_notifications_base_y: None,
            echo_active: false,
            echo_closing: false,
            echo_closing_remaining_sec: 0.0,
            angel_static_remaining_sec: 0.0,
            oneshot_anim_remaining_sec: 0.0,
            native_xp_remaining_sec: 0.0,
            native_xp_elapsed_sec: 0.0,
            native_xp_saw_playing: false,
            native_xp_stalled_retried: false,
            native_xp_total_frames: 0.0,
            world_discovery_elapsed: None,
            pending_mission_bkgd_widths: Vec::new(),
            mission_notifications_touched: false,
            use_screen_space_vog_overlay: true,
            ads_blend: 0.0,
            scoped_ads: false,
            sprinting: false,
            hip_crosshair_hidden: false,
            critical_health_warning_active: false,
            mission_tracker_unlocked: true,
            use_scaled_health_bootup: false,
            level_up_triggers_fired: 0,
            hud_toast_queue: HudToastQueue::new(),
            last_hud_toast_id: None,
            last_hud_toast_alpha_pct: None,
            last_hud_toast_visible: None,
            avm_calls_total: 0,
        }
    }

    /// Configures localized `p1.reload.desc` strings (`WillowMenu.int` `ToolTipsKB_Reload` /
    /// `ToolTipsKB_OutOfAmmo`) used when `p1.reload` enters `"reload"` or `"empty"`.
    pub fn set_reload_prompt_strings(&mut self, strings: HudReloadPromptStrings) {
        self.reload_strings = strings;
        self.last.reload_prompt = None;
    }

    /// Returns the currently configured localized `p1.reload.desc` prompt strings.
    pub fn reload_prompt_strings(&self) -> &HudReloadPromptStrings {
        &self.reload_strings
    }

    /// Attaches extracted per-level tactical map metadata so `p1.minimapEcho.minimap` renders
    /// BL2's native rotating tactical map SWF, landmarks, and objective icons.
    pub fn set_minimap_metadata(&mut self, meta: HudMinimapMetadata) {
        self.minimap_meta = Some(meta);
        self.minimap_movie_sent = None;
        self.minimap_fog_applied = false;
        self.minimap_fog_wait_ticks = 0;
        self.minimap_fog_states.clear();
        self.minimap_scale_sent = false;
        self.last_minimap_pose = None;
    }

    /// True when a valid per-level tactical map SWF URL has been attached to this HUD driver.
    pub fn has_minimap_metadata(&self) -> bool {
        self.minimap_meta
            .as_ref()
            .is_some_and(|m| !m.movie_url.trim().is_empty())
    }

    /// Sets or clears additive rich minimap markers (ground loot rarity dots, `±180 uu` elevation
    /// chevrons for enemies/NPCs/objectives/loot, and perimeter-clamped off-radar objective edge
    /// arrows) rendered onto persistent `p1.minimapEcho.minimap.__ow_mm_extra`
    /// (Lane WD-1, **UNVERIFIED** live).
    pub fn set_minimap_extra_markers(&mut self, extra: Option<&HudMinimapExtraMarkers>) {
        self.minimap_extra_markers = extra.cloned();
    }

    /// Returns the currently queued additive [`HudMinimapExtraMarkers`], if any.
    pub fn minimap_extra_markers(&self) -> Option<&HudMinimapExtraMarkers> {
        self.minimap_extra_markers.as_ref()
    }

    /// True while `p1.minimapEcho.minimap` has requested its tactical map SWF and is still
    /// waiting for `mapPlaceholder` to finish loading so fog-of-war blobs can be uncovered.
    pub fn needs_minimap_fog_tick(&self) -> bool {
        const MAX_MINIMAP_FOG_WAIT_TICKS: u8 = 60;
        self.minimap_movie_sent.is_some()
            && !self.minimap_fog_applied
            && self.minimap_fog_wait_ticks < MAX_MINIMAP_FOG_WAIT_TICKS
            && self
                .minimap_meta
                .as_ref()
                .is_some_and(|m| !m.fog_blobs.is_empty())
    }

    /// Underlying [`MovieHandle`] owned/driven by this HUD driver.
    pub fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once `_framesloaded >= _totalframes`, `_root` has entered `"16_9"`, and `p1._name == "p1"`.
    pub fn is_booted(&self) -> bool {
        self.booted
    }

    /// True while the native Scaleform `$WillowCompact` boss intro title card (`_root.__ow_boss_card`)
    /// is actively displayed on top of the HUD movie (hiding `p1`).
    pub fn is_boss_intro_active(&self) -> bool {
        self.last.boss_card_active
    }

    /// Enables or disables smooth `p1.ring` `"go"` / `"fade"` timeline transitions (default `false`
    /// for backwards compatibility with immediate `"full"` / `"none"` snapshots; **UNVERIFIED** live).
    pub fn set_ring_transitions(&mut self, enabled: bool) {
        self.use_ring_transitions = enabled;
    }

    /// True while a multi-page dialogue subtitle has upcoming timed segments still awaiting display,
    /// keeping `WindowedUiLayer` at active HUD cadence until the final page is shown.
    pub fn has_active_subtitle_pagination(&self) -> bool {
        self.active_subtitle
            .as_ref()
            .is_some_and(ActiveSubtitlePagination::has_pending_pages)
    }

    /// Number of paginated segments for the currently active dialogue subtitle (`0` when hidden).
    pub fn active_subtitle_page_count(&self) -> usize {
        self.active_subtitle.as_ref().map_or(0, |s| s.pages.len())
    }

    /// Zero-based active page index for the currently displayed dialogue subtitle (`None` when hidden).
    pub fn active_subtitle_page_index(&self) -> Option<usize> {
        self.active_subtitle.as_ref().map(|s| s.active_page)
    }

    /// Clears the `PlayedInitFrames` deduplication set and `0.2 s` trigger cooldown on `p1.init`
    /// (for new sessions or level reloads; `docs/verification/NATIVE_HUD_BOOTUP.md:23-33`).
    pub fn reset_played_init_frames(&mut self) {
        self.played_init_frames.clear();
        self.last_bootup_trigger_sec = None;
        self.active_bootup_playing = None;
        self.active_bootup_elapsed_sec = 0.0;
        self.bootup_saw_frame_gt_1 = false;
        self.bootup_frame1_retried = false;
        self.bootup_auto_dismissed = None;
        self.inspected_init_instances.clear();
        self.bootup_subclip_scan_due = false;
    }

    /// True while any `p1.init` (or synthetic `p1.bootup`) HUD bootup sequence is actively playing.
    pub fn is_hud_bootup_playing(&self) -> bool {
        self.active_bootup_playing.is_some()
    }

    /// True while the primary `p1.init` `"health"` multi-stage ECHO bootup sequence is playing.
    pub fn is_health_bootup_playing(&self) -> bool {
        self.active_bootup_playing
            .is_some_and(|b| b.module == HudBootupModule::Health)
    }

    /// True while the `p1.init` `"objective"` mission-tracker bootup sequence is playing.
    pub fn is_objective_bootup_playing(&self) -> bool {
        self.active_bootup_playing
            .is_some_and(|b| b.module == HudBootupModule::Objective)
    }

    /// True while the critical-health red warning triangle (`<= 25%` HP) is actively lit on a
    /// booted HUD (**UNVERIFIED** native threshold).
    pub fn is_critical_health_warning_active(&self) -> bool {
        self.critical_health_warning_active
    }

    /// Gates whether the top-right mission tracker (`p1.MissionNotifications`) is unlocked for
    /// display after HUD bootup completes (defaults to `true` for backwards compatibility).
    /// Setting `false` during pre-mission opening suppresses quest tracker clutter beneath the
    /// minimap matching `ref_01.png` and `ref_angel_live.png` (**UNVERIFIED** live).
    pub fn set_mission_tracker_unlocked(&mut self, unlocked: bool) {
        self.mission_tracker_unlocked = unlocked;
    }

    /// Returns the total number of native `p1.levelup` (`LEVEL UP!`) SWF animations triggered.
    pub fn level_up_triggers_fired(&self) -> u64 {
        self.level_up_triggers_fired
    }

    /// Enables or disables 30 fps (`1.25x`) rate-scaled `p1.init` `"health"` playback aligned
    /// with Act 2 end (`12.39 s` instead of `15.35 s` at 24 fps). Callers enabling this MUST
    /// advance `RuffleMoviePlayer` with [`Self::effective_swf_advance_dt`].
    pub fn set_use_scaled_health_bootup(&mut self, enabled: bool) {
        self.use_scaled_health_bootup = enabled;
    }

    /// Returns whether 30 fps (`1.25x`) rate-scaled `p1.init` `"health"` playback is enabled.
    pub fn uses_scaled_health_bootup(&self) -> bool {
        self.use_scaled_health_bootup
    }

    /// Returns the effective SWF timeline delta (seconds) to pass to `RuffleMoviePlayer::advance`:
    /// when [`Self::uses_scaled_health_bootup`] is `true` and `p1.init` `"health"` is playing,
    /// scales by [`HUD_BOOTUP_HEALTH_SWF_RATE_SCALE`] (`30/24 = 1.25x`) so F2..F368 finishes in
    /// `~12.27..12.39 s` aligned with Act 2 end (`27.19 s`); otherwise returns `delta_seconds`.
    pub fn effective_swf_advance_dt(&self, delta_seconds: f32) -> f32 {
        if !delta_seconds.is_finite() || delta_seconds <= 0.0 {
            return 0.0;
        }
        if self.use_scaled_health_bootup && self.is_health_bootup_playing() {
            delta_seconds * HUD_BOOTUP_HEALTH_SWF_RATE_SCALE
        } else {
            delta_seconds
        }
    }

    /// Returns whether the top-right mission tracker is unlocked for display once HUD bootup is ready.
    pub fn is_mission_tracker_unlocked(&self) -> bool {
        self.mission_tracker_unlocked
    }

    /// True while `p1.minimapEcho.echo` is finishing its 6-frame `"out"` close animation (`0.25 s`).
    pub fn is_echo_closing(&self) -> bool {
        self.echo_closing
    }

    /// True while Angel's brief entry static interference pulse on `p1.minimapEcho.echo` is active
    /// (**UNVERIFIED** host clean-room stand-in).
    pub fn is_angel_entry_static_active(&self) -> bool {
        self.angel_static_remaining_sec > 0.0
    }

    /// True while any driver-owned transient Flash timeline animation is still settling
    /// (Angel entry static, `p1.ring` fade-out, critical-health warning triangle `Sprite 628`,
    /// one-shot `p1.xpbar.flash` / `p1.health.flash` / `p1.levelup` / `p1.hit*` / `p1.secondwind`
    /// / `p1.shielddown`, training/cash close, or mission backdrop width reconciliation;
    /// **UNVERIFIED** host calibration).
    pub fn has_active_transient_animation(&self) -> bool {
        self.angel_static_remaining_sec > 0.0
            || self.oneshot_anim_remaining_sec > 0.0
            || self.native_xp_remaining_sec > 0.0
            || self.critical_health_warning_active
            || (self.ring_fading_out && self.ring_fade_remaining_sec > 0.0)
            || self.training_closing
            || self.cash_closing
            || !self.pending_mission_bkgd_widths.is_empty()
    }

    /// True once the Scaleform 3D cluster-turn 2D approximation (`hud3d.js`) has been applied to `p1`.
    pub fn is_3d_turn_applied(&self) -> bool {
        self.layout_3d_applied
    }

    /// Enables or disables the 2D 3D-cluster-turn approximation (`true` by default).
    pub fn set_apply_3d_turn(&mut self, enabled: bool) {
        self.apply_3d_turn = enabled;
    }

    /// Enables or disables GPU perspective-warp mode ([`crate::ui::Hud3dWarp`]; default `false`
    /// so headless and legacy 2D affine callers keep exact backwards compatibility; lane
    /// UI-PARITY-WIRE, AI-assisted (Antigravity / Gemini 4 Neon)).
    ///
    /// When enabled, [`Self::apply_hud_3d_turn`] follows `tools/hud_overlay/hud_warp.js`'s
    /// flat-canvas contract: it scales `p1` by [`HUD_3D_SCALE`] (`1.095`, **UNVERIFIED**) about
    /// `(HUD_STAGE_CX, HUD_STAGE_CY)` and skips the 2D affine `project_turned_clip` shrink/reposition
    /// on individual turned child clips, letting the GPU homography shader perform the true 3D
    /// `_yrotation` warp without double-transforming the HUD.
    pub fn set_gpu_hud_warp(&mut self, enabled: bool) {
        self.use_gpu_hud_warp = enabled;
    }

    /// True when [`Self::apply_hud_3d_turn`] leaves turned child clips flat inside `p1` for GPU
    /// perspective warping ([`crate::ui::Hud3dWarp`]).
    pub fn gpu_hud_warp(&self) -> bool {
        self.use_gpu_hud_warp
    }

    /// Controls whether Voice-of-God callers (`Angel` / `Lilith`) are rendered by the screen-space
    /// `Part_VoG_Echo` translucent hologram (`AngelVogPass`) rather than the right-hand Scaleform
    /// ECHO box (`p1.minimapEcho.echo` / legacy procedural `__ow_angel_holo`).
    ///
    /// Defaults to `true`, matching live `ORACLE-LIVE-1` (`angel_vog.json`, `ref_angel_live.png`):
    /// while Angel speaks via `Part_VoG_Echo`, `p1.minimapEcho.echo` stays idle on Frame 1 with
    /// empty `name.text` and zero procedural vector face. Set `false` only to opt back into the
    /// legacy procedural stand-in.
    pub fn set_use_screen_space_vog_overlay(&mut self, enabled: bool) {
        self.use_screen_space_vog_overlay = enabled;
    }

    /// Returns whether screen-space `Part_VoG_Echo` suppression is enabled for VoG callers
    /// (`Angel` / `Lilith`). Defaults to `true`.
    pub fn use_screen_space_vog_overlay(&self) -> bool {
        self.use_screen_space_vog_overlay
    }

    /// Updates ADS blend (`0.0..=1.0`), scoped-optic flag, and sprint flag controlling
    /// `p1.crosshairs.outer._visible` while `p1.crosshairs._visible` stays `true`
    /// (confirmed live in `ORACLE-LIVE-1` `weapon_ads_rig.json` & `ref_pistol_hip.png` vs
    /// `ref_pistol_ads.png`: hipfire -> `outer._visible = true`, ADS / sprint -> `false`).
    pub fn set_ads_crosshair_state(&mut self, ads_blend: f32, scoped: bool, sprinting: bool) {
        self.ads_blend = sanitize_unit_frac(ads_blend);
        self.scoped_ads = scoped;
        self.sprinting = sprinting;
    }

    /// Explicit override hiding `p1.crosshairs.outer._visible` (e.g. from host `hide_hip_crosshair`
    /// while aiming down sights or sprinting; live `ORACLE-LIVE-1` `weapon_ads_rig.json`).
    pub fn set_hip_crosshair_hidden(&mut self, hidden: bool) {
        self.hip_crosshair_hidden = hidden;
    }

    /// Returns `true` when `p1.crosshairs.outer._visible` should be hidden due to full ADS
    /// (`ads_blend >= HUD_ADS_CROSSHAIR_HIDE_THRESHOLD`), scoped zoom, sprinting, or explicit
    /// suppression (`set_hip_crosshair_hidden`).
    pub fn is_hip_crosshair_hidden(&self) -> bool {
        self.hip_crosshair_hidden
            || self.scoped_ads
            || self.sprinting
            || (self.ads_blend.is_finite() && self.ads_blend >= HUD_ADS_CROSSHAIR_HIDE_THRESHOLD)
    }

    /// Cumulative count of AVM1 bridge calls issued by this driver (for diagnostics and diff-skip tests).
    pub fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// Sets the 6-Vault-Hunter action-skill class, active-duration drain, kill-skill buff slots
    /// (capped at [`MAX_HUD_SKILL_BUFF_SLOTS`] = 5), and shield-breaking pulse overlay to push on
    /// the next [`Self::sync_state`] / [`Self::tick`] without requiring callers to modify
    /// [`Bl2HudState`] construction.
    pub fn apply_skill_class_state(&mut self, state: &Bl2HudSkillClassOverlay) {
        let buffs = state
            .active_buffs
            .iter()
            .take(MAX_HUD_SKILL_BUFF_SLOTS)
            .map(|b| HudSkillBuffSlot {
                label: b.label.clone(),
                remaining_frac: sanitize_unit_frac(b.remaining_frac),
                stacks: b.stacks,
                is_debuff: b.is_debuff,
            })
            .collect();
        self.skill_class_overlay = Some(Bl2HudSkillClassOverlay {
            class_icon: state.class_icon,
            action_skill_active_frac: state.action_skill_active_frac.map(sanitize_unit_frac),
            active_buffs: buffs,
            shield_breaking_pulse: state.shield_breaking_pulse,
        });
    }

    /// Clears any explicit [`Bl2HudSkillClassOverlay`] set via [`Self::apply_skill_class_state`],
    /// returning to reading class/skill/buff fields directly from [`Bl2HudState`].
    pub fn clear_skill_class_state(&mut self) {
        self.skill_class_overlay = None;
    }

    /// Returns the active [`HudVaultHunterIcon`] (from the pending overlay if set, else the last
    /// synced class icon, defaulting to [`HudVaultHunterIcon::Siren`]).
    pub fn class_icon(&self) -> HudVaultHunterIcon {
        if let Some(ref ov) = self.skill_class_overlay {
            ov.class_icon
        } else {
            self.last.class_icon.unwrap_or(HudVaultHunterIcon::Siren)
        }
    }

    /// Returns the current `p1.character` frame index (`2..=6`) driven by this HUD driver.
    pub fn class_icon_frame(&self) -> u32 {
        if let Some(ref ov) = self.skill_class_overlay {
            ov.class_icon.character_frame()
        } else {
            self.last.character_frame.unwrap_or(MAYA_CHARACTER_FRAME)
        }
    }

    /// Returns the number of active kill-skill / buff slots (`0..=5`) currently tracked by this driver.
    pub fn active_buff_count(&self) -> usize {
        if let Some(ref ov) = self.skill_class_overlay {
            ov.active_buffs.len().min(MAX_HUD_SKILL_BUFF_SLOTS)
        } else {
            self.last.buff_slots.iter().filter(|s| s.is_some()).count()
        }
    }

    /// Displays BL2's native left-side blue ECHO training text panel (`p1.training`, `AddTrainingText`
    /// path in `docs/verification/COMBAT_DOWN_RESPAWN.md`) for `duration_sec` seconds, then closes it
    /// cleanly via `"out"` once expired (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
    /// clip timing & background height padding).
    ///
    /// Passing a non-positive/non-finite duration or blank `title` + `body` clears any active panel.
    pub fn show_training_text(&mut self, title: &str, body: &str, duration_sec: f32) {
        let valid_dur = duration_sec.is_finite() && duration_sec > 0.0;
        if !valid_dur || (title.trim().is_empty() && body.trim().is_empty()) {
            if self.active_training.take().is_some() {
                self.training_closing = true;
            }
            return;
        }
        self.active_training = Some(ActiveTrainingText {
            title: title.to_string(),
            body: body.to_string(),
            remaining_sec: duration_sec.min(120.0),
            opened: false,
            text_pushed: false,
        });
        self.training_closing = false;
    }

    /// Returns `(title, body, remaining_sec)` while a native training text notice is active.
    pub fn active_training_text(&self) -> Option<(&str, &str, f32)> {
        self.active_training
            .as_ref()
            .map(|t| (t.title.as_str(), t.body.as_str(), t.remaining_sec))
    }

    /// Displays BL2's native HUD rolling cash counter (`p1.slotmachine.credits`) at `new_balance` and,
    /// when `delta < 0`, plays the bold red `-$<fee>` floating readout (`p1.moneyRemoval` label
    /// `"ganked"`, `p1.moneyRemoval.inner.moneyText`; `docs/verification/HUD_PARITY.md` line 34;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** display timeout).
    pub fn show_cash_delta(&mut self, new_balance: i32, delta: i32) {
        self.active_cash_delta = Some(ActiveCashDelta {
            new_balance: new_balance.clamp(0, MAX_DISPLAY_CREDITS),
            delta,
            remaining_sec: HUD_CASH_DELTA_DISPLAY_SECONDS,
            pushed: false,
        });
        self.cash_closing = false;
    }

    /// Returns `(new_balance, delta, remaining_sec)` while a native HUD cash-delta readout is active.
    pub fn active_cash_delta(&self) -> Option<(i32, i32, f32)> {
        self.active_cash_delta
            .as_ref()
            .map(|c| (c.new_balance, c.delta, c.remaining_sec))
    }

    /// Queues or clears the native BL2 Scaleform ground-loot comparison card (`p1.outerequip.equipcard` in
    /// `UI_HUD.HUD`, plus optional `p1.tools` prompt when `Bl2HudState::use_prompt` is unset) to be
    /// diff-pushed on the next [`Self::sync_state`] / [`Self::tick`] / [`Self::sync_after_advance`]
    /// (Lane WF5; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live in-game).
    ///
    /// Inputs are sanitized, clamped, and scrubbed so non-finite `"NaN"`/`"inf"` stat text never
    /// reaches Flash (`rarity_color_rgb` to `0.0..=1.0`, `level_req` to `0..=99`, `value_credits`
    /// to `0..=99_999_999`, `stat_rows` capped at [`MAX_GROUND_LOOT_STAT_ROWS`] = 7).
    /// Passing `None` hides `p1.outerequip` (`"off"` + `_visible = false`) cleanly.
    pub fn sync_ground_loot_card(&mut self, card: Option<&HudGroundLootCardView>) {
        self.desired_ground_loot_card = card.map(HudGroundLootCardView::with_scrubbed_stats);
    }

    /// Returns the currently queued sanitized [`HudGroundLootCardView`], or `None` when hidden.
    pub fn active_ground_loot_card(&self) -> Option<&HudGroundLootCardView> {
        self.desired_ground_loot_card.as_ref()
    }

    /// Queues or clears the rich in-world `Weapon_Card` ground loot inspection popup rendered on
    /// persistent `_root.__ow_weapon_card` (title, rarity header, manufacturer, item type, level,
    /// cash value, up to 5 stat rows with green/red/neutral compare arrows, optional element/RGB,
    /// red flavor text, primary prompt, and `Hold [E] Equip` progress bar; Lane WD-1, **UNVERIFIED** live).
    ///
    /// Additive to [`Self::sync_ground_loot_card`] so existing callers and `HudSnapshot` initializers
    /// remain 100% backwards-compatible. Scrubs `"NaN"`/`"inf"` stat strings cleanly. Passing `None`
    /// hides `_root.__ow_weapon_card` cleanly.
    pub fn set_ground_loot_card(&mut self, card: Option<&GroundLootCardSnapshot>) {
        self.desired_weapon_card = card.map(GroundLootCardSnapshot::with_scrubbed_stats);
    }

    /// Returns the currently queued sanitized [`GroundLootCardSnapshot`], or `None` when hidden.
    pub fn ground_loot_card(&self) -> Option<&GroundLootCardSnapshot> {
        self.desired_weapon_card.as_ref()
    }

    /// Displays or refreshes (coalescing without stacking or flickering) the Full-Backpack HUD
    /// denied toast (`_root.__ow_denied_toast`) showing `"Backpack {used}/{capacity} — FULL"` and
    /// Hold-`[E]` direct-equip guidance (**UNVERIFIED** host tuning).
    pub fn show_backpack_full_toast(
        &mut self,
        player: &mut RuffleMoviePlayer,
        used: usize,
        capacity: usize,
    ) -> Result<(), MovieError> {
        let cap_header = if capacity > 0 {
            let eff_used = used.max(capacity);
            format!("Backpack {eff_used}/{capacity} — FULL  |  Hold [E] to Equip")
        } else {
            "Backpack FULL  |  Hold [E] to Equip".to_string()
        };
        self.show_pickup_denied_toast(
            player,
            "backpack_full",
            "BACKPACK FULL",
            &cap_header,
            HUD_DENIED_TOAST_DEFAULT_DURATION_SEC,
        )
    }

    /// Displays or refreshes (coalescing without stacking or flickering) an Ammo-Full HUD denied
    /// toast (`_root.__ow_denied_toast`) for `ammo_label` (e.g. `"Pistol"`, `"SMG"`, `"Shotgun"`,
    /// or empty for `"ALL AMMO FULL"`; **UNVERIFIED** host tuning).
    pub fn show_ammo_full_toast(
        &mut self,
        player: &mut RuffleMoviePlayer,
        ammo_label: &str,
    ) -> Result<(), MovieError> {
        let clean = ammo_label.trim();
        let (dedupe_key, header, detail) = if clean.is_empty() {
            (
                "ammo_full:all".to_string(),
                "ALL AMMO FULL".to_string(),
                "All ammo reserves at maximum capacity".to_string(),
            )
        } else {
            let slug = compact_stat_key(clean);
            let upper = clean.to_ascii_uppercase();
            (
                format!("ammo_full:{slug}"),
                format!("{upper} AMMO FULL"),
                format!("{clean} ammo reserve at maximum capacity"),
            )
        };
        self.show_pickup_denied_toast(
            player,
            &dedupe_key,
            &header,
            &detail,
            HUD_DENIED_TOAST_DEFAULT_DURATION_SEC,
        )
    }

    /// Displays or coalesces a pickup-denied HUD banner on persistent `_root.__ow_denied_toast`
    /// with finite lifetime decay (**UNVERIFIED** host tuning). Repeated calls with the same
    /// `dedupe_key` while visible refresh `remainingSec` and increment `repeatCount` in-place
    /// without stacking clips or flickering visibility.
    pub fn show_pickup_denied_toast(
        &mut self,
        player: &mut RuffleMoviePlayer,
        dedupe_key: &str,
        header: &str,
        detail: &str,
        duration_sec: f32,
    ) -> Result<(), MovieError> {
        self.sync_pickup_denied_toast_clip(player, dedupe_key, header, detail, duration_sec)
    }

    /// Returns `Some((header, detail, remaining_sec, repeat_count))` while `_root.__ow_denied_toast`
    /// is actively visible and unexpired, or `None` when hidden/expired.
    pub fn active_denied_toast(
        &self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<Option<(String, String, f32, u32)>, MovieError> {
        self.read_active_denied_toast(player)
    }

    /// Immediately clears and hides `_root.__ow_denied_toast` if present.
    pub fn clear_denied_toast(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.hide_denied_toast_clip(player)
    }

    /// Enqueues a notification into the driver's live [`HudToastQueue`] for rendering onto
    /// `_root.__ow_hud_toast` (**UNVERIFIED** host stand-in).
    pub fn push_hud_toast(
        &mut self,
        kind: HudToastKind,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Option<u64> {
        self.hud_toast_queue.push(kind, title, detail)
    }

    /// Read-only access to the driver's live [`HudToastQueue`].
    pub fn hud_toast_queue(&self) -> &HudToastQueue {
        &self.hud_toast_queue
    }

    /// Mutable access to the driver's live [`HudToastQueue`].
    pub fn hud_toast_queue_mut(&mut self) -> &mut HudToastQueue {
        &mut self.hud_toast_queue
    }

    /// Synchronizes `_root.__ow_hud_toast` with the driver's live [`HudToastQueue`], hiding
    /// cleanly when empty or suppressed (`!allow_visible`; **UNVERIFIED** live).
    pub fn sync_hud_toast_queue(
        &mut self,
        player: &mut RuffleMoviePlayer,
        allow_visible: bool,
    ) -> Result<(), MovieError> {
        let active = self.hud_toast_queue.active().cloned();
        self.sync_hud_toast_item(player, active.as_ref(), allow_visible)
    }

    /// Returns `Some((kind_name, title, detail, alpha_01, remaining_sec))` while
    /// `_root.__ow_hud_toast` is visible and unexpired, or `None` when hidden/empty.
    pub fn active_hud_toast(
        &self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<Option<(String, String, String, f32, f32)>, MovieError> {
        self.read_active_hud_toast(player)
    }

    /// Clears the driver's [`HudToastQueue`] and hides `_root.__ow_hud_toast` cleanly.
    pub fn clear_hud_toast(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.hud_toast_queue.clear();
        self.hide_hud_toast_clip(player)
    }

    /// Reference `1280x720` stage bounds `[x_min, y_min, x_max, y_max]` for `_root.__ow_denied_toast`
    /// (**UNVERIFIED** host layout).
    pub const fn denied_toast_stage_bounds() -> [f64; 4] {
        HUD_DENIED_TOAST_STAGE_RECT
    }

    /// Reference `1280x720` stage bounds `[x_min, y_min, x_max, y_max]` for `_root.__ow_weapon_card`
    /// (**UNVERIFIED** host layout).
    pub const fn weapon_card_stage_bounds() -> [f64; 4] {
        HUD_WEAPON_CARD_STAGE_RECT
    }

    /// Reference `1280x720` stage bounds `[x_min, y_min, x_max, y_max]` for `_root.__ow_boss_bar`
    /// (Wave 20 #3; **UNVERIFIED** host layout).
    pub const fn boss_bar_stage_bounds() -> [f64; 4] {
        HUD_BOSS_BAR_STAGE_RECT
    }

    /// Projects `_root.__ow_boss_bar` into target viewport pixels with strict finite clamping and
    /// zero panics on `0x0`, `1x1`, negative, `NaN`, or `Inf` viewports (Wave 20 #3; **UNVERIFIED**).
    pub fn boss_bar_viewport_bounds(viewport_w: f64, viewport_h: f64) -> [f64; 4] {
        let layout = compute_hud_viewport_layout(viewport_w, viewport_h);
        layout.project_stage_rect_clamped(HUD_BOSS_BAR_STAGE_RECT)
    }

    /// Filters alive bosses, sanitizes all fractions/text, and caps at
    /// [`crate::overlay::MAX_BOSS_HEALTH_BARS`] for Scaleform `_root.__ow_boss_bar` sync
    /// (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
    pub fn sanitize_boss_bars_for_sync(
        bosses: &[crate::overlay::BossHealthBarView],
    ) -> Vec<crate::overlay::BossHealthBarView> {
        bosses
            .iter()
            .filter(|b| b.is_alive())
            .take(crate::overlay::MAX_BOSS_HEALTH_BARS)
            .map(crate::overlay::BossHealthBarView::sanitized)
            .collect()
    }

    /// Builds a deterministic, N6-clean `;`-delimited payload for `_root.__ow_boss_bar.serialized`
    /// (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
    pub fn serialize_boss_bars_for_sync(
        player_level: u32,
        bosses: &[crate::overlay::BossHealthBarView],
    ) -> String {
        Self::sanitize_boss_bars_for_sync(bosses)
            .into_iter()
            .map(|b| b.to_serialized_token(player_level))
            .collect::<Vec<_>>()
            .join(";")
    }

    /// Projects `_root.__ow_denied_toast` into target viewport pixels for any resolution
    /// (`1280x720`, `1920x1080`, `2560x1440`, `3840x2160`) with strict finite clamping and zero
    /// panics on `0x0`, `1x1`, negative, `NaN`, or `Inf` viewports (**UNVERIFIED**).
    pub fn denied_toast_viewport_bounds(viewport_w: f64, viewport_h: f64) -> [f64; 4] {
        let layout = compute_hud_viewport_layout(viewport_w, viewport_h);
        layout.project_stage_rect_clamped(HUD_DENIED_TOAST_STAGE_RECT)
    }

    /// Projects `_root.__ow_weapon_card` into target viewport pixels for any resolution
    /// (`1280x720`, `1920x1080`, `2560x1440`, `3840x2160`) with strict finite clamping and zero
    /// panics on `0x0`, `1x1`, negative, `NaN`, or `Inf` viewports (**UNVERIFIED**).
    pub fn weapon_card_viewport_bounds(viewport_w: f64, viewport_h: f64) -> [f64; 4] {
        let layout = compute_hud_viewport_layout(viewport_w, viewport_h);
        layout.project_stage_rect_clamped(HUD_WEAPON_CARD_STAGE_RECT)
    }

    /// Validates and computes viewport-clamped bounds for `_root.__ow_denied_toast` (recording
    /// safe finite anchor coords when the clip exists) with zero panics on `0x0`/`1x1` viewports
    /// (**UNVERIFIED**).
    pub fn apply_denied_toast_viewport(
        &mut self,
        player: &mut RuffleMoviePlayer,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<[f64; 4], MovieError> {
        let bounds = Self::denied_toast_viewport_bounds(viewport_w, viewport_h);
        if matches!(
            player.get_variable(self.movie, &format!("{HUD_DENIED_TOAST_ROOT_CLIP}._visible"))?,
            AsValue::Bool(_)
        ) {
            self.set_number(
                player,
                &format!("{HUD_DENIED_TOAST_ROOT_CLIP}._x"),
                HUD_DENIED_TOAST_STAGE_RECT[0],
            )?;
            self.set_number(
                player,
                &format!("{HUD_DENIED_TOAST_ROOT_CLIP}._y"),
                HUD_DENIED_TOAST_STAGE_RECT[1],
            )?;
        }
        Ok(bounds)
    }

    /// Advances the HUD movie by `delta_seconds`, completes the boot sequence if needed, and diff-pushes
    /// `state` into `p1.*` clips. Returns `Ok(true)` once booted and synced, `Ok(false)` while still
    /// waiting for movie boot.
    pub fn tick(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let swf_dt = self.effective_swf_advance_dt(delta_seconds);
        let _ = player.advance(self.movie, swf_dt)?;
        self.sync_after_advance(player, state, delta_seconds)
    }

    /// Completes the boot sequence if needed, diff-pushes `state` into `p1.*`, and applies the Scaleform
    /// 3D cluster turn once `HUD_3D_SETTLE_SECONDS` has elapsed (avoiding `p1.character`'s transient
    /// boot-in flare bounds). Used by [`crate::play::ui_layer::WindowedUiLayer`] after advancing the
    /// movie once so callbacks and timeline stepping are never duplicated.
    pub fn sync_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.try_boot(player)?;
        }
        if !self.booted {
            return Ok(false);
        }
        if delta_seconds.is_finite() && delta_seconds > 0.0 {
            self.post_boot_seconds += delta_seconds;
            if self.active_bootup_playing.is_some() {
                self.active_bootup_elapsed_sec += delta_seconds;
                self.bootup_subclip_scan_due = true;
            }
            if self
                .last
                .reload_prompt
                .as_ref()
                .is_some_and(|(lbl, _)| *lbl != "none")
            {
                self.reload_prompt_check_due = true;
            }
            if let Some(sub) = self.active_subtitle.as_mut()
                && sub.pages.len() > 1
            {
                sub.elapsed_sec += delta_seconds;
            }
            if self.ring_fading_out && self.ring_fade_remaining_sec > 0.0 {
                self.ring_fade_remaining_sec =
                    (self.ring_fade_remaining_sec - delta_seconds).max(0.0);
            }
            if self.echo_closing && self.echo_closing_remaining_sec > 0.0 {
                self.echo_closing_remaining_sec =
                    (self.echo_closing_remaining_sec - delta_seconds).max(0.0);
            }
            if self.angel_static_remaining_sec > 0.0 {
                self.angel_static_remaining_sec =
                    (self.angel_static_remaining_sec - delta_seconds).max(0.0);
            }
            if self.oneshot_anim_remaining_sec > 0.0 {
                self.oneshot_anim_remaining_sec =
                    (self.oneshot_anim_remaining_sec - delta_seconds).max(0.0);
            }
            if self.native_xp_remaining_sec > 0.0 {
                self.native_xp_remaining_sec =
                    (self.native_xp_remaining_sec - delta_seconds).max(0.0);
                self.native_xp_elapsed_sec += delta_seconds;
            }
            if let Some(tr) = self.active_training.as_mut()
                && tr.opened
            {
                tr.remaining_sec = (tr.remaining_sec - delta_seconds).max(0.0);
                if tr.remaining_sec <= 0.0 {
                    self.active_training = None;
                    self.training_closing = true;
                }
            }
            if let Some(cd) = self.active_cash_delta.as_mut()
                && cd.pushed
            {
                cd.remaining_sec = (cd.remaining_sec - delta_seconds).max(0.0);
                if cd.remaining_sec <= 0.0 {
                    self.active_cash_delta = None;
                    self.cash_closing = true;
                }
            }
            if let Some((_, elapsed)) = self.world_discovery_elapsed.as_mut() {
                *elapsed += delta_seconds;
            }
            self.tick_denied_toast_decay(player, delta_seconds)?;
            self.hud_toast_queue.tick(delta_seconds);
        }
        let pending_bkgd = if delta_seconds.is_finite() && delta_seconds > 0.0 {
            std::mem::take(&mut self.pending_mission_bkgd_widths)
        } else {
            Vec::new()
        };
        self.mission_notifications_touched = false;
        self.sync_state(player, state)?;
        if !pending_bkgd.is_empty() && !self.mission_notifications_touched {
            self.reconcile_mission_bkgd_widths_after_advance(player, &pending_bkgd)?;
        }
        if self.apply_3d_turn
            && !self.layout_3d_applied
            && self.post_boot_seconds >= HUD_3D_SETTLE_SECONDS
        {
            self.apply_hud_3d_turn(player)?;
        }
        Ok(true)
    }

    /// Runs the boot check (`_framesloaded >= _totalframes`, jump root to `"none"` then `"16_9"`, wait
    /// for `p1._name == "p1"`, hide `bossModule` and unused coop/modal clips).
    pub fn try_boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<bool, MovieError> {
        if self.booted {
            return Ok(true);
        }
        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if total <= 0.0 || loaded < total {
            return Ok(false);
        }
        let p1_name = self.get_string(player, "p1._name")?;
        if p1_name.as_deref() != Some("p1") {
            self.goto_and_stop_label(player, None, "none")?;
            self.goto_and_stop_label(player, None, "16_9")?;
            let p1_after = self.get_string(player, "p1._name")?;
            if p1_after.as_deref() != Some("p1") {
                return Ok(false);
            }
        }

        // Suppress unnamed `_root` sibling clips placed on `"16_9"` alongside `p1` (specifically
        // `UI_HUD/HUD.swf` Sprite `935` at `depth=664`, whose Frame 2 spawns 15 `Sprite 933` /
        // `Shape 930` `#081343` white-bordered digistruct particles calling Scaleform `tweenTo`
        // with `_z: 16000`; if `Tween` stalls or prewarm finishes under 0.3 s wall-clock, those
        // 15 dark boxes freeze permanently over the center crosshair). Stopping and hiding them
        // immediately on frame 1 prevents them from ever spawning or stalling.
        if let Ok(root_keys) = player.list_keys(self.movie, "_root") {
            self.avm_calls_total += 1;
            for key in root_keys {
                if key.starts_with("instance") && key != "p1" {
                    let _ = self.goto_and_stop_frame(player, Some(&key), 1);
                    let _ = self.set_bool(player, &format!("{key}._visible"), false);
                }
            }
        }

        // Cache direct child names of `p1` so we only touch clips that actually exist in the movie.
        let keys = player.list_keys(self.movie, "p1")?;
        self.avm_calls_total += 1;
        self.p1_keys = keys.into_iter().collect();

        for clip in BOOT_HIDDEN_CLIPS {
            if self.p1_keys.contains(*clip) {
                self.set_bool(player, &format!("p1.{clip}._visible"), false)?;
            }
        }
        // Hide native target enemy health bar (`p1.ring`) on boot until an enemy is aimed at or damaged.
        if self.p1_keys.contains("ring") {
            self.goto_and_stop_label(player, Some("p1.ring"), "none")?;
            self.set_bool(player, "p1.ring._visible", false)?;
        }
        // Keep Chapter 1 HUD digistruct bootup (`p1.init` in real `UI_HUD/HUD.swf`, or `p1.bootup`
        // in synthetic clips) stopped and hidden during normal gameplay.
        if self.p1_keys.contains("init") {
            self.goto_and_stop_label(player, Some("p1.init"), "none")?;
            self.set_bool(player, "p1.init._visible", false)?;
        }
        if self.p1_keys.contains("bootup") {
            self.goto_and_stop_label(player, Some("p1.bootup"), "none")?;
            self.set_bool(player, "p1.bootup._visible", false)?;
        }
        // Keep native low-ammo / out-of-ammo prompt (`p1.reload`, Sprite 568) hidden on `"none"` at boot.
        if self.p1_keys.contains("reload") {
            self.goto_and_stop_label(player, Some("p1.reload"), "none")?;
            self.set_bool(player, "p1.reload._visible", false)?;
            self.set_string(player, "p1.reload.desc", "")?;
        }
        // Park native XP gain callout (`p1.xp`, Sprite 640, 38 frames) idle on `"stop"` at boot
        // (confirmed live in `ORACLE-LIVE-1` `glacial_world_truth.json` `xp_trace` row 0:
        // `p1.xp._currentframe = 1.0`, `p1.xp.xp._visible = false`).
        if self.p1_keys.contains("xp") {
            self.goto_and_stop_label(player, Some("p1.xp"), "stop")?;
            self.set_bool(player, "p1.xp.xp._visible", false)?;
            self.set_bool(player, "p1.xp._visible", false)?;
        }
        // Capture unshifted `p1.MissionNotifications._y` baseline on boot so ECHO caller overlap
        // clearance can shift down and restore cleanly (lane W4-ECHO-TRACKER-OVERLAP; UNVERIFIED live).
        if self.p1_keys.contains("MissionNotifications") {
            let base_y = self.get_number(player, "p1.MissionNotifications._y")?;
            if base_y.is_finite() {
                self.mission_notifications_base_y = Some(base_y);
            }
        }
        // Establish clean idle baselines for story HUD clips so default frames emit 0 extra AVM1 calls.
        self.last.world_discovery = Some(None);
        self.last.echo_caller = Some(None);
        self.last.mission_fanfare = Some(None);
        self.last.hud_bootup = Some(AppliedHudBootup::default());
        self.last.hud_booted = Some(true);
        self.last.character_visible = Some(true);
        self.last.p1_visible = Some(true);
        self.last.world_waypoint = Some(None);
        self.last.reload_prompt = Some(("none", String::new()));
        self.echo_active = false;
        self.echo_closing = false;
        self.echo_closing_remaining_sec = 0.0;
        self.world_discovery_elapsed = None;
        self.booted = true;
        Ok(true)
    }

    /// Diff-pushes `state` into the booted `UI_HUD.HUD` movie (`p1.*`). No-op until [`is_booted`] is true.
    pub fn sync_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
    ) -> Result<(), MovieError> {
        if !self.booted {
            return Ok(());
        }

        // 0. Native 2x supersampled `$WillowCompact` boss intro title card (`_root.__ow_boss_card`,
        //    depth `19_500`). While active, hides `p1` (matching BL2 `SeqAct_ToggleCinematicMode`)
        //    and hides dialogue subtitles, returning cleanly so gameplay HUD clips do not churn.
        self.sync_boss_intro_card(player, state.boss_intro_card.as_ref())?;
        if state.boss_intro_card.is_some() {
            self.sync_dialog_subtitle(player, None, None, false)?;
            self.sync_world_waypoint(player, None, false)?;
            self.sync_xp_popups(player, &[], false)?;
            self.sync_weapon_card_overlay(player, false)?;
            self.sync_denied_toast_from_state(player, None, false)?;
            self.sync_hud_toast_item(player, None, false)?;
            self.sync_minimap_extra_overlay(player, false, None)?;
            self.sync_target_enemy_proc_icons(player, false, ElementalProcMask::EMPTY)?;
            self.sync_boss_enemy_proc_icons(player, false, ElementalProcMask::EMPTY)?;
            self.sync_reload_prompt(player, state, true)?;
            return Ok(());
        }

        // 0a. Poll active `p1.init` bootup completion BEFORE evaluating `health_bootup_in_flight`
        //     so the exact tick `p1.init` finishes (F368 / `"none"` / fly-in dismiss / timeout /
        //     injured interrupt) immediately restores crosshairs, mission tracker, world discovery,
        //     waypoint, XP popups, and all HUD modules without stalling in idle HUD cache.
        self.poll_hud_bootup_completion(player, state)?;

        // 0b. Pre-ECHO HUD chrome gating (`!state.hud_booted` hides core gameplay bars, crosshairs,
        //     minimap, and mission notifications so only world subtitles and `[E]` interact prompt show).
        //     When `hud_booted` flips `false -> true` alongside `HudBootupModule::Health`, keep
        //     `health`, `shield`, `bullets`, `grenades`, `character`, `xpbar`, `levelClassMod`,
        //     `minimapEcho.minimap`, `MissionNotifications`, and `crosshairs` hidden so `p1.init`
        //     F2 -> F134 -> F229 -> F335 owns their progressive reveal with zero 1-frame pop.
        let health_bootup_starting = state.hud_booted
            && !self.is_health_bootup_playing()
            && state.hud_bootup.as_ref().is_some_and(|b| {
                b.active
                    && b.module == HudBootupModule::Health
                    && (!self.p1_keys.contains("init") || !self.played_init_frames.contains("health"))
                    && self.bootup_auto_dismissed.is_none_or(|d| {
                        !(d.active && d.module == b.module && d.sequence_id == b.sequence_id)
                    })
            });
        let health_bootup_in_flight =
            state.hud_booted && (self.is_health_bootup_playing() || health_bootup_starting);
        let objective_bootup_starting = state.hud_booted
            && !self.is_objective_bootup_playing()
            && state.hud_bootup.as_ref().is_some_and(|b| {
                b.active
                    && b.module == HudBootupModule::Objective
                    && (!self.p1_keys.contains("init")
                        || !self.played_init_frames.contains("objective"))
                    && self.bootup_auto_dismissed.is_none_or(|d| {
                        !(d.active && d.module == b.module && d.sequence_id == b.sequence_id)
                    })
            });
        let objective_bootup_in_flight =
            state.hud_booted && (self.is_objective_bootup_playing() || objective_bootup_starting);
        let mission_tracker_ready = state.hud_booted
            && !health_bootup_in_flight
            && !objective_bootup_in_flight
            && self.mission_tracker_unlocked;
        self.sync_hud_booted_chrome(player, state.hud_booted, health_bootup_in_flight)?;

        // Resolve effective class icon, character frame, icon path, active-duration drain, buffs,
        // and shield-break pulse (explicit `apply_skill_class_state` overlay takes precedence over `state`).
        let effective_class_icon = self
            .skill_class_overlay
            .as_ref()
            .map(|ov| ov.class_icon)
            .unwrap_or(state.class_icon);
        let char_frame = if let Some(ref ov) = self.skill_class_overlay {
            ov.class_icon.character_frame()
        } else if state.class_icon != HudVaultHunterIcon::Siren
            && state.character_frame == MAYA_CHARACTER_FRAME
        {
            state.class_icon.character_frame()
        } else {
            state.character_frame.max(1)
        };
        let effective_icon_path: Option<String> = if let Some(ref ov) = self.skill_class_overlay {
            Some(ov.class_icon.skill_icon_path().to_string())
        } else if state.class_icon != HudVaultHunterIcon::Siren
            && state.skill_icon_path.as_deref() == Some(MAYA_SKILL_ICON_PATH)
        {
            Some(state.class_icon.skill_icon_path().to_string())
        } else {
            state.skill_icon_path.clone()
        };
        let effective_active_remaining = if let Some(ref ov) = self.skill_class_overlay {
            ov.action_skill_active_frac
        } else {
            state.skill_active_remaining
        };
        let effective_shield_pulse = if let Some(ref ov) = self.skill_class_overlay {
            ov.shield_breaking_pulse
        } else {
            state.shield_breaking_pulse
        };

        // 1. Character frame MUST come first so `p1.character.cooldown` exists on frames 2..=6.
        //    Gate BL2's Action Skill icon until Level 5: below Level 5, hide `p1.character` and
        //    hold frame `1` (`"none"`) so the green Siren icon does not glow READY at Level 1.
        //    Also hide the bottom-left health/shield/action-skill cluster during FFYL (`Downed` /
        //    `BleedingOut`, verified in `local/realgame/full_parity_ref/11_real_ffyl.png`).
        let is_injured_down = matches!(state.down_phase, DownPhase::Downed | DownPhase::BleedingOut);
        let skill_unlocked = state.level >= HUD_ACTION_SKILL_UNLOCK_LEVEL;
        let effective_char_frame = if skill_unlocked { char_frame } else { 1 };
        let char_visible =
            state.hud_booted && skill_unlocked && !health_bootup_in_flight && !is_injured_down;
        if self.p1_keys.contains("character") && self.last.character_visible != Some(char_visible) {
            self.set_bool(player, "p1.character._visible", char_visible)?;
            self.last.character_visible = Some(char_visible);
        }
        if self.last.character_frame != Some(effective_char_frame) {
            self.goto_and_stop_frame(player, Some("p1.character"), effective_char_frame)?;
            self.last.character_frame = Some(effective_char_frame);
            // Changing character frame resets `p1.character.cooldown` state, so invalidate icon & cooldown cache.
            self.last.skill_icon_path = None;
            self.last.skill_cooldown_frame = None;
        }
        self.last.class_icon = Some(effective_class_icon);

        // 2. Class action-skill icon (`UI_HUD_AAIcons/AA-<Class>.swf` or DLC `AAIcon-*`).
        if skill_unlocked {
            if let Some(ref icon_path) = effective_icon_path {
                if self.last.skill_icon_path.as_deref() != Some(icon_path.as_str()) {
                    self.invoke_raw(
                        player,
                        "p1.character.cooldown.icon.placeholderTexture.loadMovie",
                        &[AsValue::String(icon_path.clone())],
                    )?;
                    self.last.skill_icon_path = Some(icon_path.clone());
                }
            }
        }

        // 3. Health bar, rounded integer text & critical-health warning triangle (`HUD_PARITY.md`).
        //    In `UI_HUD/HUD.swf`, `p1.health` (`Sprite 630` / `952`) places the pulsing red
        //    warning triangle (`Sprite 629 -> Sprite 628`, 23-frame fade-in + `"loop"`) on frames
        //    `67..=99` and removes it on frame `100`. Keeping any alive health (`health > 0`) on
        //    frames `1..=99` and pulsing `p1.health.flash` + keeping transient animation stepping
        //    active while `health_frac <= 0.25` lights up the red warning triangle cleanly
        //    (matching `ref_01.png` / `ref_angel_live.png`; threshold **UNVERIFIED** native).
        let health_visible = state.hud_booted && !health_bootup_in_flight && !is_injured_down;
        if self.p1_keys.contains("health") && self.last.health_visible != Some(health_visible) {
            self.set_bool(player, "p1.health._visible", health_visible)?;
            self.last.health_visible = Some(health_visible);
        }
        let hp_fill = if state.max_health.is_finite() && state.max_health > 0.0 {
            state.health / state.max_health
        } else {
            0.0
        };
        let hp_alive = state.health.is_finite() && state.health > 0.0 && state.max_health.is_finite() && state.max_health > 0.0;
        let hp_frame = if hp_alive {
            bar_frame_down(hp_fill).min(99)
        } else {
            bar_frame_down(hp_fill)
        };
        if self.last.health_frame != Some(hp_frame) {
            self.goto_and_stop_frame(player, Some("p1.health"), hp_frame)?;
            self.last.health_frame = Some(hp_frame);
        }
        let hp_text = format_rounded_pool(state.health);
        if self.last.health_text.as_deref() != Some(hp_text.as_str()) {
            self.set_text_field(player, "p1.health.health_disp", &hp_text)?;
            self.last.health_text = Some(hp_text);
        }
        let crit_health_active =
            state.hud_booted && !health_bootup_in_flight && is_critical_health(state.health, state.max_health);
        self.critical_health_warning_active = crit_health_active;
        if self.last.critical_health_warning != Some(crit_health_active) {
            if self.p1_keys.contains("health") {
                if crit_health_active {
                    let _ = self.goto_and_play_label(player, Some("p1.health.flash"), "go");
                    self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(0.8);
                } else if self.last.critical_health_warning == Some(true) {
                    let _ = self.goto_and_stop_label(player, Some("p1.health.flash"), "stop");
                }
            }
            self.last.critical_health_warning = Some(crit_health_active);
        }

        // 4. Shield bar & rounded integer text (`"none"` when no shield equipped).
        let (sh_target, sh_text, sh_equipped) = match (state.shield, state.max_shield) {
            (Some(sh), Some(max_sh)) if max_sh.is_finite() && max_sh > 0.0 => (
                BarTarget::Frame(bar_frame_down(sh / max_sh)),
                Some(format_rounded_pool(sh)),
                true,
            ),
            _ => (BarTarget::Label("none"), None, false),
        };
        let sh_visible =
            state.hud_booted && sh_equipped && !health_bootup_in_flight && !is_injured_down;
        if self.p1_keys.contains("shield") && self.last.shield_visible != Some(sh_visible) {
            self.set_bool(player, "p1.shield._visible", sh_visible)?;
            self.last.shield_visible = Some(sh_visible);
        }
        if self.last.shield_bar.as_ref() != Some(&sh_target) {
            self.apply_bar_target(player, "p1.shield", &sh_target)?;
            self.last.shield_bar = Some(sh_target);
        }
        if let Some(text) = sh_text {
            if self.last.shield_text.as_deref() != Some(text.as_str()) {
                self.set_text_field(player, "p1.shield.shield_disp", &text)?;
                self.last.shield_text = Some(text);
            }
        } else {
            self.last.shield_text = None;
        }

        // 5. Weapon ammo bar, text (`<mag>&#160;/&#160;<reserve>`), ammo icon, and crosshairs.
        let bullets_visible = state.hud_booted && state.weapon_out && !health_bootup_in_flight;
        if self.p1_keys.contains("bullets") && self.last.bullets_visible != Some(bullets_visible) {
            self.set_bool(player, "p1.bullets._visible", bullets_visible)?;
            self.last.bullets_visible = Some(bullets_visible);
        }
        // Crosshair visibility (confirmed live in `ORACLE-LIVE-1` `weapon_ads_rig.json` and
        // `ref_pistol_hip.png` vs `ref_pistol_ads.png`): `p1.crosshairs._visible` stays `true`
        // once HUD bootup completes with a weapon equipped, while `p1.crosshairs.outer._visible`
        // hides cleanly during full ADS (`ads_blend >= 0.85` / scoped) and sprint, and restores
        // cleanly during hipfire.
        let crosshairs_visible = state.hud_booted && state.weapon_out && !health_bootup_in_flight;
        let crosshairs_outer_visible = crosshairs_visible && !self.is_hip_crosshair_hidden();
        if self.p1_keys.contains("crosshairs") {
            if self.last.crosshairs_visible != Some(crosshairs_visible) {
                self.set_bool(player, "p1.crosshairs._visible", crosshairs_visible)?;
                self.last.crosshairs_visible = Some(crosshairs_visible);
            }
            if self.last.crosshairs_outer_visible != Some(crosshairs_outer_visible) {
                self.set_bool(
                    player,
                    "p1.crosshairs.outer._visible",
                    crosshairs_outer_visible,
                )?;
                self.last.crosshairs_outer_visible = Some(crosshairs_outer_visible);
            }
        }
        let bullets_target = if !state.weapon_out {
            BarTarget::Label("noWeapon")
        } else {
            let fill = if state.ammo_clip_size > 0 {
                state.ammo_in_clip.max(0) as f32 / state.ammo_clip_size as f32
            } else {
                0.0
            };
            BarTarget::Frame(bar_frame_down(fill))
        };
        if self.last.bullets_bar.as_ref() != Some(&bullets_target) {
            self.apply_bar_target(player, "p1.bullets", &bullets_target)?;
            self.last.bullets_bar = Some(bullets_target);
        }
        if state.weapon_out {
            let ammo_text = match state.ammo_reserve {
                Some(res) => format_ratio_nbsp(state.ammo_in_clip.max(0), res.max(0)),
                None => format!("{}", state.ammo_in_clip.max(0)),
            };
            if self.last.ammo_text.as_deref() != Some(ammo_text.as_str()) {
                self.set_text_field(player, "p1.bullets.bullet_c", &ammo_text)?;
                self.last.ammo_text = Some(ammo_text);
            }
            let wf = weapon_hud_frames(state.weapon_family);
            if self.last.weapon_outer != Some(wf.outer_frame) {
                self.goto_and_stop_frame(player, Some("p1.crosshairs.outer"), wf.outer_frame)?;
                self.last.weapon_outer = Some(wf.outer_frame);
                // Switching crosshair outer frame resets the inner `weapon` clip; force spread re-push.
                self.last.weapon_spread = None;
            }
            let spread = state
                .crosshair_spread_frame
                .map(|f| f.clamp(1, 30))
                .unwrap_or_else(|| crosshair_spread_frame(wf.spread_frame, state.crosshair_bloom));
            if self.last.weapon_spread != Some(spread) {
                self.goto_and_stop_frame(player, Some("p1.crosshairs.outer.weapon"), spread)?;
                self.last.weapon_spread = Some(spread);
            }
            if self.last.weapon_ammo_icon != Some(wf.ammo_icon_frame) {
                self.goto_and_stop_frame(player, Some("p1.bullets.bullet_icon"), wf.ammo_icon_frame)?;
                self.last.weapon_ammo_icon = Some(wf.ammo_icon_frame);
            }
        } else {
            self.last.ammo_text = None;
            self.last.weapon_ammo_icon = None;
        }

        // 6. Grenades bar & text (`"none"` when max == 0).
        let gr_visible = state.hud_booted && state.grenades_max > 0 && !health_bootup_in_flight;
        if self.p1_keys.contains("grenades") && self.last.grenades_visible != Some(gr_visible) {
            self.set_bool(player, "p1.grenades._visible", gr_visible)?;
            self.last.grenades_visible = Some(gr_visible);
        }
        let (gr_target, gr_text) = if state.grenades_max == 0 {
            (BarTarget::Label("none"), None)
        } else {
            let fill = (state.grenades.min(state.grenades_max) as f32) / (state.grenades_max as f32);
            (
                BarTarget::Frame(bar_frame_down(fill)),
                Some(format_ratio_nbsp(
                    state.grenades as i32,
                    state.grenades_max as i32,
                )),
            )
        };
        if self.last.grenades_bar.as_ref() != Some(&gr_target) {
            self.apply_bar_target(player, "p1.grenades", &gr_target)?;
            self.last.grenades_bar = Some(gr_target);
        }
        if let Some(text) = gr_text {
            if self.last.grenade_text.as_deref() != Some(text.as_str()) {
                self.set_text_field(player, "p1.grenades.grenadesDisp", &text)?;
                self.last.grenade_text = Some(text);
            }
        } else {
            self.last.grenade_text = None;
        }

        // 7. XP bar, zero-padded level, and class-mod title.
        let xpf = xp_frame(state.xp_fraction);
        if self.last.xp_frame != Some(xpf) {
            self.goto_and_stop_frame(player, Some("p1.xpbar"), xpf)?;
            self.last.xp_frame = Some(xpf);
        }
        let cur_xp_frac = sanitize_unit_frac(state.xp_fraction);
        // Detect authentic in-game XP wrap-around single-level advance (`level == prev + 1` with
        // XP bar wrapping from higher progress back down), never firing on save-load level jumps
        // (e.g. `1 -> 5` or `1 -> 55`) and deferring cache updates while `p1.init` Health runs.
        let xp_wrap_level_up = matches!(
            self.last.xp_progress,
            Some((prev_lvl, prev_frac))
                if state.level == prev_lvl.saturating_add(1) && cur_xp_frac + 1.0e-5 < prev_frac
        );
        let xp_increased = match self.last.xp_progress {
            Some((prev_lvl, prev_frac)) => {
                state.level > prev_lvl
                    || (state.level == prev_lvl && cur_xp_frac > prev_frac + 1.0e-5)
            }
            None => false,
        };
        if xp_increased && state.hud_booted && !health_bootup_in_flight && self.p1_keys.contains("xpbar") {
            let _ = self.goto_and_play_label(player, Some("p1.xpbar.flash"), "go");
            self.oneshot_anim_remaining_sec =
                self.oneshot_anim_remaining_sec.max(HUD_XPBAR_FLASH_DURATION_SEC);
        }
        if !health_bootup_in_flight || self.last.xp_progress.is_none() {
            self.last.xp_progress = Some((state.level, cur_xp_frac));
        }
        let lvl_text = format_level_text(state.level);
        if self.last.level_text.as_deref() != Some(lvl_text.as_str()) {
            self.set_text_field(player, "p1.levelClassMod.level", &lvl_text)?;
            self.last.level_text = Some(lvl_text);
        }
        if self.last.class_mod_text.as_deref() != Some(state.class_mod_text.as_str()) {
            self.set_text_field(player, "p1.levelClassMod.comm", &state.class_mod_text)?;
            self.last.class_mod_text = Some(state.class_mod_text.clone());
        }

        // 8. 6-Vault-Hunter Action Skill active duration drain & cooldown (`ACTION_SKILL_HUD.md`).
        match effective_active_remaining {
            None => {
                if self.last.skill_emblem_label != Some("none") {
                    self.goto_and_stop_label(player, Some("p1.activeAbility"), "none")?;
                    self.last.skill_emblem_label = Some("none");
                    self.last.skill_emblem_bar = None;
                }
            }
            Some(rem) => {
                let target_label = effective_class_icon.active_ability_label();
                if self.last.skill_emblem_label != Some(target_label) {
                    self.goto_and_stop_label(player, Some("p1.activeAbility"), target_label)?;
                    self.last.skill_emblem_label = Some(target_label);
                    self.last.skill_emblem_bar = None;
                }
                if let Some(bar_path) = effective_class_icon.active_ability_bar_path() {
                    let bar_f = action_skill_active_bar_frame(rem);
                    if self.last.skill_emblem_bar != Some(bar_f) {
                        self.goto_and_stop_frame(player, Some(bar_path), bar_f)?;
                        self.last.skill_emblem_bar = Some(bar_f);
                    }
                }
            }
        }
        if skill_unlocked {
            let eff_cooldown = if effective_active_remaining.is_some() {
                1.0
            } else {
                state.skill_cooldown_remaining
            };
            let cd_frame = action_skill_cooldown_frame(eff_cooldown);
            if self.last.skill_cooldown_frame != Some(cd_frame) {
                self.goto_and_stop_frame(player, Some("p1.character.cooldown"), cd_frame)?;
                self.last.skill_cooldown_frame = Some(cd_frame);
            }
        }

        // 8b. Kill-skill / buff slots (`p1.triggeredSkills.rush1..=rush5`, capped at 5; UNVERIFIED live).
        // Each `rushN` clip in `UI_HUD.HUD` places a baked magenta placeholder square at
        // `p1.triggeredSkills.rushN.placeholderTexture` on frames `respondSkills` (4),
        // `triggeredSkills` (5), and `flaskBuff` (6). Load the active class's staged action-skill
        // icon SWF into `placeholderTexture` (or hide `placeholderTexture` if no icon SWF loads)
        // so the raw magenta placeholder rectangle never renders (**UNVERIFIED** live).
        let buff_icon_path: Option<String> = effective_icon_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let desired_buffs: [Option<AppliedBuffSlot>; MAX_HUD_SKILL_BUFF_SLOTS] = {
            let slice: &[HudSkillBuffSlot] = match self.skill_class_overlay.as_ref() {
                Some(ov) => &ov.active_buffs,
                None => &state.active_buffs,
            };
            std::array::from_fn(|idx| {
                slice.get(idx).map(|slot| AppliedBuffSlot {
                    frame_label: slot.rush_frame_label(),
                    cooldown_frame: slot.cooldown_frame(),
                    stacks_text: slot.stacking_text(),
                    icon_path: buff_icon_path.clone(),
                })
            })
        };
        for (idx, desired) in desired_buffs.into_iter().enumerate() {
            if self.last.buff_slots[idx] != desired {
                if self.p1_keys.contains("triggeredSkills") {
                    let slot_path = format!("p1.triggeredSkills.rush{}", idx + 1);
                    let placeholder_path = format!("{slot_path}.placeholderTexture");
                    match &desired {
                        Some(slot) => {
                            let (
                                was_none,
                                label_changed,
                                cooldown_changed,
                                stacks_changed,
                                icon_changed,
                            ) = match self.last.buff_slots[idx].as_ref() {
                                None => (true, true, true, true, true),
                                Some(prev) => {
                                    let lc = prev.frame_label != slot.frame_label;
                                    (
                                        false,
                                        lc,
                                        lc || prev.cooldown_frame != slot.cooldown_frame,
                                        lc || prev.stacks_text != slot.stacks_text,
                                        lc || prev.icon_path != slot.icon_path,
                                    )
                                }
                            };
                            if label_changed {
                                self.goto_and_stop_label(player, Some(&slot_path), slot.frame_label)?;
                            }
                            if was_none {
                                self.set_bool(player, &format!("{slot_path}._visible"), true)?;
                            }
                            if icon_changed {
                                match slot.icon_path.as_deref() {
                                    Some(icon_url) => {
                                        self.set_bool(
                                            player,
                                            &format!("{placeholder_path}._visible"),
                                            true,
                                        )?;
                                        self.invoke_raw(
                                            player,
                                            &format!("{placeholder_path}.loadMovie"),
                                            &[AsValue::String(icon_url.to_string())],
                                        )?;
                                        // If `loadMovie` could not replace the baked placeholder
                                        // (e.g. an optional DLC icon SWF was not staged), hide the
                                        // raw magenta placeholder clip rather than rendering magenta.
                                        if let Some(loaded_url) = self.get_string(
                                            player,
                                            &format!("{placeholder_path}._url"),
                                        )? && loaded_url
                                            .to_ascii_lowercase()
                                            .ends_with("/hud.swf")
                                        {
                                            self.set_bool(
                                                player,
                                                &format!("{placeholder_path}._visible"),
                                                false,
                                            )?;
                                        }
                                    }
                                    None => {
                                        self.set_bool(
                                            player,
                                            &format!("{placeholder_path}._visible"),
                                            false,
                                        )?;
                                    }
                                }
                            }
                            if cooldown_changed {
                                self.goto_and_stop_frame(
                                    player,
                                    Some(&format!("{slot_path}.cooldown")),
                                    slot.cooldown_frame,
                                )?;
                            }
                            if stacks_changed {
                                self.set_text_field(
                                    player,
                                    &format!("{slot_path}.stackingText"),
                                    &slot.stacks_text,
                                )?;
                            }
                        }
                        None => {
                            self.goto_and_stop_label(player, Some(&slot_path), "none")?;
                            self.set_bool(player, &format!("{slot_path}._visible"), false)?;
                        }
                    }
                }
                self.last.buff_slots[idx] = desired;
            }
        }

        // 8c. Shield-breaking pulse (`p1.shielddown` rising edge -> `"go"`; UNVERIFIED live).
        if effective_shield_pulse && !self.last.shield_breaking_pulse && self.p1_keys.contains("shielddown") {
            self.goto_and_play_label(player, Some("p1.shielddown"), "go")?;
            self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(0.6);
        }
        self.last.shield_breaking_pulse = effective_shield_pulse;

        // 9. Fight For Your Life (`p1.dying1`) & Second Wind (`p1.secondwind`).
        let is_injured = matches!(state.down_phase, DownPhase::Downed | DownPhase::BleedingOut);
        let bleed_ratio = state.ffyl_remaining_ratio.unwrap_or(state.bleedout_remaining);
        let desired_down = AppliedDown {
            injured: is_injured,
            bleed_frame: if is_injured {
                bar_frame_down(bleed_ratio)
            } else {
                1
            },
            title: state.injured_title.clone(),
            tip: state.injured_tip.clone(),
        };
        if self.last.down.as_ref() != Some(&desired_down) {
            if self.p1_keys.contains("dying1") {
                if !desired_down.injured {
                    self.goto_and_stop_label(player, Some("p1.dying1"), "off")?;
                } else {
                    let was_injured = self.last.down.as_ref().is_some_and(|d| d.injured);
                    if !was_injured {
                        self.goto_and_stop_label(player, Some("p1.dying1"), "fight")?;
                    }
                    self.goto_and_stop_frame(player, Some("p1.dying1.bleedout"), desired_down.bleed_frame)?;
                    if let Some(ref title) = desired_down.title {
                        self.set_text_field(player, "p1.dying1.fight", title)?;
                    }
                    // Verified in `WillowGame.int` (`InjuredTooltipString1=GET A KILL TO REVIVE`)
                    // and `local/realgame/full_parity_ref/11_real_ffyl.png`: override the SWF's
                    // mixed-case authoring placeholder `"Get a Kill to Revive!"` with BL2's
                    // uppercase `"GET A KILL TO REVIVE"` whenever `injured_tip` is unset.
                    let tip_text = desired_down
                        .tip
                        .as_deref()
                        .unwrap_or("GET A KILL TO REVIVE");
                    self.set_text_field(player, "p1.dying1.suicide", tip_text)?;
                }
            }
            self.last.down = Some(desired_down);
        }
        let trigger_second_wind = state.second_wind_count > self.last.second_wind_count
            || (state.second_wind_active && !self.last.second_wind_active);
        if trigger_second_wind {
            if self.p1_keys.contains("secondwind") {
                if let Some(ref text) = state.second_wind_text {
                    self.set_text_field(player, "p1.secondwind.inner.text1", text)?;
                    self.set_text_field(player, "p1.secondwind.inner.text2", text)?;
                }
                self.goto_and_play_label(player, Some("p1.secondwind"), "go")?;
                self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(1.2);
            }
            self.last.second_wind_count = self.last.second_wind_count.max(state.second_wind_count);
        }
        self.last.second_wind_active = state.second_wind_active;

        // 10. Mission tracker (`p1.MissionNotifications.Module1..6`).
        //     Gate writes and visibility cleanly on HUD bootup + mission module readiness:
        //     suppress while pre-ECHO (`!state.hud_booted`), while `p1.init` `"health"` or
        //     `"objective"` bootup is in flight, or while `mission_tracker_unlocked` is `false`
        //     so quest tracker text never clutters the minimap during the opening before ECHO /
        //     mission HUD activation (`ref_01.png`, `ref_angel_live.png`; **UNVERIFIED** live).
        let desired_mission_fanfare = if !mission_tracker_ready {
            None
        } else {
            resolve_mission_fanfare(state.mission_fanfare.as_ref())
        };
        let desired_mission_tracker = if !mission_tracker_ready {
            None
        } else {
            state.mission_tracker.clone()
        };
        let mut mission_tracker_applied = false;
        if self.last.mission_tracker.as_ref() != Some(&desired_mission_tracker) {
            if desired_mission_fanfare.is_none() {
                self.apply_mission_tracker(player, desired_mission_tracker.as_ref())?;
                mission_tracker_applied = true;
            }
            self.last.mission_tracker = Some(desired_mission_tracker.clone());
        }
        if self.p1_keys.contains("MissionNotifications")
            && self.last.mission_notifications_visible != Some(mission_tracker_ready)
        {
            self.set_bool(player, "p1.MissionNotifications._visible", mission_tracker_ready)?;
            self.last.mission_notifications_visible = Some(mission_tracker_ready);
        }

        // 11. Interaction / use prompt (`p1.tools` + bound `desc` variable), falling back to the active
        //     ground-loot comparison card's `action_prompt` when `state.use_prompt` is unset.
        //     When the right-hand ground-loot comparison card (`p1.outerequip`) is visible, condense
        //     verbose item-name pickup prompts (`[E] PICK UP [LEGENDARY] ... | HOLD [E] EQUIP`) to
        //     BL2's crisp `[E] PICK UP` / `[E] EQUIP` so `p1.tools.desc` never overlaps the card
        //     (preserving active hold-progress percentages when charging Hold `[E]`; **UNVERIFIED**).
        let effective_use_prompt: Option<UsePromptState> = match state.use_prompt.clone() {
            Some(mut prompt) => {
                if let Some(card) = self.desired_ground_loot_card.as_ref()
                    && (prompt.frame.eq_ignore_ascii_case("pickup")
                        || prompt.frame.eq_ignore_ascii_case("guns"))
                    && !prompt.text.contains('%')
                {
                    let condensed = card
                        .action_prompt
                        .as_deref()
                        .map(UsePromptState::infer_from_prompt)
                        .filter(|p| !p.text.is_empty())
                        .map(|p| p.text)
                        .unwrap_or_else(|| {
                            if prompt.frame.eq_ignore_ascii_case("guns") {
                                "[E] EQUIP".to_string()
                            } else {
                                "[E] PICK UP".to_string()
                            }
                        });
                    prompt.text = condensed;
                }
                Some(prompt)
            }
            None => self
                .desired_ground_loot_card
                .as_ref()
                .and_then(|c| c.action_prompt.as_deref())
                .map(UsePromptState::infer_from_prompt)
                .filter(|p| !p.text.is_empty()),
        };
        if self.last.use_prompt.as_ref() != Some(&effective_use_prompt) {
            if self.p1_keys.contains("tools") {
                match effective_use_prompt.as_ref() {
                    Some(prompt)
                        if !prompt.frame.trim().is_empty()
                            && !prompt.frame.eq_ignore_ascii_case("none") =>
                    {
                        self.goto_and_stop_label(player, Some("p1.tools"), &prompt.frame)?;
                        // Delete any own String property `p1.tools["desc"]` written by an earlier
                        // prompt or hide/boot tick so Ruffle resolves `p1.tools.desc` to the child
                        // EditText DisplayObject (`EditText 572` / `601`, authored with
                        // `wordWrap = true`, `autoSize = "none"`, fixed width `351.2 px`) rather
                        // than a shadowing String primitive before configuring `wordWrap`/`autoSize`
                        // (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED live).
                        let _ = self.delete_var(player, "p1.tools.desc")?;
                        self.set_bool(player, "p1.tools.desc.wordWrap", false)?;
                        self.set_string(player, "p1.tools.desc.autoSize", "left")?;
                        self.set_string(player, "p1.tools.desc", &prompt.text)?;
                        self.set_bool(player, "p1.tools._visible", true)?;
                        // In real `UI_HUD.HUD`, Frame 1 (`"none"`) sets `use._visible = false` and
                        // Frame 2 (`"use"`) sets `use._visible = true` via DoAction, which Ruffle
                        // queues until the next `advance()`. Flip `p1.tools.use._visible`
                        // synchronously so `"use"` renders its icon on frame 0 with no pop-in.
                        if prompt.frame.eq_ignore_ascii_case("use") {
                            self.set_bool(player, "p1.tools.use._visible", true)?;
                        }
                    }
                    _ => {
                        self.goto_and_stop_label(player, Some("p1.tools"), "none")?;
                        self.set_string(player, "p1.tools.desc", "")?;
                        self.set_bool(player, "p1.tools.use._visible", false)?;
                        self.set_bool(player, "p1.tools._visible", false)?;
                    }
                }
            }
            self.last.use_prompt = Some(effective_use_prompt);
        }

        // 12. Damage-direction arrows & level-up banner (first state establishes baseline).
        match self.last.hit_count {
            None => {
                self.last.hit_count = Some(state.hit_count);
            }
            Some(prev) if state.hit_count > prev => {
                if let Some(side) = state.hit_side
                    && matches!(side, 'u' | 'r' | 'd' | 'l')
                {
                    let arrow = format!("p1.dmg_{side}");
                    self.goto_and_stop_label(player, Some(&format!("{arrow}.inner")), "Health")?;
                    self.goto_and_play_frame(player, Some(&arrow), 2)?;
                    self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(0.5);
                }
                self.last.hit_count = Some(state.hit_count);
            }
            _ => {}
        }
        // First state establishes `level_up_count` baseline cleanly (never fires spurious LEVEL UP!
        // on driver attach / save load with non-zero count). While `health_bootup_in_flight`, hold
        // `self.last.level_up_count` steady so any real level-up during `p1.init` is deferred and
        // fires cleanly on the tick bootup completes rather than being swallowed!
        let level_up_count_advanced = if health_bootup_in_flight {
            if self.last.level_up_count.is_none() {
                self.last.level_up_count = Some(state.level_up_count);
            }
            false
        } else {
            match self.last.level_up_count {
                None => {
                    self.last.level_up_count = Some(state.level_up_count);
                    false
                }
                Some(prev) if state.level_up_count > prev => {
                    self.last.level_up_count = Some(state.level_up_count);
                    true
                }
                Some(prev) if state.level_up_count < prev => {
                    self.last.level_up_count = Some(state.level_up_count);
                    false
                }
                Some(_) => false,
            }
        };
        if (level_up_count_advanced || (xp_wrap_level_up && state.hud_booted))
            && !health_bootup_in_flight
        {
            if self.p1_keys.contains("levelup") {
                let _ = self.set_bool(player, "p1.levelup._visible", true);
            }
            self.goto_and_stop_label(player, Some("p1.levelup"), "stop")?;
            self.goto_and_play_label(player, Some("p1.levelup"), "go")?;
            self.oneshot_anim_remaining_sec =
                self.oneshot_anim_remaining_sec.max(HUD_LEVELUP_ANIM_DURATION_SEC);
            self.level_up_triggers_fired = self.level_up_triggers_fired.saturating_add(1);
        }

        // 13. Minimap & ECHO container visibility toggle (`p1.minimapEcho` parents both `minimap` and `echo`).
        //     Keep `p1.minimapEcho` hidden pre-ECHO (`!state.hud_booted`), and once booted keep it
        //     visible whenever `show_minimap` is enabled OR a non-VoG ECHO call is active/closing its
        //     `"out"` animation (`F9..F14`, 0.25 s). Voice-of-God callers (`Angel` / `Lilith`) are
        //     suppressed from the minimap ECHO box when `use_screen_space_vog_overlay` is `true`
        //     (confirmed live in `ORACLE-LIVE-1` `angel_vog.json` & `ref_angel_live.png`).
        //     During `HudBootupModule::Health`, keep `minimap` hidden on frame 0 and never force
        //     `minimap._visible = true` so `p1.init` F335 owns its reveal.
        let echo_active = state.echo_caller.as_ref().is_some_and(|e| {
            e.active && !(self.use_screen_space_vog_overlay && is_vog_echo_caller(&e.caller_name))
        });
        if self.echo_closing && (!state.hud_booted || (!echo_active && self.echo_closing_remaining_sec <= 0.0)) {
            if self.p1_keys.contains("minimapEcho") {
                self.set_bool(player, "p1.minimapEcho.echo._visible", false)?;
            }
            self.echo_closing = false;
            self.echo_closing_remaining_sec = 0.0;
        }
        let echo_will_close = state.hud_booted
            && !echo_active
            && self.last.echo_caller.as_ref().is_some_and(Option::is_some);
        let echo_keeping_container = echo_active || self.echo_closing || echo_will_close;
        let minimap_container_visible =
            state.hud_booted && (state.show_minimap || echo_keeping_container);
        if self.last.show_minimap != Some(minimap_container_visible)
            && self.p1_keys.contains("minimapEcho")
        {
            self.set_bool(player, "p1.minimapEcho._visible", minimap_container_visible)?;
            self.last.show_minimap = Some(minimap_container_visible);
        }
        if minimap_container_visible && self.p1_keys.contains("minimapEcho") {
            if health_bootup_starting {
                if self.last.show_minimap_inner != Some(false) {
                    self.set_bool(player, "p1.minimapEcho.minimap._visible", false)?;
                    self.last.show_minimap_inner = Some(false);
                }
            } else if !health_bootup_in_flight
                && self.last.show_minimap_inner != Some(state.show_minimap)
            {
                // Only explicitly toggle `p1.minimapEcho.minimap._visible` when ECHO is active without minimap,
                // or when restoring `minimap._visible = true` after hiding it.
                if !state.show_minimap || self.last.show_minimap_inner == Some(false) {
                    self.set_bool(player, "p1.minimapEcho.minimap._visible", state.show_minimap)?;
                    self.last.show_minimap_inner = Some(state.show_minimap);
                }
            }
        }

        // 14. Native BL2 ECHO training text box (`p1.training`) & cash delta (`p1.slotmachine` + `p1.moneyRemoval`).
        self.sync_training_text(player)?;
        self.sync_cash_delta(player)?;

        // 15. Native BL2 ground-loot comparison card (`p1.outerequip` / `p1.outerequip.equipcard`),
        //     additive in-world `Weapon_Card` inspection popup (`_root.__ow_weapon_card`; Lane WD-1,
        //     UNVERIFIED), and Full-Backpack / Ammo-Full pickup-denied toast (`_root.__ow_denied_toast`;
        //     Wave 8A #5, UNVERIFIED).
        self.sync_ground_loot_card_movie(player)?;
        self.sync_weapon_card_overlay(player, state.hud_booted && !health_bootup_in_flight)?;
        self.sync_denied_toast_from_state(
            player,
            state.status_toast.as_deref(),
            state.hud_booted && !health_bootup_in_flight,
        )?;
        let active_hud_toast = self
            .hud_toast_queue
            .active()
            .or_else(|| state.hud_toasts.active())
            .cloned();
        self.sync_hud_toast_item(
            player,
            active_hud_toast.as_ref(),
            state.hud_booted && !health_bootup_in_flight,
        )?;

        // 16. Native BL2 target enemy bar (`p1.ring`) & dedicated boss bar (`p1.bossModule`).
        // Matches `WillowHUDGFxMovie.UpdateCurrentTarget` (`docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`):
        // never duplicate an enemy in `p1.ring` while it is already displayed by `p1.bossModule`.
        let boss_matches_target = match (state.target_enemy.as_ref(), state.boss_enemy.as_ref()) {
            (Some(t), Some(b)) => {
                !b.display_name.trim().is_empty()
                    && t.display_name.trim().eq_ignore_ascii_case(b.display_name.trim())
            }
            _ => false,
        };
        let effective_target = if boss_matches_target {
            None
        } else {
            state.target_enemy.as_ref()
        };
        self.sync_target_enemy_bar(player, effective_target, state.target_enemy_is_badass)?;
        self.sync_boss_enemy_bar(player, state.boss_enemy.as_ref())?;
        // Wave 37: crisp elemental proc icon strips beside `p1.ring` and `p1.bossModule`
        // (visual colors/layout **UNVERIFIED** against running `Borderlands2.exe`).
        let proc_icons_allowed = state.hud_booted && !health_bootup_in_flight;
        self.sync_target_enemy_proc_icons(
            player,
            proc_icons_allowed && effective_target.is_some(),
            state.target_enemy_procs,
        )?;
        self.sync_boss_enemy_proc_icons(
            player,
            proc_icons_allowed && state.boss_enemy.is_some(),
            state.boss_enemy_procs,
        )?;

        // 17. Native BL2 story HUD clips (Lane STORY-A1; diff-cached for 0 extra AVM1 calls when unchanged).
        //     Keep `WorldDiscovery` and `MissionNotifications` cleanly suppressed while `p1.init` `"health"`
        //     is actively booting so discovery banners never collide on top of `"BOOT SEQUENCE INITIATED"`
        //     (UNVERIFIED live).
        let effective_world_discovery = if health_bootup_in_flight {
            None
        } else {
            state.world_discovery.as_ref()
        };
        self.sync_world_discovery(player, effective_world_discovery)?;
        self.sync_echo_caller(player, state.echo_caller.as_ref())?;
        self.sync_mission_fanfare(
            player,
            desired_mission_fanfare,
            desired_mission_tracker.as_ref(),
            mission_tracker_applied,
            mission_tracker_ready,
        )?;
        self.sync_hud_bootup(player, state)?;
        let subtitle_ffyl_active = matches!(
            state.down_phase,
            DownPhase::Downed | DownPhase::BleedingOut | DownPhase::Respawning
        );
        self.sync_dialog_subtitle(
            player,
            state.dialog_subtitle.as_ref(),
            state.dialog_subtitle_duration_sec,
            subtitle_ffyl_active,
        )?;

        // 18. Native BL2 rotating tactical minimap (`p1.minimapEcho.minimap`; live-verified rules
        //     from `docs/verification/HUD_MINIMAP.md` / `tools/hud_overlay/minimap.js`) plus
        //     additive rich overlay markers (`__ow_mm_extra`: loot dots, elevation chevrons, edge arrows;
        //     Lane WD-1, **UNVERIFIED** live).
        self.sync_minimap(
            player,
            state.hud_booted && state.show_minimap,
            state.minimap.as_ref(),
            state.uncovered_fog_blobs.as_ref(),
            state.world_waypoint.as_ref().is_some_and(|w| w.is_optional),
        )?;
        self.sync_minimap_extra_overlay(
            player,
            state.hud_booted && state.show_minimap && !health_bootup_in_flight,
            state.minimap.as_ref(),
        )?;

        // 19. Native BL2 low-ammo / out-of-ammo prompt (`p1.reload`, Sprite 568; lane L7-4, UNVERIFIED live).
        self.sync_reload_prompt(player, state, false)?;

        // 20. Native BL2 3D world-space mission waypoint diamond (`_root.WorldSpaceClip.SubPanel.ow_obj0`,
        //     exported `"objective clip"` Sprite 22; lane L7-4, UNVERIFIED live). Hidden during `p1.init`
        //     `"health"` bootup so no stray waypoint diamond renders before HUD boot completes.
        self.sync_world_waypoint(
            player,
            state.world_waypoint.as_ref(),
            state.hud_booted && !health_bootup_in_flight,
        )?;

        // 21. Native `$WillowCompact` floating `+N XP` popups (`_root.__ow_xp_popups`, centered just
        //     above `p1.xpbar`, zero dark pill background box; **UNVERIFIED** host stand-in).
        self.sync_xp_popups(
            player,
            &state.xp_popups,
            state.hud_booted && !health_bootup_in_flight,
        )?;

        // 22. Host Outrunner / vehicle HUD overlay (`_root.__ow_vehicle_hud`: vehicle name & seat,
        //     health bar, turbo boost meter, turret heat, exit/seat prompts; **UNVERIFIED** live).
        self.sync_vehicle_hud(
            player,
            state.vehicle.as_ref(),
            state.hud_booted && !health_bootup_in_flight,
        )?;

        Ok(())
    }

    pub(super) fn write_reload_prompt_desc(
        &mut self,
        player: &mut RuffleMoviePlayer,
        desc: &str,
    ) -> Result<(), MovieError> {
        // Clear any shadowing own property on `p1.reload.desc` first, then probe BEFORE writing
        // whether a real named child EditText (`p1.reload.desc.text`) exists. Calling
        // `set_text_field` unconditionally on an unnamed variable-bound EditText (`UI_HUD/HUD.swf`
        // EditText 564/567, `html=true`, `var_name="desc"`) would auto-create a plain Object
        // `{ text: desc }` at `p1.reload.desc` instead of setting the bound string variable!
        let _ = self.delete_var(player, "p1.reload.desc")?;
        if self.get_string(player, "p1.reload.desc.text")?.is_some() {
            self.set_text_field(player, "p1.reload.desc", desc)?;
        } else {
            let encoded = encode_html_text(desc);
            self.set_string(player, "p1.reload.desc", &encoded)?;
        }
        self.set_bool(player, "p1.reload.reload._visible", true)?;
        self.set_bool(player, "p1.reload._visible", true)?;
        Ok(())
    }

    pub(super) fn reload_prompt_desc_needs_reapply(
        &mut self,
        player: &mut RuffleMoviePlayer,
        desired: &str,
    ) -> Result<bool, MovieError> {
        let expected_var = encode_html_text(desired);
        if let Some(cur) = self.get_string(player, "p1.reload.desc")? {
            return Ok(cur.starts_with('$') || cur != expected_var);
        }
        if let Some(cur) = self.get_string(player, "p1.reload.desc.text")? {
            return Ok(cur.starts_with('$') || cur != desired);
        }
        Ok(true)
    }

    pub(super) fn sync_reload_prompt(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
        boss_intro_active: bool,
    ) -> Result<(), MovieError> {
        let label = reload_prompt_frame(state, boss_intro_active);
        let desc = match label {
            "reload" => self.reload_strings.reload.clone(),
            "empty" => self.reload_strings.out_of_ammo.clone(),
            _ => String::new(),
        };
        let check_due = std::mem::take(&mut self.reload_prompt_check_due);
        let state_matches = self
            .last
            .reload_prompt
            .as_ref()
            .is_some_and(|(prev_lbl, prev_desc)| *prev_lbl == label && prev_desc == &desc);
        if state_matches {
            if label == "none" || !check_due || !self.p1_keys.contains("reload") {
                return Ok(());
            }
            // `UI_HUD/HUD.swf` `p1.reload` (Sprite 568) Frames 2–4 queue a `DoAction`
            // (`desc = "$<StringAliasMap:hud_tip_*>"; reload._visible = true;`) that executes on
            // the *next* Ruffle tick after `gotoAndStop(label)` and would otherwise overwrite
            // `p1.reload.desc` with an unresolved `$<StringAliasMap:...>` tag (whose HTML parser
            // strips `<...>` leaving a lone `$`). Re-apply unconditionally for the first few ticks
            // after a frame transition and repair any subsequent overwrite (**UNVERIFIED** live).
            if self.reload_prompt_reapply_ticks > 0 {
                self.reload_prompt_reapply_ticks -= 1;
                self.write_reload_prompt_desc(player, &desc)?;
            } else if self.reload_prompt_desc_needs_reapply(player, &desc)? {
                self.write_reload_prompt_desc(player, &desc)?;
            }
            return Ok(());
        }
        if self.p1_keys.contains("reload") {
            if label == "none" {
                self.goto_and_stop_label(player, Some("p1.reload"), "none")?;
                self.set_bool(player, "p1.reload._visible", false)?;
                self.set_string(player, "p1.reload.desc", "")?;
                self.reload_prompt_reapply_ticks = 0;
            } else {
                self.goto_and_stop_label(player, Some("p1.reload"), label)?;
                self.write_reload_prompt_desc(player, &desc)?;
                self.reload_prompt_reapply_ticks = HUD_RELOAD_PROMPT_REAPPLY_TICKS;
            }
        } else {
            self.reload_prompt_reapply_ticks = 0;
        }
        self.last.reload_prompt = Some((label, desc));
        Ok(())
    }

    pub(super) fn ensure_world_waypoint_clip(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<bool, MovieError> {
        if self.last.world_waypoint_attached {
            return Ok(true);
        }
        if self.last.world_waypoint_failed {
            return Ok(false);
        }

        // 1. Lazily create `_root.WorldSpaceClip.SubPanel`, preferring native
        //    `_root.CreateNewWorldSpaceClip()` when defined in `UI_HUD/HUD.swf`, falling back to
        //    `createEmptyMovieClip("WorldSpaceClip", -16384)` behind `p1`.
        let mut has_subpanel = self
            .get_string(player, "WorldSpaceClip.SubPanel._name")?
            .is_some_and(|n| !n.is_empty());
        if !has_subpanel {
            let _ = self.invoke_raw(player, "CreateNewWorldSpaceClip", &[]);
            has_subpanel = self
                .get_string(player, "WorldSpaceClip.SubPanel._name")?
                .is_some_and(|n| !n.is_empty());
        }
        if !has_subpanel {
            let mut has_ws = self
                .get_string(player, "WorldSpaceClip._name")?
                .is_some_and(|n| !n.is_empty());
            if !has_ws {
                let _ = self.invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String("WorldSpaceClip".to_string()),
                        AsValue::Number(HUD_WORLD_SPACE_CLIP_DEPTH),
                    ],
                );
                has_ws = self
                    .get_string(player, "WorldSpaceClip._name")?
                    .is_some_and(|n| !n.is_empty());
            }
            if !has_ws {
                let _ = self.invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String("WorldSpaceClip".to_string()),
                        AsValue::Number(1.0),
                    ],
                );
                has_ws = self
                    .get_string(player, "WorldSpaceClip._name")?
                    .is_some_and(|n| !n.is_empty());
            }
            if !has_ws {
                self.last.world_waypoint_failed = true;
                return Ok(false);
            }
            let _ = self.invoke_raw(
                player,
                "WorldSpaceClip.createEmptyMovieClip",
                &[
                    AsValue::String("SubPanel".to_string()),
                    AsValue::Number(1.0),
                ],
            );
            has_subpanel = self
                .get_string(player, "WorldSpaceClip.SubPanel._name")?
                .is_some_and(|n| !n.is_empty());
        }
        if !has_subpanel {
            self.last.world_waypoint_failed = true;
            return Ok(false);
        }

        let _ = self.set_bool(player, "WorldSpaceClip._visible", true);
        let _ = self.set_bool(player, "WorldSpaceClip.SubPanel._visible", true);

        // 2. Attach exported library symbol `"objective clip"` (Sprite 22) as `ow_obj0`.
        let obj_path = format!("WorldSpaceClip.SubPanel.{HUD_WORLD_WAYPOINT_INSTANCE}");
        let mut attached = self
            .get_string(player, &format!("{obj_path}._name"))?
            .is_some_and(|n| !n.is_empty());
        if !attached {
            let _ = self.invoke_raw(
                player,
                "WorldSpaceClip.SubPanel.attachMovie",
                &[
                    AsValue::String(HUD_WORLD_WAYPOINT_SYMBOL.to_string()),
                    AsValue::String(HUD_WORLD_WAYPOINT_INSTANCE.to_string()),
                    AsValue::Number(1.0),
                ],
            );
            attached = self
                .get_string(player, &format!("{obj_path}._name"))?
                .is_some_and(|n| !n.is_empty());
        }
        if attached {
            self.last.world_waypoint_attached = true;
            Ok(true)
        } else {
            self.last.world_waypoint_failed = true;
            Ok(false)
        }
    }

    pub(super) fn sync_world_waypoint(
        &mut self,
        player: &mut RuffleMoviePlayer,
        waypoint: Option<&WorldWaypointHudState>,
        hud_booted: bool,
    ) -> Result<(), MovieError> {
        let obj_path = format!("WorldSpaceClip.SubPanel.{HUD_WORLD_WAYPOINT_INSTANCE}");
        let desired = if hud_booted {
            waypoint
                .filter(|w| w.screen_x.is_finite() && w.screen_y.is_finite())
                .map(|w| {
                    let scale = if w.scale.is_finite() {
                        w.scale.clamp(HUD_WAYPOINT_SCALE_MIN, HUD_WAYPOINT_SCALE_MAX)
                    } else {
                        HUD_WAYPOINT_SCALE_MAX
                    };
                    let edge_angle = if !w.on_screen && w.edge_angle_deg.is_finite() {
                        w.edge_angle_deg
                    } else {
                        0.0
                    };
                    AppliedWorldWaypoint {
                        x_tenth: (f64::from(w.screen_x) * 10.0).round() as i32,
                        y_tenth: (f64::from(w.screen_y) * 10.0).round() as i32,
                        scale_pct_tenth: (f64::from(scale) * 1000.0).round() as i32,
                        on_screen: w.on_screen,
                        edge_angle_tenth: (f64::from(edge_angle) * 10.0).round() as i32,
                        elevation_sign: w.elevation_sign.clamp(-1, 1),
                        is_optional: w.is_optional,
                    }
                })
        } else {
            None
        };

        if self.last.world_waypoint == Some(desired) {
            return Ok(());
        }

        match desired {
            None => {
                if self.last.world_waypoint_attached {
                    self.set_bool(player, &format!("{obj_path}._visible"), false)?;
                }
                self.last.world_waypoint = Some(None);
            }
            Some(wp) => {
                if !self.ensure_world_waypoint_clip(player)? {
                    self.last.world_waypoint = Some(None);
                    return Ok(());
                }
                let prev = self.last.world_waypoint.flatten();
                if prev.is_none() {
                    self.set_bool(player, &format!("{obj_path}._visible"), true)?;
                }
                if prev.is_none_or(|p| p.x_tenth != wp.x_tenth) {
                    self.set_number(player, &format!("{obj_path}._x"), f64::from(wp.x_tenth) * 0.1)?;
                }
                if prev.is_none_or(|p| p.y_tenth != wp.y_tenth) {
                    self.set_number(player, &format!("{obj_path}._y"), f64::from(wp.y_tenth) * 0.1)?;
                }
                if prev.is_none_or(|p| p.scale_pct_tenth != wp.scale_pct_tenth) {
                    let pct = f64::from(wp.scale_pct_tenth) * 0.1;
                    self.set_number(player, &format!("{obj_path}._xscale"), pct)?;
                    self.set_number(player, &format!("{obj_path}._yscale"), pct)?;
                }
                if prev.is_none_or(|p| p.is_optional != wp.is_optional) {
                    self.set_bool(
                        player,
                        &format!("{obj_path}.objective.optional._visible"),
                        wp.is_optional,
                    )?;
                }
                if prev.is_none_or(|p| p.elevation_sign != wp.elevation_sign) {
                    self.set_bool(player, &format!("{obj_path}.above._visible"), wp.elevation_sign > 0)?;
                    self.set_bool(player, &format!("{obj_path}.below._visible"), wp.elevation_sign < 0)?;
                }
                if prev.is_none_or(|p| p.on_screen != wp.on_screen) {
                    self.set_bool(player, &format!("{obj_path}.edgeArrow._visible"), !wp.on_screen)?;
                }
                if !wp.on_screen
                    && prev.is_none_or(|p| p.on_screen || p.edge_angle_tenth != wp.edge_angle_tenth)
                {
                    self.set_number(
                        player,
                        &format!("{obj_path}.edgeArrow._rotation"),
                        f64::from(wp.edge_angle_tenth) * 0.1,
                    )?;
                }
                self.last.world_waypoint = Some(Some(wp));
            }
        }
        Ok(())
    }

    pub(super) fn sync_minimap(
        &mut self,
        player: &mut RuffleMoviePlayer,
        show_minimap: bool,
        minimap: Option<&HudMinimapState>,
        uncovered_fog_blobs: Option<&BTreeSet<String>>,
        world_waypoint_optional: bool,
    ) -> Result<(), MovieError> {
        if !show_minimap || !self.p1_keys.contains("minimapEcho") {
            return Ok(());
        }
        let Some(mm) = minimap else {
            return Ok(());
        };
        let Some(meta) = self.minimap_meta.clone() else {
            return Ok(());
        };
        if meta.movie_url.trim().is_empty() {
            return Ok(());
        }

        const MM: &str = "p1.minimapEcho.minimap";
        const PH: &str = "p1.minimapEcho.minimap.mapPlaceholder";

        if self.minimap_movie_sent.as_deref() != Some(meta.movie_url.as_str()) {
            let _ = self.invoke_raw(
                player,
                &format!("{MM}.setMapMovie"),
                &[AsValue::String(meta.movie_url.clone())],
            );
            self.minimap_movie_sent = Some(meta.movie_url.clone());
            self.minimap_fog_applied = false;
            self.minimap_fog_wait_ticks = 0;
            self.minimap_fog_states.clear();
            self.minimap_scale_sent = false;
            self.last_minimap_pose = None;
        }

        if !meta.fog_blobs.is_empty() {
            let ready = if self.minimap_fog_applied {
                true
            } else {
                let ph_w = self.get_number(player, &format!("{PH}._width")).unwrap_or(0.0);
                if ph_w.is_finite() && ph_w > 0.0 {
                    true
                } else {
                    self.minimap_fog_wait_ticks = self.minimap_fog_wait_ticks.saturating_add(1);
                    false
                }
            };
            if ready {
                let first_attach = !self.minimap_fog_applied;
                for blob in &meta.fog_blobs {
                    let desired_uncovered = match uncovered_fog_blobs {
                        None => true,
                        Some(set) => set.contains(blob),
                    };
                    if first_attach || self.minimap_fog_states.get(blob) != Some(&desired_uncovered)
                    {
                        let _ = self.invoke_raw(
                            player,
                            &format!("{MM}.toggleFogOfWarBlob"),
                            &[
                                AsValue::String(blob.clone()),
                                AsValue::Bool(desired_uncovered),
                            ],
                        );
                        self.minimap_fog_states
                            .insert(blob.clone(), desired_uncovered);
                    }
                }
                self.minimap_fog_applied = true;
            }
        }

        let layout = compute_hud_minimap_layout(mm, meta.centre_xy, &meta.static_icons);
        if !self.minimap_scale_sent {
            let _ = self.set_number(player, &format!("{PH}._xscale"), layout.map_scale);
            let _ = self.set_number(player, &format!("{PH}._yscale"), layout.map_scale);
            let _ = self.set_number(player, &format!("{MM}.DirArrow._rotation"), 0.0);
            self.minimap_scale_sent = true;
        }

        let pose = (
            layout.map_x,
            layout.map_y,
            layout.map_rotation,
            layout.north_x,
            layout.north_y,
        );
        let prev_pose = self.last_minimap_pose;
        if prev_pose.is_none_or(|p| (p.0 - pose.0).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{PH}._x"), pose.0);
        }
        if prev_pose.is_none_or(|p| (p.1 - pose.1).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{PH}._y"), pose.1);
        }
        if prev_pose.is_none_or(|p| (p.2 - pose.2).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{PH}._rotation"), pose.2);
        }
        if prev_pose.is_none_or(|p| (p.3 - pose.3).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{MM}.north._x"), pose.3);
        }
        if prev_pose.is_none_or(|p| (p.4 - pose.4).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{MM}.north._y"), pose.4);
        }
        self.last_minimap_pose = Some(pose);

        // Precompute unclamped yaw-rotated coordinates for each Objective icon in exact layout order
        // so `"objective clip"` drives `above`, `below`, `edgeArrow`, `edgeArrow._rotation`, and
        // `objective.optional` dynamically (`±180 uu` threshold, **UNVERIFIED** live).
        let px = if mm.player_x.is_finite() { mm.player_x } else { 0.0 };
        let py = if mm.player_y.is_finite() { mm.player_y } else { 0.0 };
        let yaw = if mm.yaw_deg.is_finite() { mm.yaw_deg } else { 0.0 };
        let objective_sources: Vec<(f64, f64, Option<f64>)> = meta
            .static_icons
            .iter()
            .chain(mm.icons.iter())
            .filter(|icon| icon.kind == HudMinimapIconKind::Objective && icon.x.is_finite() && icon.y.is_finite())
            .map(|icon| {
                let ox = (icon.y - py) / MINIMAP_UU_PER_UNIT;
                let oy = -(icon.x - px) / MINIMAP_UU_PER_UNIT;
                let (rx, ry) = minimap_turn(ox, oy, yaw);
                let dz_uu = self.minimap_extra_markers.as_ref().and_then(|extra| {
                    if !extra.player_z.is_finite() {
                        return None;
                    }
                    extra
                        .markers
                        .iter()
                        .filter(|m| {
                            m.kind == MinimapExtraMarkerKind::Objective
                                && m.x.is_finite()
                                && m.y.is_finite()
                                && m.z.is_finite()
                        })
                        .min_by(|a, b| {
                            let da = (a.x - icon.x) * (a.x - icon.x) + (a.y - icon.y) * (a.y - icon.y);
                            let db = (b.x - icon.x) * (b.x - icon.x) + (b.y - icon.y) * (b.y - icon.y);
                            da.total_cmp(&db)
                        })
                        .and_then(|m| {
                            let dx = m.x - icon.x;
                            let dy = m.y - icon.y;
                            (dx * dx + dy * dy <= 250_000.0).then_some(m.z - extra.player_z)
                        })
                });
                (rx, ry, dz_uu)
            })
            .collect();
        let active_wp_optional = world_waypoint_optional;
        let mut objective_cursor: usize = 0;

        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut added = false;
        for (name, symbol, layer, ix, iy, visible, scale) in layout.icons {
            seen.insert(name.clone());
            let clip = format!("{MM}.{name}");
            let is_new = !self.minimap_attached_icons.contains(&name);
            if is_new {
                let depth = MINIMAP_BASE_DEPTH
                    + layer * MINIMAP_LAYER_DEPTHS
                    + (self.minimap_attached_icons.len() as u32);
                let _ = self.invoke_raw(
                    player,
                    &format!("{MM}.attachMovie"),
                    &[
                        AsValue::String(symbol.to_string()),
                        AsValue::String(name.clone()),
                        AsValue::Number(f64::from(depth)),
                    ],
                );
                self.minimap_attached_icons.insert(name.clone());
                added = true;
            }
            if symbol == "objective clip" {
                let (raw_x, raw_y, dz_uu) = objective_sources
                    .get(objective_cursor)
                    .copied()
                    .unwrap_or((ix, iy, None));
                let is_optional = active_wp_optional && objective_sources.len() == 1;
                objective_cursor = objective_cursor.saturating_add(1);
                let obj_state = compute_minimap_objective_clip_state(raw_x, raw_y, dz_uu, is_optional);
                let _ = self.set_bool(player, &format!("{clip}.above._visible"), obj_state.above);
                let _ = self.set_bool(player, &format!("{clip}.below._visible"), obj_state.below);
                let _ = self.set_bool(player, &format!("{clip}.edgeArrow._visible"), obj_state.edge_arrow);
                if obj_state.edge_arrow {
                    let _ = self.set_number(
                        player,
                        &format!("{clip}.edgeArrow._rotation"),
                        obj_state.edge_arrow_rotation_deg,
                    );
                }
                let _ = self.set_bool(
                    player,
                    &format!("{clip}.objective.optional._visible"),
                    obj_state.optional,
                );
            }
            let prev = self.last_minimap_icons.get(&name).copied();
            if prev.is_none_or(|p| p.0 != visible) {
                let _ = self.set_bool(player, &format!("{clip}._visible"), visible);
            }
            if prev.is_none_or(|p| (p.1 - ix).abs() > 1e-6) {
                let _ = self.set_number(player, &format!("{clip}._x"), ix);
            }
            if prev.is_none_or(|p| (p.2 - iy).abs() > 1e-6) {
                let _ = self.set_number(player, &format!("{clip}._y"), iy);
            }
            if prev.is_none_or(|p| (p.3 - scale).abs() > 1e-6) {
                let _ = self.set_number(player, &format!("{clip}._xscale"), scale);
                let _ = self.set_number(player, &format!("{clip}._yscale"), scale);
            }
            self.last_minimap_icons.insert(name, (visible, ix, iy, scale));
        }

        // Hide any previously-attached icon slots that are no longer reported this frame.
        let to_hide: Vec<String> = self
            .minimap_attached_icons
            .iter()
            .filter(|name| {
                !seen.contains(*name)
                    && self
                        .last_minimap_icons
                        .get(*name)
                        .is_none_or(|p| p.0)
            })
            .cloned()
            .collect();
        for name in to_hide {
            let _ = self.set_bool(player, &format!("{MM}.{name}._visible"), false);
            if let Some(entry) = self.last_minimap_icons.get_mut(&name) {
                entry.0 = false;
            }
        }

        if added {
            for (idx, top) in ["DirArrow", "north", "flash"].iter().enumerate() {
                let depth = MINIMAP_BASE_DEPTH + 5 * MINIMAP_LAYER_DEPTHS + (idx as u32);
                let _ = self.invoke_raw(
                    player,
                    &format!("{MM}.{top}.swapDepths"),
                    &[AsValue::Number(f64::from(depth))],
                );
            }
        }

        Ok(())
    }

    /// Draws an upward (`^`) or downward (`v`) elevation chevron at `(x, y)` inside `clip_path`
    /// (Lane WD-1, **UNVERIFIED** live).
    pub(super) fn draw_minimap_chevron(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        x: f64,
        y: f64,
        elevation: MinimapElevation,
        color_rgb: u32,
        scale: f64,
    ) -> Result<(), MovieError> {
        const CHEVRON_ALPHA: f64 = 96.0;
        let dir = match elevation {
            MinimapElevation::Above => -1.0,
            MinimapElevation::Below => 1.0,
            MinimapElevation::Level => return Ok(()),
        };
        let s = scale;
        let pts = [
            (x, y + dir * 4.2 * s),
            (x + 4.0 * s, y - dir * 0.4 * s),
            (x + 2.4 * s, y - dir * 1.7 * s),
            (x, y + dir * 1.4 * s),
            (x - 2.4 * s, y - dir * 1.7 * s),
            (x - 4.0 * s, y - dir * 0.4 * s),
        ];
        self.draw_boss_card_polygon(
            player,
            clip_path,
            color_rgb,
            CHEVRON_ALPHA,
            Some((0.9, 0x081018, 95.0)),
            &pts,
        )
    }

    /// Draws a ground loot rarity dot (diamond) or rarity elevation chevron at `(x, y)` inside
    /// `clip_path` (Lane WD-1, **UNVERIFIED** live).
    pub(super) fn draw_minimap_loot_marker(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        marker: &ComputedMinimapLootMarker,
    ) -> Result<(), MovieError> {
        const LOOT_ALPHA: f64 = 96.0;
        const LOOT_CHEVRON_SCALE: f64 = 1.0;
        const RADIUS_LEGENDARY: f64 = 3.8;
        const RADIUS_UNCOMMON: f64 = 3.2;
        const RADIUS_COMMON: f64 = 2.6;
        match marker.elevation {
            MinimapElevation::Level => {
                let r = if marker.rarity_tier >= 4 {
                    RADIUS_LEGENDARY
                } else if marker.rarity_tier >= 1 {
                    RADIUS_UNCOMMON
                } else {
                    RADIUS_COMMON
                };
                let pts = [
                    (marker.x, marker.y - r),
                    (marker.x + r, marker.y),
                    (marker.x, marker.y + r),
                    (marker.x - r, marker.y),
                ];
                self.draw_boss_card_polygon(
                    player,
                    clip_path,
                    marker.color_rgb,
                    LOOT_ALPHA,
                    Some((1.0, 0x081018, 95.0)),
                    &pts,
                )
            }
            MinimapElevation::Above | MinimapElevation::Below => self.draw_minimap_chevron(
                player,
                clip_path,
                marker.x,
                marker.y,
                marker.elevation,
                marker.color_rgb,
                LOOT_CHEVRON_SCALE,
            ),
        }
    }

    /// Draws a perimeter-clamped directional objective arrow rotated by `edge.angle_rad`
    /// (computed via `ow_core::num::atan2_f64`) plus an optional inward elevation chevron
    /// (Lane WD-1, **UNVERIFIED** live).
    pub(super) fn draw_minimap_edge_arrow(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        edge: &ComputedMinimapEdgeArrow,
    ) -> Result<(), MovieError> {
        const EDGE_ARROW_RGB: u32 = 0xFFD838;
        const EDGE_ARROW_ALPHA: f64 = 98.0;
        let c = cos_f64(edge.angle_rad);
        let s = sin_f64(edge.angle_rad);
        let xform = |lx: f64, ly: f64| (edge.x + lx * c - ly * s, edge.y + lx * s + ly * c);
        let pts = [
            xform(6.5, 0.0),
            xform(-3.5, 4.2),
            xform(-1.4, 0.0),
            xform(-3.5, -4.2),
        ];
        self.draw_boss_card_polygon(
            player,
            clip_path,
            EDGE_ARROW_RGB,
            EDGE_ARROW_ALPHA,
            Some((1.0, 0x1A1204, 95.0)),
            &pts,
        )?;
        if edge.elevation != MinimapElevation::Level {
            let (cx, cy) = (edge.x - 7.5 * c, edge.y - 7.5 * s);
            self.draw_minimap_chevron(
                player,
                clip_path,
                cx,
                cy,
                edge.elevation,
                EDGE_ARROW_RGB,
                0.8,
            )?;
        }
        Ok(())
    }

    /// Drives persistent `p1.minimapEcho.minimap.__ow_mm_extra` with additive ground loot rarity
    /// dots, elevation chevrons, and perimeter-clamped off-radar objective directional arrows
    /// (zero per-frame allocations, diff-skipped when unchanged; Lane WD-1, **UNVERIFIED** live).
    pub(super) fn sync_minimap_extra_overlay(
        &mut self,
        player: &mut RuffleMoviePlayer,
        allow_visible: bool,
        minimap: Option<&HudMinimapState>,
    ) -> Result<(), MovieError> {
        const MM: &str = "p1.minimapEcho.minimap";
        const OVERLAY_CLIP: &str = "p1.minimapEcho.minimap.__ow_mm_extra";
        const OVERLAY_DEPTH: f64 = (MINIMAP_BASE_DEPTH + 4 * MINIMAP_LAYER_DEPTHS + 60) as f64;

        let layout = if allow_visible
            && self.p1_keys.contains("minimapEcho")
            && let (Some(mm), Some(extra)) = (minimap, self.minimap_extra_markers.as_ref())
            && !extra.markers.is_empty()
        {
            Some(compute_hud_minimap_extra_layout(
                mm.player_x,
                mm.player_y,
                extra.player_z,
                mm.yaw_deg,
                &extra.markers,
            ))
        } else {
            None
        };

        let Some(layout) = layout.filter(ComputedMinimapExtraLayout::has_drawable_graphics) else {
            if self.last.minimap_extra_visible == Some(true) && self.last.minimap_extra_created {
                let _ = self.set_bool(player, &format!("{OVERLAY_CLIP}._visible"), false);
            }
            self.last.minimap_extra_visible = Some(false);
            return Ok(());
        };

        if self.last.minimap_extra_failed {
            return Ok(());
        }

        let desired_key = AppliedMinimapExtraKey::from_layout(&layout);
        let key_changed = self.last.minimap_extra_key.as_ref() != Some(&desired_key);
        let vis_changed = self.last.minimap_extra_visible != Some(true);
        if !key_changed && !vis_changed {
            return Ok(());
        }

        if !self.last.minimap_extra_created {
            if self
                .invoke_raw(
                    player,
                    &format!("{MM}.createEmptyMovieClip"),
                    &[
                        AsValue::String(HUD_MINIMAP_OVERLAY_CLIP.to_string()),
                        AsValue::Number(OVERLAY_DEPTH),
                    ],
                )
                .is_err()
                || !self
                    .get_string(player, &format!("{OVERLAY_CLIP}._name"))
                    .ok()
                    .flatten()
                    .is_some_and(|n| !n.is_empty())
            {
                self.last.minimap_extra_failed = true;
                return Ok(());
            }
            // Keep player direction arrow, north compass, and flash stacked strictly above extra markers.
            for (idx, top) in ["DirArrow", "north", "flash"].iter().enumerate() {
                let depth = MINIMAP_BASE_DEPTH + 5 * MINIMAP_LAYER_DEPTHS + (idx as u32);
                let _ = self.invoke_raw(
                    player,
                    &format!("{MM}.{top}.swapDepths"),
                    &[AsValue::Number(f64::from(depth))],
                );
            }
            self.last.minimap_extra_created = true;
        }

        if key_changed {
            self.invoke_raw(player, &format!("{OVERLAY_CLIP}.clear"), &[])?;

            let mut chevron_count = 0usize;
            for loot in &layout.loot_dots {
                self.draw_minimap_loot_marker(player, OVERLAY_CLIP, loot)?;
                if loot.elevation != MinimapElevation::Level {
                    chevron_count += 1;
                }
            }
            const MARKER_CHEVRON_SCALE: f64 = 0.95;
            for marker in &layout.elevation_markers {
                match marker.elevation {
                    MinimapElevation::Above => {
                        self.draw_minimap_chevron(
                            player,
                            OVERLAY_CLIP,
                            marker.x,
                            marker.y - 4.5,
                            MinimapElevation::Above,
                            marker.color_rgb,
                            MARKER_CHEVRON_SCALE,
                        )?;
                        chevron_count += 1;
                    }
                    MinimapElevation::Below => {
                        self.draw_minimap_chevron(
                            player,
                            OVERLAY_CLIP,
                            marker.x,
                            marker.y + 4.5,
                            MinimapElevation::Below,
                            marker.color_rgb,
                            MARKER_CHEVRON_SCALE,
                        )?;
                        chevron_count += 1;
                    }
                    MinimapElevation::Level => {}
                }
            }
            for edge in &layout.edge_objectives {
                self.draw_minimap_edge_arrow(player, OVERLAY_CLIP, edge)?;
                if edge.elevation != MinimapElevation::Level {
                    chevron_count += 1;
                }
            }

            // Expose lightweight inspectable summary fields on `__ow_mm_extra`.
            self.set_number(
                player,
                &format!("{OVERLAY_CLIP}.lootCount"),
                layout.loot_dots.len() as f64,
            )?;
            self.set_number(
                player,
                &format!("{OVERLAY_CLIP}.chevronCount"),
                chevron_count as f64,
            )?;
            self.set_number(
                player,
                &format!("{OVERLAY_CLIP}.edgeArrowCount"),
                layout.edge_objectives.len() as f64,
            )?;
            if let Some(first_edge) = layout.edge_objectives.first() {
                self.set_number(
                    player,
                    &format!("{OVERLAY_CLIP}.edgeArrow0Angle"),
                    first_edge.angle_deg,
                )?;
                self.set_number(
                    player,
                    &format!("{OVERLAY_CLIP}.edgeArrow0X"),
                    first_edge.x,
                )?;
                self.set_number(
                    player,
                    &format!("{OVERLAY_CLIP}.edgeArrow0Y"),
                    first_edge.y,
                )?;
            }

            self.last.minimap_extra_key = Some(desired_key);
        }

        if vis_changed {
            self.set_bool(player, &format!("{OVERLAY_CLIP}._visible"), true)?;
            self.last.minimap_extra_visible = Some(true);
        }

        Ok(())
    }

    pub(super) fn sync_target_enemy_bar(
        &mut self,
        player: &mut RuffleMoviePlayer,
        target: Option<&TargetEnemyHudState>,
        target_is_badass: bool,
    ) -> Result<(), MovieError> {
        let desired = target.map(|t| {
            let color = t.threat.text_color_hex();
            let name_trimmed = t.display_name.trim();
            // `WillowHUDGFxMovie.UpdateTargetInformation` formats `elevel` two-digit zero-padded (`%02d`;
            // `docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`, UNVERIFIED live).
            let level_str = format_level_text(t.level.max(1));
            let health_frame = enemy_bar_frame_down(t.health_frac);
            let shield_target = if health_frame < 100
                && t.has_shield
                && t.shield_frac.is_finite()
                && t.shield_frac > 0.0
            {
                BarTarget::Frame(enemy_bar_frame_down(t.shield_frac))
            } else {
                BarTarget::Label("none")
            };
            let is_badass =
                target_is_badass || name_trimmed.to_ascii_lowercase().contains("badass");
            AppliedTargetEnemy {
                name_html: format_willow_compact_html(name_trimmed, 18, color, "left"),
                level_html: format_willow_compact_html(&level_str, 22, color, "right"),
                health_frame,
                health_kind: t.health_kind,
                shield_target,
                threat: t.threat,
                is_badass,
            }
        });
        if self.ring_fading_out && desired.is_none() && self.ring_fade_remaining_sec <= 0.0 {
            if self.p1_keys.contains("ring") {
                self.goto_and_stop_label(player, Some("p1.ring"), "none")?;
                self.set_bool(player, "p1.ring._visible", false)?;
            }
            self.ring_fading_out = false;
        }
        if self.last.target_enemy.as_ref() == Some(&desired) {
            return Ok(());
        }
        if self.p1_keys.contains("ring") {
            let had_prev = self.last.target_enemy.is_some();
            let prev = self.last.target_enemy.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    self.ring_fading_out = false;
                    self.ring_fade_remaining_sec = 0.0;
                    let was_shown = prev.is_some();
                    let threat_changed = prev.is_none_or(|p| p.threat != cur.threat);
                    let name_changed = threat_changed || prev.is_none_or(|p| p.name_html != cur.name_html);
                    let level_changed = threat_changed || prev.is_none_or(|p| p.level_html != cur.level_html);
                    let health_changed = prev.is_none_or(|p| p.health_frame != cur.health_frame);
                    let health_kind_changed =
                        health_changed || prev.is_none_or(|p| p.health_kind != cur.health_kind);
                    let shield_changed = prev.is_none_or(|p| p.shield_target != cur.shield_target);
                    let badass_changed = prev.is_none_or(|p| p.is_badass != cur.is_badass);

                    if !was_shown {
                        if self.use_ring_transitions {
                            self.goto_and_play_label(player, Some("p1.ring"), "go")?;
                        } else {
                            self.goto_and_stop_label(player, Some("p1.ring"), "full")?;
                        }
                        self.set_bool(player, "p1.ring._visible", true)?;
                        // Frame 1 (`"none"`) DoAction sets `health._visible = false`; jumping straight to
                        // `"full"` skips Frame 2 (`"go"`), so restore `health._visible = true` synchronously.
                        self.set_bool(player, "p1.ring.health._visible", true)?;
                        self.set_bool(player, "p1.ring.npc._visible", false)?;
                        self.set_bool(player, "p1.ring.minibar._visible", false)?;
                        let _ = self.goto_and_stop_frame(player, Some("p1.ring.health.enemyheal"), 1);
                    }
                    if !was_shown || badass_changed {
                        self.set_bool(player, "p1.ring.champion._visible", cur.is_badass)?;
                    }
                    if threat_changed {
                        match cur.threat.frame_label() {
                            Some(lbl) => {
                                self.goto_and_stop_label(player, Some("p1.ring.dangerous"), lbl)?;
                            }
                            None => {
                                self.goto_and_stop_frame(player, Some("p1.ring.dangerous"), 1)?;
                            }
                        }
                    }
                    if name_changed {
                        self.set_bool(player, "p1.ring.dangerous.ename.html", true)?;
                        self.set_string(player, "p1.ring.dangerous.ename.htmlText", &cur.name_html)?;
                        let text_w = self.get_number(player, "p1.ring.dangerous.ename.textWidth")?;
                        if text_w.is_finite() && text_w > 0.0 {
                            self.set_number(player, "p1.ring.dangerous.TextBkgd._width", 77.0 + text_w)?;
                        }
                    }
                    if level_changed {
                        self.set_bool(player, "p1.ring.dangerous.elevel.html", true)?;
                        self.set_string(player, "p1.ring.dangerous.elevel.htmlText", &cur.level_html)?;
                    }
                    if health_changed {
                        self.goto_and_stop_frame(player, Some("p1.ring.health"), cur.health_frame)?;
                    }
                    if health_kind_changed && cur.health_frame < 100 {
                        self.goto_and_stop_label(
                            player,
                            Some("p1.ring.health.bar"),
                            cur.health_kind.bar_frame_label(),
                        )?;
                    }
                    if shield_changed {
                        self.apply_bar_target(player, "p1.ring.shield", &cur.shield_target)?;
                        self.set_bool(
                            player,
                            "p1.ring.shield._visible",
                            !matches!(cur.shield_target, BarTarget::Label("none")),
                        )?;
                    }
                }
                None => {
                    if prev.is_some() && self.use_ring_transitions {
                        self.goto_and_play_label(player, Some("p1.ring"), "fade")?;
                        self.ring_fading_out = true;
                        self.ring_fade_remaining_sec = HUD_RING_FADE_DURATION_SEC;
                    } else if prev.is_some() || !had_prev {
                        self.goto_and_stop_label(player, Some("p1.ring"), "none")?;
                        self.set_bool(player, "p1.ring._visible", false)?;
                        self.ring_fading_out = false;
                        self.ring_fade_remaining_sec = 0.0;
                    }
                }
            }
        }
        self.last.target_enemy = Some(desired);
        Ok(())
    }

    pub(super) fn sync_boss_enemy_bar(
        &mut self,
        player: &mut RuffleMoviePlayer,
        boss: Option<&BossEnemyHudState>,
    ) -> Result<(), MovieError> {
        let desired = boss.map(|b| {
            let name_trimmed = b.display_name.trim();
            let level_str = format_level_text(b.level.max(1));
            let shield_frame = if b.has_shield && b.shield_frac.is_finite() && b.shield_frac > 0.0 {
                Some(enemy_bar_frame_down(b.shield_frac))
            } else {
                None
            };
            AppliedBossEnemy {
                name_html: format_willow_compact_html(name_trimmed, 21, "#FFFFFF", "left"),
                level_html: format_willow_compact_html(&level_str, 21, "#FFFFFF", "right"),
                health_frame: enemy_bar_frame_down(b.health_frac),
                shield_frame,
            }
        });
        if self.last.boss_enemy.as_ref() == Some(&desired) {
            return Ok(());
        }
        if self.p1_keys.contains("bossModule") {
            let had_prev = self.last.boss_enemy.is_some();
            let prev = self.last.boss_enemy.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    let was_shown = prev.is_some();
                    let name_changed = prev.is_none_or(|p| p.name_html != cur.name_html);
                    let level_changed = prev.is_none_or(|p| p.level_html != cur.level_html);
                    let health_changed = prev.is_none_or(|p| p.health_frame != cur.health_frame);
                    let shield_changed = prev.is_none_or(|p| p.shield_frame != cur.shield_frame);

                    if !was_shown {
                        self.set_bool(player, "p1.bossModule._visible", true)?;
                    }
                    if name_changed {
                        self.set_bool(player, "p1.bossModule.bossName.html", true)?;
                        self.set_string(player, "p1.bossModule.bossName.htmlText", &cur.name_html)?;
                    }
                    if level_changed {
                        self.set_bool(player, "p1.bossModule.bossLevel.html", true)?;
                        self.set_string(player, "p1.bossModule.bossLevel.htmlText", &cur.level_html)?;
                    }
                    if health_changed {
                        self.goto_and_stop_frame(
                            player,
                            Some("p1.bossModule.bossBar"),
                            cur.health_frame,
                        )?;
                    }
                    if shield_changed {
                        match cur.shield_frame {
                            Some(frame) => {
                                self.set_bool(player, "p1.bossModule.bossShield._visible", true)?;
                                self.goto_and_stop_frame(
                                    player,
                                    Some("p1.bossModule.bossShield"),
                                    frame,
                                )?;
                            }
                            None => {
                                self.set_bool(player, "p1.bossModule.bossShield._visible", false)?;
                            }
                        }
                    }
                }
                None => {
                    if prev.is_some() || !had_prev {
                        self.set_bool(player, "p1.bossModule._visible", false)?;
                    }
                }
            }
        }
        self.last.boss_enemy = Some(desired);
        Ok(())
    }

    pub(super) fn sync_world_discovery(
        &mut self,
        player: &mut RuffleMoviePlayer,
        discovery: Option<&WorldDiscoveryHudState>,
    ) -> Result<(), MovieError> {
        let desired = discovery.and_then(|d| {
            let area = d.area_name.trim();
            if d.sequence_id == 0 || area.is_empty() {
                return None;
            }
            // Enforce ~3.5 s display window per `sequence_id` so area discovery banners
            // (`YOU HAVE DISCOVERED ...`) auto-expire cleanly rather than sticking indefinitely
            // while walking around (lane W4-ECHO-TRACKER-OVERLAP; UNVERIFIED live).
            match self.world_discovery_elapsed {
                Some((seq, elapsed)) if seq == d.sequence_id => {
                    if elapsed >= HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC {
                        return None;
                    }
                }
                _ => {
                    self.world_discovery_elapsed = Some((d.sequence_id, 0.0));
                }
            }
            let header = d
                .discovered_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_WORLD_DISCOVERY_LABEL);
            Some(AppliedWorldDiscovery {
                area_html: format_willow_compact_html(area, 58, "#D6F5F5", "center"),
                discovered_html: format_willow_body_html(header, 18, "#FFFFFF", "left"),
                is_first_discovery: d.is_first_discovery,
                sequence_id: d.sequence_id,
            })
        });
        if discovery.is_none_or(|d| d.sequence_id == 0 || d.area_name.trim().is_empty()) {
            self.world_discovery_elapsed = None;
        }
        if self.last.world_discovery.as_ref() == Some(&desired) {
            return Ok(());
        }

        if self.p1_keys.contains("WorldDiscovery") {
            let prev = self.last.world_discovery.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    let frame_label = if cur.is_first_discovery { "go" } else { "revisit" };
                    self.set_bool(player, "p1.WorldDiscovery._visible", true)?;
                    self.goto_and_play_label(player, Some("p1.WorldDiscovery"), frame_label)?;
                    self.set_bool(player, "p1.WorldDiscovery.LocationName._visible", true)?;
                    if cur.is_first_discovery {
                        self.set_bool(
                            player,
                            "p1.WorldDiscovery.youHaveDiscovered._visible",
                            true,
                        )?;
                        self.set_bool(
                            player,
                            "p1.WorldDiscovery.youHaveDiscovered.discoveredText.html",
                            true,
                        )?;
                        self.set_string(
                            player,
                            "p1.WorldDiscovery.youHaveDiscovered.discoveredText.htmlText",
                            &cur.discovered_html,
                        )?;
                    }
                    self.set_bool(
                        player,
                        "p1.WorldDiscovery.LocationName.inner.DispText.html",
                        true,
                    )?;
                    self.set_string(
                        player,
                        "p1.WorldDiscovery.LocationName.inner.DispText.htmlText",
                        &cur.area_html,
                    )?;

                    // Expand `LocationName.inner.DispText._height` by `+30.0` relative to its cached
                    // baseline / `textHeight` (`docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`;
                    // caching baseline avoids compounding `+30.0` across repeated triggers).
                    let base_h = match self.last.world_discovery_disp_base_height {
                        Some(h) => Some(h),
                        None => {
                            let h = self.get_number(
                                player,
                                "p1.WorldDiscovery.LocationName.inner.DispText._height",
                            )?;
                            if h.is_finite() && h > 0.0 {
                                self.last.world_discovery_disp_base_height = Some(h);
                                Some(h)
                            } else {
                                None
                            }
                        }
                    };
                    let text_h = self.get_number(
                        player,
                        "p1.WorldDiscovery.LocationName.inner.DispText.textHeight",
                    )?;
                    let target_h = if text_h.is_finite() && text_h > 0.0 {
                        let expanded = text_h + WORLD_DISCOVERY_DISP_HEIGHT_PAD;
                        Some(base_h.map_or(expanded, |b| (b + WORLD_DISCOVERY_DISP_HEIGHT_PAD).max(expanded)))
                    } else {
                        base_h.map(|b| b + WORLD_DISCOVERY_DISP_HEIGHT_PAD)
                    };
                    if let Some(h) = target_h {
                        self.set_number(
                            player,
                            "p1.WorldDiscovery.LocationName.inner.DispText._height",
                            h,
                        )?;
                    }
                }
                None => {
                    if prev.is_some() {
                        self.goto_and_stop_label(player, Some("p1.WorldDiscovery"), "stop")?;
                        self.set_bool(player, "p1.WorldDiscovery._visible", false)?;
                    }
                }
            }
        }
        self.last.world_discovery = Some(desired);
        Ok(())
    }

    pub(super) fn sync_echo_caller(
        &mut self,
        player: &mut RuffleMoviePlayer,
        echo: Option<&EchoCallerHudState>,
    ) -> Result<(), MovieError> {
        let prev_is_angel = self
            .last
            .echo_caller
            .as_ref()
            .and_then(|o| o.as_ref())
            .is_some_and(|p| p.is_angel);

        let desired = echo.and_then(|e| {
            if !e.active {
                return None;
            }
            let caller_trimmed = e.caller_name.trim();
            // Confirmed live in `ORACLE-LIVE-1` (`angel_vog.json` `peak_sample.hud_echo`,
            // `ref_angel_live.png`): while Voice-of-God callers (`Angel` / `Lilith`) speak via
            // screen-space `Part_VoG_Echo` (`AngelVogPass`), `p1.minimapEcho.echo` stays idle on
            // Frame 1 with empty `name.text` and zero procedural cartoon portrait.
            if self.use_screen_space_vog_overlay && is_vog_echo_caller(caller_trimmed) {
                return None;
            }
            let is_angel = caller_trimmed.eq_ignore_ascii_case("Angel");
            if is_angel && !prev_is_angel {
                // Briefly pulse ECHO static interference on Angel entry when legacy procedural
                // stand-in mode (`use_screen_space_vog_overlay == false`) is explicitly enabled
                // (**UNVERIFIED** clean-room stand-in pending Bink 2).
                self.angel_static_remaining_sec = HUD_ANGEL_ENTRY_STATIC_SEC;
            } else if !is_angel {
                self.angel_static_remaining_sec = 0.0;
            }
            let effective_static =
                e.static_interference || (is_angel && self.angel_static_remaining_sec > 0.0);
            let portrait_url = match e.portrait_url.as_deref() {
                Some(raw) => validate_echo_portrait_url(raw).unwrap_or_else(|_| {
                    ow_assets::swf_movie::ECHO_GENERIC_PORTRAIT_REL_URL.to_string()
                }),
                None => ow_assets::swf_movie::resolve_echo_portrait_url(caller_trimmed),
            };
            Some(AppliedEchoCaller {
                name_html: format_willow_compact_html(caller_trimmed, 19, "#B2E7F2", "center"),
                portrait_url,
                static_interference: effective_static,
                is_angel,
            })
        });
        if desired.is_none() {
            self.angel_static_remaining_sec = 0.0;
        }
        if self.last.echo_caller.as_ref() == Some(&desired)
            && self.echo_active == desired.is_some()
        {
            // While `p1.minimapEcho.echo` plays its `go` slide-in timeline (`F2..F8`), Flash
            // timeline keyframes can re-show `avatar` or finalize `background` bounds — keep
            // `avatar` hidden and redraw `__ow_angel_holo` cleanly once the clip settles (`F8`).
            if self.p1_keys.contains("minimapEcho")
                && desired.as_ref().is_some_and(|cur| cur.is_angel)
            {
                let _ = self.set_bool(player, "p1.minimapEcho.echo.avatar._visible", false);
                if !self.last.angel_holo_settled {
                    let cur_frame = self
                        .get_number(player, "p1.minimapEcho.echo._currentframe")
                        .ok()
                        .filter(|f| f.is_finite());
                    if cur_frame.is_some_and(|f| f >= 7.5) {
                        self.last.angel_holo_visible = None;
                        self.sync_angel_hologram(player, true)?;
                        self.last.angel_holo_settled = true;
                    }
                }
            }
            return Ok(());
        }

        if self.p1_keys.contains("minimapEcho") {
            let prev = self.last.echo_caller.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    self.echo_closing = false;
                    self.echo_closing_remaining_sec = 0.0;
                    let was_active = prev.is_some();
                    let name_changed = prev.is_none_or(|p| p.name_html != cur.name_html);
                    let portrait_changed = prev.is_none_or(|p| p.portrait_url != cur.portrait_url);
                    let static_changed =
                        prev.is_none_or(|p| p.static_interference != cur.static_interference);

                    if !was_active {
                        self.set_bool(player, "p1.minimapEcho.echo._visible", true)?;
                        self.goto_and_play_label(player, Some("p1.minimapEcho.echo"), "go")?;
                    }
                    if name_changed {
                        self.set_bool(player, "p1.minimapEcho.echo.name.html", true)?;
                        self.set_string(
                            player,
                            "p1.minimapEcho.echo.name.htmlText",
                            &cur.name_html,
                        )?;
                    }
                    if portrait_changed {
                        if cur.is_angel {
                            // Real BL2 plays a Bink 2 (`KB2j`) video for Angel rather than a SWF
                            // portrait; unload any prior SWF in `avatar.avatars` so generic green
                            // waveform bars (`Echo-Generic.swf`) never draw over `__ow_angel_holo`
                            // (**UNVERIFIED** clean-room stand-in pending Bink 2 video support).
                            let _ = self.invoke_raw(
                                player,
                                "p1.minimapEcho.echo.avatar.avatars.unloadMovie",
                                &[],
                            );
                        } else {
                            self.invoke_raw(
                                player,
                                "p1.minimapEcho.echo.avatar.avatars.loadMovie",
                                &[AsValue::String(cur.portrait_url.clone())],
                            )?;
                        }
                    }
                    if static_changed {
                        if cur.static_interference {
                            self.goto_and_stop_label(
                                player,
                                Some("p1.minimapEcho.echo.background"),
                                "static",
                            )?;
                        } else {
                            self.goto_and_stop_frame(
                                player,
                                Some("p1.minimapEcho.echo.background"),
                                1,
                            )?;
                        }
                    }
                    self.sync_angel_hologram(player, cur.is_angel)?;
                }
                None => {
                    let had_prev = prev.is_some();
                    self.sync_angel_hologram(player, false)?;
                    if had_prev {
                        if self.last.hud_booted != Some(false) {
                            // Play `p1.minimapEcho.echo` `"out"` (`F9..F14`, 6 frames @ 24 fps = 0.25 s)
                            // and defer `echo._visible = false` until the close animation completes.
                            self.goto_and_play_label(player, Some("p1.minimapEcho.echo"), "out")?;
                            self.echo_closing = true;
                            self.echo_closing_remaining_sec = HUD_ECHO_OUT_DURATION_SEC;
                        } else {
                            self.set_bool(player, "p1.minimapEcho.echo._visible", false)?;
                            self.echo_closing = false;
                            self.echo_closing_remaining_sec = 0.0;
                        }
                    }
                }
            }
        }
        self.sync_mission_notifications_echo_offset(player, desired.is_some())?;
        self.last.echo_caller = Some(desired);
        Ok(())
    }

    /// Resolves the ECHO portrait window rectangle `(x, y, width, height)` inside
    /// `p1.minimapEcho.echo`'s local coordinate space, clamped cleanly clear of
    /// `p1.minimapEcho.echo.name` so the caller nameplate stays unobstructed (**UNVERIFIED**
    /// clean-room stand-in pending Bink 2 video support).
    pub(super) fn resolve_echo_portrait_rect(&mut self, player: &mut RuffleMoviePlayer) -> (f64, f64, f64, f64) {
        let mut rect: Option<(f64, f64, f64, f64)> = None;
        for (child, inset) in [
            ("p1.minimapEcho.echo.background", 8.0_f64),
            ("p1.minimapEcho.echo.avatar", 0.0_f64),
        ] {
            if let Ok(Some(b)) = player.get_bounds(self.movie, child) {
                self.avm_calls_total += 1;
                if b.x_min.is_finite()
                    && b.x_max.is_finite()
                    && b.y_min.is_finite()
                    && b.y_max.is_finite()
                {
                    let cx = self.get_number(player, &format!("{child}._x")).unwrap_or(0.0);
                    let cy = self.get_number(player, &format!("{child}._y")).unwrap_or(0.0);
                    let xs = self.get_number(player, &format!("{child}._xscale")).unwrap_or(100.0);
                    let ys = self.get_number(player, &format!("{child}._yscale")).unwrap_or(100.0);
                    let sx = if xs.is_finite() && xs > 0.0 { xs / 100.0 } else { 1.0 };
                    let sy = if ys.is_finite() && ys > 0.0 { ys / 100.0 } else { 1.0 };
                    let x0 = (if cx.is_finite() { cx } else { 0.0 }) + b.x_min * sx + inset;
                    let y0 = (if cy.is_finite() { cy } else { 0.0 }) + b.y_min * sy + inset;
                    let w = (b.x_max - b.x_min) * sx - inset * 2.0;
                    let h = (b.y_max - b.y_min) * sy - inset * 2.0;
                    if w >= 24.0 && h >= 24.0 {
                        rect = Some((x0, y0, w, h));
                        break;
                    }
                }
            }
        }
        // Fallback portrait box inside `p1.minimapEcho.echo` when dynamic bounds are unavailable
        // (UNVERIFIED clean-room stand-in).
        let (mut x0, mut y0, mut w, mut h) = rect.unwrap_or((12.0, 10.0, 108.0, 96.0));
        if let Ok(name_y) = self.get_number(player, "p1.minimapEcho.echo.name._y")
            && name_y.is_finite()
        {
            let name_h = self
                .get_number(player, "p1.minimapEcho.echo.name._height")
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(24.0);
            let center_y = y0 + h * 0.5;
            if name_y >= center_y {
                let max_bottom = name_y - 3.0;
                if y0 + h > max_bottom {
                    h = (max_bottom - y0).max(24.0);
                }
            } else {
                let min_top = name_y + name_h + 3.0;
                if y0 < min_top {
                    let bottom = y0 + h;
                    y0 = min_top;
                    h = (bottom - y0).max(24.0);
                }
            }
        }
        if !x0.is_finite() || !y0.is_finite() || !w.is_finite() || !h.is_finite() {
            x0 = 12.0;
            y0 = 10.0;
            w = 108.0;
            h = 96.0;
        }
        (x0, y0, w, h)
    }

    /// Shows or hides the clean-room procedural Angel hologram (`p1.minimapEcho.echo.__ow_angel_holo`)
    /// inside the ECHO portrait window. Real BL2 plays Bink 2 (`KB2j`) video for Angel (no MIT
    /// decoder); this procedural holographic blue silhouette + scanlines + glowing cyan visor/eyes
    /// replaces the blank green generic waveform while keeping `"Angel"`'s nameplate unobstructed
    /// and hides immediately when another caller speaks or ECHO closes (**UNVERIFIED** clean-room
    /// stand-in pending Bink 2 video support).
    pub(super) fn sync_angel_hologram(
        &mut self,
        player: &mut RuffleMoviePlayer,
        show: bool,
    ) -> Result<(), MovieError> {
        const HOLO_NAME: &str = "__ow_angel_holo";
        const HOLO_PATH: &str = "p1.minimapEcho.echo.__ow_angel_holo";
        const HOLO_DEPTH: f64 = 16000.0;

        if !show {
            self.last.angel_holo_settled = false;
            if self.last.angel_holo_visible == Some(true) {
                if self.last.angel_holo_created {
                    let _ = self.set_bool(player, &format!("{HOLO_PATH}._visible"), false);
                }
                let _ = self.set_bool(player, "p1.minimapEcho.echo.avatar._visible", true);
                self.last.angel_holo_visible = Some(false);
            }
            return Ok(());
        }

        if self.last.angel_holo_failed {
            return Ok(());
        }
        if !self.last.angel_holo_created {
            if self
                .invoke_raw(
                    player,
                    "p1.minimapEcho.echo.createEmptyMovieClip",
                    &[AsValue::String(HOLO_NAME.to_string()), AsValue::Number(HOLO_DEPTH)],
                )
                .is_err()
            {
                self.last.angel_holo_failed = true;
                return Ok(());
            }
            self.last.angel_holo_created = true;
        }

        let _ = self.set_bool(player, "p1.minimapEcho.echo.avatar._visible", false);
        if self.last.angel_holo_visible != Some(true) {
            let (bx, by, bw, bh) = self.resolve_echo_portrait_rect(player);
            self.draw_angel_hologram_graphics(player, HOLO_PATH, bx, by, bw, bh)?;
            self.set_bool(player, &format!("{HOLO_PATH}._visible"), true)?;
            self.last.angel_holo_visible = Some(true);
            let cur_frame = self
                .get_number(player, "p1.minimapEcho.echo._currentframe")
                .ok()
                .filter(|f| f.is_finite());
            self.last.angel_holo_settled = cur_frame.is_some_and(|f| f >= 7.5);
        }
        Ok(())
    }

    /// Draws the clean-room procedural holographic Angel silhouette, glowing cyan visor/eyes, and
    /// scanlines into `clip_path` inside `(bx, by, bw, bh)` (**UNVERIFIED** clean-room stand-in
    /// pending Bink 2 video support).
    pub(super) fn draw_angel_hologram_graphics(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        bx: f64,
        by: f64,
        bw: f64,
        bh: f64,
    ) -> Result<(), MovieError> {
        let px = |u: f64| bx + bw * u;
        let py = |v: f64| by + bh * v;

        self.invoke_raw(player, &format!("{clip_path}.clear"), &[])?;

        // 1) Deep holographic sapphire viewport backing with cyan telemetry border.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x061A36,
            92.0,
            Some((1.5, 0x38D8FF, 90.0)),
            &[
                (px(0.0), py(0.0)),
                (px(1.0), py(0.0)),
                (px(1.0), py(1.0)),
                (px(0.0), py(1.0)),
            ],
        )?;
        // Soft inner glow vignette panel.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x0C3464,
            52.0,
            None,
            &[
                (px(0.06), py(0.06)),
                (px(0.94), py(0.06)),
                (px(0.94), py(0.94)),
                (px(0.06), py(0.94)),
            ],
        )?;

        // 2) Translucent holographic aura diamond behind the silhouette.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x1BA8F0,
            28.0,
            Some((1.0, 0x5CEEFF, 45.0)),
            &[
                (px(0.50), py(0.08)),
                (px(0.84), py(0.46)),
                (px(0.50), py(0.90)),
                (px(0.16), py(0.46)),
            ],
        )?;

        // 3) Shoulders / collar silhouette.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x166EC0,
            84.0,
            Some((1.2, 0x5AE6FF, 88.0)),
            &[
                (px(0.14), py(0.97)),
                (px(0.22), py(0.75)),
                (px(0.39), py(0.66)),
                (px(0.61), py(0.66)),
                (px(0.78), py(0.75)),
                (px(0.86), py(0.97)),
            ],
        )?;
        // Inner collar chevron highlight.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x3CC8FF,
            46.0,
            None,
            &[
                (px(0.34), py(0.72)),
                (px(0.50), py(0.86)),
                (px(0.66), py(0.72)),
                (px(0.58), py(0.68)),
                (px(0.50), py(0.78)),
                (px(0.42), py(0.68)),
            ],
        )?;

        // 4) Neck + swept holographic hair/crown framing silhouette.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x1B82D8,
            88.0,
            None,
            &[
                (px(0.43), py(0.54)),
                (px(0.57), py(0.54)),
                (px(0.59), py(0.70)),
                (px(0.41), py(0.70)),
            ],
        )?;
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x10549E,
            86.0,
            Some((1.0, 0x4CE2FF, 76.0)),
            &[
                (px(0.28), py(0.62)),
                (px(0.24), py(0.38)),
                (px(0.31), py(0.17)),
                (px(0.50), py(0.11)),
                (px(0.69), py(0.17)),
                (px(0.76), py(0.38)),
                (px(0.72), py(0.62)),
                (px(0.63), py(0.55)),
                (px(0.65), py(0.32)),
                (px(0.50), py(0.21)),
                (px(0.35), py(0.32)),
                (px(0.37), py(0.55)),
            ],
        )?;

        // 5) Luminous holographic face contour.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x2AA8EE,
            88.0,
            Some((1.2, 0x8AF4FF, 84.0)),
            &[
                (px(0.35), py(0.30)),
                (px(0.42), py(0.20)),
                (px(0.58), py(0.20)),
                (px(0.65), py(0.30)),
                (px(0.63), py(0.48)),
                (px(0.55), py(0.58)),
                (px(0.45), py(0.58)),
                (px(0.37), py(0.48)),
            ],
        )?;

        // 6) Translucent glowing cyan visor band + left/right glowing cyan-white eyes.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x5CEEFF,
            44.0,
            Some((0.8, 0x9EFAFF, 75.0)),
            &[
                (px(0.32), py(0.35)),
                (px(0.68), py(0.35)),
                (px(0.66), py(0.43)),
                (px(0.34), py(0.43)),
            ],
        )?;
        // Left eye.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0xE0FFFF,
            98.0,
            Some((1.0, 0x38E8FF, 100.0)),
            &[
                (px(0.38), py(0.39)),
                (px(0.43), py(0.365)),
                (px(0.475), py(0.39)),
                (px(0.43), py(0.415)),
            ],
        )?;
        // Right eye.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0xE0FFFF,
            98.0,
            Some((1.0, 0x38E8FF, 100.0)),
            &[
                (px(0.525), py(0.39)),
                (px(0.57), py(0.365)),
                (px(0.62), py(0.39)),
                (px(0.57), py(0.415)),
            ],
        )?;

        // 7) Holographic horizontal scanlines across the portrait frame.
        self.invoke_raw(
            player,
            &format!("{clip_path}.lineStyle"),
            &[
                AsValue::Number(1.0),
                AsValue::Number(f64::from(0x7CF4FFu32)),
                AsValue::Number(28.0),
            ],
        )?;
        const SCANLINE_COUNT: usize = 11;
        for i in 1..=SCANLINE_COUNT {
            let v = (i as f64) / ((SCANLINE_COUNT + 1) as f64);
            let sy = py(v);
            self.invoke_raw(
                player,
                &format!("{clip_path}.moveTo"),
                &[AsValue::Number(px(0.03)), AsValue::Number(sy)],
            )?;
            self.invoke_raw(
                player,
                &format!("{clip_path}.lineTo"),
                &[AsValue::Number(px(0.97)), AsValue::Number(sy)],
            )?;
        }

        // 8) Corner holographic telemetry bracket ticks.
        self.invoke_raw(
            player,
            &format!("{clip_path}.lineStyle"),
            &[
                AsValue::Number(1.5),
                AsValue::Number(f64::from(0x8CF6FFu32)),
                AsValue::Number(90.0),
            ],
        )?;
        let tick_w = (bw * 0.11).clamp(6.0, 14.0);
        let tick_h = (bh * 0.11).clamp(6.0, 14.0);
        for (cx, cy, dx, dy) in [
            (bx + 3.0, by + 3.0, tick_w, tick_h),
            (bx + bw - 3.0, by + 3.0, -tick_w, tick_h),
            (bx + 3.0, by + bh - 3.0, tick_w, -tick_h),
            (bx + bw - 3.0, by + bh - 3.0, -tick_w, -tick_h),
        ] {
            self.invoke_raw(
                player,
                &format!("{clip_path}.moveTo"),
                &[AsValue::Number(cx + dx), AsValue::Number(cy)],
            )?;
            self.invoke_raw(
                player,
                &format!("{clip_path}.lineTo"),
                &[AsValue::Number(cx), AsValue::Number(cy)],
            )?;
            self.invoke_raw(
                player,
                &format!("{clip_path}.lineTo"),
                &[AsValue::Number(cx), AsValue::Number(cy + dy)],
            )?;
        }
        Ok(())
    }

}
