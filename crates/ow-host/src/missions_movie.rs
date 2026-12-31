//! Owner: lane SM3-NATIVE-STATUS-TABS (`lane/sm3-native-map-missions-and-challenges-tabs`).
//! Native Borderlands 2 Scaleform `UI_StatusMenu.StatusMenu` `"missionlog"` frame driver for
//! `ow-host --play` over embedded Ruffle 0.7.1 (`crate::ui::RuffleMoviePlayer`) using
//! `ow_assets::mission_log::MissionLogBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room Rust port built from:
//! - `tools/hud_overlay/missions.js` (`gotoNoMissions`, `gotoRegularMissions`, frame-1 reset +
//!   `missions.selections.init()`, `ClearAllEntries`, `SetTextEntry`, `MoveHighlightBar`,
//!   `SetMoreBars`, `setActiveMission`, `missionSummary.header`, `rewardPanel.OptionalRequired`,
//!   `SetRewardsTotalCredits`, `SetRewardsXP`, `SetLevelAndDifficulty`, `SetPlayerLevel`,
//!   `SetPlayerXP`, `SetScrollArrows`, `$WillowBody` refacing, and tooltips bar)
//! - `tools/hud_overlay/mission_log.js` (status presentations, header frames, difficulty
//!   thresholds, XP bar math, category grouping, scroll window, HTML description builder)
//! - `docs/verification/MENUS_PARITY.md`
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Live `Borderlands2.exe` (`2026-12-11` / `2026-12-12` `tabs_live.json` & `06_real_status_missions.png`):
//!   confirmed `MY MISSIONS (Region)` header, `Sanctuary` / `Completed` dividers, `xp / next_level_xp`
//!   format (using `R(n)` verified in `NATIVE_PROGRESSION.md` section 3), glowing yellow
//!   `header.nav1` (`_root.bMissionLogEnabled = true` + `header.gotoAndStop("logs")`), green
//!   `LEVEL: N` / `DIFFICULTY: NORMAL` bar, `missions` `_xscale = 92.0`, and full footer tooltip bar
//!   `[Page Up] / [Page Down] Scroll     [Enter] Track     [Q] Sort     [Escape] Close     [F] Ignore`
//!   in `#A4E8F3` `SIZE="15"` `LEADING="-2"`.
//! - Host fallback region label (`"Sanctuary"` when no per-mission region metadata is attached),
//!   difficulty bar hex tints, scroll windowing, host credit/item reward omission, and fallback 3D
//!   tilt (`7.24 deg`) remain **UNVERIFIED** in the running game.
//! - Per `AGENTS.md` rule 1, no game-derived mission prose, colour tables, or localization strings
//!   are embedded in this file; presentation data and localized strings come at runtime from the
//!   player's installed Borderlands 2 packages via `ow_assets::mission_log`.

use std::collections::BTreeMap;
use std::path::Path;

use ow_assets::mission_log::{MissionDifficultyThresholds, MissionLogBundle, MissionPresentation};
use ow_assets::swf_movie::{
    FONT_LIBRARY_NAME, SwfMovieError, convert_package_movie, defer_library_imports,
    extract_exported_fonts, find_swf_movie, list_swf_import_urls, load_localization,
};
use ow_package::package::Package;
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory_movie::escape_flash_html;
use crate::inventory_movie::status_tabs::{
    MissionEntryView, MissionLogTabView, MissionObjectiveView, StatusMenuTab, StatusMenuTabState,
    point_in_rect,
};
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};

/// Clean-room verification records cited by this module.
pub const MISSIONS_MOVIE_RECORD: &str =
    "tools/hud_overlay/missions.js; tools/hud_overlay/mission_log.js; docs/verification/MENUS_PARITY.md";

/// Maximum pre-warm frames stepped at 30 fps while booting `StatusMenu.swf` into `"missionlog"`
/// (`UNVERIFIED` host bound).
pub const MISSIONS_PREWARM_FRAMES: u32 = 32;

/// Default settle frames stepped after boot or state changes before returning to 0-render idle
/// caching (`UNVERIFIED` host choice).
pub const MISSIONS_SETTLE_FRAMES: u8 = 4;

/// Live Y-axis 3D tilt in degrees observed on `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 4
/// (`tabs_live.json` `"missions": { "yrot": 5.8237 }`, 2026-12-11).
pub const DEFAULT_MISSIONS_Y_ROTATION_DEG: f64 = 5.8237;

/// Live display label for undiscovered missions (`MissionStatus::NotStarted`) observed in
/// `Borderlands2.exe` (`06_real_status_missions.png` & `tabs_live.json` `"sel2_text": "(undiscovered)"`,
/// 2026-12-11 / 2026-12-12).
pub const UNDISCOVERED_MISSION_LABEL: &str = "(undiscovered)";

/// Default tooltip colour when `tooltips.tooltips.htmlText` has no readable `COLOR` attribute
/// (confirmed `#A4E8F3` in live `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 4, 2026-12-11).
const DEFAULT_HINT_COLOR: &str = "#A4E8F3";

/// Default tooltip font size when `tooltips.tooltips.htmlText` has no readable `SIZE` attribute
/// (confirmed `SIZE="15"` in live `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 4, 2026-12-11).
const DEFAULT_HINT_SIZE: u32 = 15;

/// Tooltip line leading confirmed in live `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 4
/// (`LEADING="-2"`, 2026-12-11).
const DEFAULT_HINT_LEADING: i32 = -2;

/// Live `missions` clip scale percent observed on `Borderlands2.exe` `StatusMenuExGFxMovie`
/// Frame 4 (`_xscale = 92.0, _yscale = 92.0`, 2026-12-11).
pub const MISSIONS_STAGE_SCALE_PCT: f64 = 92.0;

/// Live PC footer tooltip string observed on `Borderlands2.exe` `StatusMenuExGFxMovie` `"missions"`
/// frame (`tabs_live.json` & `06_real_status_missions.png`, 2026-12-11 / 2026-12-12).
pub const MISSIONS_LIVE_TOOLTIP_BAR: &str = "[Page Up] / [Page Down] Scroll     [Enter] Track     [Q] Sort     [Escape] Close     [F] Ignore";

/// Default region divider label for active Sanctuary missions (`06_real_status_missions.png`,
/// 2026-12-12; host fallback when `MissionEntryView` carries no per-mission region field is
/// `UNVERIFIED`).
const DEFAULT_MISSION_REGION_LABEL: &str = "Sanctuary";

/// Cyan divider colour matching `06_real_status_missions.png` (`UNVERIFIED` host fallback when
/// `MissionListConfig::category_prefix` omits a `<font color=...>` tag).
const DEFAULT_DIVIDER_COLOR_HEX: &str = "#6ED4FF";

/// Stage centering offset moving BL2's authored `990x665` StatusMenu stage cleanly into `1280x720`
/// (`UNVERIFIED` host placement).
const STAGE_CENTER_DX: f64 = 145.0;
const STAGE_CENTER_DY: f64 = 24.0;

/// Number of description lines scrolled per PageUp / PageDown press (`tools/hud_overlay/missions.js:216-217`; `UNVERIFIED`).
pub const MISSION_DESC_SCROLL_STEP: i32 = 3;

/// Default character wrap budget for Mission Log summary/objective lines when panel width is
/// unspecified or non-finite (`UNVERIFIED` host stand-in).
pub const DEFAULT_MISSION_WRAP_CHARS: usize = 42;

/// Minimum / maximum clamped character wrap budget per line (`UNVERIFIED` host bounds).
const MIN_MISSION_WRAP_CHARS: usize = 8;
const MAX_MISSION_WRAP_CHARS: usize = 256;

/// NaN-safe panel text bounds for wrapping and clamping Mission Log copy without overflowing
/// panel width or line height (`UNVERIFIED` host utility).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MissionTextBounds {
    pub panel_width_px: f32,
    pub char_width_px: f32,
    pub max_lines: usize,
}

impl Default for MissionTextBounds {
    fn default() -> Self {
        Self {
            panel_width_px: 378.0,
            char_width_px: 9.0,
            max_lines: 12,
        }
    }
}

impl MissionTextBounds {
    /// Computes a finite, bounded characters-per-line budget, guarding strictly against `NaN`,
    /// `±Inf`, zero, and negative measurements (`UNVERIFIED`).
    pub fn max_chars_per_line(&self) -> usize {
        if !self.panel_width_px.is_finite()
            || !self.char_width_px.is_finite()
            || self.panel_width_px <= 0.0
            || self.char_width_px <= 0.0
        {
            return DEFAULT_MISSION_WRAP_CHARS;
        }
        let ratio = f64::from(self.panel_width_px) / f64::from(self.char_width_px);
        if !ratio.is_finite() || ratio <= 0.0 {
            return DEFAULT_MISSION_WRAP_CHARS;
        }
        let raw = ratio.floor().clamp(
            MIN_MISSION_WRAP_CHARS as f64,
            MAX_MISSION_WRAP_CHARS as f64,
        ) as usize;
        raw.clamp(MIN_MISSION_WRAP_CHARS, MAX_MISSION_WRAP_CHARS)
    }
}

/// Truncates `text` cleanly to at most `max_chars` characters, preferring the last whitespace
/// word boundary so words are never mid-word clipped when avoidable (`UNVERIFIED`).
pub fn truncate_mission_text_word_safe(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if max_chars == 0 || trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= max_chars {
        return trimmed.to_string();
    }
    if max_chars <= 3 {
        return ".".repeat(max_chars);
    }
    let budget = max_chars - 3;
    // Prefer the last whitespace boundary at or before `budget` so we never split a word.
    let split_at = chars
        .get(..=budget.min(chars.len().saturating_sub(1)))
        .unwrap_or(&[])
        .iter()
        .rposition(|c| c.is_whitespace())
        .filter(|&pos| pos > 0);
    let prefix: String = match split_at {
        Some(pos) => chars
            .get(..pos)
            .unwrap_or(&[])
            .iter()
            .collect::<String>()
            .trim_end()
            .to_string(),
        None => chars.get(..budget).unwrap_or(&[]).iter().collect(),
    };
    format!("{prefix}...")
}

/// Wraps `text` onto word-boundary lines of at most `max_chars_per_line` characters, preserving
/// explicit `\n` breaks and truncating single oversized tokens cleanly so nothing overflows panel
/// bounds (`UNVERIFIED`).
pub fn wrap_mission_text_words(text: &str, max_chars_per_line: usize) -> Vec<String> {
    let limit = max_chars_per_line.clamp(1, MAX_MISSION_WRAP_CHARS);
    let mut lines = Vec::new();

    for raw_para in text.split('\n') {
        let para = raw_para.trim();
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_len = 0usize;
        for word in para.split_whitespace() {
            let word_len = word.chars().count();
            if current_len == 0 {
                if word_len <= limit {
                    current.push_str(word);
                    current_len = word_len;
                } else {
                    lines.push(truncate_mission_text_word_safe(word, limit));
                }
            } else if current_len + 1 + word_len <= limit {
                current.push(' ');
                current.push_str(word);
                current_len += 1 + word_len;
            } else {
                lines.push(std::mem::take(&mut current));
                current_len = 0;
                if word_len <= limit {
                    current.push_str(word);
                    current_len = word_len;
                } else {
                    lines.push(truncate_mission_text_word_safe(word, limit));
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    lines
}

/// Wraps `text` using [`MissionTextBounds`] and clamps the result to `bounds.max_lines`,
/// word-safely ellipsizing the last visible line when content exceeds the vertical budget
/// (`UNVERIFIED`).
pub fn wrap_and_clamp_mission_text(text: &str, bounds: MissionTextBounds) -> Vec<String> {
    if bounds.max_lines == 0 {
        return Vec::new();
    }
    let max_chars = bounds.max_chars_per_line();
    let mut lines = wrap_mission_text_words(text, max_chars);
    if lines.len() <= bounds.max_lines {
        return lines;
    }
    let overflow_tail = lines.split_off(bounds.max_lines);
    let combined_last = match lines.pop() {
        Some(last) => {
            let mut joined = last;
            if let Some(next) = overflow_tail.into_iter().find(|l| !l.trim().is_empty()) {
                if !joined.is_empty() {
                    joined.push(' ');
                }
                joined.push_str(&next);
            }
            truncate_mission_text_word_safe(&joined, max_chars)
        }
        None => String::new(),
    };
    lines.push(combined_last);
    lines
}

/// Elemental trial tag inferred or attached to a multi-stage mission sub-objective (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MissionElementalTag {
    #[default]
    None,
    Incendiary,
    Shock,
    Corrosive,
    Slag,
    Explosive,
}

impl MissionElementalTag {
    /// Short uppercase elemental badge label (`UNVERIFIED`).
    pub const fn badge_label(self) -> Option<&'static str> {
        match self {
            MissionElementalTag::None => None,
            MissionElementalTag::Incendiary => Some("FIRE"),
            MissionElementalTag::Shock => Some("SHOCK"),
            MissionElementalTag::Corrosive => Some("CORROSIVE"),
            MissionElementalTag::Slag => Some("SLAG"),
            MissionElementalTag::Explosive => Some("EXPLOSIVE"),
        }
    }

    /// Accent hex color for elemental sub-objective badges (`UNVERIFIED` host palette).
    pub const fn color_hex(self) -> &'static str {
        match self {
            MissionElementalTag::None => "#E6F2FA",
            MissionElementalTag::Incendiary => "#FF6A1A",
            MissionElementalTag::Shock => "#4DA6FF",
            MissionElementalTag::Corrosive => "#5CE62E",
            MissionElementalTag::Slag => "#B84DFF",
            MissionElementalTag::Explosive => "#FFD100",
        }
    }

    /// Infers an elemental tag from objective wording (case-insensitive word match; `UNVERIFIED`).
    pub fn infer_from_text(text: &str) -> Self {
        for raw_tok in text.split(|c: char| !c.is_ascii_alphanumeric()) {
            let tok = raw_tok.to_ascii_lowercase();
            match tok.as_str() {
                "fire" | "incendiary" | "burn" | "ignite" => {
                    return MissionElementalTag::Incendiary;
                }
                "shock" | "electric" | "electrocute" => return MissionElementalTag::Shock,
                "corrosive" | "acid" | "corrode" => return MissionElementalTag::Corrosive,
                "slag" | "slagged" => return MissionElementalTag::Slag,
                "explosive" | "blast" => return MissionElementalTag::Explosive,
                _ => {}
            }
        }
        MissionElementalTag::None
    }
}

/// One structured item inside a multi-stage mission objective checklist (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionStageChecklistItem {
    pub stage_index: usize,
    pub stage_label: Option<String>,
    pub text: String,
    pub progress: u32,
    pub count: u32,
    pub done: bool,
    pub optional: bool,
    pub element: MissionElementalTag,
}

impl MissionStageChecklistItem {
    /// Builds a checklist item from a [`MissionObjectiveRecord`], inferring its elemental tag.
    pub fn from_objective(obj: &MissionObjectiveRecord, stage_index: usize) -> Self {
        Self {
            stage_index,
            stage_label: None,
            text: obj.text.clone(),
            progress: obj.progress,
            count: obj.count.max(1),
            done: obj.done,
            optional: obj.optional,
            element: MissionElementalTag::infer_from_text(&obj.text),
        }
    }

    /// True when the objective is completed (`done` or `progress >= count`).
    pub const fn is_completed(&self) -> bool {
        self.done || (self.count > 0 && self.progress >= self.count)
    }

    /// Checked/unchecked marker (`"[x]"` vs `"[ ]"` — ASCII-safe for `$WillowBody`; `UNVERIFIED`).
    pub const fn marker_symbol(&self) -> &'static str {
        if self.is_completed() { "[x]" } else { "[ ]" }
    }

    /// Formats a compact single-line plain checklist string (`UNVERIFIED`).
    pub fn format_plain(&self) -> String {
        let mut parts = Vec::new();
        parts.push(self.marker_symbol().to_string());
        if let Some(ref st) = self.stage_label
            && !st.trim().is_empty()
        {
            parts.push(format!("[{}]", st.trim()));
        }
        if self.optional {
            parts.push("(Optional)".to_string());
        }
        if let Some(badge) = self.element.badge_label() {
            parts.push(format!("[{badge}]"));
        }
        let count = self.count.max(1);
        let prog = if self.is_completed() {
            count
        } else {
            self.progress.min(count)
        };
        let suffix = if count > 1 {
            format!(": {prog}/{count}")
        } else if self.is_completed() {
            ": Done".to_string()
        } else {
            String::new()
        };
        parts.push(format!("{}{suffix}", self.text.trim()));
        parts.join(" ")
    }

    /// Formats this checklist item as Flash-escaped `$WillowBody` HTML wrapped to `max_chars`
    /// without mid-word clipping (`UNVERIFIED`).
    pub fn format_flash_html(&self, bundle: &MissionLogBundle, max_chars: usize) -> String {
        let limit = max_chars.clamp(MIN_MISSION_WRAP_CHARS, MAX_MISSION_WRAP_CHARS);
        let mut out = String::new();
        if self.optional {
            out.push_str(&bundle.markup.optional_objective_open);
        }
        out.push_str("    ");
        out.push_str(self.marker_symbol());
        out.push(' ');
        if let Some(ref st) = self.stage_label
            && !st.trim().is_empty()
        {
            out.push_str(&format!("[{}] ", escape_flash_html(st.trim())));
        }
        if self.optional {
            out.push_str("(Optional) ");
        }
        if let Some(badge) = self.element.badge_label() {
            out.push_str(&format!(
                "<font color=\"{}\">[{badge}]</font> ",
                self.element.color_hex()
            ));
        }
        let count = self.count.max(1);
        let prog = if self.is_completed() {
            count
        } else {
            self.progress.min(count)
        };
        let suffix = if count > 1 {
            format!("{}{prog}/{count}", bundle.strings.colon_and_space)
        } else if self.is_completed() {
            format!(
                "{}{}",
                bundle.strings.colon_and_space, bundle.strings.objective_complete
            )
        } else {
            String::new()
        };
        let full_body = format!("{}{suffix}", self.text.trim());
        let wrapped = wrap_mission_text_words(&full_body, limit);
        for (idx, line) in wrapped.iter().enumerate() {
            if idx > 0 {
                out.push_str("\n        ");
            }
            out.push_str(&escape_flash_html(line));
        }
        out.push('\n');
        if self.optional {
            out.push_str("</font>");
        }
        out
    }
}

/// Multi-stage mission checklist aggregating required and optional sub-objectives (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionStageChecklist {
    pub stage_title: Option<String>,
    pub items: Vec<MissionStageChecklistItem>,
}

impl MissionStageChecklist {
    /// Builds a checklist from flat [`MissionObjectiveRecord`] entries.
    pub fn from_objectives(objectives: &[MissionObjectiveRecord]) -> Self {
        let items = objectives
            .iter()
            .enumerate()
            .map(|(idx, obj)| MissionStageChecklistItem::from_objective(obj, idx))
            .collect();
        Self {
            stage_title: None,
            items,
        }
    }

    /// Returns `(completed, total)` for non-optional objectives.
    pub fn required_progress(&self) -> (usize, usize) {
        let mut done = 0usize;
        let mut total = 0usize;
        for item in &self.items {
            if !item.optional {
                total += 1;
                if item.is_completed() {
                    done += 1;
                }
            }
        }
        (done, total)
    }

    /// Returns `(completed, total)` for optional objectives.
    pub fn optional_progress(&self) -> (usize, usize) {
        let mut done = 0usize;
        let mut total = 0usize;
        for item in &self.items {
            if item.optional {
                total += 1;
                if item.is_completed() {
                    done += 1;
                }
            }
        }
        (done, total)
    }

    /// True when every required objective in this checklist is complete (or none are required).
    pub fn all_required_done(&self) -> bool {
        let (done, total) = self.required_progress();
        done == total
    }

    /// Renders the full checklist into word-wrapped Flash HTML (`UNVERIFIED`).
    pub fn format_flash_html(&self, bundle: &MissionLogBundle, max_chars: usize) -> String {
        let mut out = String::new();
        if let Some(ref title) = self.stage_title
            && !title.trim().is_empty()
        {
            out.push_str(&format!(
                "<font color=\"#FFD100\">{}</font>\n",
                escape_flash_html(title.trim())
            ));
        }
        for item in &self.items {
            out.push_str(&item.format_flash_html(bundle, max_chars));
        }
        out
    }
}

/// Active-mission star & waypoint badge metadata for Mission Log rows/headers (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissionActiveWaypointBadge {
    pub is_tracked: bool,
    pub is_turn_in: bool,
    pub is_plot: bool,
    pub badge_text: &'static str,
    pub color_hex: &'static str,
}

/// Optional weapon / gear item reward preview attached to a mission (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionRewardItemPreview {
    pub title: String,
    pub rarity_name: String,
    pub rarity_color_hex: String,
    pub item_type: String,
    pub level: u32,
}

/// Structured XP + Cash + Eridium + Item reward preview for a mission (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionRewardPreview {
    pub xp: u32,
    pub credits: u32,
    pub eridium: u32,
    pub item: Option<MissionRewardItemPreview>,
    /// Optional concise item summary tag (e.g. `"Rare Pistol"` or `"Unique Shield"`; `UNVERIFIED`).
    pub item_summary_tag: Option<String>,
}

impl MissionRewardPreview {
    /// Creates a reward preview from explicit `xp`, `cash`, and `eridium` amounts (`UNVERIFIED`).
    pub const fn new(xp: u32, cash: u32, eridium: u32) -> Self {
        Self {
            xp,
            credits: cash,
            eridium,
            item: None,
            item_summary_tag: None,
        }
    }

    /// Constructs a reward preview from a [`MissionRecord`]'s XP and credit fields.
    pub const fn from_mission(mission: &MissionRecord) -> Self {
        Self {
            xp: mission.xp,
            credits: mission.credits,
            eridium: 0,
            item: None,
            item_summary_tag: None,
        }
    }

    /// Cash reward alias matching [`Self::credits`].
    pub const fn cash(&self) -> u32 {
        self.credits
    }

    /// Sets the cash reward amount (`credits`).
    pub const fn with_cash(mut self, cash: u32) -> Self {
        self.credits = cash;
        self
    }

    pub fn with_item(mut self, item: MissionRewardItemPreview) -> Self {
        self.item = Some(item);
        self
    }

    pub const fn with_eridium(mut self, eridium: u32) -> Self {
        self.eridium = eridium;
        self
    }

    /// Sets an optional concise `item_summary_tag` (whitespace-only tags become `None`; `UNVERIFIED`).
    pub fn with_item_summary_tag(mut self, tag: impl Into<String>) -> Self {
        let raw = tag.into();
        let trimmed = raw.trim();
        self.item_summary_tag = (!trimmed.is_empty()).then(|| trimmed.to_string());
        self
    }

    /// Returns the explicit `item_summary_tag` when present.
    pub fn item_summary_tag(&self) -> Option<&str> {
        self.item_summary_tag.as_deref()
    }

    /// Returns the explicit `item_summary_tag`, or synthesizes one from [`Self::item`] (`UNVERIFIED`).
    pub fn resolved_item_summary_tag(&self) -> Option<String> {
        if let Some(tag) = self.item_summary_tag.as_deref()
            && !tag.trim().is_empty()
        {
            return Some(tag.trim().to_string());
        }
        self.item.as_ref().map(|item| {
            let mut label = String::new();
            if !item.rarity_name.trim().is_empty() {
                label.push_str(item.rarity_name.trim());
            }
            if !item.item_type.trim().is_empty() {
                if !label.is_empty() {
                    label.push(' ');
                }
                label.push_str(item.item_type.trim());
            } else if !item.title.trim().is_empty() {
                if !label.is_empty() {
                    label.push(' ');
                }
                label.push_str(item.title.trim());
            }
            label
        })
    }

    /// True if any reward (XP, cash, Eridium, item, or summary tag) is non-zero / present.
    pub fn has_any_reward(&self) -> bool {
        self.xp > 0
            || self.credits > 0
            || self.eridium > 0
            || self.item.is_some()
            || self
                .item_summary_tag
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty())
    }

    /// Formats the XP reward using the localized bundle template (`"%d XP"`).
    pub fn format_xp(&self, bundle: &MissionLogBundle) -> String {
        if bundle.strings.xp_rewards.contains("%d") {
            bundle
                .strings
                .xp_rewards
                .replace("%d", &self.xp.to_string())
        } else {
            format!("{} XP", self.xp)
        }
    }

    /// Formats the Cash reward (`"$120"`).
    pub fn format_credits(&self) -> String {
        format!("${}", self.credits)
    }

    /// Formats a clean single-line XP + Cash + Eridium + Item reward summary clamped safely to
    /// `max_chars` on word boundaries (`UNVERIFIED`).
    pub fn format_summary_line(&self, max_chars: usize) -> String {
        let mut parts = Vec::new();
        if self.xp > 0 {
            parts.push(format!("XP: {}", self.xp));
        }
        if self.credits > 0 {
            parts.push(format!("Cash: ${}", self.credits));
        }
        if self.eridium > 0 {
            parts.push(format!("Eridium: ER {}", self.eridium));
        }
        if let Some(ref item) = self.item {
            let label = if item.level > 0 {
                format!("{} {} (Lv {})", item.rarity_name.trim(), item.title.trim(), item.level)
            } else {
                format!("{} {}", item.rarity_name.trim(), item.title.trim())
            };
            parts.push(format!("Item: {}", label.trim()));
        } else if let Some(tag) = self.item_summary_tag.as_deref()
            && !tag.trim().is_empty()
        {
            parts.push(format!("Item: {}", tag.trim()));
        }
        if parts.is_empty() {
            return "No Rewards".to_string();
        }
        truncate_mission_text_word_safe(&parts.join("  |  "), max_chars)
    }

    /// Formats a Flash-escaped `$WillowBody` HTML reward preview block (`UNVERIFIED`).
    pub fn format_flash_html(&self, max_chars: usize) -> String {
        let mut lines = Vec::new();
        let mut currency_parts = Vec::new();
        if self.xp > 0 {
            currency_parts.push(format!(
                "<font color=\"#6ED4FF\">{} XP</font>",
                self.xp
            ));
        }
        if self.credits > 0 {
            currency_parts.push(format!(
                "<font color=\"#FFD100\">${}</font>",
                self.credits
            ));
        }
        if self.eridium > 0 {
            currency_parts.push(format!(
                "<font color=\"#D08CFF\">ER {}</font>",
                self.eridium
            ));
        }
        if !currency_parts.is_empty() {
            lines.push(format!("REWARDS: {}", currency_parts.join("   ")));
        }
        if let Some(ref item) = self.item {
            let color = if item
                .rarity_color_hex
                .strip_prefix('#')
                .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                item.rarity_color_hex.as_str()
            } else {
                "#FFFFFF"
            };
            let raw_item = if item.level > 0 && !item.item_type.trim().is_empty() {
                format!(
                    "{} ({}, Lv {})",
                    item.title.trim(),
                    item.item_type.trim(),
                    item.level
                )
            } else {
                item.title.trim().to_string()
            };
            let safe_item = truncate_mission_text_word_safe(&raw_item, max_chars);
            lines.push(format!(
                "ITEM: <font color=\"{color}\">{}</font>",
                escape_flash_html(&safe_item)
            ));
        } else if let Some(tag) = self.item_summary_tag.as_deref()
            && !tag.trim().is_empty()
        {
            let safe_tag = truncate_mission_text_word_safe(tag.trim(), max_chars);
            lines.push(format!(
                "ITEM: <font color=\"#A4E8F3\">{}</font>",
                escape_flash_html(&safe_tag)
            ));
        }
        lines.join("\n")
    }
}

// ------------------------------------------------------------------------------------------------ pure mission-log rules

/// Mission lifecycle status matching `tools/hud_overlay/mission_log.js`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MissionStatus {
    NotStarted,
    Active,
    RequiredDone,
    TurnIn,
    Complete,
    Failed,
}

/// One objective inside a [`MissionRecord`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionObjectiveRecord {
    pub text: String,
    pub progress: u32,
    pub count: u32,
    pub done: bool,
    pub optional: bool,
}

/// Structured mission entry consumed by [`Bl2MissionsDriver`] and pure rule helpers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionRecord {
    pub id: String,
    pub source_index: usize,
    pub name: String,
    pub status: MissionStatus,
    pub plot: bool,
    pub summary: String,
    pub description: String,
    pub turn_in_description: Option<String>,
    pub teaser: Option<String>,
    pub turn_in: String,
    pub level: u32,
    pub xp: u32,
    pub credits: u32,
    pub tracked: bool,
    pub has_sets: bool,
    pub objectives: Vec<MissionObjectiveRecord>,
}

/// One visual row in the Mission Log list (either a category divider or a selectable mission).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissionRow {
    Category {
        key: &'static str,
        text: String,
        icon_frame: String,
    },
    Mission {
        id: String,
        source_index: usize,
        name: String,
        color_hex: String,
        icon_frame: String,
    },
}

impl MissionRow {
    /// Icon frame label passed as the 4th argument to `_root.SetTextEntry`.
    pub fn icon_frame(&self) -> &str {
        match self {
            MissionRow::Category { icon_frame, .. } | MissionRow::Mission { icon_frame, .. } => {
                icon_frame.as_str()
            }
        }
    }

    /// True if this row is a selectable mission entry (not a category divider).
    pub const fn is_mission(&self) -> bool {
        matches!(self, MissionRow::Mission { .. })
    }

    /// Source index inside `MissionLogTabView::tracked_missions` when this row is a mission.
    pub const fn source_index(&self) -> Option<usize> {
        match self {
            MissionRow::Mission { source_index, .. } => Some(*source_index),
            MissionRow::Category { .. } => None,
        }
    }
}

/// XP bar readout computed by [`mission_xp_bar`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionXpBar {
    pub level: u32,
    pub text: String,
    pub percent: u32,
}

/// Selects the status presentation row from `bundle.presentation` (`tools/hud_overlay/mission_log.js::presentationKey`).
pub fn presentation_for_status(
    bundle: &MissionLogBundle,
    status: MissionStatus,
    plot: bool,
) -> &MissionPresentation {
    match status {
        MissionStatus::Active | MissionStatus::RequiredDone => {
            if plot {
                &bundle.presentation.active_plot
            } else {
                &bundle.presentation.active
            }
        }
        MissionStatus::TurnIn => &bundle.presentation.turn_in,
        MissionStatus::NotStarted => &bundle.presentation.not_started,
        MissionStatus::Complete => &bundle.presentation.complete,
        MissionStatus::Failed => &bundle.presentation.failed,
    }
}

/// Returns the `missions.missionSummary.header` frame label (`tools/hud_overlay/mission_log.js::headerFrame`).
pub const fn mission_header_frame(status: MissionStatus, plot: bool) -> &'static str {
    match status {
        MissionStatus::Active | MissionStatus::RequiredDone => {
            if plot {
                "inprogressMission"
            } else {
                "inprogress"
            }
        }
        MissionStatus::NotStarted => "new",
        MissionStatus::TurnIn => "turnin",
        MissionStatus::Complete => "complete",
        MissionStatus::Failed => "none",
    }
}

/// Computes the XP bar text and `1..=100` bar frame (`tools/hud_overlay/mission_log.js::xpBar`).
pub fn mission_xp_bar(
    mut level: u32,
    xp: u32,
    max_level: u32,
    mut required: impl FnMut(u32) -> u32,
) -> MissionXpBar {
    let max_lvl = max_level.max(1);
    if level >= max_lvl {
        return MissionXpBar {
            level,
            text: xp.to_string(),
            percent: 100,
        };
    }
    let mut start = required(level);
    let mut next = required(level.saturating_add(1));
    while next > start && xp >= next && level < max_lvl {
        level = level.saturating_add(1);
        if level >= max_lvl {
            return MissionXpBar {
                level,
                text: xp.to_string(),
                percent: 100,
            };
        }
        start = required(level);
        next = required(level.saturating_add(1));
    }
    let span = next.saturating_sub(start).max(1);
    let clamped_xp = xp.saturating_sub(start).min(span);
    let pct = ((u64::from(clamped_xp) * 100) / u64::from(span)) as u32 + 1;
    MissionXpBar {
        level,
        text: format!("{xp} / {next}"),
        percent: pct.clamp(1, 100),
    }
}

/// Required cumulative experience for `level` using Borderlands 2's verified level curve
/// (`NATIVE_PROGRESSION.md` section 3, confirmed in live `Borderlands2.exe` 2026-10-02:
/// `R(n) = max(0, trunc(f32(60 * (n^2.8 + 7.33))) - 499)`, giving `R(8) = 20208`, `R(9) = 28126`).
pub fn bl2_exp_required_for_level(level: u32) -> u32 {
    if level <= 1 {
        return 0;
    }
    let n = f64::from(level);
    let raw = (60.0 * (ow_core::num::pow_f64(n, 2.8) + 7.33)) as f32;
    if !raw.is_finite() {
        return u32::MAX;
    }
    let base = (60.0 * (1.0_f64 + 7.33)) as f32;
    let diff = raw.trunc() - base.trunc();
    if !diff.is_finite() || diff <= 0.0 {
        return 0;
    }
    if diff >= (u32::MAX as f32) {
        return u32::MAX;
    }
    (diff as i64).clamp(0, i64::from(u32::MAX)) as u32
}

/// Returns the crisp `#RRGGBB` colour for `missions.missionSummary.difficultybar` frame labels
/// (`"normal"` green matches `06_real_status_missions.png`; exact RGB hex values remain `UNVERIFIED`).
pub const fn mission_difficulty_color_hex(diff_frame: &str) -> &'static str {
    match diff_frame.as_bytes() {
        b"normal" => "#28E040",
        b"trivial" => "#B0B8C0",
        b"tough" => "#FFD100",
        b"hard" => "#FF8C1A",
        b"impossible" => "#FF3838",
        _ => "#28E040",
    }
}

/// Returns the uppercase difficulty label shown on the right side of `difficultybar`
/// (matching `StatusMenu.swf` `Sprite 518` frames 1..5 `DIFFICULTY: <TIER>`).
pub const fn mission_difficulty_label(diff_frame: &str) -> &'static str {
    match diff_frame.as_bytes() {
        b"normal" => "DIFFICULTY: NORMAL",
        b"trivial" => "DIFFICULTY: TRIVIAL",
        b"tough" => "DIFFICULTY: TOUGH",
        b"hard" => "DIFFICULTY: HARD",
        b"impossible" => "DIFFICULTY: IMPOSSIBLE",
        _ => "DIFFICULTY: NORMAL",
    }
}

/// Returns the short Title-Case difficulty tag (`"Trivial"`, `"Normal"`, `"Tough"`, `"Hard"`,
/// `"Impossible"`) corresponding to a `difficultybar` frame label (`UNVERIFIED` host formatting).
pub const fn mission_difficulty_tag(diff_frame: &str) -> &'static str {
    match diff_frame.as_bytes() {
        b"trivial" => "Trivial",
        b"normal" => "Normal",
        b"tough" => "Tough",
        b"hard" => "Hard",
        b"impossible" => "Impossible",
        _ => "Normal",
    }
}

/// Evaluates the short Title-Case difficulty tag (`"Trivial"`, `"Normal"`, `"Tough"`, `"Hard"`,
/// `"Impossible"`) for `mission_level` relative to `player_level` using `thresholds` (`UNVERIFIED`).
pub fn mission_difficulty_tag_for_levels(
    mission_level: u32,
    player_level: u32,
    thresholds: &MissionDifficultyThresholds,
) -> &'static str {
    let m_lvl = i32::try_from(mission_level.max(1)).unwrap_or(i32::MAX);
    let p_lvl = i32::try_from(player_level.max(1)).unwrap_or(i32::MAX);
    mission_difficulty_tag(thresholds.difficulty_frame(m_lvl, p_lvl))
}

/// Typed Mission Log difficulty classification relative to player level (`UNVERIFIED` host enum
/// backing the five `difficultybar` tiers and distinct `#RRGGBB` color tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MissionDifficultyTier {
    Trivial,
    Normal,
    Tough,
    Hard,
    Impossible,
}

impl MissionDifficultyTier {
    /// All five difficulty tiers in ascending danger order.
    pub const ALL: [MissionDifficultyTier; 5] = [
        Self::Trivial,
        Self::Normal,
        Self::Tough,
        Self::Hard,
        Self::Impossible,
    ];

    /// Maps a `difficultybar` frame label (`"trivial"`, `"normal"`, `"tough"`, `"hard"`,
    /// `"impossible"`) to its [`MissionDifficultyTier`] (`UNVERIFIED`).
    pub const fn from_frame(diff_frame: &str) -> Self {
        match diff_frame.as_bytes() {
            b"trivial" => Self::Trivial,
            b"tough" => Self::Tough,
            b"hard" => Self::Hard,
            b"impossible" => Self::Impossible,
            _ => Self::Normal,
        }
    }

    /// Classifies `mission_level` relative to `player_level` using `thresholds` (`UNVERIFIED`).
    pub fn for_levels(
        mission_level: u32,
        player_level: u32,
        thresholds: &MissionDifficultyThresholds,
    ) -> Self {
        let m_lvl = i32::try_from(mission_level.max(1)).unwrap_or(i32::MAX);
        let p_lvl = i32::try_from(player_level.max(1)).unwrap_or(i32::MAX);
        Self::from_frame(thresholds.difficulty_frame(m_lvl, p_lvl))
    }

    /// Title-Case display label (`"Trivial"`, `"Normal"`, `"Tough"`, `"Hard"`, `"Impossible"`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Trivial => "Trivial",
            Self::Normal => "Normal",
            Self::Tough => "Tough",
            Self::Hard => "Hard",
            Self::Impossible => "Impossible",
        }
    }

    /// Scaleform `difficultybar` frame token (`UNVERIFIED`).
    pub const fn frame_label(self) -> &'static str {
        match self {
            Self::Trivial => "trivial",
            Self::Normal => "normal",
            Self::Tough => "tough",
            Self::Hard => "hard",
            Self::Impossible => "impossible",
        }
    }

    /// Distinct `#RRGGBB` color token for this difficulty tier (`UNVERIFIED`).
    pub const fn color_hex(self) -> &'static str {
        mission_difficulty_color_hex(self.frame_label())
    }

    /// Packed 24-bit `0xRRGGBB` color token for this difficulty tier (`UNVERIFIED`).
    pub const fn color_u32(self) -> u32 {
        match self {
            Self::Trivial => 0xB0B8C0,
            Self::Normal => 0x28E040,
            Self::Tough => 0xFFD100,
            Self::Hard => 0xFF8C1A,
            Self::Impossible => 0xFF3838,
        }
    }

    /// Formats a Flash `$WillowBody` level + difficulty badge (`UNVERIFIED` host markup).
    pub fn badge_html(self, mission_level: u32) -> String {
        let lvl = mission_level.max(1);
        format!(
            "<font face=\"$WillowBody\" size=\"12\" color=\"{}\">[LV {lvl} - {}]</font>",
            self.color_hex(),
            self.label().to_ascii_uppercase()
        )
    }
}

/// Formats a mission level + difficulty color badge relative to `player_level`, appending a bright
/// green `[TURN-IN]` indicator when `status == MissionStatus::TurnIn` (`UNVERIFIED`).
pub fn format_mission_level_difficulty_badge_html(
    mission_level: u32,
    player_level: u32,
    status: MissionStatus,
    thresholds: &MissionDifficultyThresholds,
) -> String {
    let tier = MissionDifficultyTier::for_levels(mission_level, player_level, thresholds);
    let base = tier.badge_html(mission_level);
    if status == MissionStatus::TurnIn {
        format!("{base} <font face=\"$WillowBody\" size=\"12\" color=\"#66FF00\">[TURN-IN]</font>")
    } else {
        base
    }
}

/// Separates visible missions into `(main_plot_quests, optional_side_quests)` while preserving
/// input ordering and excluding `NotStarted` entries (`UNVERIFIED` host helper).
pub fn partition_main_and_optional_quests(
    missions: &[MissionRecord],
) -> (Vec<&MissionRecord>, Vec<&MissionRecord>) {
    let mut main = Vec::new();
    let mut optional = Vec::new();
    for m in missions {
        if m.status == MissionStatus::NotStarted {
            continue;
        }
        if m.plot {
            main.push(m);
        } else {
            optional.push(m);
        }
    }
    (main, optional)
}

/// Formats a single [`MissionObjectiveRecord`] as plain text with completion marker and optional
/// objective badge (`[DONE]`, `[ ]`, `[OPTIONAL]`; `UNVERIFIED` host formatting).
pub fn format_objective_badge_text(obj: &MissionObjectiveRecord) -> String {
    let done_prefix = if obj.done { "[DONE]" } else { "[ ]" };
    let opt_tag = if obj.optional { " [OPTIONAL]" } else { "" };
    if obj.count > 1 {
        let clamped_progress = obj.progress.min(obj.count);
        format!(
            "{done_prefix} {}{opt_tag}: {clamped_progress}/{}",
            obj.text.trim(),
            obj.count
        )
    } else {
        format!("{done_prefix} {}{opt_tag}", obj.text.trim())
    }
}

/// Formats a single [`MissionObjectiveRecord`] as escaped Flash HTML with strikethrough for
/// completed objectives (`<s>...</s>`) and cyan `[OPTIONAL]` badge (`#A4E8F3`; `UNVERIFIED`).
pub fn format_objective_badge_html(obj: &MissionObjectiveRecord) -> String {
    let opt_html = if obj.optional {
        " <font color=\"#A4E8F3\">[OPTIONAL]</font>"
    } else {
        ""
    };
    let count_suffix = if obj.count > 1 {
        let clamped_progress = obj.progress.min(obj.count);
        format!(": {clamped_progress}/{}", obj.count)
    } else {
        String::new()
    };
    let body = format!(
        "{}{opt_html}{count_suffix}",
        escape_flash_html(obj.text.trim())
    );
    if obj.done {
        format!("<s>{body}</s>")
    } else {
        body
    }
}

/// Formatted single objective line separating completed vs optional presentation (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedObjectiveLine {
    pub text: String,
    pub html: String,
    pub is_done: bool,
    pub is_optional: bool,
    pub progress_label: Option<String>,
}

/// Formats a [`MissionObjectiveRecord`] with clean visual separation between completed required,
/// completed optional, active required, and active optional objectives (`UNVERIFIED` host styling).
pub fn format_objective_entry(obj: &MissionObjectiveRecord) -> FormattedObjectiveLine {
    let progress_label = (obj.count > 1).then(|| {
        let clamped = if obj.done {
            obj.count
        } else {
            obj.progress.min(obj.count)
        };
        format!("{clamped}/{}", obj.count)
    });
    let text = format_objective_badge_text(obj);
    let color = if obj.done {
        "#8A929A"
    } else if obj.optional {
        "#A4E8F3"
    } else {
        "#E6F2FA"
    };
    let badge_html = format_objective_badge_html(obj);
    let status_prefix = if obj.done { "[DONE] " } else { "[ ] " };
    let html = format!("<font color=\"{color}\">{status_prefix}{badge_html}</font>");
    FormattedObjectiveLine {
        text,
        html,
        is_done: obj.done,
        is_optional: obj.optional,
        progress_label,
    }
}

/// Formats a list of objectives as a multi-line plain-text checklist (`UNVERIFIED`).
pub fn format_objectives_block_text(objectives: &[MissionObjectiveRecord]) -> String {
    objectives
        .iter()
        .map(|obj| format_objective_entry(obj).text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Formats a list of objectives as a multi-line escaped Flash HTML checklist (`UNVERIFIED`).
pub fn format_objectives_block_html(objectives: &[MissionObjectiveRecord]) -> String {
    objectives
        .iter()
        .map(|obj| format_objective_entry(obj).html)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Chapter/map grouping of missions produced by [`group_missions_by_chapter_or_map`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionChapterGroup {
    pub group_label: String,
    pub pinned_count: usize,
    pub missions: Vec<MissionRecord>,
}

/// Pins a trackable mission inside `missions` by `id` (or case-insensitive `name`), clearing
/// `tracked` on all other missions. Returns `None` without modifying existing pin state when no
/// trackable mission matches (`UNVERIFIED`).
pub fn pin_active_mission(missions: &mut [MissionRecord], mission_id: &str) -> Option<String> {
    let needle = mission_id.trim();
    if needle.is_empty() {
        return None;
    }
    let target_idx = missions.iter().position(|m| {
        (m.id == needle || m.name.eq_ignore_ascii_case(needle))
            && mission_status_is_trackable(m.status)
    })?;
    let pinned_key = if missions[target_idx].id.is_empty() {
        missions[target_idx].name.clone()
    } else {
        missions[target_idx].id.clone()
    };
    for (idx, m) in missions.iter_mut().enumerate() {
        m.tracked = idx == target_idx;
    }
    Some(pinned_key)
}

/// Groups missions by chapter/map region label, prioritizing the group containing the pinned
/// (`tracked`) mission first and sorting pinned -> TurnIn -> Active/RequiredDone -> Complete ->
/// Failed inside each group (`UNVERIFIED` host grouping helper).
pub fn group_missions_by_chapter_or_map(
    missions: &[MissionRecord],
    region_overrides: Option<&BTreeMap<String, String>>,
    hide_completed: bool,
) -> Vec<MissionChapterGroup> {
    let mut order: Vec<String> = Vec::new();
    let mut buckets: BTreeMap<String, Vec<MissionRecord>> = BTreeMap::new();
    for m in missions {
        if m.status == MissionStatus::NotStarted {
            continue;
        }
        if hide_completed && m.status == MissionStatus::Complete {
            continue;
        }
        let label = lookup_mission_region(m, region_overrides).to_string();
        if !buckets.contains_key(&label) {
            order.push(label.clone());
        }
        buckets.entry(label).or_default().push(m.clone());
    }
    let mut groups: Vec<MissionChapterGroup> = order
        .into_iter()
        .filter_map(|group_label| {
            let mut members = buckets.remove(&group_label)?;
            members.sort_by_key(|m| {
                let status_rank = match m.status {
                    MissionStatus::TurnIn => 0u8,
                    MissionStatus::Active | MissionStatus::RequiredDone => 1u8,
                    MissionStatus::Complete => 2u8,
                    MissionStatus::Failed => 3u8,
                    MissionStatus::NotStarted => 4u8,
                };
                (u8::from(!m.tracked), status_rank, m.source_index)
            });
            let pinned_count = members.iter().filter(|m| m.tracked).count();
            Some(MissionChapterGroup {
                group_label,
                pinned_count,
                missions: members,
            })
        })
        .collect();
    groups.sort_by_key(|g| u8::from(g.pinned_count == 0));
    groups
}

/// Chapter-level tracking badge summary separating Main Story vs Optional and Turn-In Ready vs
/// Active missions inside a [`MissionChapterGroup`] (`UNVERIFIED` host summary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionChapterSummary {
    pub group_label: String,
    pub main_active: usize,
    pub main_turn_in: usize,
    pub optional_active: usize,
    pub optional_turn_in: usize,
    pub has_pinned: bool,
}

impl MissionChapterSummary {
    /// Concise plain-text chapter summary badge (`UNVERIFIED` host wording).
    pub fn badge_text(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(4);
        if self.main_turn_in > 0 {
            parts.push(format!("MAIN TURN-IN {}", self.main_turn_in));
        }
        if self.main_active > 0 {
            parts.push(format!("MAIN {}", self.main_active));
        }
        if self.optional_turn_in > 0 {
            parts.push(format!("OPT TURN-IN {}", self.optional_turn_in));
        }
        if self.optional_active > 0 {
            parts.push(format!("OPT {}", self.optional_active));
        }
        if parts.is_empty() {
            return String::new();
        }
        let prefix = if self.has_pinned { "* " } else { "" };
        format!("{prefix}[{}]", parts.join(" | "))
    }

    /// Escaped Flash `$WillowBody` HTML badge string (`UNVERIFIED`).
    pub fn badge_html(&self) -> String {
        let mut spans: Vec<String> = Vec::with_capacity(5);
        if self.has_pinned {
            spans.push("<font color=\"#FFD100\">*</font>".to_string());
        }
        if self.main_turn_in > 0 {
            spans.push(format!(
                "<font color=\"#66FF00\">{}</font>",
                escape_flash_html(&format!("[MAIN TURN-IN {}]", self.main_turn_in))
            ));
        }
        if self.main_active > 0 {
            spans.push(format!(
                "<font color=\"#6ED4FF\">{}</font>",
                escape_flash_html(&format!("[MAIN {}]", self.main_active))
            ));
        }
        if self.optional_turn_in > 0 {
            spans.push(format!(
                "<font color=\"#66FF00\">{}</font>",
                escape_flash_html(&format!("[OPT TURN-IN {}]", self.optional_turn_in))
            ));
        }
        if self.optional_active > 0 {
            spans.push(format!(
                "<font color=\"#A4E8F3\">{}</font>",
                escape_flash_html(&format!("[OPT {}]", self.optional_active))
            ));
        }
        if spans.is_empty() {
            String::new()
        } else {
            format!(
                "<font face=\"$WillowBody\" size=\"12\">{}</font>",
                spans.join(" ")
            )
        }
    }
}

/// Computes a [`MissionChapterSummary`] for a chapter/map group (`UNVERIFIED`).
pub fn summarize_mission_chapter_group(group: &MissionChapterGroup) -> MissionChapterSummary {
    let mut main_active = 0usize;
    let mut main_turn_in = 0usize;
    let mut optional_active = 0usize;
    let mut optional_turn_in = 0usize;
    for m in &group.missions {
        match (m.plot, m.status) {
            (true, MissionStatus::TurnIn) => main_turn_in = main_turn_in.saturating_add(1),
            (true, MissionStatus::Active | MissionStatus::RequiredDone) => {
                main_active = main_active.saturating_add(1);
            }
            (false, MissionStatus::TurnIn) => optional_turn_in = optional_turn_in.saturating_add(1),
            (false, MissionStatus::Active | MissionStatus::RequiredDone) => {
                optional_active = optional_active.saturating_add(1);
            }
            _ => {}
        }
    }
    MissionChapterSummary {
        group_label: group.group_label.clone(),
        main_active,
        main_turn_in,
        optional_active,
        optional_turn_in,
        has_pinned: group.pinned_count > 0,
    }
}

/// Formats a chapter header combining the region/chapter label with its mission summary badge
/// (`UNVERIFIED` host markup).
pub fn format_mission_chapter_header_html(group: &MissionChapterGroup) -> String {
    let summary = summarize_mission_chapter_group(group);
    let badge = summary.badge_html();
    let label = escape_flash_html(group.group_label.trim());
    if badge.is_empty() {
        format!("<font face=\"$WillowCompact\" size=\"18\" color=\"#DFFBFF\">{label}</font>")
    } else {
        format!(
            "<font face=\"$WillowCompact\" size=\"18\" color=\"#DFFBFF\">{label}</font>  {badge}"
        )
    }
}

/// Formats a concise mission tracking badge distinguishing Main Story vs Optional and Turn-In
/// Ready vs Active/Complete/Failed (`UNVERIFIED` host markup).
pub fn format_mission_tracking_badge_html(mission: &MissionRecord) -> String {
    let (kind_label, kind_color) = if mission.plot {
        ("MAIN STORY", "#6ED4FF")
    } else {
        ("OPTIONAL", "#A4E8F3")
    };
    let (state_label, state_color) = match mission.status {
        MissionStatus::TurnIn => ("TURN-IN READY", "#66FF00"),
        MissionStatus::Active | MissionStatus::RequiredDone => ("ACTIVE", "#FFD100"),
        MissionStatus::Complete => ("COMPLETE", "#8A929A"),
        MissionStatus::Failed => ("FAILED", "#FF6B6B"),
        MissionStatus::NotStarted => ("UNDISCOVERED", "#8A929A"),
    };
    let pin = if mission.tracked {
        "<font color=\"#FFD100\">*</font> "
    } else {
        ""
    };
    format!(
        "<font face=\"$WillowBody\" size=\"12\">{pin}<font color=\"{kind_color}\">[{}]</font> <font color=\"{state_color}\">[{}]</font></font>",
        escape_flash_html(kind_label),
        escape_flash_html(state_label),
    )
}

/// Structured preview snapshot for the currently selected Mission Log entry, combining checklist,
/// difficulty tag, level, XP/Cash/Item reward preview, and active waypoint badge (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionDetailPreview {
    pub mission_id: String,
    pub title: String,
    pub summary: String,
    pub status: MissionStatus,
    pub is_tracked: bool,
    pub is_plot: bool,
    pub level: u32,
    pub difficulty_frame: &'static str,
    pub difficulty_tag: &'static str,
    pub difficulty_label: &'static str,
    pub difficulty_color_hex: &'static str,
    pub checklist: MissionStageChecklist,
    pub reward_preview: MissionRewardPreview,
    pub waypoint_badge: MissionActiveWaypointBadge,
}

impl MissionDetailPreview {
    /// Builds a [`MissionDetailPreview`] for `mission` relative to `player_level` and `bundle`
    /// (`UNVERIFIED`).
    pub fn from_mission(
        mission: &MissionRecord,
        player_level: u32,
        bundle: &MissionLogBundle,
        reward_item: Option<MissionRewardItemPreview>,
    ) -> Self {
        let m_lvl = i32::try_from(mission.level.max(1)).unwrap_or(i32::MAX);
        let p_lvl = i32::try_from(player_level.max(1)).unwrap_or(i32::MAX);
        let difficulty_frame = bundle.difficulty.difficulty_frame(m_lvl, p_lvl);
        let mut reward_preview = MissionRewardPreview::from_mission(mission);
        if let Some(item) = reward_item {
            reward_preview.item = Some(item);
        }
        Self {
            mission_id: mission.id.clone(),
            title: mission.name.clone(),
            summary: mission.summary.clone(),
            status: mission.status,
            is_tracked: mission.tracked,
            is_plot: mission.plot,
            level: mission.level.max(1),
            difficulty_frame,
            difficulty_tag: mission_difficulty_tag(difficulty_frame),
            difficulty_label: mission_difficulty_label(difficulty_frame),
            difficulty_color_hex: mission_difficulty_color_hex(difficulty_frame),
            checklist: MissionStageChecklist::from_objectives(&mission.objectives),
            reward_preview,
            waypoint_badge: mission_waypoint_badge(mission),
        }
    }
}

/// Returns true when a mission with `status` can be marked as the active tracked HUD objective.
pub const fn mission_status_is_trackable(status: MissionStatus) -> bool {
    matches!(
        status,
        MissionStatus::Active | MissionStatus::RequiredDone | MissionStatus::TurnIn
    )
}

/// Interactive `[L]` Mission Log state controller supporting active-mission switching, completed
/// mission filtering, difficulty/reward/checklist previews, and clean empty-list handling
/// (`UNVERIFIED` host controller; zero game-derived payloads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionLogController {
    missions: Vec<MissionRecord>,
    player_level: u32,
    xp_percent: u8,
    selected_id: Option<String>,
    filter_completed: bool,
    reward_items: BTreeMap<String, MissionRewardItemPreview>,
    revision: u64,
}

impl Default for MissionLogController {
    fn default() -> Self {
        Self::empty(1, 0)
    }
}

impl MissionLogController {
    /// Creates an empty `[L]` Mission Log controller (`UNVERIFIED`).
    pub fn empty(player_level: u32, xp_percent: u8) -> Self {
        Self {
            missions: Vec::new(),
            player_level: player_level.max(1),
            xp_percent: xp_percent.min(100),
            selected_id: None,
            filter_completed: false,
            reward_items: BTreeMap::new(),
            revision: 1,
        }
    }

    /// Creates a `[L]` Mission Log controller seeded with `missions`, selecting the currently
    /// tracked visible mission or the first visible entry (`UNVERIFIED`).
    pub fn new(missions: Vec<MissionRecord>, player_level: u32, xp_percent: u8) -> Self {
        let mut ctrl = Self {
            missions,
            player_level: player_level.max(1),
            xp_percent: xp_percent.min(100),
            selected_id: None,
            filter_completed: false,
            reward_items: BTreeMap::new(),
            revision: 1,
        };
        ctrl.ensure_valid_selection();
        ctrl
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    /// Strictly monotonic revision incremented only when visible Mission Log state changes.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Current player level used for difficulty tag calculation.
    pub const fn player_level(&self) -> u32 {
        self.player_level
    }

    /// Current player XP bar fill percentage (`0..=100`).
    pub const fn xp_percent(&self) -> u8 {
        self.xp_percent
    }

    /// Updates player level and XP percentage, bumping `revision` only when changed.
    pub fn set_player_progress(&mut self, player_level: u32, xp_percent: u8) -> bool {
        let next_lvl = player_level.max(1);
        let next_pct = xp_percent.min(100);
        if self.player_level == next_lvl && self.xp_percent == next_pct {
            return false;
        }
        self.player_level = next_lvl;
        self.xp_percent = next_pct;
        self.bump_revision();
        true
    }

    /// Replaces the tracked mission list, preserving current selection if still visible.
    pub fn set_missions(&mut self, missions: Vec<MissionRecord>) -> bool {
        if self.missions == missions {
            return false;
        }
        self.missions = missions;
        self.ensure_valid_selection();
        self.bump_revision();
        true
    }

    /// All mission records held by this controller (including filtered/not-started rows).
    pub fn missions(&self) -> &[MissionRecord] {
        &self.missions
    }

    /// True when completed missions are currently hidden from the selectable list.
    pub const fn filter_completed(&self) -> bool {
        self.filter_completed
    }

    /// Attaches or clears an optional item reward preview keyed by mission ID or title.
    pub fn set_reward_item(
        &mut self,
        mission_key: impl Into<String>,
        item: Option<MissionRewardItemPreview>,
    ) {
        let key = mission_key.into();
        let changed = match item {
            Some(preview) => {
                if self.reward_items.get(&key) == Some(&preview) {
                    false
                } else {
                    self.reward_items.insert(key, preview);
                    true
                }
            }
            None => self.reward_items.remove(&key).is_some(),
        };
        if changed {
            self.bump_revision();
        }
    }

    /// Visible missions in BL2 display order (TurnIn -> Active/RequiredDone -> Complete unless
    /// `filter_completed` -> Failed; excludes `NotStarted`).
    pub fn visible_missions(&self) -> Vec<&MissionRecord> {
        let mut out = Vec::with_capacity(self.missions.len());
        for m in &self.missions {
            if m.status == MissionStatus::TurnIn {
                out.push(m);
            }
        }
        for m in &self.missions {
            if matches!(m.status, MissionStatus::Active | MissionStatus::RequiredDone) {
                out.push(m);
            }
        }
        if !self.filter_completed {
            for m in &self.missions {
                if m.status == MissionStatus::Complete {
                    out.push(m);
                }
            }
        }
        for m in &self.missions {
            if m.status == MissionStatus::Failed {
                out.push(m);
            }
        }
        out
    }

    /// True when no missions are visible under the current filter.
    pub fn is_empty(&self) -> bool {
        self.visible_missions().is_empty()
    }

    /// Clean empty-list placeholder message (`UNVERIFIED` own-words text).
    pub fn empty_state_label(&self) -> &'static str {
        if self.filter_completed
            && self
                .missions
                .iter()
                .any(|m| m.status == MissionStatus::Complete)
        {
            "No active missions"
        } else {
            "No missions in log"
        }
    }

    fn mission_key(mission: &MissionRecord) -> &str {
        if mission.id.is_empty() {
            mission.name.as_str()
        } else {
            mission.id.as_str()
        }
    }

    fn ensure_valid_selection(&mut self) {
        let visible = self.visible_missions();
        if visible.is_empty() {
            self.selected_id = None;
            return;
        }
        if let Some(ref cur_id) = self.selected_id
            && visible.iter().any(|m| Self::mission_key(m) == cur_id.as_str())
        {
            return;
        }
        let fallback = visible
            .iter()
            .find(|m| m.tracked)
            .or_else(|| visible.first())
            .map(|m| Self::mission_key(m).to_string());
        self.selected_id = fallback;
    }

    /// Zero-based index of the currently selected mission inside [`Self::visible_missions`].
    pub fn selected_index(&self) -> Option<usize> {
        let sel_id = self.selected_id.as_deref()?;
        self.visible_missions()
            .iter()
            .position(|m| Self::mission_key(m) == sel_id)
    }

    /// Currently highlighted visible mission, if any.
    pub fn selected_mission(&self) -> Option<&MissionRecord> {
        let sel_id = self.selected_id.as_deref()?;
        self.visible_missions()
            .into_iter()
            .find(|m| Self::mission_key(m) == sel_id)
    }

    /// Currently tracked active mission (the HUD objective/waypoint target), if any.
    pub fn tracked_mission(&self) -> Option<&MissionRecord> {
        self.missions
            .iter()
            .find(|m| m.tracked && mission_status_is_trackable(m.status))
    }

    /// Moves selection down to the next visible mission (clamped at list end; safe on empty list).
    /// Returns `true` and bumps `revision` only when selection changed (`UNVERIFIED`).
    pub fn select_next(&mut self) -> bool {
        let visible = self.visible_missions();
        if visible.is_empty() {
            self.selected_id = None;
            return false;
        }
        let cur = self
            .selected_id
            .as_deref()
            .and_then(|id| visible.iter().position(|m| Self::mission_key(m) == id));
        let next_idx = match cur {
            Some(i) if i + 1 < visible.len() => i + 1,
            Some(_) => return false,
            None => 0,
        };
        self.selected_id = Some(Self::mission_key(visible[next_idx]).to_string());
        self.bump_revision();
        true
    }

    /// Moves selection up to the previous visible mission (clamped at index 0; safe on empty list).
    /// Returns `true` and bumps `revision` only when selection changed (`UNVERIFIED`).
    pub fn select_prev(&mut self) -> bool {
        let visible = self.visible_missions();
        if visible.is_empty() {
            self.selected_id = None;
            return false;
        }
        let cur = self
            .selected_id
            .as_deref()
            .and_then(|id| visible.iter().position(|m| Self::mission_key(m) == id));
        let next_idx = match cur {
            Some(i) if i > 0 => i - 1,
            Some(_) => return false,
            None => 0,
        };
        self.selected_id = Some(Self::mission_key(visible[next_idx]).to_string());
        self.bump_revision();
        true
    }

    /// Selects a visible mission by its 0-based visible index. Returns `true` if changed.
    pub fn select_by_index(&mut self, visible_index: usize) -> bool {
        let visible = self.visible_missions();
        let Some(target) = visible.get(visible_index) else {
            return false;
        };
        let next_key = Self::mission_key(target).to_string();
        if self.selected_id.as_deref() == Some(next_key.as_str()) {
            return false;
        }
        self.selected_id = Some(next_key);
        self.bump_revision();
        true
    }

    /// Selects a visible mission by its `source_index` (e.g. from mouse hit-testing).
    pub fn select_by_source_index(&mut self, source_index: usize) -> bool {
        let visible = self.visible_missions();
        let Some(target) = visible.iter().find(|m| m.source_index == source_index) else {
            return false;
        };
        let next_key = Self::mission_key(target).to_string();
        if self.selected_id.as_deref() == Some(next_key.as_str()) {
            return false;
        }
        self.selected_id = Some(next_key);
        self.bump_revision();
        true
    }

    /// Selects a visible mission by `mission_id` (matching `id` or `name`).
    pub fn select_by_id(&mut self, mission_id: &str) -> bool {
        let visible = self.visible_missions();
        let Some(target) = visible
            .iter()
            .find(|m| m.id == mission_id || m.name.eq_ignore_ascii_case(mission_id))
        else {
            return false;
        };
        let next_key = Self::mission_key(target).to_string();
        if self.selected_id.as_deref() == Some(next_key.as_str()) {
            return false;
        }
        self.selected_id = Some(next_key);
        self.bump_revision();
        true
    }

    /// Marks the currently selected mission as the active tracked HUD objective/waypoint
    /// (clearing `tracked` on all other missions) and returns its mission ID (`None` if empty or
    /// if the selected mission is completed/failed/not started; `UNVERIFIED`).
    pub fn activate_selected_mission(&mut self) -> Option<String> {
        let target_key = self.selected_mission().and_then(|m| {
            mission_status_is_trackable(m.status).then(|| Self::mission_key(m).to_string())
        })?;
        let mut changed = false;
        for m in &mut self.missions {
            let want = Self::mission_key(m) == target_key.as_str();
            if m.tracked != want {
                m.tracked = want;
                changed = true;
            }
        }
        if changed {
            self.bump_revision();
        }
        Some(target_key)
    }

    /// Selects and immediately activates an active mission by `mission_id` (for direct row click;
    /// `UNVERIFIED`).
    pub fn activate_mission_by_id(&mut self, mission_id: &str) -> Option<String> {
        let _ = self.select_by_id(mission_id);
        let sel = self.selected_mission()?;
        if sel.id != mission_id && !sel.name.eq_ignore_ascii_case(mission_id) {
            return None;
        }
        self.activate_selected_mission()
    }

    /// Toggles whether completed missions are hidden from the Mission Log list, re-clamping
    /// selection cleanly onto a remaining mission (or `None` when empty), and returns the new
    /// `filter_completed` state (`UNVERIFIED`).
    pub fn toggle_filter_completed(&mut self) -> bool {
        self.filter_completed = !self.filter_completed;
        self.ensure_valid_selection();
        self.bump_revision();
        self.filter_completed
    }

    /// Builds a [`MissionDetailPreview`] (checklist, difficulty tag, level, XP/Cash/Item rewards,
    /// and waypoint badge) for the currently selected visible mission (`UNVERIFIED`).
    pub fn selected_detail_preview(&self, bundle: &MissionLogBundle) -> Option<MissionDetailPreview> {
        let mission = self.selected_mission()?;
        let item = self
            .reward_items
            .get(&mission.id)
            .or_else(|| self.reward_items.get(&mission.name))
            .cloned();
        Some(MissionDetailPreview::from_mission(
            mission,
            self.player_level,
            bundle,
            item,
        ))
    }

    /// Projects this controller's visible missions and currently selected/tracked mission details
    /// into a [`MissionLogTabView`] for [`StatusMenuTabState`] and [`Bl2MissionsDriver`]
    /// (`UNVERIFIED`).
    pub fn to_tab_view(&self) -> MissionLogTabView {
        let visible = self.visible_missions();
        let detail_src = self.selected_mission().or_else(|| self.tracked_mission());
        let (title, summary, level, xp, credits, objectives) = match detail_src {
            Some(m) => {
                let objs = m
                    .objectives
                    .iter()
                    .map(|o| {
                        let count = o.count.max(1);
                        let prog = if o.done { count } else { o.progress.min(count) };
                        MissionObjectiveView {
                            label: o.text.clone(),
                            completed: o.done || prog >= count,
                            optional: o.optional,
                            progress: Some((prog, count)),
                        }
                    })
                    .collect();
                (
                    m.name.clone(),
                    m.summary.clone(),
                    m.level.max(1),
                    m.xp,
                    m.credits,
                    objs,
                )
            }
            None => (String::new(), String::new(), 1, 0, 0, Vec::new()),
        };
        let tracked_missions = visible
            .into_iter()
            .map(|m| MissionEntryView {
                title: m.name.clone(),
                level: m.level.max(1),
                completed: m.status == MissionStatus::Complete,
                tracked: m.tracked,
            })
            .collect();
        MissionLogTabView {
            active_mission_title: title,
            active_mission_summary: summary,
            active_mission_level: level,
            active_mission_reward_xp: xp,
            active_mission_reward_credits: credits,
            objectives,
            tracked_missions,
            player_level: self.player_level,
            xp_percent: self.xp_percent,
        }
    }

    /// Projects this controller's visible missions into a [`MissionRichTabView`] preserving full
    /// status badges (`TurnIn [?]`, `Available [!]`, `RequiredDone`, `Active`, `Completed`,
    /// `Failed`), resolved BL2 region divider names, `reward_item` previews, and deduplicated
    /// `elemental_tags` (`UNVERIFIED`).
    pub fn to_rich_tab_view(&self) -> MissionRichTabView {
        let base = self.to_tab_view();
        let entries = self
            .visible_missions()
            .into_iter()
            .map(|m| {
                let status_badge = MissionStatusBadge::from_status(m.status);
                let reward_item = self
                    .reward_items
                    .get(&m.id)
                    .or_else(|| self.reward_items.get(&m.name))
                    .cloned();
                let mut elemental_tags = Vec::new();
                for obj in &m.objectives {
                    let tag = MissionElementalTag::infer_from_text(&obj.text);
                    if tag != MissionElementalTag::None && !elemental_tags.contains(&tag) {
                        elemental_tags.push(tag);
                    }
                }
                if elemental_tags.is_empty() {
                    let from_summary = MissionElementalTag::infer_from_text(&m.summary);
                    if from_summary != MissionElementalTag::None {
                        elemental_tags.push(from_summary);
                    }
                }
                MissionRichEntryView {
                    base: MissionEntryView {
                        title: m.name.clone(),
                        level: m.level.max(1),
                        completed: m.status == MissionStatus::Complete,
                        tracked: m.tracked,
                    },
                    id: m.id.clone(),
                    region: lookup_mission_region(m, None).to_string(),
                    status: m.status,
                    status_badge,
                    status_glyph: status_badge.glyph(),
                    plot: m.plot,
                    reward_item,
                    elemental_tags,
                }
            })
            .collect();
        MissionRichTabView { base, entries }
    }

    /// Pushes this controller's rich per-mission metadata (`region`, `plot`, `status_override`,
    /// `turn_in`, `teaser`, and `reward_item`) directly into [`Bl2MissionsDriver`] so the
    /// Scaleform Mission Log list retains full status badges, true region dividers, and reward
    /// previews without losing fidelity through [`MissionLogTabView`] (`UNVERIFIED`).
    pub fn sync_to_driver(&self, driver: &mut Bl2MissionsDriver) {
        for m in &self.missions {
            let key = if m.id.is_empty() {
                m.name.clone()
            } else {
                m.id.clone()
            };
            let reward_item = self
                .reward_items
                .get(&m.id)
                .or_else(|| self.reward_items.get(&m.name))
                .cloned();
            let region = infer_mission_region_for_record(m).map(str::to_string);
            let turn_in = (!m.turn_in.trim().is_empty()).then(|| m.turn_in.clone());
            let _ = driver.set_mission_meta(
                key,
                Some(MissionExtraMeta {
                    region,
                    plot: Some(m.plot),
                    status_override: Some(m.status),
                    turn_in,
                    teaser: m.teaser.clone(),
                    reward_item,
                }),
            );
        }
    }

    /// Synchronizes this controller's Mission Log view and selected index into `tabs` with zero
    /// revision churn when unchanged (`UNVERIFIED`).
    pub fn sync_to_tab_state(&self, tabs: &mut StatusMenuTabState) -> bool {
        let mut changed = tabs.set_mission_log(self.to_tab_view());
        if let Some(sel_idx) = self.selected_index() {
            changed |= tabs.select_mission_index(sel_idx);
        }
        changed
    }

    /// Pins a trackable mission by ID (or case-insensitive title), bumping `revision` only when
    /// tracking state changes (`UNVERIFIED`).
    pub fn pin_mission_by_id(&mut self, mission_id: &str) -> Option<String> {
        let prev_tracked: Vec<bool> = self.missions.iter().map(|m| m.tracked).collect();
        let pinned = pin_active_mission(&mut self.missions, mission_id)?;
        let changed = self
            .missions
            .iter()
            .zip(prev_tracked.iter())
            .any(|(m, was)| m.tracked != *was);
        if changed {
            self.bump_revision();
        }
        let _ = self.select_by_id(&pinned);
        Some(pinned)
    }

    /// Groups missions by chapter/map region with the pinned mission's group first (`UNVERIFIED`).
    pub fn grouped_by_map(
        &self,
        region_overrides: Option<&BTreeMap<String, String>>,
    ) -> Vec<MissionChapterGroup> {
        group_missions_by_chapter_or_map(&self.missions, region_overrides, self.filter_completed)
    }
}

/// Explicit UI status badge preserved for Mission Log entries without collapsing into
/// `completed: bool` (`TurnIn [?]`, `Available [!]`, `RequiredDone`, `Active`, `Completed`,
/// `Failed`; `UNVERIFIED` host projection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MissionStatusBadge {
    Available,
    Active,
    RequiredDone,
    TurnIn,
    Completed,
    Failed,
}

impl MissionStatusBadge {
    /// Maps a [`MissionStatus`] to its explicit [`MissionStatusBadge`].
    pub const fn from_status(status: MissionStatus) -> Self {
        match status {
            MissionStatus::NotStarted => Self::Available,
            MissionStatus::Active => Self::Active,
            MissionStatus::RequiredDone => Self::RequiredDone,
            MissionStatus::TurnIn => Self::TurnIn,
            MissionStatus::Complete => Self::Completed,
            MissionStatus::Failed => Self::Failed,
        }
    }

    /// Compact glyph matching BL2's Mission Log indicator conventions (`!`, `?`, `*`, etc.;
    /// `UNVERIFIED` host formatting).
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Available => "!",
            Self::TurnIn => "?",
            Self::RequiredDone => "?",
            Self::Active => "*",
            Self::Completed => "✓",
            Self::Failed => "×",
        }
    }

    /// Human-readable status label (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Available => "Available",
            Self::Active => "Active",
            Self::RequiredDone => "Required Done",
            Self::TurnIn => "Ready to Turn In",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
        }
    }

    /// Scaleform icon frame label aligned with [`presentation_for_status`] (`UNVERIFIED`).
    pub const fn icon_frame(self, plot: bool) -> &'static str {
        match (self, plot) {
            (Self::Available, true) => "newMission",
            (Self::Available, false) => "new",
            (Self::TurnIn, true) => "turninMission",
            (Self::TurnIn, false) => "turnin",
            (Self::Active | Self::RequiredDone, true) => "inprogressMission",
            (Self::Active | Self::RequiredDone, false) => "inprogress",
            (Self::Completed, _) => "complete",
            (Self::Failed, _) => "failed",
        }
    }
}

/// Rich Mission Log entry view extending [`MissionEntryView`] with explicit status badge,
/// inferred/assigned region, reward item preview, and deduplicated elemental tags without
/// breaking existing [`MissionLogTabView`] callers (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionRichEntryView {
    pub base: MissionEntryView,
    pub id: String,
    pub region: String,
    pub status: MissionStatus,
    pub status_badge: MissionStatusBadge,
    pub status_glyph: &'static str,
    pub plot: bool,
    pub reward_item: Option<MissionRewardItemPreview>,
    pub elemental_tags: Vec<MissionElementalTag>,
}

/// Rich projection of [`MissionLogController`] preserving full mission status badges, regions,
/// reward item previews, and elemental tags alongside the backwards-compatible
/// [`MissionLogTabView`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionRichTabView {
    pub base: MissionLogTabView,
    pub entries: Vec<MissionRichEntryView>,
}

/// Mission Log list grouping/sort mode cycled by `[Q] Sort` (`06_real_status_missions.png`
/// defaults to `Region` showing `MY MISSIONS (Region)`; `Difficulty` and `Status` ordering
/// details remain `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MissionSortMode {
    /// Group active/turn-in/undiscovered missions by map region (`Sanctuary`, `Southern Shelf`, ...),
    /// followed by `Completed` and `Failed` (`06_real_status_missions.png`).
    #[default]
    Region,
    /// Order active/turn-in/undiscovered missions by mission level descending, then `Completed`/`Failed`.
    Difficulty,
    /// Group missions by lifecycle status (`Ready to Turn In`, `In Progress`, `Available`, `Completed`, `Failed`).
    Status,
}

impl MissionSortMode {
    pub const ALL: [MissionSortMode; 3] = [
        MissionSortMode::Region,
        MissionSortMode::Difficulty,
        MissionSortMode::Status,
    ];

    /// Display label rendered inside `MY MISSIONS (<Label>)`.
    pub const fn label(self) -> &'static str {
        match self {
            MissionSortMode::Region => "Region",
            MissionSortMode::Difficulty => "Difficulty",
            MissionSortMode::Status => "Status",
        }
    }

    /// Advances to the next sort mode (`[Q] Sort`).
    pub const fn next(self) -> Self {
        match self {
            MissionSortMode::Region => MissionSortMode::Difficulty,
            MissionSortMode::Difficulty => MissionSortMode::Status,
            MissionSortMode::Status => MissionSortMode::Region,
        }
    }

    /// Steps backward to the previous sort mode.
    pub const fn prev(self) -> Self {
        match self {
            MissionSortMode::Region => MissionSortMode::Status,
            MissionSortMode::Difficulty => MissionSortMode::Region,
            MissionSortMode::Status => MissionSortMode::Difficulty,
        }
    }

    /// True when this mode orders missions by level descending (`Difficulty` mode; `UNVERIFIED`).
    pub const fn is_level_sort(self) -> bool {
        matches!(self, MissionSortMode::Difficulty)
    }
}

/// Optional per-mission metadata attached to [`Bl2MissionsDriver`] (region divider name, story/plot
/// flag, turn-in/undiscovered status override, turn-in NPC, undiscovered teaser, and reward item
/// preview) without breaking existing [`MissionLogTabView`] callers (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionExtraMeta {
    pub region: Option<String>,
    pub plot: Option<bool>,
    pub status_override: Option<MissionStatus>,
    pub turn_in: Option<String>,
    pub teaser: Option<String>,
    pub reward_item: Option<MissionRewardItemPreview>,
}

/// Options controlling [`build_mission_rows_with_options`] (`UNVERIFIED` host list options).
#[derive(Debug, Clone, Copy, Default)]
pub struct MissionListOptions<'a> {
    pub hide_completed: bool,
    pub show_undiscovered: bool,
    pub sort_mode: MissionSortMode,
    pub regions: Option<&'a BTreeMap<String, String>>,
}

/// Maps a reward item's `item_type` string to its Scaleform `missions.rewardPanel.reward_weap`
/// icon frame label (`UNVERIFIED`).
pub fn mission_reward_icon_frame(item_type: &str) -> &'static str {
    match item_type.trim().to_ascii_lowercase().as_str() {
        "pistol" | "repeater" | "revolver" => "Pistol",
        "smg" | "submachine gun" => "SMG",
        "shotgun" => "Shotgun",
        "ar" | "assault rifle" | "combat rifle" => "ar",
        "sniper" | "sniper rifle" => "Sniper",
        "rocket" | "launcher" | "rocket launcher" => "Rocket",
        "shield" => "Shield",
        "grenade" | "grenade mod" => "Grenade",
        "class mod" | "classmod" | "comm" => "Class Mod",
        "relic" | "artifact" => "Artifact",
        _ => "Pistol",
    }
}

/// Parses a `#RRGGBB` hex color string into a 24-bit `0xRRGGBB` integer (`None` if malformed).
pub fn parse_hex_color_u32(hex: &str) -> Option<u32> {
    let digits = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// Formats `missions.selections.missionHeaderText` for `sort_mode` matching live `Borderlands2.exe`
/// `MY MISSIONS (Region)` (`06_real_status_missions.png`, 2026-12-12).
pub fn mission_list_header_for_sort(
    bundle: &MissionLogBundle,
    sort_mode: MissionSortMode,
) -> String {
    format!(
        "{} {}{}{}",
        escape_flash_html(&bundle.strings.my_missions.to_uppercase()),
        bundle.markup.header_sort_open,
        escape_flash_html(sort_mode.label()),
        bundle.markup.header_sort_close,
    )
}

/// Formats `missions.selections.missionHeaderText` matching live `Borderlands2.exe`
/// `MY MISSIONS (Region)` (`06_real_status_missions.png`, 2026-12-12).
pub fn mission_list_header(bundle: &MissionLogBundle) -> String {
    mission_list_header_for_sort(bundle, MissionSortMode::Region)
}

fn format_divider_row_text(bundle: &MissionLogBundle, divider_label: &str) -> String {
    let prefix = &bundle.list.category_prefix;
    let postfix = &bundle.list.category_postfix;
    if prefix.to_ascii_lowercase().contains("color=") {
        format!("{prefix}{}{postfix}", escape_flash_html(divider_label))
    } else {
        format!(
            "<font color=\"{DEFAULT_DIVIDER_COLOR_HEX}\">{prefix}{}{postfix}</font>",
            escape_flash_html(divider_label)
        )
    }
}

fn mission_row_from_record(m: &MissionRecord, bundle: &MissionLogBundle) -> MissionRow {
    let pres = presentation_for_status(bundle, m.status, m.plot);
    let display_name = if m.status == MissionStatus::NotStarted {
        UNDISCOVERED_MISSION_LABEL.to_string()
    } else {
        m.name.clone()
    };
    MissionRow::Mission {
        id: m.id.clone(),
        source_index: m.source_index,
        name: display_name,
        color_hex: pres.color_hex.clone(),
        icon_frame: pres.frame.clone(),
    }
}

/// Infers a canonical BL2 Mission Log region divider name from a map package or mission key
/// (`Glacial_P` -> `"Windshear Waste"`, `SouthernShelf_P` -> `"Southern Shelf"`,
/// `Ice_P` -> `"Three Horns - Divide"`, `Sanctuary_P` -> `"Sanctuary"`).
/// Returns `None` when no known First-Hour map/region token is present (`UNVERIFIED` fallback).
pub fn infer_mission_region_from_key(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("windshear waste")
        || lower.contains("windshear_waste")
        || lower.contains("windshearwaste")
        || lower.contains("glacial_p")
    {
        return Some("Windshear Waste");
    }
    if lower.contains("southern shelf")
        || lower.contains("southern_shelf")
        || lower.contains("southernshelf_p")
        || lower.contains("southernshelf")
    {
        return Some("Southern Shelf");
    }
    if lower.contains("three horns - divide")
        || lower.contains("three horns divide")
        || lower.contains("three_horns_divide")
        || lower.contains("threehorns_divide")
        || lower.contains("threehornsdivide")
        || lower.contains("ice_p")
        || lower.contains("three horns")
        || lower.contains("three_horns")
        || lower.contains("threehorns")
    {
        return Some("Three Horns - Divide");
    }
    if lower.contains("sanctuary_p") {
        return Some("Sanctuary");
    }
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        match token {
            "glacial" | "windshear" => return Some("Windshear Waste"),
            "sanctuary" => return Some("Sanctuary"),
            "ice" => return Some("Three Horns - Divide"),
            _ => {}
        }
    }
    None
}

/// Infers the BL2 region divider label for `mission` from its identifier (`id`) and display name
/// (`name`), returning `None` when genuinely unknown (`UNVERIFIED`).
pub fn infer_mission_region_for_record(mission: &MissionRecord) -> Option<&'static str> {
    infer_mission_region_from_key(&mission.id)
        .or_else(|| infer_mission_region_from_key(&mission.name))
}

fn lookup_mission_region<'a>(
    mission: &MissionRecord,
    regions: Option<&'a BTreeMap<String, String>>,
) -> &'a str {
    if let Some(explicit) = regions.and_then(|map| {
        map.get(&mission.id)
            .or_else(|| map.get(&mission.name))
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }) {
        return explicit;
    }
    infer_mission_region_for_record(mission).unwrap_or(DEFAULT_MISSION_REGION_LABEL)
}

/// Groups missions by Region (`Sanctuary` for active/turn-in missions, with turn-in rows first,
/// followed by `Completed` and `Failed` dividers, skipping `NotStarted`) matching live
/// `Borderlands2.exe` `06_real_status_missions.png` (2026-12-12; host fallback region grouping
/// when no per-mission region metadata is supplied remains `UNVERIFIED`).
pub fn build_mission_rows(missions: &[MissionRecord], bundle: &MissionLogBundle) -> Vec<MissionRow> {
    build_mission_rows_filtered(missions, bundle, false)
}

/// Groups missions like [`build_mission_rows`], optionally hiding `MissionStatus::Complete` rows
/// when `hide_completed` is `true` (`UNVERIFIED` host filter toggle).
pub fn build_mission_rows_filtered(
    missions: &[MissionRecord],
    bundle: &MissionLogBundle,
    hide_completed: bool,
) -> Vec<MissionRow> {
    build_mission_rows_with_options(
        missions,
        bundle,
        MissionListOptions {
            hide_completed,
            show_undiscovered: false,
            sort_mode: MissionSortMode::Region,
            regions: None,
        },
    )
}

/// Full real-game parity Mission Log row builder supporting multi-region grouping (`Sanctuary`,
/// `Southern Shelf`, ...), optional `[!] (undiscovered)` (`MissionStatus::NotStarted`) rows per
/// region (`06_real_status_missions.png`), `Difficulty` and `Status` sort modes, and `Completed`
/// filtering (`UNVERIFIED` host sort rules beyond Region layout).
pub fn build_mission_rows_with_options(
    missions: &[MissionRecord],
    bundle: &MissionLogBundle,
    opts: MissionListOptions<'_>,
) -> Vec<MissionRow> {
    let mut rows = Vec::new();
    let is_open = |status: MissionStatus| {
        matches!(
            status,
            MissionStatus::TurnIn | MissionStatus::Active | MissionStatus::RequiredDone
        ) || (opts.show_undiscovered && status == MissionStatus::NotStarted)
    };

    match opts.sort_mode {
        MissionSortMode::Region => {
            // Preserve deterministic first-seen region order across open/undiscovered missions
            // (matching `06_real_status_missions.png`: `Sanctuary`, then `Southern Shelf`, ...).
            let mut region_order: Vec<&str> = Vec::new();
            for m in missions {
                if !is_open(m.status) {
                    continue;
                }
                let reg = lookup_mission_region(m, opts.regions);
                if !region_order.contains(&reg) {
                    region_order.push(reg);
                }
            }
            for reg in region_order {
                let mut members: Vec<&MissionRecord> = missions
                    .iter()
                    .filter(|m| is_open(m.status) && lookup_mission_region(m, opts.regions) == reg)
                    .collect();
                if members.is_empty() {
                    continue;
                }
                // Within a region: TurnIn -> Active/RequiredDone -> Undiscovered (`NotStarted`),
                // keeping stable input order inside each status tier.
                members.sort_by_key(|m| match m.status {
                    MissionStatus::TurnIn => 0u8,
                    MissionStatus::Active | MissionStatus::RequiredDone => 1u8,
                    MissionStatus::NotStarted => 2u8,
                    _ => 3u8,
                });
                rows.push(MissionRow::Category {
                    key: "region",
                    text: format_divider_row_text(bundle, reg),
                    icon_frame: bundle.list.category_icon.clone(),
                });
                for m in members {
                    rows.push(mission_row_from_record(m, bundle));
                }
            }
        }
        MissionSortMode::Difficulty => {
            let mut open_group: Vec<&MissionRecord> =
                missions.iter().filter(|m| is_open(m.status)).collect();
            if !open_group.is_empty() {
                open_group.sort_by(|a, b| {
                    b.level
                        .cmp(&a.level)
                        .then_with(|| a.source_index.cmp(&b.source_index))
                });
                rows.push(MissionRow::Category {
                    key: "difficulty",
                    text: format_divider_row_text(bundle, "Difficulty"),
                    icon_frame: bundle.list.category_icon.clone(),
                });
                for m in open_group {
                    rows.push(mission_row_from_record(m, bundle));
                }
            }
        }
        MissionSortMode::Status => {
            let status_groups: [(&'static str, &str, &[MissionStatus]); 3] = [
                ("turnin", &bundle.strings.divider_turn_in, &[MissionStatus::TurnIn]),
                (
                    "inprogress",
                    &bundle.strings.divider_in_progress,
                    &[MissionStatus::Active, MissionStatus::RequiredDone],
                ),
                ("undiscovered", &bundle.strings.divider_new, &[MissionStatus::NotStarted]),
            ];
            for (key, divider_label, statuses) in status_groups {
                if key == "undiscovered" && !opts.show_undiscovered {
                    continue;
                }
                let mut any = false;
                for m in missions {
                    if statuses.contains(&m.status) {
                        if !any {
                            any = true;
                            rows.push(MissionRow::Category {
                                key,
                                text: format_divider_row_text(bundle, divider_label),
                                icon_frame: bundle.list.category_icon.clone(),
                            });
                        }
                        rows.push(mission_row_from_record(m, bundle));
                    }
                }
            }
        }
    }

    let trailing_groups: [(&'static str, &str, MissionStatus); 2] = [
        ("completed", &bundle.strings.divider_completed, MissionStatus::Complete),
        ("failed", &bundle.strings.divider_failed, MissionStatus::Failed),
    ];
    for (key, divider_label, status) in trailing_groups {
        if opts.hide_completed && status == MissionStatus::Complete {
            continue;
        }
        let mut any = false;
        for m in missions {
            if m.status == status {
                if !any {
                    any = true;
                    rows.push(MissionRow::Category {
                        key,
                        text: format_divider_row_text(bundle, divider_label),
                        icon_frame: bundle.list.category_icon.clone(),
                    });
                }
                rows.push(mission_row_from_record(m, bundle));
            }
        }
    }
    rows
}

/// Formats one list row's inner HTML (`tools/hud_overlay/mission_log.js::rowText`).
pub fn mission_row_text(row: &MissionRow, highlighted: bool, bundle: &MissionLogBundle) -> String {
    match row {
        MissionRow::Category { text, .. } => text.clone(),
        MissionRow::Mission { name, color_hex, .. } => {
            let color = if highlighted {
                bundle.list.highlight_color.as_str()
            } else {
                color_hex.as_str()
            };
            format!("<font color='{color}'>{}</font>", escape_flash_html(name))
        }
    }
}

/// Formats one list row's inner HTML with an explicit active-mission star indicator (`"* "`) when
/// `tracked` is true (`UNVERIFIED` host stand-in preserving [`mission_row_text`]).
pub fn mission_row_text_with_indicator(
    row: &MissionRow,
    highlighted: bool,
    tracked: bool,
    bundle: &MissionLogBundle,
) -> String {
    match row {
        MissionRow::Category { text, .. } => text.clone(),
        MissionRow::Mission { name, color_hex, .. } => {
            let color = if highlighted {
                bundle.list.highlight_color.as_str()
            } else {
                color_hex.as_str()
            };
            if tracked {
                format!(
                    "<font color='#FFD100'>* </font><font color='{color}'>{}</font>",
                    escape_flash_html(name)
                )
            } else {
                format!("<font color='{color}'>{}</font>", escape_flash_html(name))
            }
        }
    }
}

/// Computes the active-mission star / waypoint badge state for a [`MissionRecord`] (`UNVERIFIED`).
pub const fn mission_waypoint_badge(mission: &MissionRecord) -> MissionActiveWaypointBadge {
    let is_turn_in = matches!(mission.status, MissionStatus::TurnIn);
    let (badge_text, color_hex) = if mission.tracked && is_turn_in {
        ("* TURN IN", "#66FF00")
    } else if mission.tracked {
        ("* TRACKED", "#FFD100")
    } else if is_turn_in {
        ("TURN IN", "#66FF00")
    } else if mission.plot {
        ("STORY", "#6ED4FF")
    } else {
        ("OPTIONAL", "#A4E8F3")
    };
    MissionActiveWaypointBadge {
        is_tracked: mission.tracked,
        is_turn_in,
        is_plot: mission.plot,
        badge_text,
        color_hex,
    }
}

/// Concise banner payload for mission turn-in / completion notifications (`UNVERIFIED` host UI
/// formatting built cleanly from [`MissionRecord`] and [`MissionRewardPreview`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionTurnInBanner {
    pub title: String,
    pub status_label: &'static str,
    pub reward_summary: String,
    pub accent_hex: &'static str,
    pub ready_to_turn_in: bool,
}

/// Builds a [`MissionTurnInBanner`] when `mission` is in `TurnIn` or `Complete` status, returning
/// `None` for active/undiscovered/failed missions (`UNVERIFIED`).
pub fn build_mission_turn_in_banner(
    mission: &MissionRecord,
    reward: &MissionRewardPreview,
) -> Option<MissionTurnInBanner> {
    let (status_label, accent_hex, ready_to_turn_in) = match mission.status {
        MissionStatus::TurnIn => ("READY TO TURN IN", "#66FF00", true),
        MissionStatus::Complete => ("MISSION COMPLETE", "#FFD100", false),
        MissionStatus::NotStarted
        | MissionStatus::Active
        | MissionStatus::RequiredDone
        | MissionStatus::Failed => return None,
    };
    Some(MissionTurnInBanner {
        title: mission.name.trim().to_string(),
        status_label,
        reward_summary: reward.format_summary_line(64),
        accent_hex,
        ready_to_turn_in,
    })
}

/// Computes the top row index of a scrolling window of `entries` rows keeping `selected` visible
/// (`tools/hud_overlay/mission_log.js::windowTop`; `UNVERIFIED`).
pub fn mission_window_top(
    row_count: usize,
    selected: usize,
    previous_top: usize,
    entries: usize,
) -> usize {
    if entries == 0 || row_count == 0 {
        return 0;
    }
    let max_top = row_count.saturating_sub(entries);
    let mut top = previous_top.min(max_top);
    if selected < top {
        top = selected;
    } else if selected >= top.saturating_add(entries) {
        top = selected.saturating_add(1).saturating_sub(entries);
    }
    top
}

/// Moves selection in `rows` by `step` (`-1` or `+1`), skipping category divider rows and staying
/// put at list boundaries (`tools/hud_overlay/mission_log.js::moveSelection`).
pub fn move_mission_row_selection(rows: &[MissionRow], from: usize, step: isize) -> usize {
    if rows.is_empty() || step == 0 {
        return from;
    }
    let mut idx = from as isize + step;
    while idx >= 0 && (idx as usize) < rows.len() {
        if rows[idx as usize].is_mission() {
            return idx as usize;
        }
        idx += step;
    }
    from
}

/// Builds Scaleform HTML for `missions.missionSummary.description.htmlText`
/// (`tools/hud_overlay/mission_log.js::descriptionHtml`). Every text field is escaped via
/// `escape_flash_html`.
pub fn mission_description_html(mission: &MissionRecord, bundle: &MissionLogBundle) -> String {
    let s = &bundle.strings;
    let m = &bundle.markup;
    if mission.status == MissionStatus::NotStarted {
        return escape_flash_html(mission.teaser.as_deref().unwrap_or(""));
    }

    let mut out = String::new();
    out.push_str(&escape_flash_html(&mission.summary));
    out.push_str("\n\n");

    if !matches!(
        mission.status,
        MissionStatus::Failed | MissionStatus::Complete | MissionStatus::TurnIn
    ) {
        for obj in &mission.objectives {
            let count = obj.count.max(1);
            let progress = if obj.done { count } else { obj.progress.min(count) };
            let is_done = obj.done || progress >= count;
            let marker = if is_done { "[x]" } else { "[ ]" };
            let element = MissionElementalTag::infer_from_text(&obj.text);

            if obj.optional {
                out.push_str(&m.optional_objective_open);
            }
            out.push_str("    ");
            out.push_str(marker);
            out.push(' ');
            if obj.optional {
                out.push_str("(Optional) ");
            }
            if let Some(badge) = element.badge_label() {
                out.push_str(&format!(
                    "<font color=\"{}\">[{badge}]</font> ",
                    element.color_hex()
                ));
            }
            out.push_str(&escape_flash_html(&obj.text));
            if count > 1 {
                out.push_str(&escape_flash_html(&s.colon_and_space));
                out.push_str(&format!("{progress}/{count}\n"));
            } else if progress >= 1 {
                out.push_str(&escape_flash_html(&format!(
                    "{}{}",
                    s.colon_and_space, s.objective_complete
                )));
                out.push('\n');
            } else {
                out.push_str(" \n");
            }
            if obj.optional {
                out.push_str("</font>");
            }
        }
    }

    if mission.has_sets && mission.status == MissionStatus::TurnIn {
        out.push_str("    ");
        out.push_str(&escape_flash_html(&s.turn_in_hud));
        out.push_str("!\n");
    }

    let body = if mission.status == MissionStatus::TurnIn {
        mission
            .turn_in_description
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(&mission.description)
    } else {
        mission.description.as_str()
    };
    let trimmed_body = body.trim();
    let trimmed_summary = mission.summary.trim();
    if !trimmed_body.is_empty() && !trimmed_body.eq_ignore_ascii_case(trimmed_summary) {
        out.push('\n');
        out.push_str(&m.description_open);
        out.push_str(&escape_flash_html(body));
        out.push_str("</font>");
    }

    if matches!(mission.status, MissionStatus::Complete | MissionStatus::TurnIn)
        && !mission.turn_in.is_empty()
    {
        out.push_str("\n\n");
        out.push_str(&escape_flash_html(&format!(
            "{}: {}",
            s.briefing_turn_in, mission.turn_in
        )));
    }
    out
}

/// Builds the footer tooltip bar string aligned to live `Borderlands2.exe` `StatusMenuExGFxMovie`
/// Frame 4 (`"[Page Up] / [Page Down] Scroll     [Enter] Track     [Q] Sort     [Escape] Close     [F] Ignore"`,
/// confirmed in `tabs_live.json` & `06_real_status_missions.png`, 2026-12-11 / 2026-12-12).
pub fn mission_tooltip_bar(
    bundle: &MissionLogBundle,
    can_track: bool,
    can_scroll: bool,
) -> String {
    let cancel = bundle
        .strings
        .tooltip_cancel
        .replace("[Esc]", "[Escape]");
    let sort = bundle.strings.tooltip_sort.as_str();
    let track = bundle.strings.tooltip_track.as_str();
    let scroll = bundle
        .strings
        .tooltip_scroll
        .replace("[PgUp/PgDn]", "[Page Up] / [Page Down]");
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if can_scroll {
        parts.push(scroll.as_str());
    }
    if can_track {
        parts.push(track);
    }
    parts.push(sort);
    parts.push(cancel.as_str());
    parts.push("[F] Ignore");
    parts.join("     ")
}

/// Converts a live [`MissionLogTabView`] snapshot into [`MissionRecord`] rows for [`Bl2MissionsDriver`].
pub fn mission_records_from_tab_view(view: &MissionLogTabView) -> Vec<MissionRecord> {
    let build_objectives = || -> Vec<MissionObjectiveRecord> {
        view.objectives
            .iter()
            .map(|o| {
                let (progress, count) = match o.progress {
                    Some((cur, total)) => (cur, total.max(1)),
                    None => (u32::from(o.completed), 1),
                };
                MissionObjectiveRecord {
                    text: o.label.clone(),
                    progress,
                    count,
                    done: o.completed,
                    optional: o.optional,
                }
            })
            .collect()
    };

    if view.tracked_missions.is_empty() {
        let title = view.active_mission_title.trim();
        if title.is_empty() {
            return Vec::new();
        }
        return vec![MissionRecord {
            id: "active.0".to_string(),
            source_index: 0,
            name: title.to_string(),
            status: MissionStatus::Active,
            plot: false,
            summary: view.active_mission_summary.clone(),
            description: view.active_mission_summary.clone(),
            turn_in_description: None,
            teaser: None,
            turn_in: String::new(),
            level: view.active_mission_level.max(1),
            xp: view.active_mission_reward_xp,
            credits: view.active_mission_reward_credits,
            tracked: true,
            has_sets: true,
            objectives: build_objectives(),
        }];
    }

    let mut out = Vec::with_capacity(view.tracked_missions.len());
    for (idx, entry) in view.tracked_missions.iter().enumerate() {
        let matches_active = !view.active_mission_title.is_empty()
            && entry.title.eq_ignore_ascii_case(&view.active_mission_title);
        let attach_details = matches_active || (idx == 0 && view.tracked_missions.len() == 1);
        out.push(MissionRecord {
            id: format!("mission.{idx}"),
            source_index: idx,
            name: entry.title.clone(),
            status: if entry.completed {
                MissionStatus::Complete
            } else {
                MissionStatus::Active
            },
            plot: false,
            summary: if attach_details {
                view.active_mission_summary.clone()
            } else {
                String::new()
            },
            description: if attach_details {
                view.active_mission_summary.clone()
            } else {
                String::new()
            },
            turn_in_description: None,
            teaser: None,
            turn_in: String::new(),
            level: entry.level.max(1),
            xp: if attach_details {
                view.active_mission_reward_xp
            } else {
                0
            },
            credits: if attach_details {
                view.active_mission_reward_credits
            } else {
                0
            },
            tracked: entry.tracked,
            has_sets: true,
            objectives: if attach_details {
                build_objectives()
            } else {
                Vec::new()
            },
        });
    }
    out
}

/// Extracts `(color_hex, size)` from a Flash `<FONT COLOR="#RRGGBB" SIZE="NN">` tag without regex.
fn parse_hint_format(html: &str) -> (String, u32) {
    let upper = html.to_ascii_uppercase();
    let color = upper
        .find("COLOR=\"#")
        .and_then(|pos| {
            let start = pos + "COLOR=\"".len();
            let slice = html.get(start..start.saturating_add(7))?;
            let hex = slice.strip_prefix('#')?;
            if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                Some(slice.to_string())
            } else {
                None
            }
        })
        .unwrap_or_else(|| DEFAULT_HINT_COLOR.to_string());
    let size = upper
        .find("SIZE=\"")
        .and_then(|pos| {
            let start = pos + "SIZE=\"".len();
            let rest = html.get(start..)?;
            let end = rest.find('"')?;
            rest.get(..end)?
                .parse::<u32>()
                .ok()
                .filter(|&n| (6..=48).contains(&n))
        })
        .unwrap_or(DEFAULT_HINT_SIZE);
    (color, size)
}

/// Returns the 1-based Scaleform row clip path (`<container>.selection{slot + 1}`) corresponding to
/// 0-based visible window index `slot` (matching `SetTextEntry(container, slot + 1, ...)` and
/// `NATIVE_MISSION_TEXT_LIST.md`).
pub fn mission_row_clip_path(container: &str, slot_zero_based: usize) -> String {
    format!("{container}.selection{}", slot_zero_based.saturating_add(1))
}

// ------------------------------------------------------------------------------------------------ hit-testing types

/// Interactive hit-test targets sampled via `getBounds(_root)` on the native `"missionlog"` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissionsHitTarget {
    /// Visible mission entry in 1-based `missions.selections.selection{slot + 1}` mapped to its
    /// index in `MissionLogTabView::tracked_missions`.
    MissionEntry { source_index: usize },
    /// Top-bar ECHO navigation tab (`header.nav1..nav5`).
    NavTab(StatusMenuTab),
    /// Header close button (`header.pcCloseButton`).
    CloseButton,
}

/// One projected `1280x720` stage-space hitbox sampled from the live `StatusMenu` `"missionlog"` frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MissionsHitRect {
    pub target: MissionsHitTarget,
    pub screen_rect: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MissionsSyncKey {
    view_hash: u64,
    selected_index: usize,
    scroll_seq: u64,
    extra_detail_serial: u64,
    filter_completed: bool,
    show_undiscovered: bool,
    sort_mode: MissionSortMode,
}

fn hash_mission_view(view: &MissionLogTabView) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, view.active_mission_title.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, view.active_mission_summary.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, &view.active_mission_level.to_le_bytes());
    mix(&mut h, &view.active_mission_reward_xp.to_le_bytes());
    mix(&mut h, &view.active_mission_reward_credits.to_le_bytes());
    mix(&mut h, &view.player_level.to_le_bytes());
    mix(&mut h, &[view.xp_percent]);
    for o in &view.objectives {
        mix(&mut h, o.label.as_bytes());
        mix(&mut h, &[u8::from(o.completed), u8::from(o.optional)]);
        if let Some((a, b)) = o.progress {
            mix(&mut h, &a.to_le_bytes());
            mix(&mut h, &b.to_le_bytes());
        }
    }
    for m in &view.tracked_missions {
        mix(&mut h, m.title.as_bytes());
        mix(&mut h, &m.level.to_le_bytes());
        mix(&mut h, &[u8::from(m.completed), u8::from(m.tracked)]);
    }
    h
}

// ------------------------------------------------------------------------------------------------ Bl2MissionsDriver

/// Diagnostic summary of clips discovered during [`Bl2MissionsDriver::try_boot`]
/// (`UNVERIFIED` host-side telemetry).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MissionsBootReport {
    pub has_missions: bool,
    pub has_header: bool,
    pub has_selections: bool,
    pub has_summary: bool,
    pub has_level_panel: bool,
    pub has_reward_panel: bool,
    pub has_tooltips: bool,
    pub entered_missions: bool,
    pub boot_ticks: u32,
}

impl MissionsBootReport {
    /// True when any critical mission-log clip required for non-blank rendering is absent.
    pub const fn has_missing_critical_clips(&self) -> bool {
        !self.has_missions || !self.has_header || !self.has_selections || !self.has_summary
    }

    /// Names of missing expected Scaleform clips discovered during boot.
    pub fn missing_clip_names(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if !self.has_missions {
            missing.push("missions");
        }
        if !self.has_header {
            missing.push("header");
        }
        if !self.has_selections {
            missing.push("missions.selections");
        }
        if !self.has_summary {
            missing.push("missions.missionSummary");
        }
        if !self.has_level_panel {
            missing.push("missions.levelPanel");
        }
        if !self.has_reward_panel {
            missing.push("missions.rewardPanel");
        }
        if !self.has_tooltips {
            missing.push("tooltips");
        }
        missing
    }

    /// Human-readable diagnostic summary describing missing clips or `"ok"` when complete.
    pub fn fallback_summary(&self) -> String {
        let missing = self.missing_clip_names();
        if missing.is_empty() {
            "ok".to_string()
        } else {
            format!("missing clips: {}", missing.join(", "))
        }
    }
}

/// Strictly additive boot and fallback telemetry snapshot for [`Bl2MissionsDriver`]
/// (`UNVERIFIED` host-side budget thresholds and diagnostics).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MissionsBootDiagnostics {
    pub boot_ticks: u32,
    pub boot_budget_frames: u32,
    pub settle_frames_remaining: u8,
    pub boot_budget_exceeded: bool,
    pub avm_calls_total: u64,
    pub boot_report: MissionsBootReport,
}

impl MissionsBootDiagnostics {
    /// True when boot budget elapsed or any critical clip is missing.
    pub const fn has_missing_critical_clips(&self) -> bool {
        self.boot_budget_exceeded || self.boot_report.has_missing_critical_clips()
    }

    /// Human-readable boot/fallback diagnostic line (`"ok"` when booted cleanly with all clips).
    pub fn fallback_summary(&self) -> String {
        let mut notes = Vec::new();
        if self.boot_budget_exceeded {
            notes.push(format!(
                "boot budget exceeded ({}/{})",
                self.boot_ticks, self.boot_budget_frames
            ));
        }
        let missing = self.boot_report.missing_clip_names();
        if !missing.is_empty() {
            notes.push(format!("missing clips: {}", missing.join(", ")));
        }
        if notes.is_empty() {
            "ok".to_string()
        } else {
            notes.join("; ")
        }
    }
}

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native `UI_StatusMenu.StatusMenu`
/// `"missionlog"` frame running inside [`RuffleMoviePlayer`].
pub struct Bl2MissionsDriver {
    movie: MovieHandle,
    bundle: MissionLogBundle,
    booted: bool,
    entered_missions: bool,
    boot_ticks: u32,
    boot_budget_exceeded: bool,
    boot_report: MissionsBootReport,
    tilt: Menu3dTilt,
    hint_color: String,
    hint_size: u32,
    rows: Vec<MissionRow>,
    list_top: usize,
    can_scroll: bool,
    last_scroll_seq: u64,
    last_scroll_total: i32,
    hovered_nav_tab: Option<usize>,
    hit_rects: Vec<MissionsHitRect>,
    reward_items: BTreeMap<String, MissionRewardItemPreview>,
    mission_regions: BTreeMap<String, String>,
    mission_meta: BTreeMap<String, MissionExtraMeta>,
    undiscovered_missions: Vec<MissionRecord>,
    filter_completed: bool,
    show_undiscovered: bool,
    sort_mode: MissionSortMode,
    active_mission_slot: Option<usize>,
    cached_missions: Vec<MissionRecord>,
    selected_row_idx: Option<usize>,
    driver_selected_source: Option<usize>,
    last_tab_selected_index: Option<usize>,
    tracked_override_source: Option<usize>,
    last_player_level: u32,
    extra_detail_serial: u64,
    last_sync_key: Option<MissionsSyncKey>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2MissionsDriver {
    /// Creates a new driver bound to a loaded `UI_StatusMenu/StatusMenu.swf` [`MovieHandle`] and
    /// extracted [`MissionLogBundle`].
    pub fn new(movie: MovieHandle, bundle: MissionLogBundle) -> Self {
        Self {
            movie,
            bundle,
            booted: false,
            entered_missions: false,
            boot_ticks: 0,
            boot_budget_exceeded: false,
            boot_report: MissionsBootReport::default(),
            tilt: Menu3dTilt::from_movie_pose(DEFAULT_MISSIONS_Y_ROTATION_DEG, 640.0, 360.0),
            hint_color: DEFAULT_HINT_COLOR.to_string(),
            hint_size: DEFAULT_HINT_SIZE,
            rows: Vec::new(),
            list_top: 0,
            can_scroll: false,
            last_scroll_seq: 0,
            last_scroll_total: 0,
            hovered_nav_tab: Option::None,
            hit_rects: Vec::new(),
            reward_items: BTreeMap::new(),
            mission_regions: BTreeMap::new(),
            mission_meta: BTreeMap::new(),
            undiscovered_missions: Vec::new(),
            filter_completed: false,
            show_undiscovered: false,
            sort_mode: MissionSortMode::Region,
            active_mission_slot: None,
            cached_missions: Vec::new(),
            selected_row_idx: None,
            driver_selected_source: None,
            last_tab_selected_index: None,
            tracked_override_source: None,
            last_player_level: 1,
            extra_detail_serial: 0,
            last_sync_key: None,
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] driven by this Missions driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once `_root.gotoAndStop("missionlog")` has initialized `missions`.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Snapshot of clip availability observed during [`Self::try_boot`].
    pub const fn boot_report(&self) -> MissionsBootReport {
        self.boot_report
    }

    /// Strictly additive boot and fallback telemetry snapshot (`UNVERIFIED` host thresholds).
    pub const fn boot_diagnostics(&self) -> MissionsBootDiagnostics {
        MissionsBootDiagnostics {
            boot_ticks: self.boot_ticks,
            boot_budget_frames: MISSIONS_PREWARM_FRAMES,
            settle_frames_remaining: self.settle_frames_remaining,
            boot_budget_exceeded: self.boot_budget_exceeded,
            avm_calls_total: self.avm_calls_total,
            boot_report: self.boot_report,
        }
    }

    /// Human-readable boot/fallback diagnostic summary (`"ok"` when all critical clips loaded).
    pub fn boot_fallback_summary(&self) -> String {
        self.boot_diagnostics().fallback_summary()
    }

    /// Current stage-space 3D ECHO perspective tilt (`missions._yrotation`, `_x`, `_y`).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// True while booting or settling before returning to 0-render idle caching.
    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Forces at least `frames` additional settle renders (e.g. after header hover change).
    pub fn bump_settle_frames(&mut self, frames: u8) {
        self.settle_frames_remaining = self.settle_frames_remaining.max(frames);
    }

    /// Currently rendered visual list rows (category dividers + mission entries).
    pub fn rows(&self) -> &[MissionRow] {
        &self.rows
    }

    /// Currently projected `1280x720` stage-space hit targets sampled from `getBounds(_root)`.
    pub fn hit_rects(&self) -> &[MissionsHitRect] {
        &self.hit_rects
    }

    /// Currently hovered header navigation tab index (`0..5`), if any.
    pub const fn hovered_nav_tab(&self) -> Option<usize> {
        self.hovered_nav_tab
    }

    /// Attaches or clears an optional item reward preview for a mission title or id so
    /// [`Self::render_details`] surfaces XP + Cash + Item rewards cleanly (0 dirty churn when
    /// unchanged; `UNVERIFIED`).
    pub fn set_mission_reward_item(
        &mut self,
        mission_key: impl Into<String>,
        item: Option<MissionRewardItemPreview>,
    ) {
        let key = mission_key.into();
        let changed = match item {
            Some(preview) => {
                if self.reward_items.get(&key) == Some(&preview) {
                    false
                } else {
                    self.reward_items.insert(key, preview);
                    true
                }
            }
            None => self.reward_items.remove(&key).is_some(),
        };
        if changed {
            self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        }
    }

    /// Assigns or clears the region divider name (e.g. `"Sanctuary"`, `"Southern Shelf"`) for a
    /// mission title or ID (`06_real_status_missions.png`). Returns `true` only when changed.
    pub fn set_mission_region(
        &mut self,
        mission_key: impl Into<String>,
        region: Option<String>,
    ) -> bool {
        let key = mission_key.into();
        let normalized = region
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());
        let changed = match normalized {
            Some(reg) => {
                if self.mission_regions.get(&key) == Some(&reg) {
                    false
                } else {
                    self.mission_regions.insert(key, reg);
                    true
                }
            }
            None => self.mission_regions.remove(&key).is_some(),
        };
        if changed {
            self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        }
        changed
    }

    /// Attaches or clears rich per-mission metadata (region, story/plot flag, status override,
    /// turn-in NPC, teaser, and reward item preview) keyed by mission title or ID. Returns `true`
    /// only when changed (0 dirty churn when unchanged; `UNVERIFIED`).
    pub fn set_mission_meta(
        &mut self,
        mission_key: impl Into<String>,
        meta: Option<MissionExtraMeta>,
    ) -> bool {
        let key = mission_key.into();
        let changed = match meta {
            Some(m) => {
                let mut any = false;
                if let Some(ref reg) = m.region {
                    any |= self.set_mission_region(key.clone(), Some(reg.clone()));
                }
                if let Some(ref item) = m.reward_item {
                    let prev_serial = self.extra_detail_serial;
                    self.set_mission_reward_item(key.clone(), Some(item.clone()));
                    any |= self.extra_detail_serial != prev_serial;
                }
                if self.mission_meta.get(&key) != Some(&m) {
                    self.mission_meta.insert(key, m);
                    any = true;
                }
                any
            }
            None => self.mission_meta.remove(&key).is_some(),
        };
        if changed {
            self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        }
        changed
    }

    /// Supplies runtime-discovered `NotStarted` (`(undiscovered)`) mission records rendered under
    /// their region dividers when [`Self::show_undiscovered`] is enabled (`06_real_status_missions.png`).
    /// Returns `true` only when the list changed.
    pub fn set_undiscovered_missions(&mut self, mut missions: Vec<MissionRecord>) -> bool {
        for m in &mut missions {
            m.status = MissionStatus::NotStarted;
            m.tracked = false;
        }
        if self.undiscovered_missions == missions {
            return false;
        }
        self.undiscovered_missions = missions;
        self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// True when `[!] (undiscovered)` (`MissionStatus::NotStarted`) rows are displayed in the
    /// Mission Log list (`06_real_status_missions.png`).
    pub const fn show_undiscovered(&self) -> bool {
        self.show_undiscovered
    }

    /// Shows or hides `[!] (undiscovered)` rows in the Mission Log list. Returns `true` only when
    /// visibility changed.
    pub fn set_show_undiscovered(&mut self, show: bool) -> bool {
        if self.show_undiscovered == show {
            return false;
        }
        self.show_undiscovered = show;
        self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Toggles visibility of `[!] (undiscovered)` rows and returns the updated setting.
    pub fn toggle_show_undiscovered(&mut self) -> bool {
        let next = !self.show_undiscovered;
        let _ = self.set_show_undiscovered(next);
        next
    }

    /// Current Mission Log sort mode (`Region` / `Difficulty` / `Status`).
    pub const fn sort_mode(&self) -> MissionSortMode {
        self.sort_mode
    }

    /// Changes the Mission Log sort mode (`MY MISSIONS (<Mode>)`), returning `true` only when changed.
    pub fn set_sort_mode(&mut self, mode: MissionSortMode) -> bool {
        if self.sort_mode == mode {
            return false;
        }
        self.sort_mode = mode;
        self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Cycles the Mission Log sort mode (`[Q] Sort`: `Region -> Difficulty -> Status -> Region`).
    pub fn cycle_sort_mode(&mut self) -> MissionSortMode {
        let next = self.sort_mode.next();
        let _ = self.set_sort_mode(next);
        next
    }

    /// 1-based visible list slot currently carrying the white diamond set-active marker (`setActiveMission`),
    /// or `None` when no tracked active mission is visible in the current scroll window.
    pub const fn active_mission_slot(&self) -> Option<usize> {
        self.active_mission_slot
    }

    /// Builds the effective [`MissionRewardPreview`] (XP + Cash + optional attached Item) for `mission`.
    pub fn reward_preview_for(&self, mission: &MissionRecord) -> MissionRewardPreview {
        let mut preview = MissionRewardPreview::from_mission(mission);
        if let Some(item) = self
            .reward_items
            .get(&mission.id)
            .or_else(|| self.reward_items.get(&mission.name))
        {
            preview.item = Some(item.clone());
        }
        preview
    }

    /// True when completed missions are currently hidden in the Mission Log list (`UNVERIFIED`).
    pub const fn filter_completed(&self) -> bool {
        self.filter_completed
    }

    /// Toggles hiding completed missions (`MissionStatus::Complete`) in the Mission Log list and
    /// schedules a single dirty re-sync on the next frame (`UNVERIFIED`).
    pub fn toggle_filter_completed(&mut self) -> bool {
        self.filter_completed = !self.filter_completed;
        self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        self.filter_completed
    }

    /// Moves selection down to the next mission row in `self.rows` (skipping category dividers;
    /// safe on empty lists). Returns `true` only when selection changed (`UNVERIFIED`).
    pub fn select_next(&mut self) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let cur = self
            .selected_row_idx
            .filter(|&i| i < self.rows.len() && self.rows[i].is_mission());
        let next = match cur {
            Some(from) => {
                let moved = move_mission_row_selection(&self.rows, from, 1);
                if moved == from {
                    return false;
                }
                moved
            }
            None => match self.rows.iter().position(MissionRow::is_mission) {
                Some(first) => first,
                None => return false,
            },
        };
        self.selected_row_idx = Some(next);
        self.driver_selected_source = self.rows[next].source_index();
        self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Moves selection up to the previous mission row in `self.rows` (skipping category dividers;
    /// safe on empty lists). Returns `true` only when selection changed (`UNVERIFIED`).
    pub fn select_prev(&mut self) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let cur = self
            .selected_row_idx
            .filter(|&i| i < self.rows.len() && self.rows[i].is_mission());
        let next = match cur {
            Some(from) => {
                let moved = move_mission_row_selection(&self.rows, from, -1);
                if moved == from {
                    return false;
                }
                moved
            }
            None => match self.rows.iter().position(MissionRow::is_mission) {
                Some(first) => first,
                None => return false,
            },
        };
        self.selected_row_idx = Some(next);
        self.driver_selected_source = self.rows[next].source_index();
        self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Selects a visible mission row directly by `source_index` (e.g. from mouse click). Returns
    /// `true` when selection changed (`UNVERIFIED`).
    pub fn select_by_source_index(&mut self, source_index: usize) -> bool {
        let Some(row_idx) = self
            .rows
            .iter()
            .position(|r| r.source_index() == Some(source_index))
        else {
            return false;
        };
        if self.selected_row_idx == Some(row_idx)
            && self.driver_selected_source == Some(source_index)
        {
            return false;
        }
        self.selected_row_idx = Some(row_idx);
        self.driver_selected_source = Some(source_index);
        self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// Marks the currently selected active mission as tracked (clearing `tracked` on other rows)
    /// and returns its mission title so `play.rs` / `play/menus.rs` can immediately update the HUD
    /// objective and waypoint (`None` when the list is empty or a completed/failed mission is
    /// selected; `UNVERIFIED`).
    pub fn activate_selected_mission(&mut self) -> Option<String> {
        let source_index = self
            .selected_row_idx
            .and_then(|idx| self.rows.get(idx))
            .and_then(MissionRow::source_index)
            .or(self.driver_selected_source)?;
        let title = {
            let mission = self
                .cached_missions
                .iter()
                .find(|m| m.source_index == source_index)?;
            if !mission_status_is_trackable(mission.status) {
                return None;
            }
            mission.name.clone()
        };
        for m in &mut self.cached_missions {
            m.tracked = m.source_index == source_index;
        }
        self.tracked_override_source = Some(source_index);
        self.extra_detail_serial = self.extra_detail_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        Some(title)
    }

    /// Currently selected mission record cached by the driver, if any (`UNVERIFIED`).
    pub fn selected_mission(&self) -> Option<&MissionRecord> {
        let source_index = self
            .selected_row_idx
            .and_then(|idx| self.rows.get(idx))
            .and_then(MissionRow::source_index)
            .or(self.driver_selected_source)?;
        self.cached_missions
            .iter()
            .find(|m| m.source_index == source_index)
    }

    /// Currently tracked active mission cached by the driver, if any (`UNVERIFIED`).
    pub fn tracked_mission(&self) -> Option<&MissionRecord> {
        self.cached_missions
            .iter()
            .find(|m| m.tracked && mission_status_is_trackable(m.status))
    }

    /// Structured detail preview (checklist, difficulty tag, level, XP/Cash/Item reward preview,
    /// and waypoint badge) for the currently selected mission (`UNVERIFIED`).
    pub fn selected_detail_preview(&self) -> Option<MissionDetailPreview> {
        let mission = self.selected_mission()?;
        let item = self
            .reward_items
            .get(&mission.id)
            .or_else(|| self.reward_items.get(&mission.name))
            .cloned();
        Some(MissionDetailPreview::from_mission(
            mission,
            self.last_player_level,
            &self.bundle,
            item,
        ))
    }

    /// Hit-tests `1280x720` stage coordinates `(stage_x, stage_y)` against live projected `getBounds`
    /// targets (`header.pcCloseButton`, `header.nav1..nav5`, and visible mission list rows).
    pub fn hit_test(&self, stage_x: f32, stage_y: f32) -> Option<MissionsHitTarget> {
        if !stage_x.is_finite() || !stage_y.is_finite() {
            return None;
        }
        for hit in self.hit_rects.iter().rev() {
            if point_in_rect(stage_x, stage_y, hit.screen_rect) {
                return Some(hit.target);
            }
        }
        None
    }

    /// Drives header tab hover frames (`header.nav1..nav5`, skipping `MissionLog` = `nav1` which
    /// stays `"selected"`). Returns `true` if hover state changed.
    pub fn set_hovered_nav_tab(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tab_index: Option<usize>,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            return Ok(false);
        }
        let next = tab_index.filter(|&i| i < 5 && i != StatusMenuTab::MissionLog.index());
        if self.hovered_nav_tab == next {
            return Ok(false);
        }
        if let Some(prev) = self.hovered_nav_tab.take() {
            let _ = self.goto_and_stop_label(player, Some(&format!("header.nav{}", prev + 1)), "up");
        }
        if let Some(idx) = next {
            let _ = self.goto_and_stop_label(player, Some(&format!("header.nav{}", idx + 1)), "over");
            self.hovered_nav_tab = Some(idx);
        }
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        Ok(true)
    }

    /// Advances the `StatusMenu` movie by `delta_seconds`, completes boot if needed, and diff-pushes
    /// `tabs`. Returns `Ok(true)` once booted and synced.
    pub fn tick(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tabs: &StatusMenuTabState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let _ = player.advance(self.movie, delta_seconds)?;
        self.sync_after_advance(player, tabs)
    }

    /// Completes boot if needed and diff-pushes `tabs` after the caller has already advanced the
    /// movie once (used by [`crate::play::ui_layer::WindowedUiLayer`]).
    ///
    /// When already booted, settled (`settle_frames_remaining == 0`), and the mission view hash,
    /// selected index, and scroll sequence are unchanged, issues **0 AVM1 calls**.
    pub fn sync_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tabs: &StatusMenuTabState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.try_boot(player)?;
        }
        if !self.booted {
            return Ok(false);
        }

        let view_hash = hash_mission_view(tabs.mission_log());
        let tab_selected = tabs.mission_selected_index();
        if self.last_tab_selected_index != Some(tab_selected) {
            if self.last_tab_selected_index.is_some() {
                self.driver_selected_source = None;
            }
            self.last_tab_selected_index = Some(tab_selected);
        }
        if let Some(prev) = self.last_sync_key
            && prev.view_hash != view_hash
        {
            self.tracked_override_source = None;
        }
        let effective_selected = self.driver_selected_source.unwrap_or(tab_selected);

        let (scroll_seq, scroll_total) = tabs.mission_description_scroll();
        let sync_key = MissionsSyncKey {
            view_hash,
            selected_index: effective_selected,
            scroll_seq,
            extra_detail_serial: self.extra_detail_serial,
            filter_completed: self.filter_completed,
            show_undiscovered: self.show_undiscovered,
            sort_mode: self.sort_mode,
        };

        let state_changed = self.last_sync_key != Some(sync_key);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(true);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        if state_changed {
            let only_scroll = self.last_sync_key.is_some_and(|prev| {
                prev.view_hash == sync_key.view_hash
                    && prev.selected_index == sync_key.selected_index
                    && prev.extra_detail_serial == sync_key.extra_detail_serial
                    && prev.filter_completed == sync_key.filter_completed
                    && prev.show_undiscovered == sync_key.show_undiscovered
                    && prev.sort_mode == sync_key.sort_mode
                    && prev.scroll_seq != sync_key.scroll_seq
            });
            if only_scroll && scroll_seq != self.last_scroll_seq {
                let delta = scroll_total.saturating_sub(self.last_scroll_total);
                if delta != 0 {
                    self.scroll_description(player, delta)?;
                }
                self.last_scroll_seq = scroll_seq;
                self.last_scroll_total = scroll_total;
            } else {
                let mut records = mission_records_from_tab_view(tabs.mission_log());
                for m in &mut records {
                    if let Some(meta) = self
                        .mission_meta
                        .get(&m.id)
                        .or_else(|| self.mission_meta.get(&m.name))
                    {
                        if let Some(plot) = meta.plot {
                            m.plot = plot;
                        }
                        if let Some(status) = meta.status_override {
                            m.status = status;
                        }
                        if let Some(ref turn_in) = meta.turn_in {
                            m.turn_in = turn_in.clone();
                        }
                        if let Some(ref teaser) = meta.teaser {
                            m.teaser = Some(teaser.clone());
                        }
                    }
                }
                if self.show_undiscovered && !self.undiscovered_missions.is_empty() {
                    let base_idx = records.len();
                    for (offset, undisc) in self.undiscovered_missions.iter().enumerate() {
                        let mut clone = undisc.clone();
                        clone.status = MissionStatus::NotStarted;
                        clone.tracked = false;
                        clone.source_index = base_idx + offset;
                        records.push(clone);
                    }
                }
                if let Some(tracked_src) = self.tracked_override_source
                    && records
                        .iter()
                        .any(|m| m.source_index == tracked_src && mission_status_is_trackable(m.status))
                {
                    for m in &mut records {
                        m.tracked = m.source_index == tracked_src;
                    }
                }
                self.sync_records(player, &records, tabs.mission_log(), effective_selected)?;
                self.last_scroll_seq = scroll_seq;
                self.last_scroll_total = scroll_total;
                self.refresh_hit_targets(player)?;
            }
            self.last_sync_key = Some(sync_key);
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
            return Ok(true);
        }

        if frame_advanced {
            self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
            if self.settle_frames_remaining == 0 {
                self.finish_missions_tweens(player);
                self.update_3d_tilt(player)?;
                self.refresh_hit_targets(player)?;
            }
        }
        Ok(true)
    }

    /// Runs the bounded boot sequence for `UI_StatusMenu.StatusMenu` `"missionlog"` frame
    /// (enforcing [`MISSIONS_PREWARM_FRAMES`] so broken movies fail cleanly).
    pub fn try_boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<bool, MovieError> {
        if self.booted {
            return Ok(true);
        }
        self.boot_ticks = self.boot_ticks.saturating_add(1);

        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if !total.is_finite() || total <= 0.0 || !loaded.is_finite() || loaded < total {
            if self.boot_ticks < MISSIONS_PREWARM_FRAMES {
                return Ok(false);
            }
            self.boot_budget_exceeded = true;
            self.boot_report.boot_ticks = self.boot_ticks;
            return Err(MovieError::Backend(
                "StatusMenu missionlog movie did not finish loading frames within boot budget"
                    .to_string(),
            ));
        }

        if !self.entered_missions {
            // Enable `header.icon4` (Missions diamond) BEFORE entering `"missionlog"` so `header`
            // Frame 1 (`"logs"`) plays its glowing yellow active state instead of dimming to `"gray"`.
            let _ = self.set_bool(player, "bMissionLogEnabled", true);
            self.goto_and_stop_label(player, None, "missionlog")?;
            self.entered_missions = true;
            self.boot_report.entered_missions = true;
            // Wait 1 frame so Frame 4 DoAction (`SetTextEntry`, `SetPlayerLevel`, `SetPlayerXP`)
            // and `MissionListPanel.onLoad` finish initializing before boot populates the screen.
            if self.boot_ticks < MISSIONS_PREWARM_FRAMES {
                return Ok(false);
            }
        }

        let m_tf = self.get_number(player, "missions._totalframes")?;
        if !m_tf.is_finite() || m_tf <= 0.0 {
            if self.boot_ticks < MISSIONS_PREWARM_FRAMES {
                return Ok(false);
            }
            self.boot_budget_exceeded = true;
            self.boot_report.boot_ticks = self.boot_ticks;
            return Err(MovieError::Backend(
                "StatusMenu missionlog frame did not initialize missions clip within boot budget"
                    .to_string(),
            ));
        }

        // Wait 1 extra frame after `missions` appears so `missions` F1 `tweenFrom` and `selections.init()`
        // finish queueing before `tweenEnd(true)` snaps every child panel to 100% opacity and final pose.
        if self.boot_ticks < 3 {
            return Ok(false);
        }

        // Hide ring, enable Mission Log icon (`bMissionLogEnabled = true`) so `header.icon4` glows
        // bright yellow on `"logs"`, highlight `header.nav1`, center stage, read tooltip hint format & 3D tilt.
        self.set_bool(player, "ring._visible", false)?;
        let _ = self.set_bool(player, "bMissionLogEnabled", true);
        let _ = self.goto_and_stop_label(player, Some("header"), "logs");
        let _ = self.invoke_raw(player, "header.icon4.gotoAndPlay", &[AsValue::Number(2.0)]);
        for candidate in StatusMenuTab::ALL {
            let frame = if candidate == StatusMenuTab::MissionLog {
                "selected"
            } else {
                "up"
            };
            let clip = format!("header.{}", candidate.nav_clip_name());
            let _ = self.goto_and_stop_label(player, Some(&clip), frame);
        }
        let _ = self.set_string(player, "activeTab", StatusMenuTab::MissionLog.frame_label());

        if self.read_bounds_root(player, "header")?.is_some() {
            for clip in ["header", "missions", "tooltips"] {
                let x = self.get_number(player, &format!("{clip}._x"))?;
                let y = self.get_number(player, &format!("{clip}._y"))?;
                if x.is_finite() {
                    self.set_number(player, &format!("{clip}._x"), x + STAGE_CENTER_DX)?;
                }
                if y.is_finite() {
                    self.set_number(player, &format!("{clip}._y"), y + STAGE_CENTER_DY)?;
                }
            }
        }
        // Apply live `StatusMenuExGFxMovie` Frame 4 `missions` clip scale (`92.0`, 2026-12-11).
        self.set_number(player, "missions._xscale", MISSIONS_STAGE_SCALE_PCT)?;
        self.set_number(player, "missions._yscale", MISSIONS_STAGE_SCALE_PCT)?;

        let tip_html = self
            .get_string_opt(player, "tooltips.tooltips.htmlText")?
            .unwrap_or_default();
        let (c, sz) = parse_hint_format(&tip_html);
        self.hint_color = c;
        self.hint_size = sz;

        self.boot_report = MissionsBootReport {
            has_missions: true,
            has_header: self.get_string_opt(player, "header._name")?.is_some(),
            has_selections: self.get_string_opt(player, "missions.selections._name")?.is_some(),
            has_summary: self
                .get_string_opt(player, "missions.missionSummary._name")?
                .is_some(),
            has_level_panel: self
                .get_string_opt(player, "missions.levelPanel._name")?
                .is_some(),
            has_reward_panel: self
                .get_string_opt(player, "missions.rewardPanel._name")?
                .is_some(),
            has_tooltips: self.get_string_opt(player, "tooltips._name")?.is_some(),
            entered_missions: self.entered_missions,
            boot_ticks: self.boot_ticks,
        };
        self.finish_missions_tweens(player);
        let _ = self.invoke_raw(player, "missions.selections.init", &[]);
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player)?;
        self.settle_frames_remaining = MISSIONS_SETTLE_FRAMES;
        self.booted = true;
        Ok(true)
    }

    fn finish_missions_tweens(&mut self, player: &mut RuffleMoviePlayer) {
        for clip in [
            "missions",
            "missions.selections",
            "missions.missionSummary",
            "missions.levelPanel",
            "missions.rewardPanel",
            "missions.listbkgd",
            "missions.infopanelbkgd",
            "missions.rewardpanelbkgd",
        ] {
            let _ = self.invoke_raw(player, &format!("{clip}.tweenEnd"), &[AsValue::Bool(true)]);
        }
    }

    // -------------------------------------------------------------------------------------------- render & sync

    fn sync_records(
        &mut self,
        player: &mut RuffleMoviePlayer,
        all_missions: &[MissionRecord],
        view: &MissionLogTabView,
        selected_source_index: usize,
    ) -> Result<(), MovieError> {
        self.last_player_level = view.player_level.max(1);
        let listed: Vec<&MissionRecord> = all_missions
            .iter()
            .filter(|m| {
                (self.show_undiscovered || m.status != MissionStatus::NotStarted)
                    && (!self.filter_completed || m.status != MissionStatus::Complete)
            })
            .collect();

        if listed.is_empty() {
            self.invoke_raw(player, "gotoNoMissions", &[])?;
            self.rows.clear();
            self.cached_missions.clear();
            self.selected_row_idx = None;
            self.driver_selected_source = None;
            self.active_mission_slot = None;
            self.list_top = 0;
            self.can_scroll = false;
            self.render_general(player, view)?;
            let cancel_html = format!(
                "<textformat leading=\"{DEFAULT_HINT_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"{DEFAULT_HINT_SIZE}\" color=\"{DEFAULT_HINT_COLOR}\">{}</font></p></textformat>",
                escape_flash_html(
                    &self
                        .bundle
                        .strings
                        .tooltip_cancel
                        .replace("[Esc]", "[Escape]")
                )
            );
            self.set_html_text(player, "tooltips.tooltips", &cancel_html)?;
            return Ok(());
        }

        self.invoke_raw(player, "gotoRegularMissions", &[])?;
        let cur_frame = self.get_number(player, "missions._currentframe")?;
        if cur_frame.is_finite() && (cur_frame - 1.0).abs() > 0.5 {
            self.invoke_raw(player, "missions.gotoAndStop", &[AsValue::Number(1.0)])?;
            let _ = self.invoke_raw(player, "missions.selections.init", &[]);
        }

        let header_html = mission_list_header_for_sort(&self.bundle, self.sort_mode);
        self.set_html_text(player, "missions.selections.missionHeaderText", &header_html)?;

        let listed_owned: Vec<MissionRecord> = listed.into_iter().cloned().collect();
        let region_map = (!self.mission_regions.is_empty()).then_some(&self.mission_regions);
        self.rows = build_mission_rows_with_options(
            &listed_owned,
            &self.bundle,
            MissionListOptions {
                hide_completed: self.filter_completed,
                show_undiscovered: self.show_undiscovered,
                sort_mode: self.sort_mode,
                regions: region_map,
            },
        );

        // Locate selected row matching `selected_source_index`, falling back to tracked or first mission.
        let selected_row = self
            .rows
            .iter()
            .position(|r| r.source_index() == Some(selected_source_index))
            .or_else(|| {
                self.rows.iter().position(|r| {
                    r.source_index()
                        .and_then(|si| listed_owned.iter().find(|m| m.source_index == si))
                        .is_some_and(|m| m.tracked)
                })
            })
            .or_else(|| self.rows.iter().position(MissionRow::is_mission));
        self.selected_row_idx = selected_row;
        self.cached_missions = listed_owned.clone();

        self.render_list(player, &listed_owned, selected_row)?;

        let selected_mission = selected_row
            .and_then(|row_idx| self.rows.get(row_idx))
            .and_then(MissionRow::source_index)
            .and_then(|si| listed_owned.iter().find(|m| m.source_index == si));
        if let Some(mission) = selected_mission {
            self.render_details(player, mission, view)?;
        }
        self.render_general(player, view)?;
        self.render_tooltips(player, selected_mission)?;
        Ok(())
    }

    fn render_list(
        &mut self,
        player: &mut RuffleMoviePlayer,
        missions: &[MissionRecord],
        selected_row: Option<usize>,
    ) -> Result<(), MovieError> {
        let entries = self.bundle.list.entries.max(1);
        let container = self.bundle.list.container.clone();
        self.invoke_raw(
            player,
            "ClearAllEntries",
            &[AsValue::String(container.clone())],
        )?;

        let sel = selected_row.unwrap_or(0);
        self.list_top = mission_window_top(self.rows.len(), sel, self.list_top, entries);

        let visible_count = entries.min(self.rows.len().saturating_sub(self.list_top));
        for slot in 0..visible_count {
            let row_idx = self.list_top + slot;
            let row = &self.rows[row_idx];
            let highlighted = selected_row == Some(row_idx);
            let inner = mission_row_text(row, highlighted, &self.bundle);
            let html = format!("<font face=\"$WillowBody\">{inner}</font>");
            let icon = row.icon_frame().to_string();
            self.invoke_raw(
                player,
                "SetTextEntry",
                &[
                    AsValue::String(container.clone()),
                    AsValue::Number((slot + 1) as f64),
                    AsValue::String(html),
                    AsValue::String(icon),
                ],
            )?;
        }

        if let Some(sel_idx) = selected_row {
            let rel_slot = sel_idx.saturating_sub(self.list_top) + 1;
            self.invoke_raw(
                player,
                "MoveHighlightBar",
                &[
                    AsValue::String(container.clone()),
                    AsValue::Number(rel_slot as f64),
                ],
            )?;
        }

        let more_up_path = format!("{container}.{}", self.bundle.list.more_up);
        let more_down_path = format!("{container}.{}", self.bundle.list.more_down);
        self.invoke_raw(
            player,
            "SetMoreBars",
            &[
                AsValue::String(more_up_path),
                AsValue::Bool(self.list_top > 0),
                AsValue::String(more_down_path),
                AsValue::Bool(self.list_top + entries < self.rows.len()),
            ],
        )?;

        let tracked_row = self.rows.iter().position(|r| {
            r.source_index()
                .and_then(|si| missions.iter().find(|m| m.source_index == si))
                .is_some_and(|m| m.tracked && mission_status_is_trackable(m.status))
        });
        let active_slot = match tracked_row {
            Some(idx) if idx >= self.list_top && idx < self.list_top + entries => {
                let slot_1based = idx - self.list_top + 1;
                self.active_mission_slot = Some(slot_1based);
                slot_1based as f64
            }
            _ => {
                self.active_mission_slot = None;
                0.0
            }
        };
        self.invoke_raw(player, "setActiveMission", &[AsValue::Number(active_slot)])?;
        Ok(())
    }

    fn render_details(
        &mut self,
        player: &mut RuffleMoviePlayer,
        mission: &MissionRecord,
        view: &MissionLogTabView,
    ) -> Result<(), MovieError> {
        let header_frame = mission_header_frame(mission.status, mission.plot);
        let _ = self.goto_and_stop_label(
            player,
            Some("missions.missionSummary.header"),
            header_frame,
        );
        self.set_string(
            player,
            "missions.missionSummary.header.description.text",
            &mission.name,
        )?;
        self.reface_text(player, "missions.missionSummary.header.description")?;

        let opt_frame = if mission.plot { "required" } else { "optional" };
        let opt_label = if mission.plot {
            self.bundle.strings.story_mission.clone()
        } else {
            self.bundle.strings.optional_mission.clone()
        };
        let _ = self.goto_and_stop_label(
            player,
            Some("missions.rewardPanel.OptionalRequired"),
            opt_frame,
        );
        let opt_html = format!(
            "<font face=\"$WillowBody\">{}</font>",
            escape_flash_html(&opt_label)
        );
        self.set_html_text(player, "missions.rewardPanel.OptionalRequired.textField", &opt_html)?;

        self.invoke_raw(
            player,
            "SetRewardsTotalCredits",
            &[AsValue::Number(f64::from(mission.credits))],
        )?;
        let xp_str = if mission.xp == 0 {
            String::new()
        } else if self.bundle.strings.xp_rewards.contains("%d") {
            self.bundle
                .strings
                .xp_rewards
                .replace("%d", &mission.xp.to_string())
        } else {
            format!("{} XP", mission.xp)
        };
        self.invoke_raw(player, "SetRewardsXP", &[AsValue::String(xp_str)])?;

        let player_level = i32::try_from(view.player_level.max(1)).unwrap_or(i32::MAX);
        let mission_level = i32::try_from(mission.level.max(1)).unwrap_or(i32::MAX);
        let lvl_str = self
            .bundle
            .strings
            .mission_level
            .replace("%d", &mission.level.to_string());
        let diff_frame = self
            .bundle
            .difficulty
            .difficulty_frame(mission_level, player_level);
        self.invoke_raw(
            player,
            "SetLevelAndDifficulty",
            &[
                AsValue::String(lvl_str.clone()),
                AsValue::String(diff_frame.to_string()),
            ],
        )?;
        let diff_color = mission_difficulty_color_hex(diff_frame);
        let level_display = if lvl_str.contains(':') {
            lvl_str.to_uppercase()
        } else {
            format!("LEVEL: {}", mission.level)
        };
        let level_html = format!(
            "<font face=\"$WillowBody\" size=\"14\" color=\"{diff_color}\">{}</font>",
            escape_flash_html(&level_display)
        );
        self.set_html_text(player, "missions.missionSummary.difficultybar.level", &level_html)?;
        let diff_text = mission_difficulty_label(diff_frame);
        let diff_html = format!(
            "<p align=\"right\"><font face=\"$WillowBody\" size=\"14\" color=\"{diff_color}\">{}</font></p>",
            escape_flash_html(diff_text)
        );
        self.set_html_text(
            player,
            "missions.missionSummary.difficultybar.difficulty",
            &diff_html,
        )?;

        let reward_preview = self.reward_preview_for(mission);
        let has_item_reward = reward_preview.item.is_some();
        self.set_bool(
            player,
            "missions.rewardPanel.reward_weap._visible",
            has_item_reward,
        )?;
        if let Some(ref reward_item) = reward_preview.item {
            let icon_frame = mission_reward_icon_frame(&reward_item.item_type);
            let _ = self.goto_and_stop_label(
                player,
                Some("missions.rewardPanel.reward_weap"),
                icon_frame,
            );
            if let Some(hex) = parse_hex_color_u32(&reward_item.rarity_color_hex) {
                let _ = self.invoke_raw(
                    player,
                    "missions.rewardPanel.reward_weap.SetRarityColor",
                    &[AsValue::Number(f64::from(hex))],
                );
            }
        }
        let _ = self.set_bool(
            player,
            "missions.rewardPanel.reward_other._visible",
            reward_preview.eridium > 0,
        );

        let mut desc_body = mission_description_html(mission, &self.bundle);
        if has_item_reward {
            let item_html = reward_preview.format_flash_html(DEFAULT_MISSION_WRAP_CHARS);
            if !item_html.is_empty() {
                if !desc_body.is_empty() {
                    desc_body.push_str("\n\n");
                }
                desc_body.push_str(&item_html);
            }
        }
        let desc_html = format!(
            "<textformat leading=\"{DEFAULT_HINT_LEADING}\"><font face=\"$WillowBody\" size=\"{DEFAULT_HINT_SIZE}\">{desc_body}</font></textformat>"
        );
        self.set_html_text(player, "missions.missionSummary.description", &desc_html)?;
        self.set_number(player, "missions.missionSummary.description.scroll", 1.0)?;
        let max_scroll = self.get_number(player, "missions.missionSummary.description.maxscroll")?;
        self.can_scroll = max_scroll.is_finite() && max_scroll > 1.0;
        let _ = self.invoke_raw(player, "SetScrollArrows", &[]);
        Ok(())
    }

    fn render_general(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &MissionLogTabView,
    ) -> Result<(), MovieError> {
        let level = view.player_level.max(1);
        let pct = u32::from(view.xp_percent).clamp(1, 100);
        let start_xp = bl2_exp_required_for_level(level);
        let next_xp = bl2_exp_required_for_level(level.saturating_add(1));
        let span = next_xp.saturating_sub(start_xp);
        let current_xp = start_xp.saturating_add(
            ((u64::from(span) * u64::from(view.xp_percent.min(100))) / 100) as u32,
        );
        let xp_text = if next_xp > start_xp {
            format!("{current_xp} / {next_xp}")
        } else {
            current_xp.to_string()
        };
        let lvl_text = format!("{}{level}", self.bundle.strings.level_string);
        self.invoke_raw(player, "SetPlayerLevel", &[AsValue::String(lvl_text)])?;
        self.invoke_raw(
            player,
            "SetPlayerXP",
            &[AsValue::String(xp_text), AsValue::Number(f64::from(pct))],
        )?;
        self.reface_text(player, "missions.levelPanel.level")?;
        self.reface_text(player, "missions.levelPanel.xp")?;
        let _ = self.invoke_raw(player, "SetScrollArrows", &[]);
        Ok(())
    }

    fn render_tooltips(
        &mut self,
        player: &mut RuffleMoviePlayer,
        selected_mission: Option<&MissionRecord>,
    ) -> Result<(), MovieError> {
        // Live `Borderlands2.exe` (`tabs_live.json` & `06_real_status_missions.png`, 2026-12-12)
        // displays the full 5-action Mission Log footer bar whenever a mission is selected.
        let show_full = selected_mission.is_some();
        let bar = mission_tooltip_bar(&self.bundle, show_full, show_full || self.can_scroll);
        let html = format!(
            "<textformat leading=\"{DEFAULT_HINT_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"{}\" color=\"{}\">{}</font></p></textformat>",
            DEFAULT_HINT_SIZE,
            DEFAULT_HINT_COLOR,
            escape_flash_html(&bar)
        );
        self.set_html_text(player, "tooltips.tooltips", &html)
    }

    fn scroll_description(
        &mut self,
        player: &mut RuffleMoviePlayer,
        step: i32,
    ) -> Result<(), MovieError> {
        let cur = self.get_number(player, "missions.missionSummary.description.scroll")?;
        let max = self.get_number(player, "missions.missionSummary.description.maxscroll")?;
        let cur_i = if cur.is_finite() { cur.round() as i32 } else { 1 };
        let max_i = if max.is_finite() && max >= 1.0 {
            max.round() as i32
        } else {
            1
        };
        let next = cur_i.saturating_add(step).clamp(1, max_i);
        self.set_number(
            player,
            "missions.missionSummary.description.scroll",
            f64::from(next),
        )?;
        let _ = self.invoke_raw(player, "SetScrollArrows", &[]);
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let yrot = self.get_number(player, "missions._yrotation")?;
        let ox = self.get_number(player, "missions._x")?;
        let oy = self.get_number(player, "missions._y")?;
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_MISSIONS_Y_ROTATION_DEG
        };
        let x = if ox.is_finite() { ox } else { 640.0 };
        let y = if oy.is_finite() { oy } else { 360.0 };
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- getBounds hit-testing

    /// Samples live `getBounds(_root)` for visible mission rows (1-based
    /// `missions.selections.selection{slot + 1}` matching `SetTextEntry(container, slot + 1, ...)`),
    /// header navigation tabs (`header.nav1..nav5`), and `header.pcCloseButton`.
    pub fn refresh_hit_targets(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.hit_rects.clear();

        let entries = self.bundle.list.entries.max(1);
        let visible_count = entries.min(self.rows.len().saturating_sub(self.list_top));
        for slot in 0..visible_count {
            let Some(source_index) = self.rows[self.list_top + slot].source_index() else {
                continue;
            };
            let path = mission_row_clip_path(&self.bundle.list.container, slot);
            if let Some(b) = self.read_bounds_root(player, &path)? {
                self.hit_rects.push(MissionsHitRect {
                    target: MissionsHitTarget::MissionEntry { source_index },
                    screen_rect: self.tilt.project_rect_f32(b),
                });
            }
        }

        for tab in StatusMenuTab::ALL {
            let path = format!("header.{}", tab.nav_clip_name());
            if let Some(b) = self.read_bounds_root(player, &path)? {
                self.hit_rects.push(MissionsHitRect {
                    target: MissionsHitTarget::NavTab(tab),
                    screen_rect: self.tilt.project_rect_f32(b),
                });
            }
        }
        if let Some(b) = self.read_bounds_root(player, "header.pcCloseButton")? {
            self.hit_rects.push(MissionsHitRect {
                target: MissionsHitTarget::CloseButton,
                screen_rect: self.tilt.project_rect_f32(b),
            });
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- AVM1 helpers

    fn set_html_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        html: &str,
    ) -> Result<(), MovieError> {
        self.set_bool(player, &format!("{path}.html"), true)?;
        self.set_string(player, &format!("{path}.htmlText"), html)
    }

    fn reface_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<(), MovieError> {
        if let Some(text) = self.get_string_opt(player, &format!("{path}.text"))? {
            let html = format!("<font face=\"$WillowBody\">{}</font>", escape_flash_html(&text));
            self.set_html_text(player, path, &html)?;
        }
        Ok(())
    }

    fn read_bounds_root(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        let b = player.get_bounds_in(self.movie, clip_path, "_root")?;
        self.avm_calls_total += 1;
        Ok(b)
    }

    fn goto_and_stop_label(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip: Option<&str>,
        label: &str,
    ) -> Result<(), MovieError> {
        let method = match clip {
            Some(c) => format!("{c}.gotoAndStop"),
            None => "gotoAndStop".to_string(),
        };
        self.invoke_raw(player, &method, &[AsValue::String(label.to_string())])
    }

    fn invoke_raw(
        &mut self,
        player: &mut RuffleMoviePlayer,
        method: &str,
        args: &[AsValue],
    ) -> Result<(), MovieError> {
        let _ = player.invoke(self.movie, method, args)?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_string(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: &str,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::String(value.to_string()))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_bool(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: bool,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Bool(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: f64,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Number(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn get_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<f64, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::Number(n) => n,
            _ => f64::NAN,
        })
    }

    fn get_string_opt(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<Option<String>, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::String(s) => Some(s),
            _ => None,
        })
    }
}

// ------------------------------------------------------------------------------------------------ real BL2 mission turn-in / accept modal (`UI_Mission.MissionInterface`)

/// Cooked `GFxUI.SwfMovie` export path of Borderlands 2's Quest Accept / Turn-In modal screen
/// (`Startup.upk` / `Glacial_P.upk`; confirmed live in `ORACLE-LIVE-2` `mission_turnin_truth.json`).
pub const MISSION_INTERFACE_MOVIE_PATH: &str = "UI_Mission.MissionInterface";

/// Virtual SWF path inside [`MissionTurnInSwfBundle::virtual_assets`] for `UI_Mission.MissionInterface`.
pub const MISSION_INTERFACE_VIRTUAL_PATH: &str = "UI_Mission/MissionInterface.swf";

/// Cooked `GFxUI.SwfMovie` library imported by `UI_Mission.MissionInterface` for the `reward` clip
/// (`Startup.upk`, `docs/verification/MISSION_SCREEN.md`).
pub const SHARED_WILLOW_MISSION_PATH: &str = "SharedWillowMission.SharedWillowMission";

/// Virtual SWF path inside [`MissionTurnInSwfBundle::virtual_assets`] for `SharedWillowMission`.
pub const SHARED_WILLOW_MISSION_VIRTUAL_PATH: &str =
    "SharedWillowMission/SharedWillowMission.swf";

/// Live `missions._x` authored horizontal placement on Frame 2 of `UI_Mission.MissionInterface`
/// (`PlaceObject2` `tx=453.50`, `missions._yrotation = 6`).
pub const MISSION_TURNIN_MISSIONS_X: f64 = 453.5;

/// Live `missions._y` single-mission vertical placement observed on `QuestAcceptGFxMovie`
/// (`ORACLE-LIVE-2` `mission_turnin_truth.json`: `280.79998779296875`).
pub const MISSION_TURNIN_SINGLE_MISSION_Y: f64 = 280.8;

/// Live `reward._x` authored horizontal placement on Frame 14 of `UI_Mission.MissionInterface`
/// (`PlaceObject2` `tx=419.70`, `reward._yrotation = 6`).
pub const MISSION_TURNIN_REWARD_X: f64 = 419.7;

/// Live `reward._y` authored vertical placement on Frame 14 of `UI_Mission.MissionInterface`
/// (`PlaceObject2` `ty=315.65`).
pub const MISSION_TURNIN_REWARD_Y: f64 = 315.65;

/// Live `missions.pcCloseButton._y` vertical offset observed on `QuestAcceptGFxMovie`
/// (`ORACLE-LIVE-2` `mission_turnin_truth.json`: `-136.10000610351562`).
pub const MISSION_TURNIN_CLOSE_BUTTON_Y: f64 = -136.1;

/// Live PC tooltip bar on the Turn-In review page (`ORACLE-LIVE-2` `mission_turnin_truth.json`
/// `turnin_movie.texts["missions.tooltips.text"]`).
pub const MISSION_TURNIN_TOOLTIPS_TURNIN: &str =
    "[Enter] Collect Reward     [Escape] Exit     [Page Up] / [Page Down] Scroll";

/// PC tooltip bar on the Mission Accept / Offer review page (`UNVERIFIED` stand-in matching
/// `tools/hud_overlay/mission_screen_model.js`).
pub const MISSION_TURNIN_TOOLTIPS_ACCEPT: &str =
    "[Enter] Accept     [Escape] Decline     [Page Up] / [Page Down] Scroll";

/// Live PC tooltip bar on the Rewards Confirmation page when a gear reward is present
/// (`ORACLE-LIVE-2` `mission_turnin_truth.json` `reward_movie.texts["reward.tooltips.text"]`).
pub const MISSION_TURNIN_TOOLTIPS_REWARD_GEAR: &str = "[Enter] Accept    [F] Inspect";

/// PC tooltip bar on the Rewards Confirmation page when only XP/cash rewards are granted
/// (`docs/verification/MISSION_SCREEN.md`).
pub const MISSION_TURNIN_TOOLTIPS_REWARD_ONLY: &str = "[Enter] Accept";

/// Maximum pre-warm / frame-settle ticks stepped at 30 fps when transitioning `_root` into `"intro"`
/// or `"reward"` on `UI_Mission.MissionInterface` (`UNVERIFIED` host bound).
pub const MISSION_TURNIN_PREWARM_FRAMES: u32 = 32;

/// Default settle frames after boot or state change before entering 0-AVM-churn idle caching
/// (`UNVERIFIED` host choice).
pub const MISSION_TURNIN_SETTLE_FRAMES: u8 = 4;

/// Active page phase of the real BL2 Mission Turn-In / Accept modal (`QuestAcceptGFxMovie`,
/// `UI_Mission.MissionInterface`; confirmed two-page turn-in flow in `ORACLE-LIVE-2`
/// `mission_turnin_truth.json` and `docs/verification/MISSION_SCREEN.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MissionTurnInPhase {
    #[default]
    Closed,
    /// Page 1 (`ref_mission_turnin.png`): briefing/turn-in summary, level/difficulty bar,
    /// XP/cash/gear preview, and `[Enter] Collect Reward` / `[Enter] Accept` prompt.
    ReviewTurnIn,
    /// Page 2 (`ref_mission_turnin_reward.png`, `DisplayRewardsPage`): `"MISSION COMPLETE!"`
    /// banner, XP, cash, optional gear item card, and `[Enter] Accept` / `[F] Inspect` prompt.
    RewardsConfirm,
}

/// Optional gear/weapon reward card displayed on the `RewardsConfirm` page
/// (`ref_mission_turnin_reward.png`; host struct formatting is `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionTurnInGearReward {
    pub name: String,
    pub rarity_label: String,
    pub rarity_color_hex: String,
    pub item_type: String,
    pub manufacturer: String,
    pub level: u32,
    /// Ordered stat label/value pairs (e.g. `("Damage", "11")`, `("Accuracy", "89.3")`).
    pub stats: Vec<(String, String)>,
    pub special_text: Option<String>,
    pub sell_value: u32,
}

impl MissionTurnInGearReward {
    /// Compact one-line summary for fallback overlays and logs.
    pub fn summary_line(&self) -> String {
        let mut parts = Vec::new();
        if !self.rarity_label.trim().is_empty() {
            parts.push(self.rarity_label.trim().to_string());
        }
        if !self.name.trim().is_empty() {
            parts.push(self.name.trim().to_string());
        }
        let mut head = parts.join(" ");
        if !self.manufacturer.trim().is_empty() {
            if !head.is_empty() {
                head.push_str(" - ");
            }
            head.push_str(self.manufacturer.trim());
        }
        if self.level > 0 {
            head.push_str(&format!(" (Lv {})", self.level));
        }
        head
    }
}

/// Snapshot of the mission currently shown in the BL2 Turn-In / Accept modal screen
/// (`QuestAcceptGFxMovie` / `UI_Mission.MissionInterface`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionTurnInView {
    pub title: String,
    pub is_story: bool,
    pub level: u32,
    /// Difficulty token (`"trivial"`, `"normal"`, `"tough"`, `"hard"`, `"impossible"`).
    pub difficulty: String,
    /// Short top objective summary line (shown in white at top of `missions.description`).
    pub summary: String,
    /// Body briefing or turn-in prose (shown in muted `#8B8B8B` per `ORACLE-LIVE-2`).
    pub description: String,
    /// Turn-in giver display label (e.g. `"Cabinet"` or NPC name; omitted when empty).
    pub turn_in_giver: String,
    pub xp_reward: u32,
    pub cash_reward: u32,
    pub gear_reward: Option<MissionTurnInGearReward>,
    /// `true` when offering a new mission to accept (`header = "new"`, single-step confirm);
    /// `false` when turning in a completed mission (`header = "turnin"`, two-page confirm -> rewards).
    pub is_accept_vs_turnin: bool,
}

impl Default for MissionTurnInView {
    fn default() -> Self {
        Self {
            title: String::new(),
            is_story: false,
            level: 1,
            difficulty: "normal".to_string(),
            summary: String::new(),
            description: String::new(),
            turn_in_giver: String::new(),
            xp_reward: 0,
            cash_reward: 0,
            gear_reward: None,
            is_accept_vs_turnin: false,
        }
    }
}

impl MissionTurnInView {
    /// Normalized Scaleform difficulty frame label passed to `_root.SetLevelAndDifficulty`
    /// (`"trivial"`, `"normal"`, `"tough"`, `"hard"`, `"impossible"`).
    pub fn difficulty_frame(&self) -> &'static str {
        match self.difficulty.trim().to_ascii_lowercase().as_str() {
            "trivial" => "trivial",
            "tough" => "tough",
            "hard" => "hard",
            "impossible" => "impossible",
            _ => "normal",
        }
    }

    /// Header frame label for `missions.header.gotoAndStop(...)` (`"new"` vs `"turnin"`).
    pub const fn header_frame(&self) -> &'static str {
        if self.is_accept_vs_turnin {
            "new"
        } else {
            "turnin"
        }
    }

    /// Frame label for `OptionalRequired.gotoAndStop(...)` (`"required"` vs `"optional"`).
    pub const fn optional_required_frame(&self) -> &'static str {
        if self.is_story {
            "required"
        } else {
            "optional"
        }
    }

    /// Text written to `missions.OptionalRequired.textField.htmlText` (confirmed live in
    /// `ORACLE-LIVE-2` `mission_turnin_truth.json`: `"STORY MISSION"` / `"OPTIONAL MISSION"`).
    pub const fn optional_required_label(&self) -> &'static str {
        if self.is_story {
            "STORY MISSION"
        } else {
            "OPTIONAL MISSION"
        }
    }

    /// Level text passed to `_root.SetLevelAndDifficulty` (`"LEVEL: N"`, confirmed live in
    /// `ORACLE-LIVE-2` `mission_turnin_truth.json`).
    pub fn level_text(&self) -> String {
        format!("LEVEL: {}", self.level.max(1))
    }

    /// XP reward readout passed to `_root.SetRewardsXP` and `reward.xpReward.text` (`"N XP"`,
    /// confirmed live in `ORACLE-LIVE-2` `mission_turnin_truth.json`).
    pub fn xp_text(&self) -> String {
        format!("{} XP", self.xp_reward)
    }

    /// Cash reward readout (`"$N"`, confirmed live in `ref_mission_turnin_reward.png`).
    pub fn cash_text(&self) -> String {
        format!("${}", self.cash_reward)
    }

    /// Tooltip prompt line for `phase` (`ORACLE-LIVE-2` `mission_turnin_truth.json`).
    pub fn tooltips_for_phase(&self, phase: MissionTurnInPhase) -> &'static str {
        match phase {
            MissionTurnInPhase::Closed => "",
            MissionTurnInPhase::ReviewTurnIn => {
                if self.is_accept_vs_turnin {
                    MISSION_TURNIN_TOOLTIPS_ACCEPT
                } else {
                    MISSION_TURNIN_TOOLTIPS_TURNIN
                }
            }
            MissionTurnInPhase::RewardsConfirm => {
                if self.gear_reward.is_some() {
                    MISSION_TURNIN_TOOLTIPS_REWARD_GEAR
                } else {
                    MISSION_TURNIN_TOOLTIPS_REWARD_ONLY
                }
            }
        }
    }

    /// Builds the Scaleform `$WillowBody` HTML written to `missions.description.htmlText`,
    /// matching the live `ORACLE-LIVE-2` structure: white summary, muted `#8B8B8B` body, and
    /// white `Turn In: <giver>` footer when non-empty.
    pub fn description_html(&self) -> String {
        let mut blocks = Vec::new();
        let summary = self.summary.trim();
        if !summary.is_empty() {
            blocks.push(escape_flash_html(summary));
        }
        let body = self.description.trim();
        if !body.is_empty() {
            blocks.push(format!(
                "<font color=\"#8B8B8B\">{}</font>",
                escape_flash_html(body)
            ));
        }
        let giver = self.turn_in_giver.trim();
        if !giver.is_empty() {
            blocks.push(format!("Turn In: {}", escape_flash_html(giver)));
        }
        blocks.join("\n\n")
    }
}

/// High-level action emitted by [`MissionTurnInState`] key/input handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MissionTurnInAction {
    #[default]
    None,
    /// Player confirmed on `ReviewTurnIn` (turn-in mode): advanced to `RewardsConfirm` page.
    AdvanceToRewards,
    /// Player accepted the offered mission (accept mode) or accepted the rewards on `RewardsConfirm`:
    /// modal is now `Closed` and host should commit mission accept/completion + grant rewards.
    AcceptAndComplete,
    /// Player cancelled out of `ReviewTurnIn` via `[Escape]`: modal is now `Closed` with no state commit.
    Cancel,
    /// Player pressed `[F] Inspect` on `RewardsConfirm` when a gear reward is present.
    InspectReward,
}

/// Clean non-Ruffle fallback overlay snapshot describing the active Mission Turn-In / Accept page
/// when the cooked SWF movie is unavailable (`UNVERIFIED` host fallback layout).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionTurnInFallbackOverlay {
    pub phase: MissionTurnInPhase,
    pub header: String,
    pub title: String,
    pub badge: String,
    pub level_line: String,
    pub difficulty_line: String,
    pub body_lines: Vec<String>,
    pub turn_in_line: Option<String>,
    pub xp_text: Option<String>,
    pub cash_text: Option<String>,
    pub gear_summary: Option<String>,
    pub gear_stats: Vec<String>,
    pub tooltips: String,
}

/// Deterministic state machine for Borderlands 2's Mission Turn-In / Accept modal screen
/// (`QuestAcceptGFxMovie`, `UI_Mission.MissionInterface`).
///
/// Key semantics confirmed live in `ORACLE-LIVE-2` (`mission_turnin_truth.json`) and
/// `docs/verification/MISSION_SCREEN.md`:
/// - `open_turn_in` enters `ReviewTurnIn`; `on_confirm` advances to `RewardsConfirm`
///   (`MissionTurnInAction::AdvanceToRewards`); a second `on_confirm` closes the modal with
///   `MissionTurnInAction::AcceptAndComplete`.
/// - `on_cancel` closes `ReviewTurnIn` with `MissionTurnInAction::Cancel`, and is a **no-op**
///   (`MissionTurnInAction::None`) on `RewardsConfirm` (Escape never skips an awarded reward).
/// - `open_accept` enters `ReviewTurnIn` with `is_accept_vs_turnin = true`; `on_confirm` closes
///   immediately with `MissionTurnInAction::AcceptAndComplete`.
#[derive(Debug, Clone, Default)]
pub struct MissionTurnInState {
    phase: MissionTurnInPhase,
    view: Option<MissionTurnInView>,
    scroll_line: i32,
    inspecting_reward: bool,
    revision: u64,
}

impl MissionTurnInState {
    pub const fn new() -> Self {
        Self {
            phase: MissionTurnInPhase::Closed,
            view: None,
            scroll_line: 0,
            inspecting_reward: false,
            revision: 0,
        }
    }

    pub const fn phase(&self) -> MissionTurnInPhase {
        self.phase
    }

    pub fn view(&self) -> Option<&MissionTurnInView> {
        self.view.as_ref()
    }

    pub const fn is_open(&self) -> bool {
        !matches!(self.phase, MissionTurnInPhase::Closed)
    }

    pub const fn scroll_line(&self) -> i32 {
        self.scroll_line
    }

    pub const fn is_inspecting_reward(&self) -> bool {
        self.inspecting_reward
    }

    /// Monotonically incremented whenever visible modal state changes (used by
    /// [`Bl2MissionTurnInDriver`] for 0-AVM-churn dirty caching).
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Opens the modal on Page 1 (`ReviewTurnIn`) in mission turn-in mode (`[Enter] Collect Reward`).
    pub fn open_turn_in(&mut self, mut view: MissionTurnInView) {
        view.is_accept_vs_turnin = false;
        self.phase = MissionTurnInPhase::ReviewTurnIn;
        self.view = Some(view);
        self.scroll_line = 0;
        self.inspecting_reward = false;
        self.bump_revision();
    }

    /// Opens the modal on Page 1 (`ReviewTurnIn`) in mission offer/accept mode (`[Enter] Accept`).
    pub fn open_accept(&mut self, mut view: MissionTurnInView) {
        view.is_accept_vs_turnin = true;
        self.phase = MissionTurnInPhase::ReviewTurnIn;
        self.view = Some(view);
        self.scroll_line = 0;
        self.inspecting_reward = false;
        self.bump_revision();
    }

    /// Forces the modal closed immediately (e.g. player death or map transition).
    pub fn close(&mut self) {
        if self.phase != MissionTurnInPhase::Closed || self.view.is_some() {
            self.phase = MissionTurnInPhase::Closed;
            self.view = None;
            self.scroll_line = 0;
            self.inspecting_reward = false;
            self.bump_revision();
        }
    }

    /// Handles `[Enter]` confirmation according to the current [`MissionTurnInPhase`].
    /// Defensively closes the modal if `view` is unexpectedly absent so it can never deadlock.
    pub fn on_confirm(&mut self) -> MissionTurnInAction {
        match self.phase {
            MissionTurnInPhase::Closed => MissionTurnInAction::None,
            MissionTurnInPhase::ReviewTurnIn => {
                let Some(view) = self.view.as_ref() else {
                    self.close();
                    return MissionTurnInAction::Cancel;
                };
                let is_accept = view.is_accept_vs_turnin;
                if is_accept {
                    self.phase = MissionTurnInPhase::Closed;
                    self.view = None;
                    self.scroll_line = 0;
                    self.inspecting_reward = false;
                    self.bump_revision();
                    MissionTurnInAction::AcceptAndComplete
                } else {
                    self.phase = MissionTurnInPhase::RewardsConfirm;
                    self.scroll_line = 0;
                    self.inspecting_reward = false;
                    self.bump_revision();
                    MissionTurnInAction::AdvanceToRewards
                }
            }
            MissionTurnInPhase::RewardsConfirm => {
                self.phase = MissionTurnInPhase::Closed;
                self.view = None;
                self.scroll_line = 0;
                self.inspecting_reward = false;
                self.bump_revision();
                MissionTurnInAction::AcceptAndComplete
            }
        }
    }

    /// Handles `[E]` / use-key confirmation on the mission modal (delegating cleanly to
    /// [`Self::on_confirm`] so cabinet/NPC turn-in modals confirm reliably via `E` or `Enter`;
    /// **UNVERIFIED** live without Better UI Controls).
    pub fn on_use_key(&mut self) -> MissionTurnInAction {
        self.on_confirm()
    }

    /// Handles a mouse click in `1280x720` stage coordinates on the mission turn-in / accept modal
    /// (`pcCloseButton` `[X]` cancels on Page 1; clicking the confirm/collect footer or card
    /// advances/accepts; clicking `[F] Inspect` on Page 2 toggles gear inspection; non-finite
    /// coordinates are ignored cleanly; **UNVERIFIED** host hit rectangles).
    pub fn on_click_stage(&mut self, stage_x: f64, stage_y: f64) -> MissionTurnInAction {
        if !stage_x.is_finite() || !stage_y.is_finite() || self.phase == MissionTurnInPhase::Closed
        {
            return MissionTurnInAction::None;
        }
        match self.phase {
            MissionTurnInPhase::Closed => MissionTurnInAction::None,
            MissionTurnInPhase::ReviewTurnIn => {
                // `missions.pcCloseButton` `[X]` sits at the top-right corner of the single-mission
                // panel (`ref_mission_turnin.png`: x ~ 655..695, y ~ 125..165 on 1280x720 stage).
                if (648.0..=704.0).contains(&stage_x) && (120.0..=172.0).contains(&stage_y) {
                    return self.on_cancel();
                }
                // `[Escape] Exit` footer prompt band (`ref_mission_turnin.png`: x ~ 365..475, y ~ 600..640).
                if (365.0..=478.0).contains(&stage_x) && (596.0..=644.0).contains(&stage_y) {
                    return self.on_cancel();
                }
                // `[Enter] Collect Reward` / `[Enter] Accept` footer prompt or panel confirm region.
                if (175.0..=364.0).contains(&stage_x) && (596.0..=644.0).contains(&stage_y) {
                    return self.on_confirm();
                }
                MissionTurnInAction::None
            }
            MissionTurnInPhase::RewardsConfirm => {
                // `[F] Inspect` footer prompt (`ref_mission_turnin_reward.png`: x ~ 410..520, y ~ 544..584).
                if (410.0..=524.0).contains(&stage_x) && (540.0..=588.0).contains(&stage_y) {
                    return self.on_inspect();
                }
                // `[Enter] Accept` footer prompt or reward panel confirmation click.
                if (270.0..=409.0).contains(&stage_x) && (540.0..=588.0).contains(&stage_y)
                    || (240.0..=780.0).contains(&stage_x) && (220.0..=525.0).contains(&stage_y)
                {
                    return self.on_confirm();
                }
                MissionTurnInAction::None
            }
        }
    }

    /// Handles `[Escape]` cancellation. Closes `ReviewTurnIn` with [`MissionTurnInAction::Cancel`];
    /// strictly ignored (`MissionTurnInAction::None`) on `RewardsConfirm` (confirmed live in
    /// `docs/verification/MISSION_SCREEN.md`), unless `view` is missing (defensive anti-deadlock).
    pub fn on_cancel(&mut self) -> MissionTurnInAction {
        match self.phase {
            MissionTurnInPhase::Closed => MissionTurnInAction::None,
            MissionTurnInPhase::ReviewTurnIn => {
                self.phase = MissionTurnInPhase::Closed;
                self.view = None;
                self.scroll_line = 0;
                self.inspecting_reward = false;
                self.bump_revision();
                MissionTurnInAction::Cancel
            }
            MissionTurnInPhase::RewardsConfirm => {
                if self.view.is_none() {
                    self.close();
                    MissionTurnInAction::Cancel
                } else {
                    MissionTurnInAction::None
                }
            }
        }
    }

    /// Handles `[F] Inspect` on `RewardsConfirm` when a gear reward is present.
    pub fn on_inspect(&mut self) -> MissionTurnInAction {
        if self.phase == MissionTurnInPhase::RewardsConfirm
            && self
                .view
                .as_ref()
                .is_some_and(|v| v.gear_reward.is_some())
        {
            self.inspecting_reward = !self.inspecting_reward;
            self.bump_revision();
            MissionTurnInAction::InspectReward
        } else {
            MissionTurnInAction::None
        }
    }

    /// Handles `[Page Up]` / `[Page Down]` description scrolling on `ReviewTurnIn`. Returns `true`
    /// only when the clamped scroll offset actually changed.
    pub fn on_scroll(&mut self, delta: i32) -> bool {
        if self.phase != MissionTurnInPhase::ReviewTurnIn || delta == 0 {
            return false;
        }
        let next = self.scroll_line.saturating_add(delta).max(0);
        if next == self.scroll_line {
            return false;
        }
        self.scroll_line = next;
        self.bump_revision();
        true
    }

    /// Produces a clean structured fallback overlay description for hosts running without Ruffle.
    pub fn fallback_overlay(&self) -> Option<MissionTurnInFallbackOverlay> {
        if self.phase == MissionTurnInPhase::Closed {
            return None;
        }
        let view = self.view.as_ref()?;
        let bounds = MissionTextBounds::default();
        let mut body_lines = Vec::new();
        if !view.summary.trim().is_empty() {
            body_lines.extend(wrap_mission_text_words(&view.summary, bounds.max_chars_per_line()));
        }
        if !view.description.trim().is_empty() {
            body_lines.extend(wrap_mission_text_words(
                &view.description,
                bounds.max_chars_per_line(),
            ));
        }
        let turn_in_line = (!view.turn_in_giver.trim().is_empty())
            .then(|| format!("Turn In: {}", view.turn_in_giver.trim()));
        let (gear_summary, gear_stats) = match view.gear_reward.as_ref() {
            Some(gear) => (
                Some(gear.summary_line()),
                gear.stats
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect(),
            ),
            None => (None, Vec::new()),
        };
        let header = match self.phase {
            MissionTurnInPhase::Closed => String::new(),
            MissionTurnInPhase::ReviewTurnIn => {
                if view.is_accept_vs_turnin {
                    "MISSION OFFER".to_string()
                } else {
                    "MISSION TURN IN".to_string()
                }
            }
            MissionTurnInPhase::RewardsConfirm => "MISSION COMPLETE!".to_string(),
        };
        Some(MissionTurnInFallbackOverlay {
            phase: self.phase,
            header,
            title: view.title.clone(),
            badge: view.optional_required_label().to_string(),
            level_line: view.level_text(),
            difficulty_line: format!("DIFFICULTY: {}", view.difficulty_frame().to_ascii_uppercase()),
            body_lines,
            turn_in_line,
            xp_text: (view.xp_reward > 0).then(|| view.xp_text()),
            cash_text: (view.cash_reward > 0).then(|| view.cash_text()),
            gear_summary,
            gear_stats,
            tooltips: view.tooltips_for_phase(self.phase).to_string(),
        })
    }
}

/// Converted in-memory SWF bundle for Borderlands 2's real `UI_Mission.MissionInterface` modal
/// screen and its imported `SharedWillowMission` / shared component / font libraries.
#[derive(Debug, Clone)]
pub struct MissionTurnInSwfBundle {
    pub mission_swf: Vec<u8>,
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    pub imported_movies: Vec<String>,
}

/// Resolves `CookedPCConsole` from either a Borderlands 2 game root or a `CookedPCConsole` path.
fn resolve_cooked_dir_for_mission_interface(game_root_or_cooked: &Path) -> Result<std::path::PathBuf, SwfMovieError> {
    if ow_core::install::resolve(game_root_or_cooked, "Startup.upk")
        .ok()
        .flatten()
        .is_some()
    {
        return Ok(game_root_or_cooked.to_path_buf());
    }
    let cooked = ow_core::install::cooked_or_join(game_root_or_cooked)?;
    Ok(cooked)
}

/// Loads and converts Borderlands 2's real cooked `UI_Mission.MissionInterface` modal movie and its
/// imported `SharedWillowMission.SharedWillowMission` reward library (plus `UI_FontsEn.FontsEn` and
/// optional shared UI component libraries) directly from the player's installed packages.
///
/// Applies [`defer_library_imports`] to single-frame imported libraries (notably
/// `SharedWillowMission/SharedWillowMission.swf`) so Ruffle 0.7.1 instantiates `reward` reliably
/// (`docs/verification/MISSION_SCREEN.md`).
///
/// **Status (`AGENTS.md` rule 7):** Scaleform-to-SWF conversion rules remain **UNVERIFIED** in the
/// running game.
pub fn prepare_mission_turnin_swf_bundle(
    game_root_or_cooked: &Path,
) -> Result<MissionTurnInSwfBundle, SwfMovieError> {
    let cooked = resolve_cooked_dir_for_mission_interface(game_root_or_cooked)?;
    let startup_path = ow_core::install::resolve_or_join(&cooked, "Startup.upk")?;
    let startup = Package::load(&startup_path)?;

    let loc_dir = cooked
        .parent()
        .and_then(|parent| {
            ow_core::install::resolve(parent, "Localization/INT")
                .ok()
                .flatten()
        })
        .filter(|dir| dir.is_dir());
    let localization = match loc_dir.as_deref() {
        Some(dir) => load_localization(dir).ok(),
        None => None,
    };

    // 1. Shared font library (`UI_FontsEn.FontsEn` in `Startup.upk`).
    let fonts_swf = convert_package_movie(&startup, "UI_FontsEn.FontsEn", &cooked, None, None)?;
    let exported_fonts = extract_exported_fonts(&fonts_swf.bytes)?;
    let mut font_libs: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    font_libs.insert(FONT_LIBRARY_NAME.to_string(), exported_fonts);

    let mut virtual_assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut imported_movies: Vec<String> = Vec::new();
    virtual_assets.insert(FONT_LIBRARY_NAME.to_string(), fonts_swf.bytes.clone());
    for folder in [
        "UI_Mission",
        "SharedWillowMission",
        "SharedWillowComponents",
        "SharedComponents",
        "SharedWillowInventory",
    ] {
        virtual_assets.insert(
            format!("{folder}/{FONT_LIBRARY_NAME}"),
            fonts_swf.bytes.clone(),
        );
    }

    let defer_if_single_frame = |bytes: Vec<u8>| -> Vec<u8> {
        match defer_library_imports(&bytes) {
            Ok((deferred, _)) => deferred,
            Err(_) => bytes,
        }
    };

    // 2. Optional shared component libraries from `WillowGame.upk` (when installed).
    if let Ok(Some(willow_path)) = ow_core::install::resolve(&cooked, "WillowGame.upk")
        && let Ok(willow) = Package::load(&willow_path)
    {
        for &(export_path, vpath) in &[
            (
                "SharedWillowComponents.SharedWillowComponents",
                "SharedWillowComponents/SharedWillowComponents.swf",
            ),
            (
                "SharedComponents.ConsoleComponents",
                "SharedComponents/ConsoleComponents.swf",
            ),
        ] {
            if let Ok(converted) = convert_package_movie(
                &willow,
                export_path,
                &cooked,
                localization.as_ref(),
                Some(&font_libs),
            ) {
                virtual_assets.insert(vpath.to_string(), defer_if_single_frame(converted.bytes));
                imported_movies.push(vpath.to_string());
            }
        }
    }

    // 3. Optional `SharedWillowInventory` from `Startup.upk` (imported by `SharedWillowMission` for item cards).
    if find_swf_movie(&startup, "SharedWillowInventory.SharedWillowInventory")
        .ok()
        .flatten()
        .is_some()
        && let Ok(converted) = convert_package_movie(
            &startup,
            "SharedWillowInventory.SharedWillowInventory",
            &cooked,
            localization.as_ref(),
            Some(&font_libs),
        )
    {
        virtual_assets.insert(
            "SharedWillowInventory/SharedWillowInventory.swf".to_string(),
            defer_if_single_frame(converted.bytes),
        );
        imported_movies.push("SharedWillowInventory/SharedWillowInventory.swf".to_string());
    }

    // 4. Required `SharedWillowMission.SharedWillowMission` reward library (deferred for Ruffle 0.7.1).
    let shared_mission = convert_package_movie(
        &startup,
        SHARED_WILLOW_MISSION_PATH,
        &cooked,
        localization.as_ref(),
        Some(&font_libs),
    )?;
    virtual_assets.insert(
        SHARED_WILLOW_MISSION_VIRTUAL_PATH.to_string(),
        defer_if_single_frame(shared_mission.bytes),
    );
    imported_movies.push(SHARED_WILLOW_MISSION_VIRTUAL_PATH.to_string());

    // 5. Required `UI_Mission.MissionInterface` (from `Startup.upk`, fallback `Glacial_P.upk`).
    let mission_swf = if find_swf_movie(&startup, MISSION_INTERFACE_MOVIE_PATH)?
        .is_some()
    {
        convert_package_movie(
            &startup,
            MISSION_INTERFACE_MOVIE_PATH,
            &cooked,
            localization.as_ref(),
            Some(&font_libs),
        )?
    } else {
        let glacial_path = ow_core::install::resolve_or_join(&cooked, "Glacial_P.upk")?;
        let glacial = Package::load(&glacial_path)?;
        convert_package_movie(
            &glacial,
            MISSION_INTERFACE_MOVIE_PATH,
            &cooked,
            localization.as_ref(),
            Some(&font_libs),
        )?
    };

    if let Ok(urls) = list_swf_import_urls(&mission_swf.bytes) {
        for url in urls {
            if !imported_movies.contains(&url) {
                imported_movies.push(url);
            }
        }
    }

    virtual_assets.insert(
        MISSION_INTERFACE_VIRTUAL_PATH.to_string(),
        mission_swf.bytes.clone(),
    );

    Ok(MissionTurnInSwfBundle {
        mission_swf: mission_swf.bytes,
        virtual_assets,
        imported_movies,
    })
}

/// Diagnostic boot snapshot returned by [`Bl2MissionTurnInDriver::boot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MissionTurnInBootReport {
    pub root_frame: i32,
    pub has_missions: bool,
    pub has_header: bool,
    pub has_description: bool,
    pub has_tooltips: bool,
    pub has_reward: bool,
}

impl MissionTurnInBootReport {
    /// True when any critical turn-in clip required for non-blank rendering is absent.
    pub const fn has_missing_critical_clips(&self) -> bool {
        !self.has_missions || !self.has_header || !self.has_description
    }

    /// Names of missing expected Scaleform clips discovered during boot.
    pub fn missing_clip_names(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if !self.has_missions {
            missing.push("missions");
        }
        if !self.has_header {
            missing.push("missions.header");
        }
        if !self.has_description {
            missing.push("missions.description");
        }
        if !self.has_tooltips {
            missing.push("missions.tooltips");
        }
        if !self.has_reward {
            missing.push("reward");
        }
        missing
    }

    /// Human-readable diagnostic summary describing missing clips or `"ok"` when complete.
    pub fn fallback_summary(&self) -> String {
        let missing = self.missing_clip_names();
        if missing.is_empty() {
            "ok".to_string()
        } else {
            format!("missing clips: {}", missing.join(", "))
        }
    }
}

/// Real BL2 `UI_Mission.MissionInterface` (`QuestAcceptGFxMovie`) Ruffle driver with 0-AVM-churn
/// dirty caching and automatic [`MissionTurnInFallbackOverlay`] caching.
///
/// Mirrors the live `ORACLE-LIVE-2` (`mission_turnin_truth.json`) write sequence for both pages:
/// - **Page 1 (`ReviewTurnIn` / `"intro"`):** `missions.header` (`"turnin"` / `"new"`),
///   `missions.header.description.text`, `missions.OptionalRequired` + `textField.htmlText`,
///   `SetLevelAndDifficulty`, `SetRewardsTotalCredits`, `SetRewardsXP`, `missions.description.htmlText`,
///   `missions.reward_weap._visible`, `missions.selections._visible = false`, `missions._y = 280.8`,
///   `missions.pcCloseButton._visible = true`, `missions.pcCloseButton._y = -136.1`, and `missions.tooltips`.
/// - **Page 2 (`RewardsConfirm` / `"reward"`):** `reward.SetNumItemChoices`,
///   `reward.rewardsHeader.text = "MISSION COMPLETE!"`, `reward.missionTitle.text`,
///   `reward.rewards.text = "REWARDS"`, `reward.xpReward.text`, `reward.credits._visible`,
///   `reward.cashHeader._visible`, `SetRewardsTotalCredits`, `reward.OptionalRequired`,
///   `reward.norewardtext._visible = false`, and `reward.tooltips`.
pub struct Bl2MissionTurnInDriver {
    movie: MovieHandle,
    booted: bool,
    synced_revision: Option<u64>,
    synced_phase: MissionTurnInPhase,
    applied_scroll: i32,
    settle_frames_remaining: u8,
    avm_calls_total: u64,
    last_fallback: Option<MissionTurnInFallbackOverlay>,
}

impl Bl2MissionTurnInDriver {
    pub const fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            synced_revision: None,
            synced_phase: MissionTurnInPhase::Closed,
            applied_scroll: 0,
            settle_frames_remaining: 0,
            avm_calls_total: 0,
            last_fallback: None,
        }
    }

    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    pub const fn synced_phase(&self) -> MissionTurnInPhase {
        self.synced_phase
    }

    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Most recent structured fallback overlay description (for non-Ruffle renderers or HUD fallback).
    pub fn fallback_overlay(&self) -> Option<&MissionTurnInFallbackOverlay> {
        self.last_fallback.as_ref()
    }

    /// Pre-warms `UI_Mission.MissionInterface` until `_root` settles on a frame and probes the
    /// core `missions` / `reward` display clips.
    pub fn boot<P: MoviePlayer>(
        &mut self,
        player: &mut P,
    ) -> Result<MissionTurnInBootReport, MovieError> {
        let mut last_frame = -1i32;
        let mut stable = 0u32;
        for _ in 0..MISSION_TURNIN_PREWARM_FRAMES {
            let _ = player.advance(self.movie, 1.0 / 30.0)?;
            let frame = self.read_root_frame(player)?;
            if frame > 0 && frame == last_frame {
                stable += 1;
                if stable >= 2 {
                    break;
                }
            } else {
                stable = 0;
                last_frame = frame;
            }
        }
        if self.clip_exists(player, "missions")? {
            self.finish_clip_tween(
                player,
                "missions",
                MISSION_TURNIN_MISSIONS_X,
                MISSION_TURNIN_SINGLE_MISSION_Y,
            );
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        let report = self.probe_clips(player)?;
        self.booted = true;
        self.settle_frames_remaining = MISSION_TURNIN_SETTLE_FRAMES;
        Ok(report)
    }

    /// Cancels `gfx.motion.Tween.tweenFrom` intro animations (`_alpha: 0`, `_xscale: 2`,
    /// `_yscale: 2`, `_x: 933/833`) that otherwise stall under fast wall-clock host ticks or
    /// self-poison when Frame 2 (`"intro"`) is re-entered mid-tween, and restores authored
    /// full-opacity/full-scale geometry.
    fn finish_clip_tween<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        clip: &str,
        authored_x: f64,
        authored_y: f64,
    ) {
        let _ = self.invoke_method(player, Some(clip), "tweenEnd", &[AsValue::Bool(true)]);
        let _ = self.set_var(player, &format!("{clip}._alpha"), AsValue::Number(100.0));
        let _ = self.set_var(player, &format!("{clip}._xscale"), AsValue::Number(100.0));
        let _ = self.set_var(player, &format!("{clip}._yscale"), AsValue::Number(100.0));
        let _ = self.set_var(player, &format!("{clip}._x"), AsValue::Number(authored_x));
        let _ = self.set_var(player, &format!("{clip}._y"), AsValue::Number(authored_y));
    }

    /// Advances the movie by `delta_seconds` and diff-syncs `state` (0 AVM1 calls when settled and
    /// `state.revision()` is unchanged).
    pub fn tick<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        state: &MissionTurnInState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let state_changed =
            self.synced_revision != Some(state.revision()) || self.synced_phase != state.phase();
        if self.booted && !state_changed && self.settle_frames_remaining == 0 {
            return Ok(true);
        }
        let _ = player.advance(self.movie, delta_seconds)?;
        self.sync(player, state)
    }

    /// Diff-syncs `state` into the loaded `UI_Mission.MissionInterface` movie.
    ///
    /// Issues **0 AVM1 calls** once booted, settled (`settle_frames_remaining == 0`), and neither
    /// `state.revision()` nor `state.phase()` has changed since the last sync.
    pub fn sync<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        state: &MissionTurnInState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            let _ = self.boot(player)?;
        }
        let state_changed =
            self.synced_revision != Some(state.revision()) || self.synced_phase != state.phase();
        if !state_changed {
            if self.settle_frames_remaining > 0 {
                self.settle_frames_remaining -= 1;
            }
            return Ok(true);
        }

        self.last_fallback = state.fallback_overlay();

        match state.phase() {
            MissionTurnInPhase::Closed => {
                let _ = self.set_var(player, "_root._visible", AsValue::Bool(false));
                self.hide_clip_if_exists(player, "missions");
                self.hide_clip_if_exists(player, "reward");
                self.applied_scroll = 0;
            }
            MissionTurnInPhase::ReviewTurnIn => {
                let Some(view) = state.view() else {
                    let _ = self.set_var(player, "_root._visible", AsValue::Bool(false));
                    self.hide_clip_if_exists(player, "missions");
                    self.hide_clip_if_exists(player, "reward");
                    self.applied_scroll = 0;
                    return Ok(false);
                };
                let phase_changed = self.synced_phase != MissionTurnInPhase::ReviewTurnIn;
                let has_missions_header = self.clip_exists(player, "missions.header")?;
                let on_missions_frame = self.read_root_frame(player).unwrap_or(-1) == 6;
                if (phase_changed && !(has_missions_header && on_missions_frame))
                    || !has_missions_header
                {
                    if self.clip_exists(player, "missions").unwrap_or(false) {
                        self.finish_clip_tween(
                            player,
                            "missions",
                            MISSION_TURNIN_MISSIONS_X,
                            MISSION_TURNIN_SINGLE_MISSION_Y,
                        );
                    }
                    self.goto_and_play_settled(player, "intro", "missions.header")?;
                }
                self.apply_review_page(player, view, state.scroll_line())?;
                // Advance enough SWF frames for `rewards_credits` slot-machine digits to settle cleanly.
                for _ in 0..16 {
                    let _ = player.advance(self.movie, 1.0 / 24.0)?;
                }
                self.applied_scroll = state.scroll_line();
            }
            MissionTurnInPhase::RewardsConfirm => {
                let Some(view) = state.view() else {
                    let _ = self.set_var(player, "_root._visible", AsValue::Bool(false));
                    self.hide_clip_if_exists(player, "missions");
                    self.hide_clip_if_exists(player, "reward");
                    self.applied_scroll = 0;
                    return Ok(false);
                };
                let phase_changed = self.synced_phase != MissionTurnInPhase::RewardsConfirm;
                if phase_changed || !self.clip_exists(player, "reward")? {
                    if self.clip_exists(player, "reward").unwrap_or(false) {
                        self.finish_clip_tween(
                            player,
                            "reward",
                            MISSION_TURNIN_REWARD_X,
                            MISSION_TURNIN_REWARD_Y,
                        );
                    }
                    self.goto_and_play_settled(player, "reward", "reward")?;
                }
                self.apply_rewards_page(player, view)?;
                for _ in 0..16 {
                    let _ = player.advance(self.movie, 1.0 / 24.0)?;
                }
                self.applied_scroll = 0;
            }
        }

        self.synced_revision = Some(state.revision());
        self.synced_phase = state.phase();
        self.settle_frames_remaining = MISSION_TURNIN_SETTLE_FRAMES;
        Ok(true)
    }

    fn goto_and_play_settled<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        label: &str,
        wait_clip: &str,
    ) -> Result<(), MovieError> {
        let _ = self.invoke_method(
            player,
            None,
            "gotoAndPlay",
            &[AsValue::String(label.to_string())],
        );
        let mut last_frame = -1i32;
        let mut stable = 0u32;
        for _ in 0..MISSION_TURNIN_PREWARM_FRAMES {
            let _ = player.advance(self.movie, 1.0 / 30.0)?;
            if self.clip_exists(player, wait_clip)? {
                let frame = self.read_root_frame(player)?;
                if frame > 0 && frame == last_frame {
                    stable += 1;
                    if stable >= 2 {
                        break;
                    }
                } else {
                    stable = 0;
                    last_frame = frame;
                }
            }
        }
        Ok(())
    }

    /// Hides a root child clip ONLY if it is currently instantiated as a live `MovieClip`
    /// (`<clip>._name` is defined). Setting `<clip>._visible` on an uninstantiated timeline clip
    /// causes AVM1/Ruffle to auto-create a plain `{ _visible: false }` object on `_root`, which
    /// permanently shadows the real imported `MovieClip` (`reward` on Frame 14 or `missions` on
    /// Frame 6) on subsequent frame transitions.
    fn hide_clip_if_exists<P: MoviePlayer>(&mut self, player: &mut P, clip: &str) {
        if self.clip_exists(player, clip).unwrap_or(false) {
            let _ = self.set_var(player, &format!("{clip}._visible"), AsValue::Bool(false));
        }
    }

    fn apply_review_page<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        view: &MissionTurnInView,
        scroll_line: i32,
    ) -> Result<(), MovieError> {
        let _ = self.set_var(player, "_root._visible", AsValue::Bool(true));
        self.hide_clip_if_exists(player, "reward");
        self.finish_clip_tween(
            player,
            "missions",
            MISSION_TURNIN_MISSIONS_X,
            MISSION_TURNIN_SINGLE_MISSION_Y,
        );
        let _ = self.set_var(player, "missions._visible", AsValue::Bool(true));
        let _ = self.set_var(player, "missions.pcCloseButton._visible", AsValue::Bool(true));
        let _ = self.set_var(player, "missions.selections._visible", AsValue::Bool(false));
        let _ = self.set_var(
            player,
            "missions.pcCloseButton._y",
            AsValue::Number(MISSION_TURNIN_CLOSE_BUTTON_Y),
        );
        let _ = self.invoke_method(
            player,
            Some("missions.header"),
            "gotoAndStop",
            &[AsValue::String(view.header_frame().to_string())],
        );
        let _ = self.set_var(
            player,
            "missions.header.description.text",
            AsValue::String(view.title.clone()),
        );
        let _ = self.invoke_method(
            player,
            Some("missions.OptionalRequired"),
            "gotoAndStop",
            &[AsValue::String(view.optional_required_frame().to_string())],
        );
        let _ = self.set_var(
            player,
            "missions.OptionalRequired.textField.html",
            AsValue::Bool(true),
        );
        let _ = self.set_var(
            player,
            "missions.OptionalRequired.textField.htmlText",
            AsValue::String(view.optional_required_label().to_string()),
        );
        let _ = self.invoke_method(
            player,
            None,
            "SetLevelAndDifficulty",
            &[
                AsValue::String(view.level_text()),
                AsValue::String(view.difficulty_frame().to_string()),
            ],
        );
        let _ = self.invoke_method(
            player,
            None,
            "SetRewardsTotalCredits",
            &[AsValue::Number(f64::from(view.cash_reward))],
        );
        let _ = self.invoke_method(
            player,
            None,
            "SetRewardsXP",
            &[AsValue::String(view.xp_text())],
        );
        let _ = self.set_var(
            player,
            "missions.rewards_xp._visible",
            AsValue::Bool(view.xp_reward > 0),
        );
        let _ = self.set_var(
            player,
            "missions.rewards_credits._visible",
            AsValue::Bool(view.cash_reward > 0),
        );
        let _ = self.set_var(
            player,
            "missions.reward_weap._visible",
            AsValue::Bool(view.gear_reward.is_some()),
        );
        if let Some(gear) = view.gear_reward.as_ref() {
            let zippy_frame = mission_reward_icon_frame(&gear.item_type);
            let _ = self.invoke_method(
                player,
                Some("missions.reward_weap"),
                "gotoAndStop",
                &[AsValue::String(zippy_frame.to_string())],
            );
        }
        let _ = self.set_var(player, "missions.reward_other._visible", AsValue::Bool(false));

        let _ = self.set_var(player, "missions.description.multiline", AsValue::Bool(true));
        let _ = self.set_var(player, "missions.description.wordWrap", AsValue::Bool(true));
        let _ = self.set_var(
            player,
            "missions.description.autoSize",
            AsValue::String("none".to_string()),
        );
        let _ = self.set_var(player, "missions.description.html", AsValue::Bool(true));
        let _ = self.set_var(
            player,
            "missions.description.htmlText",
            AsValue::String(view.description_html()),
        );
        if scroll_line > 0 || self.applied_scroll > 0 {
            let _ = self.set_var(
                player,
                "missions.description.scroll",
                AsValue::Number(f64::from(scroll_line.saturating_add(1))),
            );
        }

        let tips = view.tooltips_for_phase(MissionTurnInPhase::ReviewTurnIn);
        let _ = self.set_var(player, "missions.tooltips.wordWrap", AsValue::Bool(false));
        let _ = self.set_var(
            player,
            "missions.tooltips.autoSize",
            AsValue::String("left".to_string()),
        );
        let _ = self.set_var(player, "missions.tooltips.html", AsValue::Bool(true));
        let _ = self.set_var(
            player,
            "missions.tooltips.text",
            AsValue::String(tips.to_string()),
        );
        let _ = self.set_var(
            player,
            "missions.tooltips.htmlText",
            AsValue::String(format!(
                "<font face=\"$WillowBody\" size=\"15\" color=\"#A4E8F3\">{}</font>",
                escape_flash_html(tips)
            )),
        );
        Ok(())
    }

    fn apply_rewards_page<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        view: &MissionTurnInView,
    ) -> Result<(), MovieError> {
        let _ = self.set_var(player, "_root._visible", AsValue::Bool(true));
        self.hide_clip_if_exists(player, "missions");
        self.finish_clip_tween(
            player,
            "reward",
            MISSION_TURNIN_REWARD_X,
            MISSION_TURNIN_REWARD_Y,
        );
        let _ = self.set_var(player, "reward._visible", AsValue::Bool(true));
        let has_xp = view.xp_reward > 0;
        let has_cash = view.cash_reward > 0;
        let has_gear = view.gear_reward.is_some();
        let item_choices = if has_gear { 1.0 } else { 0.0 };
        let _ = self.invoke_method(
            player,
            Some("reward"),
            "SetNumItemChoices",
            &[AsValue::Number(item_choices)],
        );
        let _ = self.set_var(
            player,
            "reward.rewardsHeader.text",
            AsValue::String("MISSION COMPLETE!".to_string()),
        );
        let _ = self.set_var(
            player,
            "reward.missionTitle.text",
            AsValue::String(view.title.clone()),
        );
        let _ = self.set_var(
            player,
            "reward.rewards.text",
            AsValue::String("REWARDS".to_string()),
        );
        let _ = self.set_var(
            player,
            "reward.expHeader.text",
            AsValue::String("EXPERIENCE".to_string()),
        );
        let _ = self.set_var(player, "reward.expHeader._visible", AsValue::Bool(has_xp));
        let _ = self.set_var(player, "reward.xpReward._visible", AsValue::Bool(has_xp));
        let _ = self.set_var(
            player,
            "reward.xpReward.text",
            AsValue::String(view.xp_text()),
        );
        // Frame 14 of `UI_Mission.MissionInterface` binds cash on the reward page through
        // `_root.SetRewardsPageCash(CashAmount)` (calling `reward.credits.SetValue`), while
        // `_root.SetRewardsTotalCredits` is kept for Page 1 / stub parity.
        let _ = self.invoke_method(
            player,
            None,
            "SetRewardsPageCash",
            &[AsValue::Number(f64::from(view.cash_reward))],
        );
        let _ = self.invoke_method(
            player,
            None,
            "SetRewardsTotalCredits",
            &[AsValue::Number(f64::from(view.cash_reward))],
        );
        let _ = self.set_var(
            player,
            "reward.cashHeader.text",
            AsValue::String("MONEY".to_string()),
        );
        let _ = self.set_var(player, "reward.credits._visible", AsValue::Bool(has_cash));
        let _ = self.set_var(
            player,
            "reward.cashHeader._visible",
            AsValue::Bool(has_cash),
        );
        let _ = self.set_var(
            player,
            "reward.gearHeader.text",
            AsValue::String("GEAR".to_string()),
        );
        let _ = self.set_var(player, "reward.gearHeader._visible", AsValue::Bool(has_gear));

        if let Some(gear) = view.gear_reward.as_ref() {
            let _ = self.set_var(player, "reward.card1._visible", AsValue::Bool(true));
            let rarity_frame = match gear.rarity_label.trim().to_ascii_lowercase().as_str() {
                "uncommon" | "green" => "green",
                "rare" | "blue" => "blue",
                "epic" | "very rare" | "purple" => "purple",
                "legendary" | "orange" => "orange",
                "e-tech" | "etech" | "magenta" => "magenta",
                "pearlescent" | "cyan" => "cyan",
                _ => "white",
            };
            let _ = self.invoke_method(
                player,
                None,
                "SetCardFrame",
                &[
                    AsValue::Number(1.0),
                    AsValue::String(rarity_frame.to_string()),
                ],
            );
            let zippy_frame = mission_reward_icon_frame(&gear.item_type);
            let fun_stats = gear.special_text.clone().unwrap_or_default();
            let _ = self.invoke_method(
                player,
                None,
                "SetGenericInfo",
                &[
                    AsValue::Number(1.0),
                    AsValue::String(String::new()),
                    AsValue::String(gear.name.clone()),
                    AsValue::String(gear.manufacturer.clone()),
                    AsValue::Number(f64::from(gear.level.max(1))),
                    AsValue::String(zippy_frame.to_string()),
                    AsValue::String(fun_stats),
                    AsValue::Number(f64::from(gear.sell_value)),
                ],
            );
            for (stat_idx, (label, value)) in gear.stats.iter().take(5).enumerate() {
                let _ = self.invoke_method(
                    player,
                    None,
                    "SetCardUIStat",
                    &[
                        AsValue::Number(1.0),
                        AsValue::Number((stat_idx + 1) as f64),
                        AsValue::String(label.clone()),
                        AsValue::String(value.clone()),
                    ],
                );
            }
            let _ = self.invoke_method(
                player,
                None,
                "ToggleCreditsSpinner",
                &[AsValue::Number(1.0), AsValue::Bool(gear.sell_value > 0)],
            );
        } else {
            let _ = self.set_var(player, "reward.card1._visible", AsValue::Bool(false));
        }

        let _ = self.invoke_method(
            player,
            Some("reward.OptionalRequired"),
            "gotoAndStop",
            &[AsValue::String(view.optional_required_frame().to_string())],
        );
        let _ = self.set_var(
            player,
            "reward.OptionalRequired.textField.html",
            AsValue::Bool(true),
        );
        let _ = self.set_var(
            player,
            "reward.OptionalRequired.textField.htmlText",
            AsValue::String(view.optional_required_label().to_string()),
        );
        let _ = self.set_var(
            player,
            "reward.norewardtext._visible",
            AsValue::Bool(!has_xp && !has_cash && !has_gear),
        );
        let _ = self.set_var(player, "reward.reward_other._visible", AsValue::Bool(false));

        let tips = view.tooltips_for_phase(MissionTurnInPhase::RewardsConfirm);
        let _ = self.set_var(player, "reward.tooltips.wordWrap", AsValue::Bool(false));
        let _ = self.set_var(
            player,
            "reward.tooltips.autoSize",
            AsValue::String("left".to_string()),
        );
        let _ = self.set_var(player, "reward.tooltips.html", AsValue::Bool(true));
        let _ = self.set_var(
            player,
            "reward.tooltips.text",
            AsValue::String(tips.to_string()),
        );
        let _ = self.set_var(
            player,
            "reward.tooltips.htmlText",
            AsValue::String(format!(
                "<font face=\"$WillowBody\" size=\"16\" color=\"#ECAC02\">{}</font>",
                escape_flash_html(tips)
            )),
        );
        Ok(())
    }

    fn probe_clips<P: MoviePlayer>(
        &mut self,
        player: &mut P,
    ) -> Result<MissionTurnInBootReport, MovieError> {
        Ok(MissionTurnInBootReport {
            root_frame: self.read_root_frame(player)?,
            has_missions: self.clip_exists(player, "missions")?,
            has_header: self.clip_exists(player, "missions.header")?,
            has_description: self.clip_exists(player, "missions.description")?,
            has_tooltips: self.clip_exists(player, "missions.tooltips")?,
            has_reward: self.clip_exists(player, "reward")?,
        })
    }

    fn read_root_frame<P: MoviePlayer>(&mut self, player: &mut P) -> Result<i32, MovieError> {
        let val = player.get_variable(self.movie, "_root._currentframe")?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::Number(n) if n.is_finite() => ow_core::num::trunc_i32_f64(n),
            _ => -1,
        })
    }

    fn clip_exists<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        path: &str,
    ) -> Result<bool, MovieError> {
        let val = player.get_variable(self.movie, &format!("{path}._name"))?;
        self.avm_calls_total += 1;
        Ok(!matches!(val, AsValue::Undefined | AsValue::Null))
    }

    fn set_var<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        path: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, value)?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn invoke_method<P: MoviePlayer>(
        &mut self,
        player: &mut P,
        target: Option<&str>,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        let full = match target {
            Some(prefix) => format!("{prefix}.{method}"),
            None => method.to_string(),
        };
        let res = player.invoke(self.movie, &full, args)?;
        self.avm_calls_total += 1;
        Ok(res)
    }
}

// ------------------------------------------------------------------------------------------------ unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory_movie::status_tabs::{MissionEntryView, MissionObjectiveView};
    use ow_ui::movie::MovieDescriptor;

    #[test]
    fn bl2_exp_required_for_level_matches_known_levels_and_saturates_safely() {
        assert_eq!(bl2_exp_required_for_level(0), 0);
        assert_eq!(bl2_exp_required_for_level(1), 0);
        assert_eq!(bl2_exp_required_for_level(8), 20_208);
        assert_eq!(bl2_exp_required_for_level(9), 28_126);
        assert!(bl2_exp_required_for_level(80) > bl2_exp_required_for_level(9));
        // High levels must saturate cleanly to `u32::MAX` without modulo wraparound.
        assert_eq!(bl2_exp_required_for_level(1000), u32::MAX);
        assert_eq!(bl2_exp_required_for_level(u32::MAX), u32::MAX);
    }

    fn sample_bundle() -> MissionLogBundle {
        MissionLogBundle {
            presentation: ow_assets::mission_log::MissionPresentationTable::default(),
            list: ow_assets::mission_log::MissionListConfig::default(),
            difficulty: ow_assets::mission_log::MissionDifficultyThresholds::default(),
            strings: ow_assets::mission_log::MissionLogStrings::default(),
            markup: ow_assets::mission_log::MissionLogMarkup::default(),
        }
    }

    fn build_synthetic_missions_status_menu_swf() -> Vec<u8> {
        use ruffle_core::swf::{
            self, Compression, FileAttributes, Fixed8, FrameLabel, Header, Rectangle, SwfStr, Tag,
            Twips,
        };

        const OP_END: u8 = 0x00;
        const OP_STOP: u8 = 0x07;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;
        const OP_PUSH: u8 = 0x96;

        let push_str = |buf: &mut Vec<u8>, s: &str| {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let push_i32 = |buf: &mut Vec<u8>, v: i32| {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let init_child = |buf: &mut Vec<u8>, parent: &[&str], name: &str| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, name);
            push_i32(buf, 0);
            buf.push(OP_INIT_OBJECT);
            buf.push(OP_SET_MEMBER);
        };
        let set_num = |buf: &mut Vec<u8>, parent: &[&str], field: &str, val: i32| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, field);
            push_i32(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let set_str = |buf: &mut Vec<u8>, parent: &[&str], field: &str, val: &str| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, field);
            push_str(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let define_setter_fn = |buf: &mut Vec<u8>,
                                parent: &[&str],
                                method_name: &str,
                                params: &[&str],
                                store_pairs: &[(&str, &str)]| {
            let mut body = Vec::new();
            for &(dst_field, param_name) in store_pairs {
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, dst_field);
                push_str(&mut body, param_name);
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
            }
            body.push(OP_END);

            let mut header_payload = Vec::new();
            header_payload.push(0);
            header_payload.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for p in params {
                header_payload.extend_from_slice(p.as_bytes());
                header_payload.push(0);
            }
            header_payload.extend_from_slice(&(body.len() as u16).to_le_bytes());

            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method_name);
            buf.push(OP_DEFINE_FUNCTION);
            buf.extend_from_slice(&(header_payload.len() as u16).to_le_bytes());
            buf.extend_from_slice(&header_payload);
            buf.extend_from_slice(&body);
            buf.push(OP_SET_MEMBER);
        };

        let frame1_asm = vec![OP_STOP, OP_END];
        let mut ml_asm = Vec::new();
        init_child(&mut ml_asm, &[], "ring");
        init_child(&mut ml_asm, &[], "header");
        for nav in ["nav1", "nav2", "nav3", "nav4", "nav5", "pcCloseButton"] {
            init_child(&mut ml_asm, &["header"], nav);
        }
        init_child(&mut ml_asm, &[], "tooltips");
        init_child(&mut ml_asm, &["tooltips"], "tooltips");
        set_str(
            &mut ml_asm,
            &["tooltips", "tooltips"],
            "htmlText",
            "<FONT COLOR=\"#CCDDFF\" SIZE=\"14\">Hint</FONT>",
        );
        init_child(&mut ml_asm, &[], "missions");
        set_num(&mut ml_asm, &["missions"], "_totalframes", 2);
        set_num(&mut ml_asm, &["missions"], "_currentframe", 1);
        set_num(&mut ml_asm, &["missions"], "_x", 640);
        set_num(&mut ml_asm, &["missions"], "_y", 360);
        init_child(&mut ml_asm, &["missions"], "selections");
        init_child(&mut ml_asm, &["missions", "selections"], "missionHeaderText");
        init_child(&mut ml_asm, &["missions"], "missionSummary");
        init_child(&mut ml_asm, &["missions", "missionSummary"], "header");
        init_child(
            &mut ml_asm,
            &["missions", "missionSummary", "header"],
            "description",
        );
        init_child(&mut ml_asm, &["missions", "missionSummary"], "difficultybar");
        init_child(
            &mut ml_asm,
            &["missions", "missionSummary", "difficultybar"],
            "level",
        );
        init_child(
            &mut ml_asm,
            &["missions", "missionSummary", "difficultybar"],
            "difficulty",
        );
        init_child(&mut ml_asm, &["missions", "missionSummary"], "description");
        set_num(
            &mut ml_asm,
            &["missions", "missionSummary", "description"],
            "maxscroll",
            6,
        );
        set_num(
            &mut ml_asm,
            &["missions", "missionSummary", "description"],
            "scroll",
            1,
        );
        init_child(&mut ml_asm, &["missions"], "rewardPanel");
        init_child(&mut ml_asm, &["missions", "rewardPanel"], "OptionalRequired");
        init_child(
            &mut ml_asm,
            &["missions", "rewardPanel", "OptionalRequired"],
            "textField",
        );
        init_child(&mut ml_asm, &["missions", "rewardPanel"], "reward_weap");
        init_child(&mut ml_asm, &["missions"], "levelPanel");
        init_child(&mut ml_asm, &["missions", "levelPanel"], "level");
        init_child(&mut ml_asm, &["missions", "levelPanel"], "xp");

        define_setter_fn(&mut ml_asm, &[], "gotoNoMissions", &[], &[]);
        define_setter_fn(&mut ml_asm, &[], "gotoRegularMissions", &[], &[]);
        define_setter_fn(&mut ml_asm, &[], "ClearAllEntries", &["c"], &[("rec_clear", "c")]);
        define_setter_fn(
            &mut ml_asm,
            &[],
            "SetTextEntry",
            &["c", "slot", "txt", "ty"],
            &[("rec_last_slot", "slot"), ("rec_last_txt", "txt")],
        );
        define_setter_fn(
            &mut ml_asm,
            &[],
            "MoveHighlightBar",
            &["c", "slot"],
            &[("rec_hl_slot", "slot")],
        );
        define_setter_fn(&mut ml_asm, &[], "SetMoreBars", &["u", "bu", "d", "bd"], &[]);
        define_setter_fn(
            &mut ml_asm,
            &[],
            "setActiveMission",
            &["slot"],
            &[("rec_active_slot", "slot")],
        );
        define_setter_fn(
            &mut ml_asm,
            &[],
            "SetLevelAndDifficulty",
            &["lvl", "diff"],
            &[("rec_lvl", "lvl"), ("rec_diff", "diff")],
        );
        define_setter_fn(&mut ml_asm, &[], "SetPlayerLevel", &["lvl"], &[("rec_plvl", "lvl")]);
        define_setter_fn(
            &mut ml_asm,
            &[],
            "SetPlayerXP",
            &["txt", "pct"],
            &[("rec_pxp_txt", "txt"), ("rec_pxp", "pct")],
        );
        define_setter_fn(&mut ml_asm, &[], "SetRewardsTotalCredits", &["c"], &[("rec_credits", "c")]);
        define_setter_fn(&mut ml_asm, &[], "SetRewardsXP", &["s"], &[("rec_xp", "s")]);
        define_setter_fn(&mut ml_asm, &[], "SetScrollArrows", &[], &[]);

        ml_asm.push(OP_STOP);
        ml_asm.push(OP_END);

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
            num_frames: 2,
        };
        let lbl = SwfStr::from_utf8_str("missionlog");
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&frame1_asm),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: lbl,
                is_anchor: false,
            }),
            Tag::DoAction(&ml_asm),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic missionlog SWF must serialize");
        out
    }

    fn build_minimal_empty_swf(frame_count: u16) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0x00);
        body.extend_from_slice(&[0x00, 30]);
        body.extend_from_slice(&frame_count.to_le_bytes());
        if frame_count > 0 {
            body.extend_from_slice(&((1u16 << 6)).to_le_bytes());
        }
        body.extend_from_slice(&0u16.to_le_bytes());
        let total_len = (8 + body.len()) as u32;
        let mut swf = Vec::with_capacity(total_len as usize);
        swf.extend_from_slice(b"FWS");
        swf.push(8);
        swf.extend_from_slice(&total_len.to_le_bytes());
        swf.extend_from_slice(&body);
        swf
    }

    #[test]
    fn mission_log_pure_rules_rows_window_difficulty_xp_and_escaping() {
        let bundle = sample_bundle();
        let missions = vec![
            MissionRecord {
                id: "m0".to_string(),
                source_index: 0,
                name: "Synth <Active> & Go".to_string(),
                status: MissionStatus::Active,
                plot: true,
                summary: "Check <A & B>".to_string(),
                description: "Longer desc > 0".to_string(),
                turn_in_description: None,
                teaser: None,
                turn_in: String::new(),
                level: 10,
                xp: 250,
                credits: 0,
                tracked: true,
                has_sets: true,
                objectives: vec![
                    MissionObjectiveRecord {
                        text: "Collect cells".to_string(),
                        progress: 2,
                        count: 5,
                        done: false,
                        optional: false,
                    },
                    MissionObjectiveRecord {
                        text: "Bonus scan".to_string(),
                        progress: 1,
                        count: 1,
                        done: true,
                        optional: true,
                    },
                ],
            },
            MissionRecord {
                id: "m1".to_string(),
                source_index: 1,
                name: "Synth Ready".to_string(),
                status: MissionStatus::TurnIn,
                plot: false,
                summary: "Return now".to_string(),
                description: "Base".to_string(),
                turn_in_description: Some("Speak to NPC".to_string()),
                teaser: None,
                turn_in: "Guide".to_string(),
                level: 7,
                xp: 100,
                credits: 50,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            },
            MissionRecord {
                id: "m2".to_string(),
                source_index: 2,
                name: "Hidden".to_string(),
                status: MissionStatus::NotStarted,
                plot: false,
                summary: String::new(),
                description: String::new(),
                turn_in_description: None,
                teaser: None,
                turn_in: String::new(),
                level: 1,
                xp: 0,
                credits: 0,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            },
        ];

        // Region grouping (`Sanctuary` divider with TurnIn first, then Active); NotStarted is excluded.
        let rows = build_mission_rows(&missions, &bundle);
        assert_eq!(rows.len(), 3);
        assert!(matches!(rows[0], MissionRow::Category { key: "region", .. }));
        assert!(matches!(rows[1], MissionRow::Mission { source_index: 1, .. }));
        assert!(matches!(rows[2], MissionRow::Mission { source_index: 0, .. }));

        // Skipping category divider rows cleanly.
        assert_eq!(move_mission_row_selection(&rows, 1, 1), 2);
        assert_eq!(move_mission_row_selection(&rows, 2, -1), 1);
        assert_eq!(move_mission_row_selection(&rows, 1, -1), 1);

        // Window clamping keeps selected row visible.
        assert_eq!(mission_window_top(20, 12, 0, 10), 3);
        assert_eq!(mission_window_top(20, 2, 5, 10), 2);

        // Description escaping & objective formatting + deduplication when description == summary.
        let desc = mission_description_html(&missions[0], &bundle);
        assert!(desc.contains("Check &lt;A &amp; B&gt;"));
        assert!(desc.contains("Collect cells: 2/5"));
        assert!(desc.contains("Bonus scan: Done"));
        assert!(desc.contains("Longer desc &gt; 0"));

        let mut dup_mission = missions[0].clone();
        dup_mission.description = dup_mission.summary.clone();
        let dup_desc = mission_description_html(&dup_mission, &bundle);
        assert_eq!(
            dup_desc.matches("Check &lt;A &amp; B&gt;").count(),
            1,
            "duplicate summary/description must only render once: {dup_desc}"
        );

        // Verified BL2 level curve (`R(8) = 20208`, `R(9) = 28126`, `06_real_status_missions.png`).
        assert_eq!(bl2_exp_required_for_level(1), 0);
        assert_eq!(bl2_exp_required_for_level(8), 20_208);
        assert_eq!(bl2_exp_required_for_level(9), 28_126);

        // Header shows Region sort matching live BL2.
        let hdr = mission_list_header(&bundle);
        assert!(hdr.contains("MY MISSIONS"));
        assert!(hdr.contains("(Region)"));

        // XP bar math.
        let bar = mission_xp_bar(5, 150, 50, |lvl| lvl * 20);
        assert_eq!(bar.level, 7);
        assert_eq!(bar.text, "150 / 160");
        assert_eq!(bar.percent, 51);
        let maxed = mission_xp_bar(50, 9999, 50, |lvl| lvl * 20);
        assert_eq!(maxed.percent, 100);
        assert_eq!(maxed.text, "9999");

        // Header frame mapping.
        assert_eq!(mission_header_frame(MissionStatus::Active, true), "inprogressMission");
        assert_eq!(mission_header_frame(MissionStatus::Active, false), "inprogress");
        assert_eq!(mission_header_frame(MissionStatus::TurnIn, false), "turnin");
        assert_eq!(mission_header_frame(MissionStatus::Complete, false), "complete");
    }

    #[test]
    fn synthetic_missions_driver_boots_syncs_scrolls_and_diff_skips() {
        let swf = build_synthetic_missions_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .expect("load synthetic missionlog SWF");

        let mut driver = Bl2MissionsDriver::new(handle, sample_bundle());
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::MissionLog);
        tabs.set_mission_log(MissionLogTabView {
            active_mission_title: "Synth Alpha".to_string(),
            active_mission_summary: "Inspect the testing range.".to_string(),
            active_mission_level: 8,
            active_mission_reward_xp: 395,
            active_mission_reward_credits: 120,
            objectives: vec![MissionObjectiveView {
                label: "Reach the marker".to_string(),
                completed: false,
                optional: false,
                progress: Some((1, 3)),
            }],
            tracked_missions: vec![
                MissionEntryView {
                    title: "Synth Alpha".to_string(),
                    level: 8,
                    completed: false,
                    tracked: true,
                },
                MissionEntryView {
                    title: "Synth Beta".to_string(),
                    level: 10,
                    completed: false,
                    tracked: false,
                },
            ],
            player_level: 8,
            xp_percent: 45,
        });

        let mut booted = false;
        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                booted = true;
                break;
            }
        }
        assert!(booted && driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_active_slot").unwrap(),
            AsValue::Number(2.0),
            "slot 1 is category divider, slot 2 is tracked Synth Alpha"
        );
        assert_eq!(
            player.get_variable(handle, "rec_diff").unwrap(),
            AsValue::String("normal".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_xp").unwrap(),
            AsValue::String("395 XP".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_credits").unwrap(),
            AsValue::Number(120.0)
        );
        assert_eq!(
            player.get_variable(handle, "missions._xscale").unwrap(),
            AsValue::Number(MISSIONS_STAGE_SCALE_PCT)
        );
        assert_eq!(
            player.get_variable(handle, "missions._yscale").unwrap(),
            AsValue::Number(MISSIONS_STAGE_SCALE_PCT)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pxp_txt").unwrap(),
            AsValue::String("23771 / 28126".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "bMissionLogEnabled").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            mission_tooltip_bar(&sample_bundle(), true, true),
            MISSIONS_LIVE_TOOLTIP_BAR
        );

        // Settle and verify 0 AVM1 calls while idle!
        for _ in 0..usize::from(MISSIONS_SETTLE_FRAMES) + 2 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let calls_settled = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_settled,
            "idle settled missionlog frame must issue 0 AVM1 calls"
        );

        // PageDown scroll updates description.scroll cleanly without full re-render.
        assert!(tabs.scroll_mission_description(MISSION_DESC_SCROLL_STEP));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "missions.missionSummary.description.scroll")
                .unwrap(),
            AsValue::Number(4.0)
        );

        // Multi-tick scroll coalescing (e.g. two PageDown/wheel ticks in one frame) applies the sum cleanly.
        assert!(tabs.scroll_mission_description(1));
        assert!(tabs.scroll_mission_description(1));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "missions.missionSummary.description.scroll")
                .unwrap(),
            AsValue::Number(6.0),
            "two +1 scroll ticks before a single render must coalesce to +2 (4 -> 6)"
        );

        // Select second mission and track it.
        assert!(tabs.move_mission_selection(1));
        assert!(tabs.track_selected_mission());
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_active_slot").unwrap(),
            AsValue::Number(3.0)
        );

        // Verify 1-based row clip paths align with SetTextEntry's 1-based slots:
        // slot 0 = category divider -> selection1, slot 1 = first mission -> selection2, slot 2 = second -> selection3.
        assert_eq!(mission_row_clip_path("missions.selections", 0), "missions.selections.selection1");
        assert_eq!(mission_row_clip_path("missions.selections", 1), "missions.selections.selection2");
        assert_eq!(mission_row_clip_path("missions.selections", 2), "missions.selections.selection3");
    }

    #[test]
    fn missions_driver_enforces_boot_budget_on_broken_movie() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/ZeroMissions.swf",
                build_minimal_empty_swf(0),
            ))
            .expect("load empty swf");
        let mut driver = Bl2MissionsDriver::new(handle, sample_bundle());
        let tabs = StatusMenuTabState::default();
        let mut saw_err = false;
        for _ in 0..=MISSIONS_PREWARM_FRAMES + 2 {
            match driver.tick(&mut player, &tabs, 1.0 / 30.0) {
                Ok(false) => {}
                Ok(true) => panic!("0-frame SWF must not boot"),
                Err(_) => {
                    saw_err = true;
                    break;
                }
            }
        }
        assert!(saw_err, "missions driver must fail cleanly after MISSIONS_PREWARM_FRAMES");
        assert!(!driver.is_booted());
    }

    /// Real-install GPU visual proof: boots Borderlands 2's real `UI_StatusMenu.StatusMenu`
    /// `"missionlog"` frame + real `extract_mission_log_bundle(&cooked, loc_dir)` on `wgpu`,
    /// populates a synthetic mission list (AGENTS.md rule 1: no hardcoded game prose), renders
    /// `local/p1/status_tabs_proof/02_missions_log.png`, and asserts 0 `wgpu` validation errors,
    /// rich rendered pixels, and live `getBounds` hit targets.
    #[test]
    #[ignore = "reads installed Borderlands 2 packages and renders offscreen on GPU"]
    fn real_install_bl2_missions_movie_visual_proof() {
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};

        let cooked = std::env::var_os("BL2_COOKED")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("BL2 CookedPCConsole directory not found (set BL2_COOKED)");
        let loc_dir = cooked
            .parent()
            .and_then(|parent| ow_core::install::resolve(parent, "Localization/INT").ok().flatten())
            .filter(|dir| dir.is_dir());

        let status_bundle =
            ow_assets::swf_movie::convert_status_menu_bundle_with_loc(&cooked, loc_dir.as_deref())
                .expect("convert_status_menu_bundle_with_loc must succeed");
        let mission_bundle =
            ow_assets::mission_log::extract_mission_log_bundle(&cooked, loc_dir.as_deref())
                .expect("extract_mission_log_bundle must succeed");

        let rewritten = crate::ui::rewrite_swf_stage_rect(
            &status_bundle.status_menu_swf,
            crate::inventory_movie::STATUS_MENU_STAGE_WIDTH as u32,
            crate::inventory_movie::STATUS_MENU_STAGE_HEIGHT as u32,
        )
        .expect("rewrite_swf_stage_rect must succeed");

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
        })
        .expect("no GPU or fallback adapter available");

        let (device, queue) = crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host real missions visual proof"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("failed to request wgpu device");

        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut compositor = crate::ui::UiCompositor::new(&device, format);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("RuffleMoviePlayer::new_wgpu must succeed");

        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", rewritten),
                status_bundle.virtual_assets,
            )
            .expect("load StatusMenu.swf for missionlog");
        let _ = player.set_scale_mode(handle, crate::ui::UiScaleMode::ExactFit);

        let mut driver = Bl2MissionsDriver::new(handle, mission_bundle);
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::MissionLog);
        tabs.set_mission_log(MissionLogTabView {
            active_mission_title: "Sanctuary Range Check".to_string(),
            active_mission_summary: "Verify target calibration in the testing courtyard.".to_string(),
            active_mission_level: 8,
            active_mission_reward_xp: 395,
            active_mission_reward_credits: 120,
            objectives: vec![
                MissionObjectiveView {
                    label: "Visit the courtyard console".to_string(),
                    completed: true,
                    optional: false,
                    progress: Some((1, 1)),
                },
                MissionObjectiveView {
                    label: "Hit calibration targets".to_string(),
                    completed: false,
                    optional: false,
                    progress: Some((2, 5)),
                },
                MissionObjectiveView {
                    label: "Inspect optional supply crate".to_string(),
                    completed: false,
                    optional: true,
                    progress: None,
                },
            ],
            tracked_missions: vec![
                MissionEntryView {
                    title: "Sanctuary Range Check".to_string(),
                    level: 8,
                    completed: false,
                    tracked: true,
                },
                MissionEntryView {
                    title: "Courtyard Patrol".to_string(),
                    level: 9,
                    completed: false,
                    tracked: false,
                },
                MissionEntryView {
                    title: "Arrival Calibration".to_string(),
                    level: 5,
                    completed: true,
                    tracked: false,
                },
            ],
            player_level: 8,
            xp_percent: 62,
        });

        for _ in 0..MISSIONS_PREWARM_FRAMES {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() && !driver.needs_settle_frames() {
                break;
            }
        }
        assert!(driver.is_booted(), "real StatusMenu missionlog frame must boot");
        let hits = driver.hit_rects().len();
        eprintln!(
            "MISSIONS_PROOF: tilt={:?}, rows={}, hit_targets={}, avm_calls={}",
            driver.menu_tilt(),
            driver.rows().len(),
            hits,
            driver.avm_calls_total(),
        );
        assert!(hits >= 5, "expected >= 5 live hit targets, got {hits}");

        let tex = player
            .render_to_texture(handle)
            .expect("render_to_texture must succeed");
        let tex_view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let rgba = crate::anim::arms::capture_with(&device, &queue, format, (w, h), &mut |encoder, target| {
            {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("missions-proof-clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.04,
                                g: 0.07,
                                b: 0.11,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            compositor.encode_with_tilt_and_fade(
                &device,
                &queue,
                encoder,
                target,
                &tex_view,
                driver.menu_tilt(),
                false,
            );
            Ok(())
        })
        .expect("capture_with must succeed");

        let non_bg_pixels = rgba
            .chunks_exact(4)
            .filter(|px| px[0] > 70 || px[1] > 90 || px[2] > 110)
            .count();
        assert!(
            non_bg_pixels > 20_000,
            "expected rich rendered Mission Log pixels (>20000), got {non_bg_pixels}"
        );

        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let out_path = repo_root
            .join("local")
            .join("p1")
            .join("status_tabs_proof")
            .join("02_missions_log.png");
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let encoded = ow_assets::png::encode(w, h, &rgba).expect("png::encode must succeed");
        std::fs::write(&out_path, encoded).expect("write PNG must succeed");
        eprintln!("wrote {} ({non_bg_pixels} bright pixels)", out_path.display());

        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let gpu_errors = errors.lock().unwrap();
        assert!(
            gpu_errors.is_empty(),
            "expected 0 wgpu validation errors, got {:?}",
            *gpu_errors
        );
    }

    #[test]
    fn multistage_elemental_checklist_waypoint_rewards_and_nan_safe_wrapping() {
        let bundle = sample_bundle();

        // 1. 4-stage elemental firing-range trial + optional bonus objective.
        let firing_range_objectives = vec![
            MissionObjectiveRecord {
                text: "Test Fire weapon on target".to_string(),
                progress: 1,
                count: 1,
                done: true,
                optional: false,
            },
            MissionObjectiveRecord {
                text: "Test Shock weapon on shielded target".to_string(),
                progress: 1,
                count: 1,
                done: true,
                optional: false,
            },
            MissionObjectiveRecord {
                text: "Test Corrosive weapon on armored target".to_string(),
                progress: 0,
                count: 1,
                done: false,
                optional: false,
            },
            MissionObjectiveRecord {
                text: "Apply Slag and finish target".to_string(),
                progress: 0,
                count: 1,
                done: false,
                optional: false,
            },
            MissionObjectiveRecord {
                text: "Land 3 critical hits in a row".to_string(),
                progress: 2,
                count: 3,
                done: false,
                optional: true,
            },
        ];

        let mut checklist = MissionStageChecklist::from_objectives(&firing_range_objectives);
        checklist.stage_title = Some("Elemental Trials (4 Stages)".to_string());
        assert_eq!(checklist.required_progress(), (2, 4));
        assert_eq!(checklist.optional_progress(), (0, 1));
        assert!(!checklist.all_required_done());
        assert_eq!(checklist.items[0].element, MissionElementalTag::Incendiary);
        assert_eq!(checklist.items[1].element, MissionElementalTag::Shock);
        assert_eq!(checklist.items[2].element, MissionElementalTag::Corrosive);
        assert_eq!(checklist.items[3].element, MissionElementalTag::Slag);
        assert_eq!(checklist.items[0].marker_symbol(), "[x]");
        assert_eq!(checklist.items[2].marker_symbol(), "[ ]");
        assert!(checklist.items[0].format_plain().contains("[x] [FIRE]"));
        assert!(checklist.items[4].format_plain().contains("(Optional)"));
        assert!(checklist.items[4].format_plain().contains("2/3"));

        let html = checklist.format_flash_html(&bundle, 36);
        assert!(html.contains("[FIRE]"));
        assert!(html.contains("[SHOCK]"));
        assert!(html.contains("[CORROSIVE]"));
        assert!(html.contains("[SLAG]"));
        assert!(html.contains("(Optional)"));

        // 2. MissionRecord description renders checked/unchecked + optional + elemental markers
        //    and waypoint badge / active star indicator cleanly.
        let trial_mission = MissionRecord {
            id: "trial.range".to_string(),
            source_index: 0,
            name: "Elemental Range Practice".to_string(),
            status: MissionStatus::Active,
            plot: false,
            summary: "Complete all four elemental tests at the range.".to_string(),
            description: "Switch between fire, shock, corrosive, and slag weapons.".to_string(),
            turn_in_description: None,
            teaser: None,
            turn_in: "Range Instructor".to_string(),
            level: 8,
            xp: 450,
            credits: 175,
            tracked: true,
            has_sets: true,
            objectives: firing_range_objectives,
        };
        let desc = mission_description_html(&trial_mission, &bundle);
        assert!(desc.contains("[x] <font color=\"#FF6A1A\">[FIRE]</font>"));
        assert!(desc.contains("[ ] <font color=\"#5CE62E\">[CORROSIVE]</font>"));
        assert!(desc.contains("[ ] (Optional) Land 3 critical hits in a row: 2/3"));

        let badge = mission_waypoint_badge(&trial_mission);
        assert!(badge.is_tracked);
        assert_eq!(badge.badge_text, "* TRACKED");
        let rows = build_mission_rows(&[trial_mission.clone()], &bundle);
        let row_html = mission_row_text_with_indicator(&rows[1], true, true, &bundle);
        assert!(row_html.contains("* ") && row_html.contains("Elemental Range Practice"));

        // 3. XP + Cash + Item reward preview formatting and driver integration.
        let item_preview = MissionRewardItemPreview {
            title: "Precision Sidearm".to_string(),
            rarity_name: "Rare".to_string(),
            rarity_color_hex: "#3399FF".to_string(),
            item_type: "Pistol".to_string(),
            level: 8,
        };
        let reward = MissionRewardPreview::from_mission(&trial_mission)
            .with_eridium(4)
            .with_item(item_preview.clone());
        assert!(reward.has_any_reward());
        assert_eq!(reward.format_xp(&bundle), "450 XP");
        assert_eq!(reward.format_credits(), "$175");
        let summary = reward.format_summary_line(96);
        assert!(summary.contains("XP: 450") && summary.contains("Cash: $175") && summary.contains("Precision Sidearm"));
        let reward_html = reward.format_flash_html(42);
        assert!(reward_html.contains("450 XP") && reward_html.contains("$175") && reward_html.contains("#3399FF"));

        // Driver displays item reward when attached via `set_mission_reward_item`.
        let swf = build_synthetic_missions_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/RewardPreview.swf", swf))
            .expect("load synthetic missions swf");
        let mut driver = Bl2MissionsDriver::new(handle, sample_bundle());
        driver.set_mission_reward_item("Synth Alpha", Some(item_preview));
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::MissionLog);
        tabs.set_mission_log(MissionLogTabView {
            active_mission_title: "Synth Alpha".to_string(),
            active_mission_summary: "Inspect the testing range.".to_string(),
            active_mission_level: 8,
            active_mission_reward_xp: 450,
            active_mission_reward_credits: 175,
            objectives: vec![MissionObjectiveView {
                label: "Test Shock rounds".to_string(),
                completed: true,
                optional: false,
                progress: Some((1, 1)),
            }],
            tracked_missions: vec![MissionEntryView {
                title: "Synth Alpha".to_string(),
                level: 8,
                completed: false,
                tracked: true,
            }],
            player_level: 8,
            xp_percent: 50,
        });
        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());
        assert_eq!(
            player
                .get_variable(handle, "missions.rewardPanel.reward_weap._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        let desc_pushed = match player
            .get_variable(handle, "missions.missionSummary.description.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected description htmlText string, got {other:?}"),
        };
        assert!(desc_pushed.contains("Precision Sidearm"));
        assert!(desc_pushed.contains("[SHOCK]"));

        // 4. NaN / Inf / negative MissionTextBounds and word-safe wrapping / truncation.
        let nan_bounds = MissionTextBounds {
            panel_width_px: f32::NAN,
            char_width_px: f32::INFINITY,
            max_lines: 3,
        };
        assert_eq!(nan_bounds.max_chars_per_line(), DEFAULT_MISSION_WRAP_CHARS);
        let neg_bounds = MissionTextBounds {
            panel_width_px: -120.0,
            char_width_px: 0.0,
            max_lines: 2,
        };
        assert_eq!(neg_bounds.max_chars_per_line(), DEFAULT_MISSION_WRAP_CHARS);

        // Word-safe truncation never clips a word in the middle when a space exists.
        let trunc = truncate_mission_text_word_safe("Eliminate bandits guarding the ridge outpost", 24);
        assert!(trunc.chars().count() <= 24);
        assert_eq!(trunc, "Eliminate bandits...");
        assert!(!trunc.contains("guard"));

        // Wrapping keeps every line strictly within panel character budget, even for huge tokens.
        let wrapped = wrap_mission_text_words(
            "Reach the relay tower then Supercalifragilisticexpialidocious end",
            18,
        );
        assert!(wrapped.iter().all(|l| l.chars().count() <= 18));
        assert!(wrapped.iter().any(|l| l.ends_with("...")));

        // Vertical clamping enforces `max_lines` and ellipsizes cleanly on a word boundary.
        let clamped = wrap_and_clamp_mission_text(
            "Step one clear the gate. Step two activate the beacon. Step three return to the hub for reward.",
            MissionTextBounds {
                panel_width_px: 216.0,
                char_width_px: 9.0,
                max_lines: 2,
            },
        );
        assert_eq!(clamped.len(), 2);
        assert!(clamped.iter().all(|l| l.chars().count() <= 24));
        assert!(clamped[1].ends_with("..."));
    }

    #[test]
    fn mission_log_controller_active_switching_completed_filter_difficulty_rewards_and_empty_handling() {
        let bundle = sample_bundle();

        // 1. Empty list handling must never panic and returns clean empty state.
        let mut empty_ctrl = MissionLogController::empty(8, 35);
        assert!(empty_ctrl.is_empty());
        assert_eq!(empty_ctrl.empty_state_label(), "No missions in log");
        assert!(!empty_ctrl.select_next());
        assert!(!empty_ctrl.select_prev());
        assert_eq!(empty_ctrl.activate_selected_mission(), None);
        assert!(empty_ctrl.selected_detail_preview(&bundle).is_none());
        let empty_view = empty_ctrl.to_tab_view();
        assert!(empty_view.tracked_missions.is_empty());
        assert!(empty_view.active_mission_title.is_empty());

        // 2. Populated controller with Trivial (Lv 5), Normal (Lv 8), Tough (Lv 9), Completed, and NotStarted.
        let missions = vec![
            MissionRecord {
                id: "m_active_norm".to_string(),
                source_index: 0,
                name: "Synth Patrol".to_string(),
                status: MissionStatus::Active,
                plot: true,
                summary: "Sweep the synth perimeter.".to_string(),
                description: "Clear every beacon.".to_string(),
                turn_in_description: None,
                teaser: None,
                turn_in: "Commander".to_string(),
                level: 8,
                xp: 420,
                credits: 150,
                tracked: true,
                has_sets: true,
                objectives: vec![
                    MissionObjectiveRecord {
                        text: "Activate relay".to_string(),
                        progress: 1,
                        count: 2,
                        done: false,
                        optional: false,
                    },
                    MissionObjectiveRecord {
                        text: "Scan shock conduit".to_string(),
                        progress: 1,
                        count: 1,
                        done: true,
                        optional: true,
                    },
                ],
            },
            MissionRecord {
                id: "m_active_tough".to_string(),
                source_index: 1,
                name: "Synth Ridge Assault".to_string(),
                status: MissionStatus::Active,
                plot: false,
                summary: "Secure the upper ridge.".to_string(),
                description: "Hold the ridge beacon.".to_string(),
                turn_in_description: None,
                teaser: None,
                turn_in: "Scout".to_string(),
                level: 9,
                xp: 650,
                credits: 240,
                tracked: false,
                has_sets: true,
                objectives: vec![MissionObjectiveRecord {
                    text: "Defeat defenders".to_string(),
                    progress: 0,
                    count: 4,
                    done: false,
                    optional: false,
                }],
            },
            MissionRecord {
                id: "m_turnin_triv".to_string(),
                source_index: 2,
                name: "Synth Calibration".to_string(),
                status: MissionStatus::TurnIn,
                plot: false,
                summary: "Report back to the console.".to_string(),
                description: "Calibration complete.".to_string(),
                turn_in_description: Some("Claim your reward.".to_string()),
                teaser: None,
                turn_in: "Quartermaster".to_string(),
                level: 5,
                xp: 180,
                credits: 75,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            },
            MissionRecord {
                id: "m_done".to_string(),
                source_index: 3,
                name: "Synth Arrival".to_string(),
                status: MissionStatus::Complete,
                plot: true,
                summary: "Completed intro.".to_string(),
                description: "Already finished.".to_string(),
                turn_in_description: None,
                teaser: None,
                turn_in: "Guide".to_string(),
                level: 2,
                xp: 90,
                credits: 25,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            },
            MissionRecord {
                id: "m_hidden".to_string(),
                source_index: 4,
                name: "Synth Future".to_string(),
                status: MissionStatus::NotStarted,
                plot: false,
                summary: String::new(),
                description: String::new(),
                turn_in_description: None,
                teaser: None,
                turn_in: String::new(),
                level: 12,
                xp: 900,
                credits: 500,
                tracked: false,
                has_sets: false,
                objectives: Vec::new(),
            },
        ];

        let mut ctrl = MissionLogController::new(missions, 8, 55);
        ctrl.set_reward_item(
            "m_active_tough",
            Some(MissionRewardItemPreview {
                title: "Synth Carbine".to_string(),
                rarity_name: "Rare".to_string(),
                rarity_color_hex: "#3399FF".to_string(),
                item_type: "Assault Rifle".to_string(),
                level: 9,
            }),
        );

        // Visible order: TurnIn (0), Active Norm (1), Active Tough (2), Complete (3); NotStarted excluded.
        assert_eq!(ctrl.visible_missions().len(), 4);
        assert_eq!(ctrl.selected_mission().unwrap().id, "m_active_norm");
        assert_eq!(ctrl.selected_index(), Some(1));

        let norm_preview = ctrl.selected_detail_preview(&bundle).unwrap();
        assert_eq!(norm_preview.difficulty_tag, "Normal");
        assert_eq!(norm_preview.level, 8);
        assert_eq!(norm_preview.reward_preview.xp, 420);
        assert_eq!(norm_preview.reward_preview.credits, 150);
        assert_eq!(norm_preview.checklist.required_progress(), (0, 1));
        assert_eq!(norm_preview.checklist.optional_progress(), (1, 1));
        assert_eq!(norm_preview.waypoint_badge.badge_text, "* TRACKED");

        // Move up to TurnIn (Trivial, Lv 5 vs Player Lv 8).
        assert!(ctrl.select_prev());
        assert_eq!(ctrl.selected_mission().unwrap().id, "m_turnin_triv");
        assert!(!ctrl.select_prev(), "clamps at index 0");
        let triv_preview = ctrl.selected_detail_preview(&bundle).unwrap();
        assert_eq!(triv_preview.difficulty_tag, "Trivial");

        // Move down twice to Active Tough (Lv 9 vs Player Lv 8) and activate it.
        assert!(ctrl.select_next());
        assert!(ctrl.select_next());
        assert_eq!(ctrl.selected_mission().unwrap().id, "m_active_tough");
        let activated = ctrl.activate_selected_mission();
        assert_eq!(activated.as_deref(), Some("m_active_tough"));
        assert_eq!(ctrl.tracked_mission().unwrap().id, "m_active_tough");
        assert!(!ctrl.missions().iter().find(|m| m.id == "m_active_norm").unwrap().tracked);
        let tough_preview = ctrl.selected_detail_preview(&bundle).unwrap();
        assert_eq!(tough_preview.difficulty_tag, "Tough");
        assert_eq!(tough_preview.reward_preview.xp, 650);
        assert_eq!(tough_preview.reward_preview.credits, 240);
        assert!(tough_preview.reward_preview.item.is_some());
        assert!(tough_preview.is_tracked);

        // Selecting Completed mission refuses activation (cannot track completed missions).
        assert!(ctrl.select_next());
        assert_eq!(ctrl.selected_mission().unwrap().id, "m_done");
        assert!(!ctrl.select_next(), "clamps at last visible entry");
        assert_eq!(ctrl.activate_selected_mission(), None);
        assert_eq!(ctrl.tracked_mission().unwrap().id, "m_active_tough");

        // Toggling completed filter hides `m_done` and snaps selection back to the tracked active mission!
        assert!(ctrl.toggle_filter_completed());
        assert_eq!(ctrl.visible_missions().len(), 3);
        assert!(ctrl.visible_missions().iter().all(|m| m.status != MissionStatus::Complete));
        assert_eq!(ctrl.selected_mission().unwrap().id, "m_active_tough");

        // Toggling filter back restores `m_done`.
        assert!(!ctrl.toggle_filter_completed());
        assert_eq!(ctrl.visible_missions().len(), 4);

        // Filter hides ALL entries cleanly when only completed missions exist.
        let mut done_only = MissionLogController::new(
            vec![MissionRecord {
                id: "m_only_done".to_string(),
                source_index: 0,
                name: "Synth Finished".to_string(),
                status: MissionStatus::Complete,
                plot: false,
                summary: "Done.".to_string(),
                description: "Done.".to_string(),
                turn_in_description: None,
                teaser: None,
                turn_in: String::new(),
                level: 4,
                xp: 100,
                credits: 50,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            }],
            8,
            10,
        );
        assert!(done_only.toggle_filter_completed());
        assert!(done_only.is_empty());
        assert_eq!(done_only.empty_state_label(), "No active missions");
        assert_eq!(done_only.activate_selected_mission(), None);
    }

    #[test]
    fn missions_driver_interactive_switching_completed_filter_and_zero_idle_churn() {
        let swf = build_synthetic_missions_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/InteractiveMissions.swf", swf))
            .expect("load synthetic missionlog SWF");

        let mut driver = Bl2MissionsDriver::new(handle, sample_bundle());
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::MissionLog);
        tabs.set_mission_log(MissionLogTabView {
            active_mission_title: "Synth Alpha".to_string(),
            active_mission_summary: "Inspect the testing range.".to_string(),
            active_mission_level: 8,
            active_mission_reward_xp: 395,
            active_mission_reward_credits: 120,
            objectives: vec![MissionObjectiveView {
                label: "Reach the marker".to_string(),
                completed: false,
                optional: false,
                progress: Some((1, 3)),
            }],
            tracked_missions: vec![
                MissionEntryView {
                    title: "Synth Alpha".to_string(),
                    level: 8,
                    completed: false,
                    tracked: true,
                },
                MissionEntryView {
                    title: "Synth Beta".to_string(),
                    level: 10,
                    completed: false,
                    tracked: false,
                },
                MissionEntryView {
                    title: "Synth Gamma Done".to_string(),
                    level: 4,
                    completed: true,
                    tracked: false,
                },
            ],
            player_level: 8,
            xp_percent: 45,
        });

        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());
        // Region divider + 2 active + Completed divider + 1 completed = 5 rows.
        assert_eq!(driver.rows().len(), 5);
        assert_eq!(driver.selected_mission().unwrap().name, "Synth Alpha");

        // Driver `select_next()` moves to Synth Beta and `activate_selected_mission()` tracks it!
        assert!(driver.select_next());
        let activated = driver.activate_selected_mission();
        assert_eq!(activated.as_deref(), Some("Synth Beta"));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_active_slot").unwrap(),
            AsValue::Number(3.0),
            "slot 1 = divider, slot 2 = Alpha, slot 3 = newly tracked Beta"
        );
        let preview = driver.selected_detail_preview().unwrap();
        assert_eq!(preview.title, "Synth Beta");
        assert_eq!(preview.difficulty_tag, "Tough");
        assert!(preview.is_tracked);

        // Moving to Completed row skips Completed divider cleanly, and activate returns None.
        assert!(driver.select_next());
        assert_eq!(driver.selected_mission().unwrap().name, "Synth Gamma Done");
        assert_eq!(driver.activate_selected_mission(), None);

        // `select_prev()` jumps back over the Completed divider to Synth Beta.
        assert!(driver.select_prev());
        assert_eq!(driver.selected_mission().unwrap().name, "Synth Beta");

        // `toggle_filter_completed()` hides Completed divider and row (5 -> 3 rows).
        assert!(driver.toggle_filter_completed());
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(driver.rows().len(), 3, "only Region divider + 2 active missions");

        // Settle and verify 0 AVM1 calls while idle!
        for _ in 0..usize::from(MISSIONS_SETTLE_FRAMES) + 3 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let settled_calls = driver.avm_calls_total();
        for _ in 0..4 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "filtered missionlog must issue 0 AVM1 calls once settled"
        );
    }

    #[test]
    fn real_game_missions_parity_multi_region_undiscovered_completed_sort_rewards_and_dirty_cache() {
        let bundle = sample_bundle();
        assert!((DEFAULT_MISSIONS_Y_ROTATION_DEG - 5.8237).abs() < 1e-6);

        // 1. Multi-region + Undiscovered + Completed grouping matching `06_real_status_missions.png`.
        let missions = vec![
            MissionRecord {
                id: "m_hub_story".to_string(),
                source_index: 0,
                name: "Synth Story Hub".to_string(),
                status: MissionStatus::Active,
                plot: true,
                summary: "Install synth cells.".to_string(),
                description: "Carry out hub instructions.".to_string(),
                turn_in_description: None,
                teaser: None,
                turn_in: "Mechanic".to_string(),
                level: 8,
                xp: 1187,
                credits: 22,
                tracked: true,
                has_sets: true,
                objectives: vec![
                    MissionObjectiveRecord {
                        text: "Install first cell".to_string(),
                        progress: 0,
                        count: 1,
                        done: false,
                        optional: false,
                    },
                    MissionObjectiveRecord {
                        text: "Verify terminal".to_string(),
                        progress: 1,
                        count: 1,
                        done: true,
                        optional: false,
                    },
                ],
            },
            MissionRecord {
                id: "m_hub_undisc".to_string(),
                source_index: 1,
                name: "Hidden Hub Task".to_string(),
                status: MissionStatus::NotStarted,
                plot: false,
                summary: String::new(),
                description: String::new(),
                turn_in_description: None,
                teaser: Some("Speak to a contact in Central Hub.".to_string()),
                turn_in: String::new(),
                level: 8,
                xp: 300,
                credits: 40,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            },
            MissionRecord {
                id: "m_outpost_side".to_string(),
                source_index: 2,
                name: "Synth Outpost Signal".to_string(),
                status: MissionStatus::Active,
                plot: false,
                summary: "Check the outpost radio.".to_string(),
                description: "Investigate the signal.".to_string(),
                turn_in_description: None,
                teaser: None,
                turn_in: String::new(),
                level: 5,
                xp: 240,
                credits: 55,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            },
            MissionRecord {
                id: "m_outpost_undisc".to_string(),
                source_index: 3,
                name: "Hidden Outpost Task".to_string(),
                status: MissionStatus::NotStarted,
                plot: false,
                summary: String::new(),
                description: String::new(),
                turn_in_description: None,
                teaser: Some("Check the bounty board in North Outpost.".to_string()),
                turn_in: String::new(),
                level: 10,
                xp: 500,
                credits: 90,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            },
            MissionRecord {
                id: "m_done".to_string(),
                source_index: 4,
                name: "Synth Prologue".to_string(),
                status: MissionStatus::Complete,
                plot: true,
                summary: "Completed prologue.".to_string(),
                description: "Prologue done.".to_string(),
                turn_in_description: None,
                teaser: None,
                turn_in: "Guide".to_string(),
                level: 3,
                xp: 120,
                credits: 15,
                tracked: false,
                has_sets: true,
                objectives: Vec::new(),
            },
        ];

        let mut regions = BTreeMap::new();
        regions.insert("m_hub_story".to_string(), "Central Hub".to_string());
        regions.insert("m_hub_undisc".to_string(), "Central Hub".to_string());
        regions.insert("m_outpost_side".to_string(), "North Outpost".to_string());
        regions.insert("m_outpost_undisc".to_string(), "North Outpost".to_string());

        let rows = build_mission_rows_with_options(
            &missions,
            &bundle,
            MissionListOptions {
                hide_completed: false,
                show_undiscovered: true,
                sort_mode: MissionSortMode::Region,
                regions: Some(&regions),
            },
        );
        // Expected rows:
        // 0: Category("Central Hub")
        // 1: Mission("Synth Story Hub", icon="inprogressMission")
        // 2: Mission("(undiscovered)", icon="new")
        // 3: Category("North Outpost")
        // 4: Mission("Synth Outpost Signal", icon="inprogress")
        // 5: Mission("(undiscovered)", icon="new")
        // 6: Category("Completed")
        // 7: Mission("Synth Prologue", icon="complete")
        assert_eq!(rows.len(), 8);
        assert!(matches!(&rows[0], MissionRow::Category { key: "region", text, .. } if text.contains("Central Hub")));
        assert!(matches!(&rows[1], MissionRow::Mission { name, icon_frame, .. } if name == "Synth Story Hub" && icon_frame == "inprogressMission"));
        assert!(matches!(&rows[2], MissionRow::Mission { name, icon_frame, .. } if name == UNDISCOVERED_MISSION_LABEL && icon_frame == "new"));
        assert!(matches!(&rows[3], MissionRow::Category { key: "region", text, .. } if text.contains("North Outpost")));
        assert!(matches!(&rows[4], MissionRow::Mission { name, icon_frame, .. } if name == "Synth Outpost Signal" && icon_frame == "inprogress"));
        assert!(matches!(&rows[5], MissionRow::Mission { name, icon_frame, .. } if name == UNDISCOVERED_MISSION_LABEL && icon_frame == "new"));
        assert!(matches!(&rows[6], MissionRow::Category { key: "completed", .. }));
        assert!(matches!(&rows[7], MissionRow::Mission { name, icon_frame, .. } if name == "Synth Prologue" && icon_frame == "complete"));

        // Difficulty & Status sort modes and headers.
        assert!(mission_list_header_for_sort(&bundle, MissionSortMode::Region).contains("(Region)"));
        assert!(mission_list_header_for_sort(&bundle, MissionSortMode::Difficulty).contains("(Difficulty)"));
        assert!(mission_list_header_for_sort(&bundle, MissionSortMode::Status).contains("(Status)"));
        let diff_rows = build_mission_rows_with_options(
            &missions,
            &bundle,
            MissionListOptions {
                hide_completed: true,
                show_undiscovered: true,
                sort_mode: MissionSortMode::Difficulty,
                regions: Some(&regions),
            },
        );
        // Highest level (10, undiscovered) comes first under Difficulty divider.
        assert!(matches!(&diff_rows[0], MissionRow::Category { key: "difficulty", .. }));
        assert_eq!(diff_rows[1].source_index(), Some(3));

        // Difficulty ratings: Trivial (Lv 5 vs 8), Normal (Lv 8 vs 8), Tough (Lv 10 vs 8).
        assert_eq!(mission_difficulty_tag_for_levels(5, 8, &bundle.difficulty), "Trivial");
        assert_eq!(mission_difficulty_tag_for_levels(8, 8, &bundle.difficulty), "Normal");
        assert_eq!(mission_difficulty_tag_for_levels(10, 8, &bundle.difficulty), "Tough");

        // Reward icon frame & hex color parser.
        assert_eq!(mission_reward_icon_frame("SMG"), "SMG");
        assert_eq!(mission_reward_icon_frame("Assault Rifle"), "ar");
        assert_eq!(mission_reward_icon_frame("Shield"), "Shield");
        assert_eq!(parse_hex_color_u32("#9933FF"), Some(0x9933FF));
        assert_eq!(parse_hex_color_u32("invalid"), None);

        // 2. Driver live integration: multi-region + undiscovered + item reward + set-active slot
        //    + 0-AVM-churn dirty cache (including idempotent `set_mission_reward_item`).
        let swf = build_synthetic_missions_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/ParityMissions.swf", swf))
            .expect("load synthetic missionlog SWF");
        let mut driver = Bl2MissionsDriver::new(handle, sample_bundle());
        let reward_item = MissionRewardItemPreview {
            title: "Synth SMG".to_string(),
            rarity_name: "Epic".to_string(),
            rarity_color_hex: "#9933FF".to_string(),
            item_type: "SMG".to_string(),
            level: 8,
        };
        assert!(driver.set_mission_meta(
            "Synth Alpha",
            Some(MissionExtraMeta {
                region: Some("Central Hub".to_string()),
                plot: Some(true),
                status_override: None,
                turn_in: Some("Mechanic".to_string()),
                teaser: None,
                reward_item: Some(reward_item.clone()),
            }),
        ));
        assert!(driver.set_mission_region("Synth Beta", Some("North Outpost".to_string())));
        assert!(driver.set_mission_region("undisc_hub", Some("Central Hub".to_string())));
        assert!(driver.set_undiscovered_missions(vec![MissionRecord {
            id: "undisc_hub".to_string(),
            source_index: 99,
            name: "Hidden Task".to_string(),
            status: MissionStatus::NotStarted,
            plot: false,
            summary: String::new(),
            description: String::new(),
            turn_in_description: None,
            teaser: Some("Talk to the hub vendor.".to_string()),
            turn_in: String::new(),
            level: 8,
            xp: 200,
            credits: 30,
            tracked: false,
            has_sets: true,
            objectives: Vec::new(),
        }]));
        assert!(driver.set_show_undiscovered(true));

        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::MissionLog);
        tabs.set_mission_log(MissionLogTabView {
            active_mission_title: "Synth Alpha".to_string(),
            active_mission_summary: "Install the fuel cells.".to_string(),
            active_mission_level: 8,
            active_mission_reward_xp: 1187,
            active_mission_reward_credits: 22,
            objectives: vec![
                MissionObjectiveView {
                    label: "Install first cell".to_string(),
                    completed: false,
                    optional: false,
                    progress: Some((0, 1)),
                },
                MissionObjectiveView {
                    label: "Help mechanic".to_string(),
                    completed: true,
                    optional: false,
                    progress: Some((1, 1)),
                },
            ],
            tracked_missions: vec![
                MissionEntryView {
                    title: "Synth Alpha".to_string(),
                    level: 8,
                    completed: false,
                    tracked: true,
                },
                MissionEntryView {
                    title: "Synth Beta".to_string(),
                    level: 5,
                    completed: false,
                    tracked: false,
                },
                MissionEntryView {
                    title: "Synth Done".to_string(),
                    level: 3,
                    completed: true,
                    tracked: false,
                },
            ],
            player_level: 8,
            xp_percent: 76,
        });

        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());
        assert_eq!(driver.active_mission_slot(), Some(2));
        assert_eq!(
            player.get_variable(handle, "rec_active_slot").unwrap(),
            AsValue::Number(2.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_credits").unwrap(),
            AsValue::Number(22.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_xp").unwrap(),
            AsValue::String("1187 XP".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "missions.rewardPanel.reward_weap._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        match player
            .get_variable(handle, "missions.missionSummary.description.htmlText")
            .unwrap()
        {
            AsValue::String(desc) => {
                assert!(desc.contains("leading=\"-2\""), "expected leading=-2: {desc}");
                assert!(desc.contains("size=\"15\""), "expected size=15: {desc}");
                assert!(desc.contains("[ ] Install first cell"), "expected unchecked objective: {desc}");
                assert!(desc.contains("[x] Help mechanic"), "expected checked objective: {desc}");
                assert!(desc.contains("Synth SMG"), "expected item reward preview: {desc}");
            }
            other => panic!("expected description html string, got {other:?}"),
        }

        // Selecting `(undiscovered)` cannot be set as active tracked mission!
        assert!(driver.select_next());
        assert_eq!(driver.selected_mission().unwrap().status, MissionStatus::NotStarted);
        assert_eq!(driver.activate_selected_mission(), None);

        // Sort mode cycling updates header cleanly (`[Q] Sort`).
        assert_eq!(driver.cycle_sort_mode(), MissionSortMode::Difficulty);
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        match player
            .get_variable(handle, "missions.selections.missionHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(hdr) => assert!(hdr.contains("(Difficulty)"), "got {hdr}"),
            other => panic!("expected header html string, got {other:?}"),
        }

        // Settle, then confirm idempotent `set_mission_reward_item` & idle ticks cause 0 AVM1 calls!
        for _ in 0..usize::from(MISSIONS_SETTLE_FRAMES) + 3 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let settled_calls = driver.avm_calls_total();
        driver.set_mission_reward_item("Synth Alpha", Some(reward_item));
        for _ in 0..4 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "identical reward item + idle ticks must issue 0 AVM1 calls"
        );
    }

    /// Minimal synthetic `MoviePlayer` stub recording all variable writes and method invocations so
    /// [`Bl2MissionTurnInDriver`] can be tested deterministically without external game packages.
    struct StubTurnInPlayer {
        root_frame: i32,
        on_reward_page: bool,
        vars: BTreeMap<String, AsValue>,
        calls: Vec<(String, Vec<AsValue>)>,
    }

    impl StubTurnInPlayer {
        fn new() -> Self {
            Self {
                root_frame: 6,
                on_reward_page: false,
                vars: BTreeMap::new(),
                calls: Vec::new(),
            }
        }
    }

    impl MoviePlayer for StubTurnInPlayer {
        fn load(&mut self, _movie: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
            Ok(MovieHandle::new(1))
        }

        fn close(&mut self, _handle: MovieHandle, _unload: bool) -> Result<(), MovieError> {
            Ok(())
        }

        fn set_paused(&mut self, _handle: MovieHandle, _paused: bool) -> Result<(), MovieError> {
            Ok(())
        }

        fn is_loaded(&self, _handle: MovieHandle) -> bool {
            true
        }

        fn advance(
            &mut self,
            _handle: MovieHandle,
            _delta_seconds: f32,
        ) -> Result<ow_ui::movie::AdvanceReport, MovieError> {
            Ok(ow_ui::movie::AdvanceReport::default())
        }

        fn invoke(
            &mut self,
            _handle: MovieHandle,
            method: &str,
            args: &[AsValue],
        ) -> Result<AsValue, MovieError> {
            self.calls.push((method.to_string(), args.to_vec()));
            if method == "gotoAndPlay"
                && let Some(AsValue::String(label)) = args.first()
            {
                if label == "reward" {
                    self.on_reward_page = true;
                    self.root_frame = 14;
                } else {
                    self.on_reward_page = false;
                    self.root_frame = 6;
                }
            }
            Ok(AsValue::Undefined)
        }

        fn get_variable(
            &mut self,
            _handle: MovieHandle,
            path: &str,
        ) -> Result<AsValue, MovieError> {
            if path == "_root._currentframe" {
                return Ok(AsValue::Number(f64::from(self.root_frame)));
            }
            if path == "reward._name" {
                return Ok(if self.on_reward_page {
                    AsValue::String("reward".to_string())
                } else {
                    AsValue::Undefined
                });
            }
            if matches!(
                path,
                "missions._name"
                    | "missions.header._name"
                    | "missions.description._name"
                    | "missions.tooltips._name"
            ) {
                return Ok(if !self.on_reward_page {
                    AsValue::String(path.split('.').next().unwrap_or("missions").to_string())
                } else {
                    AsValue::Undefined
                });
            }
            Ok(self.vars.get(path).cloned().unwrap_or(AsValue::Undefined))
        }

        fn set_variable(
            &mut self,
            _handle: MovieHandle,
            path: &str,
            value: AsValue,
        ) -> Result<(), MovieError> {
            self.vars.insert(path.to_string(), value);
            Ok(())
        }
    }

    fn synthetic_turnin_view() -> MissionTurnInView {
        MissionTurnInView {
            title: "Synth Locker Calibration".to_string(),
            is_story: true,
            level: 1,
            difficulty: "normal".to_string(),
            summary: "Retrieve the starter tool.".to_string(),
            description: "Synthetic test briefing verifying two-page turn-in flow.".to_string(),
            turn_in_giver: "Storage Locker".to_string(),
            xp_reward: 75,
            cash_reward: 15,
            gear_reward: Some(MissionTurnInGearReward {
                name: "Synth Sidearm".to_string(),
                rarity_label: "Common".to_string(),
                rarity_color_hex: "#FFFFFF".to_string(),
                item_type: "Pistol".to_string(),
                manufacturer: "SynthCo".to_string(),
                level: 1,
                stats: vec![
                    ("Damage".to_string(), "12".to_string()),
                    ("Accuracy".to_string(), "88.5".to_string()),
                ],
                special_text: Some("Synthetic test perk.".to_string()),
                sell_value: 20,
            }),
            is_accept_vs_turnin: false,
        }
    }

    #[test]
    fn mission_turnin_state_machine_covers_turnin_rewards_cancel_accept_and_scroll_lifecycle() {
        let mut state = MissionTurnInState::new();
        assert_eq!(state.phase(), MissionTurnInPhase::Closed);
        assert!(!state.is_open());
        assert_eq!(state.on_confirm(), MissionTurnInAction::None);
        assert_eq!(state.on_cancel(), MissionTurnInAction::None);
        assert_eq!(state.on_inspect(), MissionTurnInAction::None);
        assert!(!state.on_scroll(2));
        assert!(state.fallback_overlay().is_none());

        // 1. Full turn-in lifecycle: Closed -> ReviewTurnIn -> RewardsConfirm -> AcceptAndComplete -> Closed.
        state.open_turn_in(synthetic_turnin_view());
        assert_eq!(state.phase(), MissionTurnInPhase::ReviewTurnIn);
        assert!(state.is_open());
        assert!(state.on_scroll(3));
        assert_eq!(state.scroll_line(), 3);
        assert!(state.on_scroll(-10));
        assert_eq!(state.scroll_line(), 0);
        assert!(!state.on_scroll(-2));
        let rev_overlay = state.fallback_overlay().expect("review fallback overlay");
        assert_eq!(rev_overlay.phase, MissionTurnInPhase::ReviewTurnIn);
        assert_eq!(rev_overlay.badge, "STORY MISSION");
        assert_eq!(rev_overlay.tooltips, MISSION_TURNIN_TOOLTIPS_TURNIN);
        assert_eq!(rev_overlay.turn_in_line.as_deref(), Some("Turn In: Storage Locker"));

        assert_eq!(state.on_confirm(), MissionTurnInAction::AdvanceToRewards);
        assert_eq!(state.phase(), MissionTurnInPhase::RewardsConfirm);
        assert!(state.is_open());
        // Escape on RewardsConfirm is strictly a no-op (confirmed live in MISSION_SCREEN.md).
        assert_eq!(state.on_cancel(), MissionTurnInAction::None);
        assert_eq!(state.phase(), MissionTurnInPhase::RewardsConfirm);
        // [F] Inspect toggles inspect state when a gear reward exists.
        assert_eq!(state.on_inspect(), MissionTurnInAction::InspectReward);
        assert!(state.is_inspecting_reward());
        assert_eq!(state.on_inspect(), MissionTurnInAction::InspectReward);
        assert!(!state.is_inspecting_reward());
        let rew_overlay = state.fallback_overlay().expect("rewards fallback overlay");
        assert_eq!(rew_overlay.header, "MISSION COMPLETE!");
        assert_eq!(rew_overlay.xp_text.as_deref(), Some("75 XP"));
        assert_eq!(rew_overlay.cash_text.as_deref(), Some("$15"));
        assert_eq!(rew_overlay.tooltips, MISSION_TURNIN_TOOLTIPS_REWARD_GEAR);
        assert!(rew_overlay.gear_summary.as_deref().unwrap().contains("Synth Sidearm"));

        assert_eq!(state.on_confirm(), MissionTurnInAction::AcceptAndComplete);
        assert_eq!(state.phase(), MissionTurnInPhase::Closed);
        assert!(!state.is_open());

        // 2. Cancel from ReviewTurnIn closes without committing.
        state.open_turn_in(synthetic_turnin_view());
        assert_eq!(state.on_cancel(), MissionTurnInAction::Cancel);
        assert_eq!(state.phase(), MissionTurnInPhase::Closed);

        // 3. Accept/offer mode closes directly on confirm with AcceptAndComplete.
        let mut offer = synthetic_turnin_view();
        offer.is_story = false;
        offer.gear_reward = None;
        state.open_accept(offer);
        assert_eq!(state.phase(), MissionTurnInPhase::ReviewTurnIn);
        assert!(state.view().unwrap().is_accept_vs_turnin);
        let offer_overlay = state.fallback_overlay().expect("offer overlay");
        assert_eq!(offer_overlay.badge, "OPTIONAL MISSION");
        assert_eq!(offer_overlay.tooltips, MISSION_TURNIN_TOOLTIPS_ACCEPT);
        assert_eq!(state.on_confirm(), MissionTurnInAction::AcceptAndComplete);
        assert_eq!(state.phase(), MissionTurnInPhase::Closed);
    }

    #[test]
    fn bl2_mission_turnin_driver_drives_both_pages_and_has_zero_idle_avm_churn() {
        let mut player = StubTurnInPlayer::new();
        let mut driver = Bl2MissionTurnInDriver::new(MovieHandle::new(1));
        let boot = driver.boot(&mut player).expect("stub boot");
        assert!(driver.is_booted());
        assert!(boot.has_missions && boot.has_header && boot.has_description && boot.has_tooltips);

        let mut state = MissionTurnInState::new();
        state.open_turn_in(synthetic_turnin_view());
        assert!(driver.sync(&mut player, &state).expect("sync review"));
        assert_eq!(driver.synced_phase(), MissionTurnInPhase::ReviewTurnIn);
        assert_eq!(
            player.vars.get("missions.header.description.text"),
            Some(&AsValue::String("Synth Locker Calibration".to_string()))
        );
        assert_eq!(
            player.vars.get("missions.OptionalRequired.textField.htmlText"),
            Some(&AsValue::String("STORY MISSION".to_string()))
        );
        assert_eq!(
            player.vars.get("missions.tooltips.text"),
            Some(&AsValue::String(MISSION_TURNIN_TOOLTIPS_TURNIN.to_string()))
        );
        assert_eq!(
            player.vars.get("missions.reward_weap._visible"),
            Some(&AsValue::Bool(true))
        );
        assert!(player.calls.iter().any(|(m, a)| {
            m == "SetLevelAndDifficulty"
                && a == &[
                    AsValue::String("LEVEL: 1".to_string()),
                    AsValue::String("normal".to_string()),
                ]
        }));
        assert!(player.calls.iter().any(|(m, a)| {
            m == "SetRewardsTotalCredits" && a == &[AsValue::Number(15.0)]
        }));
        assert!(player.calls.iter().any(|(m, a)| {
            m == "SetRewardsXP" && a == &[AsValue::String("75 XP".to_string())]
        }));

        // Settle, then confirm 0 AVM1 churn on idle ticks.
        for _ in 0..usize::from(MISSION_TURNIN_SETTLE_FRAMES) + 2 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        }
        assert!(!driver.needs_settle_frames());
        let settled_calls = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
            assert!(driver.sync(&mut player, &state).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "idle review ticks must issue 0 AVM1 calls"
        );

        // Advance to RewardsConfirm page and verify live ORACLE-LIVE-2 reward page writes.
        assert_eq!(state.on_confirm(), MissionTurnInAction::AdvanceToRewards);
        assert!(driver.sync(&mut player, &state).expect("sync rewards"));
        assert_eq!(driver.synced_phase(), MissionTurnInPhase::RewardsConfirm);
        assert_eq!(
            player.vars.get("reward.rewardsHeader.text"),
            Some(&AsValue::String("MISSION COMPLETE!".to_string()))
        );
        assert_eq!(
            player.vars.get("reward.missionTitle.text"),
            Some(&AsValue::String("Synth Locker Calibration".to_string()))
        );
        assert_eq!(
            player.vars.get("reward.rewards.text"),
            Some(&AsValue::String("REWARDS".to_string()))
        );
        assert_eq!(
            player.vars.get("reward.xpReward.text"),
            Some(&AsValue::String("75 XP".to_string()))
        );
        assert_eq!(
            player.vars.get("reward.tooltips.text"),
            Some(&AsValue::String(
                MISSION_TURNIN_TOOLTIPS_REWARD_GEAR.to_string()
            ))
        );
        assert!(player.calls.iter().any(|(m, a)| {
            m == "reward.SetNumItemChoices" && a == &[AsValue::Number(1.0)]
        }));

        // Complete and close.
        assert_eq!(state.on_confirm(), MissionTurnInAction::AcceptAndComplete);
        assert!(driver.sync(&mut player, &state).expect("sync closed"));
        assert_eq!(driver.synced_phase(), MissionTurnInPhase::Closed);
        assert_eq!(player.vars.get("_root._visible"), Some(&AsValue::Bool(false)));
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages and boots UI_Mission.MissionInterface in Ruffle"]
    fn real_install_mission_turnin_interface_extracts_and_boots_in_ruffle() {
        use std::path::PathBuf;

        let game_root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .or_else(|| std::env::var_os("OW_GAME_DIR"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
                    ),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 install directory not found");

        let bundle = prepare_mission_turnin_swf_bundle(&game_root)
            .expect("prepare_mission_turnin_swf_bundle must extract UI_Mission.MissionInterface");
        assert!(
            bundle.mission_swf.starts_with(b"FWS"),
            "converted UI_Mission.MissionInterface must be uncompressed FWS"
        );
        assert!(
            bundle
                .virtual_assets
                .contains_key(SHARED_WILLOW_MISSION_VIRTUAL_PATH),
            "bundle must stage deferred SharedWillowMission library"
        );
        println!(
            "EXTRACTED UI_Mission.MissionInterface: swf_bytes={} virtual_assets={} imports={:?}",
            bundle.mission_swf.len(),
            bundle.virtual_assets.len(),
            bundle.imported_movies
        );

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new(MISSION_INTERFACE_VIRTUAL_PATH, bundle.mission_swf),
                bundle.virtual_assets,
            )
            .expect("load real UI_Mission.MissionInterface in Ruffle");

        let mut driver = Bl2MissionTurnInDriver::new(handle);
        let boot = driver
            .boot(&mut player)
            .expect("boot UI_Mission.MissionInterface");
        println!("BOOT REPORT: {boot:?}");
        assert!(driver.is_booted());

        // Sync Closed first (matching real play startup on Frame 6 before any cabinet turn-in):
        // must NOT auto-vivify `_root.reward = {}` shadowing Frame 14's SharedWillowMission clip!
        let mut state = MissionTurnInState::new();
        assert!(driver.sync(&mut player, &state).expect("sync initial closed"));

        // Page 1: ReviewTurnIn (`missions` clip on frame 6).
        state.open_turn_in(synthetic_turnin_view());
        assert!(driver.sync(&mut player, &state).expect("sync review page"));
        let review_frame = player
            .get_variable(handle, "_root._currentframe")
            .expect("review frame");
        let title_val = player
            .get_variable(handle, "missions.header.description.text")
            .expect("title text");
        let tip_val = player
            .get_variable(handle, "missions.tooltips.text")
            .expect("tooltips text");
        let assert_clip_visible = |p: &mut RuffleMoviePlayer, clip: &str, expected_x: f64| {
            let alpha = match p.get_variable(handle, &format!("{clip}._alpha")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("{clip}._alpha expected number, got {other:?}"),
            };
            let xscale = match p.get_variable(handle, &format!("{clip}._xscale")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("{clip}._xscale expected number, got {other:?}"),
            };
            let yscale = match p.get_variable(handle, &format!("{clip}._yscale")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("{clip}._yscale expected number, got {other:?}"),
            };
            let x = match p.get_variable(handle, &format!("{clip}._x")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("{clip}._x expected number, got {other:?}"),
            };
            assert!(
                alpha >= 99.0,
                "{clip}._alpha must be 100 after tweenEnd (not stuck at 0), got {alpha}"
            );
            assert!(
                xscale >= 99.0 && yscale >= 99.0,
                "{clip} scale must be 100% after tweenEnd (not stuck at 2%), got ({xscale}, {yscale})"
            );
            assert!(
                (x - expected_x).abs() < 2.0,
                "{clip}._x must be near authored {expected_x} (not off-screen 933/833), got {x}"
            );
        };
        assert_clip_visible(&mut player, "missions", MISSION_TURNIN_MISSIONS_X);
        println!(
            "PAGE 1 (ReviewTurnIn): frame={review_frame:?} title={title_val:?} tips={tip_val:?}"
        );
        assert_eq!(
            title_val,
            AsValue::String("Synth Locker Calibration".to_string())
        );

        // Page 2: RewardsConfirm (`reward` clip imported from SharedWillowMission).
        assert_eq!(state.on_confirm(), MissionTurnInAction::AdvanceToRewards);
        assert!(driver.sync(&mut player, &state).expect("sync rewards page"));
        assert_clip_visible(&mut player, "reward", MISSION_TURNIN_REWARD_X);
        let reward_frame = player
            .get_variable(handle, "_root._currentframe")
            .expect("reward frame");
        let reward_name = player
            .get_variable(handle, "reward._name")
            .expect("reward._name");
        let reward_hdr = player
            .get_variable(handle, "reward.rewardsHeader.text")
            .expect("reward header");
        let reward_title = player
            .get_variable(handle, "reward.missionTitle.text")
            .expect("reward missionTitle");
        let reward_xp = player
            .get_variable(handle, "reward.xpReward.text")
            .expect("reward xpReward");
        println!(
            "PAGE 2 (RewardsConfirm): frame={reward_frame:?} reward._name={reward_name:?} hdr={reward_hdr:?} title={reward_title:?} xp={reward_xp:?}"
        );
        assert!(
            !matches!(reward_name, AsValue::Undefined | AsValue::Null),
            "SharedWillowMission reward clip must instantiate in Ruffle, got {reward_name:?}"
        );
        assert_eq!(
            reward_hdr,
            AsValue::String("MISSION COMPLETE!".to_string())
        );
        assert_eq!(
            reward_title,
            AsValue::String("Synth Locker Calibration".to_string())
        );
        assert_eq!(reward_xp, AsValue::String("75 XP".to_string()));

        // Settle and verify 0 AVM1 churn on idle ticks.
        for _ in 0..usize::from(MISSION_TURNIN_SETTLE_FRAMES) + 2 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        }
        let settled = driver.avm_calls_total();
        for _ in 0..4 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled,
            "real UI_Mission.MissionInterface idle ticks must issue 0 AVM1 calls"
        );

        // Complete & dismiss, then re-open Page 1 -> Page 2 to verify neither `missions` nor
        // `reward` is ever shadowed across repeated modal open/close cycles.
        assert_eq!(state.on_confirm(), MissionTurnInAction::AcceptAndComplete);
        assert!(driver.sync(&mut player, &state).expect("sync closed after reward"));
        state.open_turn_in(synthetic_turnin_view());
        assert!(driver.sync(&mut player, &state).expect("sync reopened review"));
        let reopened_missions = player
            .get_variable(handle, "missions._name")
            .expect("reopened missions._name");
        assert!(
            !matches!(reopened_missions, AsValue::Undefined | AsValue::Null),
            "missions clip must remain a real MovieClip on reopen, got {reopened_missions:?}"
        );
        assert_clip_visible(&mut player, "missions", MISSION_TURNIN_MISSIONS_X);
        assert_eq!(state.on_confirm(), MissionTurnInAction::AdvanceToRewards);
        assert!(driver.sync(&mut player, &state).expect("sync reopened rewards"));
        let reopened_reward = player
            .get_variable(handle, "reward._name")
            .expect("reopened reward._name");
        assert!(
            !matches!(reopened_reward, AsValue::Undefined | AsValue::Null),
            "reward clip must remain a real MovieClip on reopen, got {reopened_reward:?}"
        );
        assert_clip_visible(&mut player, "reward", MISSION_TURNIN_REWARD_X);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 install + wgpu GPU"]
    fn real_install_mission_turnin_gpu_capture_proof() {
        use crate::ui::{Menu3dTilt, RuffleMoviePlayer, UiCompositor};
        use ow_assets::png;
        use ow_ui::movie::MovieDescriptor;
        use std::path::PathBuf;

        let game_root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .or_else(|| std::env::var_os("OW_GAME_DIR"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 install directory not found");

        let bundle = prepare_mission_turnin_swf_bundle(&game_root)
            .expect("extract UI_Mission.MissionInterface");
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        );
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            },
        ))
        .expect("wgpu adapter");
        let (device, queue) = crate::executor::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("mission_turnin_gpu_proof"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            },
        ))
        .expect("wgpu device");
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance.clone(),
            adapter.clone(),
            device.clone(),
            queue.clone(),
            (1280, 720),
        )
        .expect("create wgpu RuffleMoviePlayer");
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new(MISSION_INTERFACE_VIRTUAL_PATH, bundle.mission_swf),
                bundle.virtual_assets,
            )
            .expect("load UI_Mission.MissionInterface into wgpu Ruffle");

        let mut driver = Bl2MissionTurnInDriver::new(handle);
        let _ = driver.boot(&mut player).expect("boot");

        let view = MissionTurnInView {
            title: "My First Gun".to_string(),
            is_story: true,
            level: 1,
            difficulty: "normal".to_string(),
            summary: "Get a gun.".to_string(),
            description: "You just moved five feet and opened a locker. Later, when you're killing skyscraper-sized monsters with a gun that shoots lightning, you'll look back on this moment and be like, \"heh.\"".to_string(),
            turn_in_giver: "Cabinet".to_string(),
            xp_reward: 71,
            cash_reward: 10,
            gear_reward: Some(MissionTurnInGearReward {
                name: "Basic Repeater".to_string(),
                rarity_label: "Common".to_string(),
                rarity_color_hex: "#FFFFFF".to_string(),
                item_type: "Pistol".to_string(),
                manufacturer: "DAHL".to_string(),
                level: 1,
                sell_value: 20,
                special_text: Some("Burst fire while zoomed.".to_string()),
                stats: vec![
                    ("Damage".to_string(), "11".to_string()),
                    ("Accuracy".to_string(), "89.3".to_string()),
                    ("Fire Rate".to_string(), "12.5".to_string()),
                    ("Reload Speed".to_string(), "1.5".to_string()),
                    ("Magazine Size".to_string(), "10".to_string()),
                ],
            }),
            is_accept_vs_turnin: false,
        };
        let mut state = MissionTurnInState::new();
        state.open_turn_in(view);

        let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../local/scratch/mission_turnin_proof");
        std::fs::create_dir_all(&out_dir).expect("mkdir mission_turnin_proof");

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let compositor = UiCompositor::new(&device, format);
        let render_page = |player: &mut RuffleMoviePlayer,
                           driver: &mut Bl2MissionTurnInDriver,
                           state: &MissionTurnInState,
                           tilt: Menu3dTilt,
                           filename: &str| {
            let _ = driver.tick(player, state, 1.0 / 60.0).expect("tick");
            let movie_view = player
                .render_to_texture_view(driver.movie())
                .expect("render movie");
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(filename),
                size: wgpu::Extent3d {
                    width: 1280,
                    height: 720,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: None,
            });
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mission_turnin_bg"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.03,
                                g: 0.07,
                                b: 0.14,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            compositor.encode_with_tilt(&device, &mut encoder, &view, &movie_view, tilt);
            let bytes_per_row = 1280 * 4;
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(bytes_per_row * 720),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(720),
                    },
                },
                wgpu::Extent3d {
                    width: 1280,
                    height: 720,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(Some(encoder.finish()));
            let slice = readback.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let rgba = slice.get_mapped_range().expect("map readback").to_vec();
            readback.unmap();

            // Count pixels visibly distinct from the dark-blue backdrop.
            let lit_px = rgba
                .chunks_exact(4)
                .filter(|px| {
                    let dr = (i32::from(px[0]) - 50).abs();
                    let dg = (i32::from(px[1]) - 76).abs();
                    let db = (i32::from(px[2]) - 105).abs();
                    dr + dg + db > 40
                })
                .count();
            let lit_pct = (lit_px as f64) * 100.0 / (1280.0 * 720.0);
            let path = out_dir.join(filename);
            let png_bytes = png::encode(1280, 720, &rgba).expect("encode png");
            std::fs::write(&path, png_bytes).expect("write png");
            println!(
                "[mission_turnin_proof] {filename}: lit_pct={lit_pct}% -> {}",
                path.display()
            );
            assert!(
                lit_pct > 12.0,
                "{filename} rendered blank/nearly-blank (lit_pct={lit_pct}%)"
            );
        };

        let review_tilt = Menu3dTilt {
            y_rotation_deg: 6.0,
            origin_x: MISSION_TURNIN_MISSIONS_X as f32,
            origin_y: MISSION_TURNIN_SINGLE_MISSION_Y as f32,
            ..Menu3dTilt::identity()
        };
        render_page(
            &mut player,
            &mut driver,
            &state,
            review_tilt,
            "ow_mission_turnin_review.png",
        );

        assert_eq!(state.on_confirm(), MissionTurnInAction::AdvanceToRewards);
        let reward_tilt = Menu3dTilt {
            y_rotation_deg: 6.0,
            origin_x: MISSION_TURNIN_REWARD_X as f32,
            origin_y: MISSION_TURNIN_REWARD_Y as f32,
            ..Menu3dTilt::identity()
        };
        render_page(
            &mut player,
            &mut driver,
            &state,
            reward_tilt,
            "ow_mission_turnin_reward.png",
        );
    }

    #[test]
    fn cabinet_turnin_rewards_card_use_key_click_dismissal_and_reopen_without_deadlock() {
        let mut player = StubTurnInPlayer::new();
        let mut driver = Bl2MissionTurnInDriver::new(MovieHandle::new(1));
        driver.boot(&mut player).expect("stub boot");

        // 0. Syncing Closed on Frame 6 must NOT write `reward._visible` (which would auto-vivify
        //    a plain `_root.reward = {}` shadowing Frame 14's SharedWillowMission MovieClip).
        let mut state = MissionTurnInState::new();
        assert!(driver.sync(&mut player, &state).expect("sync initial closed"));
        assert_eq!(
            player.vars.get("reward._visible"),
            None,
            "closed sync on Frame 6 must not auto-vivify uninstantiated reward clip"
        );

        // 1. Open cabinet turn-in (`My First Gun`-style view with XP, cash, and gear pistol reward).
        state.open_turn_in(synthetic_turnin_view());
        assert!(driver.sync(&mut player, &state).expect("sync review"));
        assert_eq!(player.vars.get("missions._visible"), Some(&AsValue::Bool(true)));
        assert_eq!(
            player.vars.get("reward._visible"),
            None,
            "review sync on Frame 6 must not auto-vivify uninstantiated reward clip"
        );
        assert_eq!(player.vars.get("missions.description.wordWrap"), Some(&AsValue::Bool(true)));
        assert_eq!(player.vars.get("missions.tooltips.wordWrap"), Some(&AsValue::Bool(false)));
        assert_eq!(
            player.vars.get("missions.tooltips.autoSize"),
            Some(&AsValue::String("left".to_string()))
        );

        // Clicking top-right `[X]` close button on Page 1 cancels cleanly without committing.
        assert_eq!(state.on_click_stage(672.0, 146.0), MissionTurnInAction::Cancel);
        assert!(!state.is_open());
        assert!(driver.sync(&mut player, &state).expect("sync closed after X click"));
        assert_eq!(player.vars.get("_root._visible"), Some(&AsValue::Bool(false)));
        assert_eq!(player.vars.get("missions._visible"), Some(&AsValue::Bool(false)));

        // Re-open, confirm via `[E]` (`on_use_key`) -> advances to Page 2 (`RewardsConfirm`) and
        // populates `SetRewardsPageCash`, `SetCardFrame`, `SetGenericInfo`, `SetCardUIStat`,
        // `ToggleCreditsSpinnerForCard`, and unclipped tooltips.
        state.open_turn_in(synthetic_turnin_view());
        assert!(driver.sync(&mut player, &state).expect("sync reopened review"));
        assert_eq!(state.on_use_key(), MissionTurnInAction::AdvanceToRewards);
        assert!(driver.sync(&mut player, &state).expect("sync rewards"));
        assert_eq!(player.vars.get("reward._visible"), Some(&AsValue::Bool(true)));
        assert_eq!(player.vars.get("reward.card1._visible"), Some(&AsValue::Bool(true)));
        assert_eq!(player.vars.get("reward.gearHeader._visible"), Some(&AsValue::Bool(true)));
        assert_eq!(player.vars.get("reward.tooltips.wordWrap"), Some(&AsValue::Bool(false)));
        assert!(player.calls.iter().any(|(m, a)| {
            m == "SetRewardsPageCash" && a == &[AsValue::Number(15.0)]
        }));
        assert!(player.calls.iter().any(|(m, a)| {
            m == "SetCardFrame"
                && a == &[AsValue::Number(1.0), AsValue::String("white".to_string())]
        }));
        assert!(player.calls.iter().any(|(m, a)| {
            m == "SetGenericInfo" && a.get(2) == Some(&AsValue::String("Synth Sidearm".to_string()))
        }));
        assert!(player.calls.iter().any(|(m, a)| {
            m == "SetCardUIStat"
                && a == &[
                    AsValue::Number(1.0),
                    AsValue::Number(1.0),
                    AsValue::String("Damage".to_string()),
                    AsValue::String("12".to_string()),
                ]
        }));

        // Click `[F] Inspect` band toggles inspect, NaN click is ignored, click `[Enter] Accept` completes & closes.
        assert_eq!(state.on_click_stage(f64::NAN, 560.0), MissionTurnInAction::None);
        assert_eq!(state.on_click_stage(460.0, 562.0), MissionTurnInAction::InspectReward);
        assert!(state.is_inspecting_reward());
        assert_eq!(state.on_click_stage(330.0, 562.0), MissionTurnInAction::AcceptAndComplete);
        assert!(!state.is_open());
        assert!(driver.sync(&mut player, &state).expect("sync final dismiss"));
        assert_eq!(player.vars.get("_root._visible"), Some(&AsValue::Bool(false)));
        assert_eq!(player.vars.get("reward._visible"), Some(&AsValue::Bool(false)));
    }
}
