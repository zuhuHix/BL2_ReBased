//! Wave 24 #3 — First-Hour Combat HUD Juice:
//! - Directional incoming-damage arc ring tracker ([`DirectionalDamageArcState`], cap [`MAX_DAMAGE_ARCS`])
//! - Floating damage number style/badge formatter ([`DamagePopupStyle`], [`FormattedDamagePopup`])
//! - Low-ammo, reload, shield-break, shield-recharging, and low-HP heartbeat alert state ([`HudVitalsAlertState`])
//! - Non-overlapping FIFO milestone banner queue ([`MilestoneBannerQueue`], cap [`MAX_BANNERS`])
//!
//! AI-assisted (Antigravity / Gemini Helium). Clean-room host presentation module.
//! **UNVERIFIED:** All timings, thresholds, colors, scale curves, fade envelopes, and layout metrics
//! in this module are host stand-ins and remain unconfirmed against running `Borderlands2.exe`.

use std::collections::VecDeque;

use ow_core::num::sin_f64;

use crate::overlay::{DirectionalDamageArc, FloatingDamageCallout, FloatingDamageView};

const PI_F64: f64 = std::f64::consts::PI;
const TAU_F64: f64 = std::f64::consts::TAU;

// ---------------------------------------------------------------------------
// 1. Directional Incoming-Damage Arc Tracker (UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------

/// Maximum simultaneous incoming-damage arcs retained in [`DirectionalDamageArcState`]
/// (Wave 24 #3; **UNVERIFIED** host cap).
pub const MAX_DAMAGE_ARCS: usize = 8;

/// Smooth fadeout lifetime of a single incoming-damage arc in seconds
/// (Wave 24 #3; **UNVERIFIED** host timing).
pub const DAMAGE_ARC_LIFETIME_SEC: f32 = 0.85;

/// Per-step dt clamp preventing frame hitches from expiring all arcs in a single tick
/// (Wave 24 #3; **UNVERIFIED** host timing guard).
pub const DAMAGE_ARC_MAX_DT_SEC: f32 = 0.50;

/// Cyan shield-hit tint for directional damage arcs (**UNVERIFIED** host palette).
pub const DAMAGE_ARC_SHIELD_TINT_SRGB: [u8; 4] = [52, 198, 252, 255];

/// Crimson health-hit tint for directional damage arcs (**UNVERIFIED** host palette).
pub const DAMAGE_ARC_HEALTH_TINT_SRGB: [u8; 4] = [232, 34, 38, 255];

/// Wraps an arbitrary bearing angle in radians into `[-PI, PI]`.
/// Non-finite inputs (`NaN`, `+/-Inf`) return `0.0`.
pub fn wrap_bearing_rad(angle_rad: f32) -> f32 {
    if !angle_rad.is_finite() {
        return 0.0;
    }
    let mut a = f64::from(angle_rad) % TAU_F64;
    if a > PI_F64 {
        a -= TAU_F64;
    } else if a < -PI_F64 {
        a += TAU_F64;
    }
    let wrapped = (a as f32).clamp(-std::f32::consts::PI, std::f32::consts::PI);
    if wrapped == 0.0 { 0.0 } else { wrapped }
}

/// One active incoming-damage arc stored inside [`DirectionalDamageArcState`]
/// (Wave 24 #3; **UNVERIFIED** host presentation state).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DamageArcEntry {
    /// Relative bearing in radians wrapped to `[-PI, PI]` (`0` = ahead, `+PI/2` = right, `-PI/2` = left).
    pub bearing_rad: f32,
    /// `true` for shield-absorbed hits (cyan tint), `false` for health hits (crimson tint).
    pub is_shield_hit: bool,
    /// Clamped relative hit intensity in `(0.0, 1.0]`.
    pub intensity: f32,
    /// Remaining fadeout time in seconds (`0.0..=DAMAGE_ARC_LIFETIME_SEC`).
    pub remaining_sec: f32,
}

impl DamageArcEntry {
    /// Computes the current smooth ease-out fade alpha in `[0.0, 1.0]`, scaled by hit intensity.
    pub fn alpha(&self) -> f32 {
        if !self.remaining_sec.is_finite() || !self.intensity.is_finite() || self.remaining_sec <= 0.0
        {
            return 0.0;
        }
        let life_t = (self.remaining_sec / DAMAGE_ARC_LIFETIME_SEC).clamp(0.0, 1.0);
        let smooth = life_t * (2.0 - life_t);
        (smooth * self.intensity.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }

    /// Returns the base tint color (cyan for shield hits, crimson for health hits) with alpha
    /// scaled by [`Self::alpha`].
    pub fn color_srgb(&self) -> [u8; 4] {
        let base = if self.is_shield_hit {
            DAMAGE_ARC_SHIELD_TINT_SRGB
        } else {
            DAMAGE_ARC_HEALTH_TINT_SRGB
        };
        let a = ((self.alpha() * f32::from(base[3])) + 0.5)
            .floor()
            .clamp(0.0, 255.0) as u8;
        [base[0], base[1], base[2], a]
    }

    /// Converts this entry into the existing [`DirectionalDamageArc`] overlay struct.
    pub fn to_overlay_arc(&self) -> DirectionalDamageArc {
        DirectionalDamageArc {
            relative_yaw_rad: wrap_bearing_rad(self.bearing_rad),
            alpha: self.alpha(),
            is_shield_hit: self.is_shield_hit,
        }
    }
}

/// Bounded ring tracking up to [`MAX_DAMAGE_ARCS`] directional incoming-damage arcs with
/// shield-cyan / health-crimson tinting, intensity scaling, and `0.85 s` smooth fadeout
/// (Wave 24 #3; **UNVERIFIED** host HUD state).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DirectionalDamageArcState {
    entries: VecDeque<DamageArcEntry>,
}

impl DirectionalDamageArcState {
    /// Creates an empty incoming-damage arc ring.
    pub fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(MAX_DAMAGE_ARCS),
        }
    }

    /// Records an incoming hit at `bearing_rad` (wrapped to `[-PI, PI]`).
    ///
    /// Rejects non-finite bearings, non-finite intensities, and non-positive intensities (`<= 0.0`).
    /// When the ring already holds [`MAX_DAMAGE_ARCS`] entries, the oldest entry is evicted.
    pub fn push_hit(&mut self, bearing_rad: f32, is_shield_hit: bool, intensity: f32) -> bool {
        if !bearing_rad.is_finite() || !intensity.is_finite() || intensity <= 0.0 {
            return false;
        }
        let entry = DamageArcEntry {
            bearing_rad: wrap_bearing_rad(bearing_rad),
            is_shield_hit,
            intensity: intensity.clamp(0.0, 1.0),
            remaining_sec: DAMAGE_ARC_LIFETIME_SEC,
        };
        if self.entries.len() >= MAX_DAMAGE_ARCS {
            let _ = self.entries.pop_front();
        }
        self.entries.push_back(entry);
        true
    }

    /// Convenience helper scaling intensity from `damage / reference_max` (clamped into `[0.20, 1.0]`
    /// for positive finite damage).
    pub fn push_scaled_hit(
        &mut self,
        bearing_rad: f32,
        is_shield_hit: bool,
        damage: f32,
        reference_max: f32,
    ) -> bool {
        if !damage.is_finite() || !reference_max.is_finite() || damage <= 0.0 || reference_max <= 0.0
        {
            return false;
        }
        let ratio = (damage / reference_max).clamp(0.20, 1.0);
        self.push_hit(bearing_rad, is_shield_hit, ratio)
    }

    /// Advances fadeout timers by `dt_sec` (non-finite / `<= 0.0` ignored; clamped to
    /// [`DAMAGE_ARC_MAX_DT_SEC`]) and prunes expired arcs.
    pub fn step(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let step_dt = dt_sec.min(DAMAGE_ARC_MAX_DT_SEC);
        for entry in &mut self.entries {
            if !entry.remaining_sec.is_finite() {
                entry.remaining_sec = 0.0;
            } else {
                entry.remaining_sec = (entry.remaining_sec - step_dt).max(0.0);
            }
        }
        self.entries.retain(|e| e.remaining_sec > 0.0 && e.alpha() > 0.0);
    }

    /// Clears all active damage arcs.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Number of active arcs currently in the ring (`0..=MAX_DAMAGE_ARCS`).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no damage arcs are active.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates active arcs from oldest to newest.
    pub fn iter(&self) -> impl Iterator<Item = &DamageArcEntry> {
        self.entries.iter()
    }

    /// Materializes overlay-ready [`DirectionalDamageArc`] items compatible with
    /// `crate::overlay::rects_directional_damage`.
    pub fn to_overlay_arcs(&self) -> Vec<DirectionalDamageArc> {
        self.entries
            .iter()
            .filter(|e| e.alpha() > 0.0)
            .map(DamageArcEntry::to_overlay_arc)
            .collect()
    }
}

// ---------------------------------------------------------------------------
// 2. Floating Damage Number Style & Formatter (UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------

/// Default floating damage popup lifetime in seconds (Wave 24 #3; **UNVERIFIED** host timing).
pub const DAMAGE_POPUP_DEFAULT_LIFETIME_SEC: f32 = 1.20;

/// Total vertical rise in pixels across a floating damage popup's lifetime
/// (Wave 24 #3; **UNVERIFIED** host motion).
pub const DAMAGE_POPUP_RISE_PX: f32 = 52.0;

/// Clean-room BL2-inspired floating combat damage presentation styles
/// (Wave 24 #3; **UNVERIFIED** host color tokens, badge strings, and scale-pop curves).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DamagePopupStyle {
    #[default]
    Normal,
    Critical,
    Fire,
    Shock,
    Corrosive,
    Slag,
    Explosive,
    Resist,
    Immune,
}

impl DamagePopupStyle {
    /// All supported floating damage popup styles in canonical display order.
    pub const ALL: [DamagePopupStyle; 9] = [
        DamagePopupStyle::Normal,
        DamagePopupStyle::Critical,
        DamagePopupStyle::Fire,
        DamagePopupStyle::Shock,
        DamagePopupStyle::Corrosive,
        DamagePopupStyle::Slag,
        DamagePopupStyle::Explosive,
        DamagePopupStyle::Resist,
        DamagePopupStyle::Immune,
    ];

    /// Primary sRGB fill color token for this popup style (**UNVERIFIED** host palette).
    pub const fn color_srgb(self) -> [u8; 4] {
        match self {
            DamagePopupStyle::Normal => [246, 246, 242, 255],
            DamagePopupStyle::Critical => [255, 214, 48, 255],
            DamagePopupStyle::Fire => [255, 118, 24, 255],
            DamagePopupStyle::Shock => [68, 206, 255, 255],
            DamagePopupStyle::Corrosive => [106, 236, 54, 255],
            DamagePopupStyle::Slag => [196, 86, 255, 255],
            DamagePopupStyle::Explosive => [255, 178, 52, 255],
            DamagePopupStyle::Resist => [158, 176, 198, 255],
            DamagePopupStyle::Immune => [192, 196, 206, 255],
        }
    }

    /// Dark outline / drop-shadow sRGB color token for crisp legibility (**UNVERIFIED**).
    pub const fn outline_srgb(self) -> [u8; 4] {
        match self {
            DamagePopupStyle::Critical => [46, 20, 4, 245],
            DamagePopupStyle::Fire => [44, 14, 4, 240],
            DamagePopupStyle::Shock => [6, 24, 44, 240],
            DamagePopupStyle::Corrosive => [12, 34, 8, 240],
            DamagePopupStyle::Slag => [30, 8, 46, 240],
            DamagePopupStyle::Explosive => [46, 22, 6, 240],
            DamagePopupStyle::Resist => [16, 24, 34, 235],
            DamagePopupStyle::Immune => [24, 26, 32, 235],
            DamagePopupStyle::Normal => [12, 14, 18, 235],
        }
    }

    /// Optional badge callout displayed above/alongside the damage value (**UNVERIFIED**).
    pub const fn badge_text(self) -> Option<&'static str> {
        match self {
            DamagePopupStyle::Critical => Some("CRITICAL!"),
            DamagePopupStyle::Resist => Some("RESIST"),
            DamagePopupStyle::Immune => Some("IMMUNE"),
            DamagePopupStyle::Normal
            | DamagePopupStyle::Fire
            | DamagePopupStyle::Shock
            | DamagePopupStyle::Corrosive
            | DamagePopupStyle::Slag
            | DamagePopupStyle::Explosive => None,
        }
    }

    /// Peak pop-in scale factor reached shortly after spawn (**UNVERIFIED** host curve).
    pub const fn peak_scale(self) -> f32 {
        match self {
            DamagePopupStyle::Critical => 1.65,
            DamagePopupStyle::Explosive => 1.38,
            DamagePopupStyle::Fire
            | DamagePopupStyle::Shock
            | DamagePopupStyle::Corrosive
            | DamagePopupStyle::Slag => 1.24,
            DamagePopupStyle::Normal => 1.15,
            DamagePopupStyle::Immune => 1.05,
            DamagePopupStyle::Resist => 0.92,
        }
    }

    /// Steady hold scale factor after the initial pop settles (**UNVERIFIED** host curve).
    pub const fn settle_scale(self) -> f32 {
        match self {
            DamagePopupStyle::Critical => 1.18,
            DamagePopupStyle::Explosive => 1.06,
            DamagePopupStyle::Fire
            | DamagePopupStyle::Shock
            | DamagePopupStyle::Corrosive
            | DamagePopupStyle::Slag => 1.00,
            DamagePopupStyle::Normal => 0.95,
            DamagePopupStyle::Immune => 0.88,
            DamagePopupStyle::Resist => 0.80,
        }
    }

    /// Short human-readable style token for logs/tests (**UNVERIFIED**).
    pub const fn label(self) -> &'static str {
        match self {
            DamagePopupStyle::Normal => "NORMAL",
            DamagePopupStyle::Critical => "CRITICAL",
            DamagePopupStyle::Fire => "FIRE",
            DamagePopupStyle::Shock => "SHOCK",
            DamagePopupStyle::Corrosive => "CORROSIVE",
            DamagePopupStyle::Slag => "SLAG",
            DamagePopupStyle::Explosive => "EXPLOSIVE",
            DamagePopupStyle::Resist => "RESIST",
            DamagePopupStyle::Immune => "IMMUNE",
        }
    }

    /// Maps this popup style to the existing overlay [`FloatingDamageCallout`] badge enum.
    pub const fn to_overlay_callout(self) -> FloatingDamageCallout {
        match self {
            DamagePopupStyle::Critical => FloatingDamageCallout::Critical,
            DamagePopupStyle::Resist => FloatingDamageCallout::Resist,
            DamagePopupStyle::Immune => FloatingDamageCallout::Blocked,
            DamagePopupStyle::Normal
            | DamagePopupStyle::Fire
            | DamagePopupStyle::Shock
            | DamagePopupStyle::Corrosive
            | DamagePopupStyle::Slag
            | DamagePopupStyle::Explosive => FloatingDamageCallout::None,
        }
    }

    /// Computes the scale-pop animation multiplier at `age_sec` within `lifetime_sec`.
    /// Safe against non-finite, negative, and zero lifetimes.
    pub fn scale_at(self, age_sec: f32, lifetime_sec: f32) -> f32 {
        if !age_sec.is_finite() || !lifetime_sec.is_finite() || lifetime_sec <= 0.0 {
            return self.settle_scale();
        }
        let t = (age_sec / lifetime_sec).clamp(0.0, 1.0);
        let peak = self.peak_scale();
        let settle = self.settle_scale();
        if t < 0.10 {
            let k = t / 0.10;
            let start = settle * 0.72;
            start + (peak - start) * k
        } else if t < 0.28 {
            let k = (t - 0.10) / 0.18;
            let ease = 1.0 - (1.0 - k) * (1.0 - k);
            peak + (settle - peak) * ease
        } else if t < 0.75 {
            settle
        } else {
            let k = (t - 0.75) / 0.25;
            settle * (1.0 - 0.16 * k)
        }
    }

    /// Computes the fade opacity in `[0.0, 1.0]` at `age_sec` within `lifetime_sec`.
    /// Non-finite inputs or `lifetime_sec <= 0.0` return `0.0`.
    pub fn alpha_at(self, age_sec: f32, lifetime_sec: f32) -> f32 {
        if !age_sec.is_finite() || !lifetime_sec.is_finite() || lifetime_sec <= 0.0 || age_sec < 0.0
        {
            return 0.0;
        }
        if age_sec >= lifetime_sec {
            return 0.0;
        }
        let t = age_sec / lifetime_sec;
        if t <= 0.70 {
            1.0
        } else {
            ((1.0 - t) / 0.30).clamp(0.0, 1.0)
        }
    }

    /// Formats a combat damage number using clean integer rounding (no trailing decimals).
    /// `Immune` always formats as `"IMMUNE"`. Non-finite or non-positive values format as `"0"`.
    pub fn format_damage_number(self, amount: f32) -> String {
        if matches!(self, DamagePopupStyle::Immune) {
            return "IMMUNE".to_string();
        }
        if !amount.is_finite() || amount <= 0.0 {
            return "0".to_string();
        }
        let rounded = amount.round().clamp(0.0, 999_999_999.0) as u64;
        rounded.to_string()
    }

    /// Produces a complete formatted popup snapshot at `(age_sec, lifetime_sec)`.
    pub fn format_popup(
        self,
        amount: f32,
        age_sec: f32,
        lifetime_sec: f32,
    ) -> FormattedDamagePopup {
        let valid_life = lifetime_sec.is_finite() && lifetime_sec > 0.0;
        let t = if valid_life && age_sec.is_finite() {
            (age_sec / lifetime_sec).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let rise_ease = 1.0 - (1.0 - t) * (1.0 - t);
        let alpha = self.alpha_at(age_sec, lifetime_sec);
        let base_col = self.color_srgb();
        let alpha_u8 = ((f32::from(base_col[3]) * alpha) + 0.5)
            .floor()
            .clamp(0.0, 255.0) as u8;
        FormattedDamagePopup {
            style: self,
            value_text: self.format_damage_number(amount),
            badge_text: self.badge_text(),
            color_srgb: [base_col[0], base_col[1], base_col[2], alpha_u8],
            outline_srgb: self.outline_srgb(),
            scale: self.scale_at(age_sec, lifetime_sec),
            alpha,
            rise_px: DAMAGE_POPUP_RISE_PX * rise_ease,
        }
    }

    /// Builds an overlay [`FloatingDamageView`] matching this style's color and callout badge.
    pub fn to_floating_damage_view(
        self,
        world_pos: [f32; 3],
        amount: f32,
        is_dot: bool,
        age_sec: f32,
    ) -> FloatingDamageView {
        let safe_amount = if amount.is_finite() && amount >= 0.0 {
            amount
        } else {
            0.0
        };
        let safe_age = if age_sec.is_finite() && age_sec >= 0.0 {
            age_sec
        } else {
            0.0
        };
        FloatingDamageView::new_with_callout(
            world_pos,
            safe_amount,
            self.color_srgb(),
            self.to_overlay_callout(),
            is_dot,
            safe_age,
        )
    }
}

/// Ready-to-draw formatted floating damage popup snapshot
/// (Wave 24 #3; **UNVERIFIED** host presentation data).
#[derive(Debug, Clone, PartialEq)]
pub struct FormattedDamagePopup {
    pub style: DamagePopupStyle,
    pub value_text: String,
    pub badge_text: Option<&'static str>,
    pub color_srgb: [u8; 4],
    pub outline_srgb: [u8; 4],
    pub scale: f32,
    pub alpha: f32,
    pub rise_px: f32,
}

// ---------------------------------------------------------------------------
// 3. Low-Ammo, Reload, Shield-Break / Recharging & Low-HP Alert State
// ---------------------------------------------------------------------------

/// Magazine ratio at or below which the reticle low-ammo pulse activates (`<= 25%`)
/// (Wave 24 #3; **UNVERIFIED** host threshold).
pub const LOW_AMMO_RATIO_THRESHOLD: f32 = 0.25;

/// Health ratio at or below which the low-HP heartbeat vignette activates (`<= 30%`)
/// (Wave 24 #3; **UNVERIFIED** host threshold).
pub const LOW_HP_HEARTBEAT_THRESHOLD: f32 = 0.30;

/// Duration of the shield-break warning pulse in seconds
/// (Wave 24 #3; **UNVERIFIED** host timing).
pub const SHIELD_BREAK_PULSE_DURATION_SEC: f32 = 0.90;

/// Maximum per-step dt processed by [`HudVitalsAlertState::step`]
/// (Wave 24 #3; **UNVERIFIED** host timing guard).
pub const VITALS_ALERT_MAX_DT_SEC: f32 = 0.50;

/// Upper bound on low-HP heartbeat vignette alpha so the viewport stays readable
/// (Wave 24 #3; **UNVERIFIED** host playability cap).
pub const LOW_HP_VIGNETTE_MAX_ALPHA: f32 = 0.55;

/// Tracks reticle low-ammo pulsing, empty-magazine reload flashing, shield-break warning
/// pulses, shield-recharging shimmer, and low-HP heartbeat vignette intensity
/// (Wave 24 #3; **UNVERIFIED** host HUD state).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudVitalsAlertState {
    pub low_ammo_active: bool,
    pub reload_flash_active: bool,
    pub shield_depleted: bool,
    pub shield_recharging: bool,
    pub shield_break_pulse_sec: f32,
    pub low_hp_active: bool,
    pub ammo_ratio: f32,
    pub shield_ratio: f32,
    pub health_ratio: f32,
    pub phase_sec: f32,
    prev_shield_positive: bool,
}

impl Default for HudVitalsAlertState {
    fn default() -> Self {
        Self::new()
    }
}

impl HudVitalsAlertState {
    /// Creates an idle vitals alert state with full ratios and no active warnings.
    pub fn new() -> Self {
        Self {
            low_ammo_active: false,
            reload_flash_active: false,
            shield_depleted: false,
            shield_recharging: false,
            shield_break_pulse_sec: 0.0,
            low_hp_active: false,
            ammo_ratio: 1.0,
            shield_ratio: 1.0,
            health_ratio: 1.0,
            phase_sec: 0.0,
            prev_shield_positive: false,
        }
    }

    /// Updates alert triggers from current weapon magazine, shield, and health values.
    ///
    /// Threshold rules (**UNVERIFIED** host defaults):
    /// - `mag_capacity > 0 && mag / mag_capacity <= 0.25` enables low-ammo pulse.
    /// - `mag_capacity > 0 && mag == 0` enables empty-mag reload flash.
    /// - Crossing from positive shield to `0` triggers the shield-break warning pulse.
    /// - `0 < health / max_health <= 0.30` enables the low-HP heartbeat vignette.
    ///
    /// Non-finite or zero-capacity inputs are handled defensively without panicking.
    #[allow(clippy::too_many_arguments)]
    pub fn update_vitals(
        &mut self,
        mag: u32,
        mag_capacity: u32,
        shield: f32,
        max_shield: f32,
        shield_recharging: bool,
        health: f32,
        max_health: f32,
    ) {
        if mag_capacity == 0 {
            self.ammo_ratio = 1.0;
            self.low_ammo_active = false;
            self.reload_flash_active = false;
        } else {
            let ratio = ((mag as f32) / (mag_capacity as f32)).clamp(0.0, 1.0);
            self.ammo_ratio = ratio;
            self.low_ammo_active = ratio <= LOW_AMMO_RATIO_THRESHOLD;
            self.reload_flash_active = mag == 0;
        }

        let has_shield = max_shield.is_finite() && max_shield > 0.0;
        if has_shield {
            let sr = if shield.is_finite() {
                (shield / max_shield).clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.shield_ratio = sr;
            let now_depleted = sr <= 0.0;
            if self.prev_shield_positive && now_depleted {
                self.shield_break_pulse_sec = SHIELD_BREAK_PULSE_DURATION_SEC;
            }
            self.shield_depleted = now_depleted;
            self.shield_recharging = shield_recharging && sr < 1.0;
            self.prev_shield_positive = !now_depleted;
        } else {
            self.shield_ratio = 0.0;
            self.shield_depleted = false;
            self.shield_recharging = false;
            self.prev_shield_positive = false;
        }

        if max_health.is_finite() && max_health > 0.0 {
            if health.is_finite() {
                self.health_ratio = (health / max_health).clamp(0.0, 1.0);
            }
            self.low_hp_active =
                self.health_ratio > 0.0 && self.health_ratio <= LOW_HP_HEARTBEAT_THRESHOLD;
        } else {
            self.health_ratio = 1.0;
            self.low_hp_active = false;
        }
    }

    /// Manually fires the shield-break warning pulse (e.g. on an explicit shield-depleted event).
    pub fn trigger_shield_break(&mut self) {
        self.shield_depleted = true;
        self.shield_ratio = 0.0;
        self.shield_break_pulse_sec = SHIELD_BREAK_PULSE_DURATION_SEC;
        self.prev_shield_positive = false;
    }

    /// Advances pulse animation phases and decays the shield-break warning timer.
    /// Non-finite or `<= 0.0` deltas are ignored; huge deltas clamp to [`VITALS_ALERT_MAX_DT_SEC`].
    pub fn step(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let step_dt = dt_sec.min(VITALS_ALERT_MAX_DT_SEC);
        if self.phase_sec.is_finite() {
            self.phase_sec = (self.phase_sec + step_dt) % 60.0;
        } else {
            self.phase_sec = step_dt;
        }
        if self.shield_break_pulse_sec.is_finite() && self.shield_break_pulse_sec > 0.0 {
            self.shield_break_pulse_sec = (self.shield_break_pulse_sec - step_dt).max(0.0);
        } else {
            self.shield_break_pulse_sec = 0.0;
        }
    }

    /// Returns `true` when any reticle/edge alert visual is currently active.
    pub fn any_active(&self) -> bool {
        self.low_ammo_active
            || self.reload_flash_active
            || self.shield_break_pulse_sec > 0.0
            || self.shield_recharging
            || self.low_hp_active
    }

    /// Reticle alert text token: `"RELOAD"` when empty, `"LOW AMMO"` when `<= 25%`, else `None`.
    pub fn reticle_prompt_text(&self) -> Option<&'static str> {
        if self.reload_flash_active {
            Some("RELOAD")
        } else if self.low_ammo_active {
            Some("LOW AMMO")
        } else {
            None
        }
    }

    /// Oscillating opacity in `[0.0, 1.0]` for the reticle low-ammo pulse.
    pub fn low_ammo_pulse_alpha(&self) -> f32 {
        if !self.low_ammo_active {
            return 0.0;
        }
        let phase = if self.phase_sec.is_finite() {
            f64::from(self.phase_sec)
        } else {
            0.0
        };
        let wave = (0.5 + 0.5 * sin_f64(phase * 7.5)) as f32;
        (0.35 + 0.65 * wave).clamp(0.0, 1.0)
    }

    /// Faster oscillating opacity in `[0.0, 1.0]` for the empty-magazine reload flash.
    pub fn reload_flash_alpha(&self) -> f32 {
        if !self.reload_flash_active {
            return 0.0;
        }
        let phase = if self.phase_sec.is_finite() {
            f64::from(self.phase_sec)
        } else {
            0.0
        };
        let wave = (0.5 + 0.5 * sin_f64(phase * 13.0)) as f32;
        (0.25 + 0.75 * wave).clamp(0.0, 1.0)
    }

    /// Decaying warning opacity in `[0.0, 1.0]` immediately following a shield break.
    pub fn shield_break_pulse_alpha(&self) -> f32 {
        if !self.shield_break_pulse_sec.is_finite() || self.shield_break_pulse_sec <= 0.0 {
            return 0.0;
        }
        let t = (self.shield_break_pulse_sec / SHIELD_BREAK_PULSE_DURATION_SEC).clamp(0.0, 1.0);
        (t * (2.0 - t)).clamp(0.0, 1.0)
    }

    /// Gentle oscillating cyan shimmer opacity in `[0.0, 0.75]` while the shield is recharging.
    pub fn shield_recharging_pulse_alpha(&self) -> f32 {
        if !self.shield_recharging {
            return 0.0;
        }
        let phase = if self.phase_sec.is_finite() {
            f64::from(self.phase_sec)
        } else {
            0.0
        };
        let wave = (0.5 + 0.5 * sin_f64(phase * 6.0)) as f32;
        (0.20 + 0.55 * wave).clamp(0.0, 0.75)
    }

    /// Heartbeat vignette opacity in `[0.0, LOW_HP_VIGNETTE_MAX_ALPHA]` when alive with
    /// `health_ratio <= 0.30`. Escalates as HP approaches zero.
    pub fn low_hp_vignette_alpha(&self) -> f32 {
        if !self.low_hp_active || !self.health_ratio.is_finite() || self.health_ratio <= 0.0 {
            return 0.0;
        }
        let urgency = ((LOW_HP_HEARTBEAT_THRESHOLD - self.health_ratio.clamp(0.0, LOW_HP_HEARTBEAT_THRESHOLD))
            / LOW_HP_HEARTBEAT_THRESHOLD)
            .clamp(0.0, 1.0);
        let phase = if self.phase_sec.is_finite() {
            f64::from(self.phase_sec)
        } else {
            0.0
        };
        // Double-pulse heartbeat envelope (primary thump + secondary echo).
        let cycle = (phase * (1.2 + f64::from(urgency) * 0.8)).rem_euclid(1.0);
        let beat = if cycle < 0.16 {
            let k = (cycle / 0.16) as f32;
            k * (2.0 - k)
        } else if cycle < 0.30 {
            1.0 - ((cycle - 0.16) / 0.14) as f32
        } else if cycle < 0.44 {
            let k = ((cycle - 0.30) / 0.14) as f32;
            0.62 * k * (2.0 - k)
        } else if cycle < 0.62 {
            0.62 * (1.0 - ((cycle - 0.44) / 0.18) as f32)
        } else {
            0.0
        };
        let base = 0.14 + 0.16 * urgency;
        let peak = base + (0.14 + 0.25 * urgency) * beat.clamp(0.0, 1.0);
        peak.clamp(0.0, LOW_HP_VIGNETTE_MAX_ALPHA)
    }
}

// ---------------------------------------------------------------------------
// 4. Milestone Banner Queue (UNVERIFIED host stand-in, FIFO cap = 8)
// ---------------------------------------------------------------------------

/// Maximum total banners (active + pending) held simultaneously in [`MilestoneBannerQueue`]
/// (Wave 24 #3; **UNVERIFIED** host cap).
pub const MAX_BANNERS: usize = 8;

/// Default display lifetime per milestone banner in seconds
/// (Wave 24 #3; **UNVERIFIED** host timing).
pub const BANNER_DEFAULT_DURATION_SEC: f32 = 2.80;

/// Maximum dt accepted per [`MilestoneBannerQueue::step`] call
/// (Wave 24 #3; **UNVERIFIED** host timing guard).
pub const BANNER_MAX_DT_SEC: f32 = 0.50;

/// Maximum characters preserved in a milestone banner title (**UNVERIFIED** host cap).
pub const BANNER_TITLE_MAX_CHARS: usize = 40;

/// Maximum characters preserved in a milestone banner subtitle (**UNVERIFIED** host cap).
pub const BANNER_SUBTITLE_MAX_CHARS: usize = 56;

/// Category of celebratory milestone banner displayed sequentially via [`MilestoneBannerQueue`]
/// (Wave 24 #3; **UNVERIFIED** host colors and tags).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MilestoneBannerKind {
    LevelUp,
    BadassRankUp,
    AreaDiscovered,
    ChallengeCompleted,
}

impl MilestoneBannerKind {
    /// Short uppercase header label rendered above the banner title (**UNVERIFIED**).
    pub const fn tag_label(self) -> &'static str {
        match self {
            MilestoneBannerKind::LevelUp => "LEVEL UP!",
            MilestoneBannerKind::BadassRankUp => "BADASS RANK UP!",
            MilestoneBannerKind::AreaDiscovered => "DISCOVERED",
            MilestoneBannerKind::ChallengeCompleted => "CHALLENGE COMPLETE",
        }
    }

    /// Accent bar / border sRGB color token (**UNVERIFIED** host palette).
    pub const fn accent_srgb(self) -> [u8; 4] {
        match self {
            MilestoneBannerKind::LevelUp => [255, 206, 48, 255],
            MilestoneBannerKind::BadassRankUp => [186, 108, 255, 255],
            MilestoneBannerKind::AreaDiscovered => [72, 224, 246, 255],
            MilestoneBannerKind::ChallengeCompleted => [92, 232, 128, 255],
        }
    }

    /// Banner background sRGB color token (**UNVERIFIED** host palette).
    pub const fn bg_srgb(self) -> [u8; 4] {
        match self {
            MilestoneBannerKind::LevelUp => [28, 20, 6, 228],
            MilestoneBannerKind::BadassRankUp => [22, 12, 34, 228],
            MilestoneBannerKind::AreaDiscovered => [8, 20, 28, 228],
            MilestoneBannerKind::ChallengeCompleted => [10, 24, 16, 228],
        }
    }

    /// Default display duration in seconds for this milestone category (**UNVERIFIED**).
    pub const fn default_duration_sec(self) -> f32 {
        match self {
            MilestoneBannerKind::LevelUp => 3.00,
            MilestoneBannerKind::BadassRankUp => 2.60,
            MilestoneBannerKind::AreaDiscovered => 2.80,
            MilestoneBannerKind::ChallengeCompleted => 2.50,
        }
    }
}

fn sanitize_banner_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    for ch in raw.chars() {
        let clean = if ch.is_control() || ch == '|' || ch == ';' {
            ' '
        } else {
            ch
        };
        if clean.is_whitespace() {
            if !out.is_empty() && !prev_space {
                if out.chars().count() >= max_chars {
                    break;
                }
                out.push(' ');
                prev_space = true;
            }
        } else {
            if out.chars().count() >= max_chars {
                break;
            }
            out.push(clean);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        let _ = out.pop();
    }
    out
}

/// One queued or active celebratory milestone banner inside [`MilestoneBannerQueue`]
/// (Wave 24 #3; **UNVERIFIED** host state).
#[derive(Debug, Clone, PartialEq)]
pub struct MilestoneBannerEntry {
    pub kind: MilestoneBannerKind,
    pub title: String,
    pub subtitle: String,
    pub duration_sec: f32,
    pub elapsed_sec: f32,
}

impl MilestoneBannerEntry {
    /// Creates a new sanitized milestone banner entry with its kind's default display duration.
    pub fn new(
        kind: MilestoneBannerKind,
        title: impl Into<String>,
        subtitle: impl Into<String>,
    ) -> Self {
        let t_raw = title.into();
        let s_raw = subtitle.into();
        Self {
            kind,
            title: sanitize_banner_text(&t_raw, BANNER_TITLE_MAX_CHARS),
            subtitle: sanitize_banner_text(&s_raw, BANNER_SUBTITLE_MAX_CHARS),
            duration_sec: kind.default_duration_sec(),
            elapsed_sec: 0.0,
        }
    }

    /// Sets a custom finite positive display duration (invalid values fall back to
    /// [`BANNER_DEFAULT_DURATION_SEC`]).
    pub fn with_duration(mut self, duration_sec: f32) -> Self {
        self.duration_sec = if duration_sec.is_finite() && duration_sec > 0.0 {
            duration_sec.clamp(0.10, 15.0)
        } else {
            BANNER_DEFAULT_DURATION_SEC
        };
        self
    }

    /// Normalized lifecycle progress in `[0.0, 1.0]`.
    pub fn progress(&self) -> f32 {
        if !self.duration_sec.is_finite() || self.duration_sec <= 0.0 {
            return 1.0;
        }
        if !self.elapsed_sec.is_finite() || self.elapsed_sec <= 0.0 {
            return 0.0;
        }
        (self.elapsed_sec / self.duration_sec).clamp(0.0, 1.0)
    }

    /// Smooth fade-in (`0..0.12`), hold (`0.12..0.82`), and fade-out (`0.82..1.0`) opacity curve.
    pub fn alpha(&self) -> f32 {
        let p = self.progress();
        if p < 0.12 {
            (p / 0.12).clamp(0.0, 1.0)
        } else if p <= 0.82 {
            1.0
        } else {
            ((1.0 - p) / 0.18).clamp(0.0, 1.0)
        }
    }

    /// Returns `true` when this banner has completed its display duration.
    pub fn is_finished(&self) -> bool {
        !self.duration_sec.is_finite()
            || self.duration_sec <= 0.0
            || !self.elapsed_sec.is_finite()
            || self.elapsed_sec >= self.duration_sec
    }
}

/// Ordered, non-overlapping FIFO queue for celebratory HUD milestone banners, strictly bounded to
/// [`MAX_BANNERS`] total live entries (active + pending) so simultaneous boss-kill milestones never
/// collide or overwrite each other (Wave 24 #3; **UNVERIFIED** host HUD state).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MilestoneBannerQueue {
    active: Option<MilestoneBannerEntry>,
    pending: VecDeque<MilestoneBannerEntry>,
}

impl MilestoneBannerQueue {
    /// Creates an empty milestone banner queue.
    pub fn new() -> Self {
        Self {
            active: None,
            pending: VecDeque::with_capacity(MAX_BANNERS),
        }
    }

    /// Enqueues a banner if total live banners (`active` + `pending`) is below [`MAX_BANNERS`].
    ///
    /// If no banner is currently active, the new banner becomes active immediately.
    /// Returns `false` without overwriting existing entries if the queue is already full.
    pub fn enqueue(&mut self, entry: MilestoneBannerEntry) -> bool {
        if self.total_len() >= MAX_BANNERS {
            return false;
        }
        let mut sanitized = entry;
        sanitized.elapsed_sec = 0.0;
        if !sanitized.duration_sec.is_finite() || sanitized.duration_sec <= 0.0 {
            sanitized.duration_sec = BANNER_DEFAULT_DURATION_SEC;
        }
        if self.active.is_none() {
            self.active = Some(sanitized);
        } else {
            self.pending.push_back(sanitized);
        }
        true
    }

    /// Enqueues a level-up celebration banner.
    pub fn enqueue_level_up(&mut self, new_level: u32, skill_point_awarded: bool) -> bool {
        let subtitle = if skill_point_awarded {
            "SKILL POINT AWARDED"
        } else {
            "STATS INCREASED"
        };
        self.enqueue(MilestoneBannerEntry::new(
            MilestoneBannerKind::LevelUp,
            format!("LEVEL {new_level}"),
            subtitle,
        ))
    }

    /// Enqueues a Badass Rank milestone banner.
    pub fn enqueue_badass_rank_up(&mut self, new_rank: u32) -> bool {
        self.enqueue(MilestoneBannerEntry::new(
            MilestoneBannerKind::BadassRankUp,
            format!("RANK {new_rank}"),
            "TOKEN EARNED",
        ))
    }

    /// Enqueues an area discovery banner.
    pub fn enqueue_area_discovered(&mut self, area_name: &str) -> bool {
        self.enqueue(MilestoneBannerEntry::new(
            MilestoneBannerKind::AreaDiscovered,
            area_name.to_string(),
            "NEW AREA",
        ))
    }

    /// Enqueues a challenge completion banner.
    pub fn enqueue_challenge_completed(&mut self, challenge_name: &str, rank: u32) -> bool {
        self.enqueue(MilestoneBannerEntry::new(
            MilestoneBannerKind::ChallengeCompleted,
            challenge_name.to_string(),
            format!("TIER {rank} COMPLETE"),
        ))
    }

    /// Advances the active banner timer by `dt_sec` (non-finite / `<= 0.0` ignored; clamped to
    /// [`BANNER_MAX_DT_SEC`]). When the active banner finishes, promotes the next queued banner.
    pub fn step(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let step_dt = dt_sec.min(BANNER_MAX_DT_SEC);
        let finished = if let Some(active) = &mut self.active {
            if !active.elapsed_sec.is_finite() {
                active.elapsed_sec = active.duration_sec;
            } else {
                active.elapsed_sec += step_dt;
            }
            active.is_finished()
        } else {
            false
        };
        if finished {
            self.active = self.pending.pop_front();
        }
    }

    /// Immediately dismisses the active banner and promotes the next pending banner, if any.
    pub fn skip_active(&mut self) {
        self.active = self.pending.pop_front();
    }

    /// Returns the single currently displaying banner, if any.
    pub fn active(&self) -> Option<&MilestoneBannerEntry> {
        self.active.as_ref()
    }

    /// Returns the pending banners waiting behind the active slot (FIFO order).
    pub fn pending(&self) -> &VecDeque<MilestoneBannerEntry> {
        &self.pending
    }

    /// Number of banners waiting behind the currently active slot.
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Total live banners (`active` + `pending`), always `<= MAX_BANNERS`.
    pub fn total_len(&self) -> usize {
        usize::from(self.active.is_some()) + self.pending.len()
    }

    /// Returns `true` if no banner is active or pending.
    pub fn is_empty(&self) -> bool {
        self.active.is_none() && self.pending.is_empty()
    }

    /// Clears the active banner and all pending banners.
    pub fn clear(&mut self) {
        self.active = None;
        self.pending.clear();
    }
}
