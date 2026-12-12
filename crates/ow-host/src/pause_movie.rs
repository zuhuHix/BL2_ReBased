//! Owner: lane MENU-VP1 (`lane/menu-vp1-native-vendor-and-pause-movies`) & lane
//! P3-PAUSE-AND-VENDOR-PARITY (`lane/p3-pause-and-vendor-parity`).
//! Native Borderlands 2 Scaleform `UI_FrontEnd_TitleMenusClik.TitleMenusClik` Pause Menu driver
//! for `ow-host` over embedded Ruffle 0.7.1 (`crate::ui::RuffleMoviePlayer`) using
//! `ow_assets::swf_movie::PauseMenuSwfBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built cleanly from direct local observation of
//! `UI_FrontEnd_TitleMenusClik.TitleMenusClik` extracted from `Startup.upk` and live-confirmed
//! 2026-12-12 real-game Pause Menu capture (`local/realgame/full_parity_ref/03_real_pause_menu.png`):
//! - Root (`1280x720`, 7 frames; frame 7 stops): places `menu` (`FrontEndMenu`).
//! - `menu` (`FrontEndMenu`): `pauseMenuDeco` (dark vignette + scanline backdrop, visible in Pause),
//!   `lobbyMenuDeco` (hidden in Pause), `SetDecoVisible(bLobbyDecoVisible, bPauseDecoVisible)`, and
//!   `inner` (frame labels `"16x9"` and `"4x3"`).
//! - `menu.inner`:
//!   - `menuHeader.menuHeaderText` (`EditText`): clean `"PAUSE"` heading above the cyan horizontal rule.
//!   - `list` (`ScrollingListSkinned` / `WillowScrollingList`): `ClearListItems()`,
//!     `AddListItem(caption, bDisabled, bNew)`, `CommitListItems()`, `selectedIndex`,
//!     `FocusFirstAvailableListItem()`, `_yrotation` (`15.0` deg in `menu.inner` DoAction).
//!     Stock BL2 Pause entry order (live-confirmed 2026-12-12): `RESUME`, `NETWORK MODE`, `OPTIONS`,
//!     `ACHIEVEMENTS`, `QUIT`.
//!   - `tooltips` (`EditText`): right-aligned bottom-right 2-line footer tooltips
//!     (`[Enter] Select   [Escape] Back` / `[N] Network Mode`).
//!   - `messageOfTheDay`: Main Menu only — hidden (`_visible = false`) in Pause Menu (live-confirmed
//!     2026-12-12).
//!   - `playerList` (`PlayerListClip`): top-right party/session roster shown in Pause Menu
//!     (live-confirmed 2026-12-12): `show()`, `setConnectionQuality("none")`,
//!     `beginConfigureRows(true, 1)`, `configureHeaderInfoRow(0, 0, "myParty", icon, mission, slots)`,
//!     `configurePlayerInfoRow(1, 1, name, level, classIcon, isHost, ...)`,
//!     `configureMessagePromptRow(2..=4, 2, "Invite friend...")`, `endConfigureRows()`.
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Live-confirmed (2026-12-12 real-game capture `03_real_pause_menu.png`): `"PAUSE"` header with
//!   cyan rule, entry order (`RESUME`, `NETWORK MODE`, `OPTIONS`, `ACHIEVEMENTS`, `QUIT`), hidden
//!   `messageOfTheDay`, visible `pauseMenuDeco` backdrop, top-right `playerList` showing active
//!   mission + `[1/4]` + host player plate with level & crown + 3 `"Invite friend..."` rows, and
//!   bottom-right 2-line tooltips.
//! - Observed on installed `TitleMenusClik.swf`: clip hierarchy, frame labels (`"16x9"`, `"4x3"`,
//!   `"myParty"`, `"friendsOnly"`, `"offline"`, `"In"`), `_yrotation` (`15.0`), and AS2 method
//!   signatures on `FrontEndMenu`, `WillowScrollingList`, and `PlayerListClip`.
//! - **UNVERIFIED** host stand-ins: `PauseMenuEntry::ALL` legacy 4-entry ordering for existing
//!   `play.rs` tests, `NetworkMode` / `Achievements` -> `PauseMenuAction::ToggleOptionsHint` action
//!   stand-in until Wave 2 wiring, `defaultClassIcon` empty-path class icon fallback, fallback
//!   click rects, and 3D tilt focal length `1229.0`.
//! - Per `AGENTS.md` rule 1, no game-derived menu prose or SWF bytes are embedded in this module;
//!   unit tests use clean-room synthetic SWFs only (rule 9).

use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory_movie::escape_flash_html;
use crate::inventory_movie::status_tabs::point_in_rect;
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};

/// Clean-room verification record note for this module.
pub const PAUSE_MOVIE_RECORD: &str =
    "observed UI_FrontEnd_TitleMenusClik.TitleMenusClik clip hierarchy, WillowScrollingList & PlayerListClip API; layout live-confirmed 2026-12-12 (03_real_pause_menu.png); host action stand-ins UNVERIFIED";

/// Reference stage width in pixels matching `TitleMenusClik.swf` (`1280x720`).
pub const PAUSE_STAGE_WIDTH: f64 = 1280.0;

/// Reference stage height in pixels matching `TitleMenusClik.swf` (`1280x720`).
pub const PAUSE_STAGE_HEIGHT: f64 = 720.0;

/// Maximum pre-warm frames stepped at 24 fps while booting `TitleMenusClik.swf`
/// (`UNVERIFIED` host bound).
pub const PAUSE_PREWARM_FRAMES: u32 = 32;

/// Default settle frames stepped after boot or state changes before returning to 0-render idle
/// caching (`UNVERIFIED` host choice).
pub const PAUSE_SETTLE_FRAMES: u8 = 4;

/// Default Y-axis 3D tilt in degrees (`menu.inner.list._yrotation = 15` observed in
/// `TitleMenusClik` Sprite 171 DoAction; `UNVERIFIED` in the running game).
pub const DEFAULT_PAUSE_Y_ROTATION_DEG: f64 = 15.0;

/// Universal footer tooltip text colour and size (`#A4E8F3` at `SIZE="15"`, matching StatusMenu;
/// exact point size inside `TitleMenusClik` remains `UNVERIFIED`).
const TOOLTIP_COLOR: &str = "#A4E8F3";
const TOOLTIP_SIZE: u32 = 15;

/// Default `HeaderInfo.icon` frame label observed on `TitleMenusClik` Sprite 116
/// (`"public"`, `"inviteOnly"`, `"friendsOnly"`, `"lan"`, `"offline"`).
const DEFAULT_NETWORK_ICON_FRAME: &str = "friendsOnly";

/// Maximum open party invite rows displayed below the host player row in `playerList`
/// (live-confirmed 2026-12-12: 3 `"Invite friend..."` rows for a `[1/4]` solo session).
const MAX_PLAYER_LIST_INVITE_ROWS: u8 = 3;

/// Fallback `1280x720` pause list bounding box used only when a synthetic mock SWF has no vector
/// geometry for `getBounds(_root)` (`UNVERIFIED` host layout calibration).
const FALLBACK_LIST_X0: f32 = 110.0;
const FALLBACK_LIST_X1: f32 = 520.0;
const FALLBACK_LIST_Y0: f32 = 210.0;
const FALLBACK_LIST_ROW_PITCH: f32 = 54.0;
const FALLBACK_LIST_ROW_HEIGHT: f32 = 46.0;

// ------------------------------------------------------------------------------------------------ state types

/// Selectable entry inside the native Borderlands 2 Pause Menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseMenuEntry {
    Resume,
    NetworkMode,
    Options,
    Achievements,
    ReturnToSanctuary,
    QuitToDesktop,
}

impl PauseMenuEntry {
    /// Legacy 4-entry host pause ordering kept for backwards compatibility with existing `play.rs`
    /// callers and tests (`UNVERIFIED` host ordering).
    pub const ALL: [Self; 4] = [
        PauseMenuEntry::Resume,
        PauseMenuEntry::Options,
        PauseMenuEntry::ReturnToSanctuary,
        PauseMenuEntry::QuitToDesktop,
    ];

    /// Stock Borderlands 2 Pause Menu entry list and order, live-confirmed 2026-12-12
    /// (`03_real_pause_menu.png`: `RESUME`, `NETWORK MODE`, `OPTIONS`, `ACHIEVEMENTS`, `QUIT`).
    pub const BL2_PAUSE_ENTRIES: [Self; 5] = [
        PauseMenuEntry::Resume,
        PauseMenuEntry::NetworkMode,
        PauseMenuEntry::Options,
        PauseMenuEntry::Achievements,
        PauseMenuEntry::QuitToDesktop,
    ];

    /// Display caption pushed to `WillowScrollingList.AddListItem`.
    pub const fn label(self) -> &'static str {
        match self {
            PauseMenuEntry::Resume => "RESUME",
            PauseMenuEntry::NetworkMode => "NETWORK MODE",
            PauseMenuEntry::Options => "OPTIONS",
            PauseMenuEntry::Achievements => "ACHIEVEMENTS",
            PauseMenuEntry::ReturnToSanctuary => "RETURN TO SANCTUARY",
            PauseMenuEntry::QuitToDesktop => "QUIT",
        }
    }

    /// Maps this menu entry to the host [`PauseMenuAction`] triggered on activation.
    ///
    /// `NetworkMode` and `Achievements` route to `ToggleOptionsHint` as an `UNVERIFIED` stand-in
    /// until Wave 2 wires dedicated handlers without breaking existing exhaustive `PauseMenuAction`
    /// matches in `play.rs`.
    pub const fn action(self) -> PauseMenuAction {
        match self {
            PauseMenuEntry::Resume => PauseMenuAction::Resume,
            PauseMenuEntry::NetworkMode => PauseMenuAction::ToggleOptionsHint,
            PauseMenuEntry::Options => PauseMenuAction::ToggleOptionsHint,
            PauseMenuEntry::Achievements => PauseMenuAction::ToggleOptionsHint,
            PauseMenuEntry::ReturnToSanctuary => PauseMenuAction::ReturnToSanctuary,
            PauseMenuEntry::QuitToDesktop => PauseMenuAction::QuitToDesktop,
        }
    }
}

/// Action emitted when the player confirms a [`PauseMenuEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseMenuAction {
    Resume,
    ToggleOptionsHint,
    ReturnToSanctuary,
    QuitToDesktop,
}

/// Plain-data Pause Menu state synchronized into [`Bl2PauseMovieDriver`].
///
/// Strictly `Send` for [`crate::sim::Snapshot::pause_menu`]. Existing `play.rs` callers construct
/// via `PauseMenuState::default()` and mutate fields directly; optional roster fields default
/// cleanly and can be populated by Wave 2 via field assignment or builder helpers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseMenuState {
    pub open: bool,
    pub selected: usize,
    pub map_label: String,
    pub player_summary: String,
    pub entries: Vec<PauseMenuEntry>,
    pub status_note: Option<String>,
    /// Active mission heading shown in top-right `menu.inner.playerList` (falls back to
    /// `map_label`, then `"Plan B"` when `None`; `UNVERIFIED` default stand-in).
    pub active_mission: Option<String>,
    /// Local player display name shown in `playerList` row 1 (falls back to parsing
    /// `player_summary`, then `"Maya"` when `None`; `UNVERIFIED` default stand-in).
    pub player_name: Option<String>,
    /// Local player level shown in `playerList` row 1 (falls back to parsing `player_summary`,
    /// then `8` when `None`; `UNVERIFIED` default stand-in).
    pub player_level: Option<u32>,
    /// Current party size shown in `playerList` slot counter (e.g. `1` in `[1/4]`).
    pub party_count: u8,
    /// Maximum party capacity shown in `playerList` slot counter (e.g. `4` in `[1/4]`).
    pub party_capacity: u8,
    /// Whether the local player is party host (shows the gold crown `partyLeaderIcon`).
    pub is_host: bool,
    /// Optional `HeaderInfo.icon` frame label (`"public"`, `"inviteOnly"`, `"friendsOnly"`,
    /// `"lan"`, `"offline"`). Defaults to `"friendsOnly"` when `None`.
    pub network_icon: Option<String>,
    /// Optional `PlayerInfoClip` class icon movie path (`""` uses `defaultClassIcon`).
    pub class_icon: Option<String>,
    /// Whether OpenWillow's snappy Fast Warp respawn & Fast Travel timing mode is active
    /// (`false` = authentic `ClassicBl2` timings; `true` = `FastWarp` **UNVERIFIED** custom QOL
    /// option). Defaults to `false` in [`Default`] and [`Self::bl2_default`] so existing pause
    /// snapshots and tests stay unchanged until Wave 2 wires `PauseMenuEntry::Options` toggling.
    pub fast_warp_respawn: bool,
}

impl Default for PauseMenuState {
    fn default() -> Self {
        Self {
            open: false,
            selected: 0,
            map_label: String::new(),
            player_summary: String::new(),
            entries: PauseMenuEntry::ALL.to_vec(),
            status_note: None,
            active_mission: None,
            player_name: None,
            player_level: None,
            party_count: 1,
            party_capacity: 4,
            is_host: true,
            network_icon: None,
            class_icon: None,
            fast_warp_respawn: false,
        }
    }
}

impl PauseMenuState {
    /// Constructs a Pause Menu state populated with the live-confirmed 5-entry BL2 Pause list
    /// (`RESUME`, `NETWORK MODE`, `OPTIONS`, `ACHIEVEMENTS`, `QUIT`) and `[1/4]` host defaults
    /// (`UNVERIFIED` stand-in session values until Wave 2 supplies live mission/player state).
    pub fn bl2_default() -> Self {
        Self {
            entries: PauseMenuEntry::BL2_PAUSE_ENTRIES.to_vec(),
            active_mission: Some("Plan B".to_string()),
            player_name: Some("Maya".to_string()),
            player_level: Some(8),
            ..Self::default()
        }
    }

    /// Builder helper setting the active mission title displayed in top-right `playerList`.
    pub fn with_active_mission(mut self, mission: impl Into<String>) -> Self {
        self.active_mission = Some(mission.into());
        self
    }

    /// Builder helper setting local player name and level displayed in top-right `playerList`.
    pub fn with_player(mut self, name: impl Into<String>, level: u32) -> Self {
        self.player_name = Some(name.into());
        self.player_level = Some(level);
        self
    }

    /// Builder helper setting party count, capacity, and host-crown flag in `playerList`.
    pub fn with_party(mut self, count: u8, capacity: u8, is_host: bool) -> Self {
        self.party_count = count;
        self.party_capacity = capacity;
        self.is_host = is_host;
        self
    }

    /// Builder helper setting whether OpenWillow's Fast Warp respawn & Fast Travel mode is active
    /// (`UNVERIFIED` custom QOL option; AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn with_fast_warp_respawn(mut self, enabled: bool) -> Self {
        self.fast_warp_respawn = enabled;
        self
    }

    /// Moves [`Self::selected`] by `delta` (`-1` up, `+1` down), wrapping cleanly via `rem_euclid`.
    pub fn move_selection(&mut self, delta: i32) {
        if self.entries.is_empty() {
            self.selected = 0;
            return;
        }
        let len = self.entries.len() as i64;
        let cur = (self.selected.min(self.entries.len() - 1)) as i64;
        let next = (cur + i64::from(delta)).rem_euclid(len) as usize;
        self.selected = next;
    }

    /// Returns the currently selected [`PauseMenuEntry`], clamping safely if `entries` shrank.
    pub fn selected_entry(&self) -> Option<PauseMenuEntry> {
        if self.entries.is_empty() {
            return None;
        }
        let idx = self.selected.min(self.entries.len() - 1);
        self.entries.get(idx).copied()
    }

    /// Returns the [`PauseMenuAction`] for [`Self::selected_entry`].
    pub fn activate_selected(&self) -> Option<PauseMenuAction> {
        self.selected_entry().map(PauseMenuEntry::action)
    }
}

/// Diagnostic summary of clips discovered during [`Bl2PauseMovieDriver::boot`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PauseBootReport {
    pub has_menu: bool,
    pub has_inner: bool,
    pub has_list: bool,
    pub has_header: bool,
    pub has_tooltips: bool,
    pub has_motd: bool,
    pub has_player_list: bool,
}

// ------------------------------------------------------------------------------------------------ pure formatting helpers

/// Formats the bottom-right 2-line `#A4E8F3` `SIZE="15"` tooltip HTML for `menu.inner.tooltips`
/// matching BL2's 2026-12-12 real-game Pause capture (`03_real_pause_menu.png`).
pub fn format_pause_tooltip_html(status_note: Option<&str>) -> String {
    let line1 = "[Enter] Select   [Escape] Back";
    let line2 = match status_note.map(str::trim).filter(|s| !s.is_empty()) {
        Some(note) => format!("{note}   |   [N] Network Mode"),
        None => "[N] Network Mode".to_string(),
    };
    format!(
        "<p align=\"right\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}\n{}</font></p>",
        escape_flash_html(line1),
        escape_flash_html(&line2),
    )
}

/// Formats the clean `"PAUSE"` heading for `menu.inner.menuHeader.menuHeaderText`, matching BL2's
/// 2026-12-12 real-game Pause capture (`03_real_pause_menu.png`: `"PAUSE"` with cyan rule, without
/// appending map names).
pub fn format_pause_header_html(_map_label: &str) -> String {
    "<font face=\"$WillowCompact\" size=\"26\" color=\"#E6F2FA\">PAUSE</font>".to_string()
}

/// Formats a plain summary HTML block (retained for backwards compatibility; Pause Menu keeps
/// `menu.inner.messageOfTheDay` hidden per live-confirmed 2026-12-12 capture).
pub fn format_pause_summary_html(player_summary: &str, status_note: Option<&str>) -> String {
    let mut parts = Vec::new();
    let summary = player_summary.trim();
    if !summary.is_empty() {
        parts.push(escape_flash_html(summary));
    }
    if let Some(note) = status_note.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!(
            "<font color=\"#FFD100\">{}</font>",
            escape_flash_html(note)
        ));
    }
    format!(
        "<font face=\"$WillowBody\" size=\"15\" color=\"#E6F2FA\">{}</font>",
        parts.join("\n")
    )
}

/// Formats the party slot counter displayed in `menu.inner.playerList` header (`"[1/4]"`).
pub fn format_pause_slot_info(party_count: u8, party_capacity: u8) -> String {
    let cap = party_capacity.max(1);
    let count = party_count.clamp(1, cap);
    format!("[{count}/{cap}]")
}

/// Extracts `(player_name, player_level)` from legacy `PauseMenuState::player_summary` strings
/// (e.g. `"Maya  |  Lv 8  |  $250  |  0 Eridium"` or `"LV 8 Synth Runner"`) when explicit roster
/// fields are unset (`UNVERIFIED` host compatibility parser).
pub fn parse_pause_player_summary(summary: &str) -> (Option<String>, Option<u32>) {
    let trimmed = summary.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    let mut name: Option<String> = None;
    let mut level: Option<u32> = None;

    for segment in trimmed.split('|') {
        let seg = segment.trim();
        if seg.is_empty() {
            continue;
        }
        let lower = seg.to_ascii_lowercase();
        if let Some(rest) = lower
            .strip_prefix("lv ")
            .or_else(|| lower.strip_prefix("lvl "))
            .or_else(|| lower.strip_prefix("level "))
        {
            let offset = seg.len() - rest.len();
            let orig_rest = seg[offset..].trim();
            let mut parts = orig_rest.splitn(2, char::is_whitespace);
            if let Some(num_str) = parts.next()
                && let Ok(lv) = num_str.parse::<u32>()
            {
                level = Some(lv);
                if name.is_none()
                    && let Some(trailing) = parts.next().map(str::trim).filter(|s| !s.is_empty())
                {
                    name = Some(trailing.to_string());
                }
                continue;
            }
        }
        if name.is_none() && !seg.starts_with('$') && !lower.contains("eridium") {
            name = Some(seg.to_string());
        }
    }
    (name, level)
}

fn resolve_player_list_values(state: &PauseMenuState) -> (String, String, String, u32, u8, String, String) {
    let mission = state
        .active_mission
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let m = state.map_label.trim();
            (!m.is_empty()).then_some(m)
        })
        .unwrap_or("Plan B")
        .to_string();

    let (parsed_name, parsed_level) = parse_pause_player_summary(&state.player_summary);
    let player_name = state
        .player_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(parsed_name)
        .unwrap_or_else(|| "Maya".to_string());
    let player_level = state.player_level.or(parsed_level).unwrap_or(8);

    let cap = state.party_capacity.max(1);
    let count = state.party_count.clamp(1, cap);
    let slot_info = format_pause_slot_info(count, cap);
    let invite_rows = cap.saturating_sub(count).min(MAX_PLAYER_LIST_INVITE_ROWS);

    let network_icon = state
        .network_icon
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_NETWORK_ICON_FRAME)
        .to_string();
    let class_icon = state
        .class_icon
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    (
        mission,
        slot_info,
        player_name,
        player_level,
        invite_rows,
        network_icon,
        class_icon,
    )
}

fn hash_pause_state(state: &PauseMenuState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    let mix_opt = |h: &mut u64, opt: Option<&str>| {
        if let Some(s) = opt {
            mix(h, &[1]);
            mix(h, s.as_bytes());
        } else {
            mix(h, &[0]);
        }
        mix(h, &[0xff]);
    };
    mix(&mut h, &[u8::from(state.open)]);
    mix(&mut h, &(state.selected as u64).to_le_bytes());
    mix(&mut h, state.map_label.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, state.player_summary.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, &(state.entries.len() as u64).to_le_bytes());
    for entry in &state.entries {
        mix(
            &mut h,
            &[match entry {
                PauseMenuEntry::Resume => 1,
                PauseMenuEntry::NetworkMode => 2,
                PauseMenuEntry::Options => 3,
                PauseMenuEntry::Achievements => 4,
                PauseMenuEntry::ReturnToSanctuary => 5,
                PauseMenuEntry::QuitToDesktop => 6,
            }],
        );
    }
    mix_opt(&mut h, state.status_note.as_deref());
    mix_opt(&mut h, state.active_mission.as_deref());
    mix_opt(&mut h, state.player_name.as_deref());
    if let Some(lv) = state.player_level {
        mix(&mut h, &[1]);
        mix(&mut h, &lv.to_le_bytes());
    } else {
        mix(&mut h, &[0]);
    }
    mix(
        &mut h,
        &[
            state.party_count,
            state.party_capacity,
            u8::from(state.is_host),
        ],
    );
    mix_opt(&mut h, state.network_icon.as_deref());
    mix_opt(&mut h, state.class_icon.as_deref());
    mix(&mut h, &[u8::from(state.fast_warp_respawn)]);
    h
}

// ------------------------------------------------------------------------------------------------ Bl2PauseMovieDriver

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native
/// `UI_FrontEnd_TitleMenusClik.TitleMenusClik` Pause Menu running inside [`RuffleMoviePlayer`].
pub struct Bl2PauseMovieDriver {
    movie: MovieHandle,
    booted: bool,
    boot_report: PauseBootReport,
    tilt: Menu3dTilt,
    last_entries: Vec<PauseMenuEntry>,
    entry_hit_rects: Vec<[f32; 4]>,
    last_state_hash: Option<u64>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2PauseMovieDriver {
    /// Creates a new driver bound to a loaded `UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf`
    /// [`MovieHandle`].
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            boot_report: PauseBootReport::default(),
            tilt: Menu3dTilt::from_movie_pose(
                DEFAULT_PAUSE_Y_ROTATION_DEG,
                PAUSE_STAGE_WIDTH * 0.5,
                PAUSE_STAGE_HEIGHT * 0.5,
            ),
            last_entries: Vec::new(),
            entry_hit_rects: Vec::new(),
            last_state_hash: None,
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] driven by this Pause Menu driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once [`Self::boot`] has succeeded.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Clip availability detected during [`Self::boot`].
    pub const fn boot_report(&self) -> PauseBootReport {
        self.boot_report
    }

    /// Current stage-space 3D tilt (`menu.inner.list._yrotation`).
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

    /// Currently projected `1280x720` stage-space row hitboxes (1 per entry in `state.entries`).
    pub fn entry_hit_rects(&self) -> &[[f32; 4]] {
        &self.entry_hit_rects
    }

    /// Boots `TitleMenusClik.swf` cleanly within [`PAUSE_PREWARM_FRAMES`], advances past the
    /// 7-frame intro timeline, activates `pauseMenuDeco` via `menu.SetDecoVisible(false, true)`,
    /// selects `menu.inner` `"16x9"`, hides `menu.inner.messageOfTheDay`, settles CLIK intro
    /// tweens via `tweenEnd(true)`, and probes all clips gracefully without panicking if optional
    /// clips are missing in synthetic mocks.
    pub fn boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<PauseBootReport, MovieError> {
        if self.booted {
            return Ok(self.boot_report);
        }

        let mut loaded_ok = false;
        for _ in 0..PAUSE_PREWARM_FRAMES {
            let total = self.get_number(player, "_totalframes")?;
            let loaded = self.get_number(player, "_framesloaded")?;
            if total.is_finite() && total > 0.0 && loaded.is_finite() && loaded >= total {
                loaded_ok = true;
                break;
            }
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        if !loaded_ok {
            return Err(MovieError::Backend(
                "TitleMenusClik pause menu movie did not finish loading frames within boot budget"
                    .to_string(),
            ));
        }

        // Advance to the final settled frame (`frame 7` in real `TitleMenusClik.swf`).
        let total = self.get_number(player, "_totalframes")?;
        if total.is_finite() && total > 1.0 {
            let target = total.round().min(7.0);
            let _ = self.invoke_raw(player, "gotoAndStop", &[AsValue::Number(target)]);
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }

        let has_menu = self.clip_exists(player, "menu")?;
        let has_inner = has_menu && self.clip_exists(player, "menu.inner")?;
        let has_list = has_inner && self.clip_exists(player, "menu.inner.list")?;
        let has_header =
            has_inner && self.clip_exists(player, "menu.inner.menuHeader.menuHeaderText")?;
        let has_tooltips = has_inner && self.clip_exists(player, "menu.inner.tooltips")?;
        let has_motd = has_inner && self.clip_exists(player, "menu.inner.messageOfTheDay")?;
        let has_player_list = has_inner && self.clip_exists(player, "menu.inner.playerList")?;

        if has_menu {
            let _ = self.invoke_raw(
                player,
                "menu.SetDecoVisible",
                &[AsValue::Bool(false), AsValue::Bool(true)],
            );
            if self.clip_exists(player, "menu.lobbyMenuDeco")? {
                let _ = self.set_bool(player, "menu.lobbyMenuDeco._visible", false);
            }
            if self.clip_exists(player, "menu.pauseMenuDeco")? {
                let _ = self.set_bool(player, "menu.pauseMenuDeco._visible", true);
            }
        }
        if has_inner {
            let _ = self.invoke_raw(
                player,
                "menu.inner.gotoAndStop",
                &[AsValue::String("16x9".to_string())],
            );
            // Real BL2 Pause Menu never displays the Main Menu MOTD splatter (live-confirmed 2026-12-12).
            if has_motd {
                let _ = self.set_bool(player, "menu.inner.messageOfTheDay._visible", false);
            }
        }

        self.boot_report = PauseBootReport {
            has_menu,
            has_inner,
            has_list,
            has_header,
            has_tooltips,
            has_motd,
            has_player_list,
        };
        self.finish_intro_tweens(player);
        self.update_3d_tilt(player)?;
        self.booted = true;
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        self.last_frames_stepped = player.frames_stepped(self.movie).unwrap_or(0);
        Ok(self.boot_report)
    }

    /// Diff-pushes `state` into the booted `TitleMenusClik` Pause Menu movie.
    ///
    /// Returns `Ok(true)` when state changed and was pushed into AVM1, or `Ok(false)` when
    /// skipped via diff-caching (issuing **0 AVM1 calls** once settled).
    pub fn sync_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMenuState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.boot(player)?;
        }

        let state_hash = hash_pause_state(state);
        let state_changed = self.last_state_hash != Some(state_hash);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(false);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        if !state_changed {
            if frame_advanced {
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if self.settle_frames_remaining == 0 {
                    self.finish_intro_tweens(player);
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets(player, state)?;
                }
            }
            return Ok(false);
        }

        self.sync_state_inner(player, state)?;
        self.last_state_hash = Some(state_hash);
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        self.finish_intro_tweens(player);
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player, state)?;
        Ok(true)
    }

    /// Hit-tests normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` against the
    /// pause menu entries and returns the clicked entry index in `0..state.entries.len()`.
    pub fn hit_test_click(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &PauseMenuState,
    ) -> Option<usize> {
        if !state.open
            || state.entries.is_empty()
            || !norm_x.is_finite()
            || !norm_y.is_finite()
            || !(0.0..=1.0).contains(&norm_x)
            || !(0.0..=1.0).contains(&norm_y)
        {
            return None;
        }
        let stage_x = norm_x * (PAUSE_STAGE_WIDTH as f32);
        let stage_y = norm_y * (PAUSE_STAGE_HEIGHT as f32);
        let count = state.entries.len();

        if self.entry_hit_rects.len() == count {
            for (idx, rect) in self.entry_hit_rects.iter().enumerate() {
                if point_in_rect(stage_x, stage_y, *rect) {
                    return Some(idx);
                }
            }
            return None;
        }

        // Fallback deterministic row boxes if `hit_test_click` is queried before first sync.
        for idx in 0..count {
            let y0 = FALLBACK_LIST_Y0 + (idx as f32) * FALLBACK_LIST_ROW_PITCH;
            let rect = [FALLBACK_LIST_X0, y0, FALLBACK_LIST_X1, y0 + FALLBACK_LIST_ROW_HEIGHT];
            if point_in_rect(stage_x, stage_y, rect) {
                return Some(idx);
            }
        }
        None
    }

    // -------------------------------------------------------------------------------------------- internal sync

    fn finish_intro_tweens(&mut self, player: &mut RuffleMoviePlayer) {
        for clip in [
            "menu",
            "menu.pauseMenuDeco",
            "menu.inner",
            "menu.inner.menuHeader",
            "menu.inner.list",
            "menu.inner.playerList",
        ] {
            let _ = self.invoke_raw(player, &format!("{clip}.tweenEnd"), &[AsValue::Bool(true)]);
        }
    }

    fn sync_state_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMenuState,
    ) -> Result<(), MovieError> {
        if self.boot_report.has_menu {
            let _ = self.set_bool(player, "menu._visible", state.open);
            if !state.open {
                return Ok(());
            }
            let _ = self.invoke_raw(
                player,
                "menu.SetDecoVisible",
                &[AsValue::Bool(false), AsValue::Bool(true)],
            );
            if self.clip_exists(player, "menu.lobbyMenuDeco")? {
                let _ = self.set_bool(player, "menu.lobbyMenuDeco._visible", false);
            }
            if self.clip_exists(player, "menu.pauseMenuDeco")? {
                let _ = self.set_bool(player, "menu.pauseMenuDeco._visible", true);
            }
        } else if !state.open {
            return Ok(());
        }

        // 1. Header (`menu.inner.menuHeader.menuHeaderText`): clean "PAUSE" with cyan rule.
        if self.boot_report.has_header {
            let header_html = format_pause_header_html(&state.map_label);
            let _ = self.set_html_text(player, "menu.inner.menuHeader.menuHeaderText", &header_html);
        }

        // 2. Scrolling list (`menu.inner.list` — `WillowScrollingList`).
        if self.boot_report.has_list {
            if self.last_entries != state.entries {
                let _ = self.invoke_raw(player, "menu.inner.list.ClearListItems", &[]);
                for entry in &state.entries {
                    let _ = self.invoke_raw(
                        player,
                        "menu.inner.list.AddListItem",
                        &[
                            AsValue::String(entry.label().to_string()),
                            AsValue::Bool(false),
                            AsValue::Bool(false),
                        ],
                    );
                }
                let _ = self.invoke_raw(player, "menu.inner.list.CommitListItems", &[]);
                self.last_entries = state.entries.clone();
            }
            if !state.entries.is_empty() {
                let clamped = state.selected.min(state.entries.len() - 1);
                let _ = self.set_number(
                    player,
                    "menu.inner.list.selectedIndex",
                    clamped as f64,
                );
            }
        }

        // 3. Message of the Day (`menu.inner.messageOfTheDay`): ALWAYS hidden in Pause Menu
        //    (Main Menu only; live-confirmed 2026-12-12 `03_real_pause_menu.png`).
        if self.boot_report.has_motd {
            let _ = self.set_bool(player, "menu.inner.messageOfTheDay._visible", false);
        }

        // 4. Top-right session roster (`menu.inner.playerList` — `PlayerListClip`):
        //    active mission + `[1/4]` header, host player plate with level & crown, and up to
        //    3 `"Invite friend..."` rows (live-confirmed 2026-12-12 `03_real_pause_menu.png`).
        if self.boot_report.has_player_list {
            self.sync_player_list(player, state)?;
        }

        // 5. Right-aligned 2-line `#A4E8F3` `SIZE="15"` footer tooltips (`menu.inner.tooltips`).
        if self.boot_report.has_tooltips {
            let tip_html = format_pause_tooltip_html(state.status_note.as_deref());
            let _ = self.set_html_text(player, "menu.inner.tooltips", &tip_html);
        }

        Ok(())
    }

    fn sync_player_list(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMenuState,
    ) -> Result<(), MovieError> {
        let (mission, slot_info, player_name, player_level, invite_rows, network_icon, class_icon) =
            resolve_player_list_values(state);

        let pl = "menu.inner.playerList";
        let _ = self.set_bool(player, &format!("{pl}._visible"), true);
        let _ = self.invoke_raw(player, &format!("{pl}.show"), &[]);
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.setConnectionQuality"),
            &[AsValue::String("none".to_string())],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.beginConfigureRows"),
            &[AsValue::Bool(true), AsValue::Number(1.0)],
        );
        // Row 0: mission header + `[1/4]` slot count (`HeaderInfo`).
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configureHeaderInfoRow"),
            &[
                AsValue::Number(0.0),
                AsValue::Number(0.0),
                AsValue::String("myParty".to_string()),
                AsValue::String(network_icon),
                AsValue::String(mission),
                AsValue::String(slot_info),
            ],
        );
        // Row 1: local host player plate (`PlayerInfoClip`, blue plate, level, crown).
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configurePlayerInfoRow"),
            &[
                AsValue::Number(1.0),
                AsValue::Number(1.0),
                AsValue::String(player_name),
                AsValue::Number(f64::from(player_level)),
                AsValue::String(class_icon),
                AsValue::Bool(state.is_host),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Number(0.0),
                AsValue::Bool(false),
            ],
        );
        // Rows 2..=4: open co-op slots (`"Invite friend..."`).
        for idx in 0..invite_rows {
            let row_idx = 2.0 + f64::from(idx);
            let _ = self.invoke_raw(
                player,
                &format!("{pl}.configureMessagePromptRow"),
                &[
                    AsValue::Number(row_idx),
                    AsValue::Number(2.0),
                    AsValue::String("Invite friend...".to_string()),
                ],
            );
        }
        let _ = self.invoke_raw(player, &format!("{pl}.endConfigureRows"), &[]);
        for arrow in ["moreUp", "moreDown"] {
            let arrow_path = format!("{pl}.{arrow}");
            if self.clip_exists(player, &arrow_path)? {
                let _ = self.set_bool(player, &format!("{arrow_path}._visible"), false);
            }
        }
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let yrot = if self.boot_report.has_list {
            self.get_number(player, "menu.inner.list._yrotation")?
        } else {
            f64::NAN
        };
        let ox = if self.boot_report.has_inner {
            self.get_number(player, "menu.inner._x")?
        } else {
            f64::NAN
        };
        let oy = if self.boot_report.has_inner {
            self.get_number(player, "menu.inner._y")?
        } else {
            f64::NAN
        };
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_PAUSE_Y_ROTATION_DEG
        };
        let x = if ox.is_finite() && ox.abs() > 0.01 {
            ox
        } else {
            PAUSE_STAGE_WIDTH * 0.5
        };
        let y = if oy.is_finite() && oy.abs() > 0.01 {
            oy
        } else {
            PAUSE_STAGE_HEIGHT * 0.5
        };
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    fn refresh_hit_targets(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMenuState,
    ) -> Result<(), MovieError> {
        self.entry_hit_rects.clear();
        if !state.open || state.entries.is_empty() {
            return Ok(());
        }

        let count = state.entries.len();
        let list_bounds = if self.boot_report.has_list {
            self.read_bounds_root(player, "menu.inner.list")?
        } else {
            None
        };

        if let Some(b) = list_bounds
            && b.width() > 20.0
            && b.height() > 20.0
        {
            let projected = self.tilt.project_rect_f32(b);
            let total_h = (projected[3] - projected[1]).max(1.0);
            let row_h = (total_h / (count as f32)).min(FALLBACK_LIST_ROW_PITCH);
            for idx in 0..count {
                let y0 = projected[1] + (idx as f32) * row_h;
                let y1 = y0 + row_h * 0.92;
                self.entry_hit_rects
                    .push([projected[0], y0, projected[2], y1]);
            }
            return Ok(());
        }

        for idx in 0..count {
            let y0 = FALLBACK_LIST_Y0 + (idx as f32) * FALLBACK_LIST_ROW_PITCH;
            self.entry_hit_rects.push([
                FALLBACK_LIST_X0,
                y0,
                FALLBACK_LIST_X1,
                y0 + FALLBACK_LIST_ROW_HEIGHT,
            ]);
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- AVM1 helpers

    fn clip_exists(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
        // Real Flash `MovieClip` / `TextField` instances serialize to `Undefined`/`Null` directly
        // across `ExternalInterface`, so probe scalar `_name` first, then `_x`, then the object
        // itself (for synthetic plain-Object mocks).
        let name = player.get_variable(self.movie, &format!("{path}._name"))?;
        self.avm_calls_total += 1;
        if let AsValue::String(s) = name
            && !s.is_empty()
        {
            return Ok(true);
        }
        let x = player.get_variable(self.movie, &format!("{path}._x"))?;
        self.avm_calls_total += 1;
        if let AsValue::Number(n) = x
            && n.is_finite()
        {
            return Ok(true);
        }
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(!matches!(val, AsValue::Undefined | AsValue::Null))
    }

    fn set_html_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        html: &str,
    ) -> Result<(), MovieError> {
        self.set_bool(player, &format!("{path}.html"), true)?;
        self.set_string(player, &format!("{path}.htmlText"), html)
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
}

// ------------------------------------------------------------------------------------------------ unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use ow_ui::movie::MovieDescriptor;

    /// Clean-room synthetic mock SWF mirroring `TitleMenusClik.swf` (`menu`, `menu.pauseMenuDeco`,
    /// `menu.lobbyMenuDeco`, `menu.inner`, `menuHeader.menuHeaderText`, `list`, `tooltips`,
    /// `messageOfTheDay`, `playerList`) (AGENTS.md rule 9 — zero game payloads).
    fn build_synthetic_pause_swf(include_list_and_motd: bool) -> Vec<u8> {
        use ruffle_core::swf::{
            self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips,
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
        let define_recorder = |buf: &mut Vec<u8>,
                               parent: &[&str],
                               method_name: &str,
                               params: &[&str],
                               stores: &[(&str, &str)]| {
            let mut body = Vec::new();
            for &(dst, param) in stores {
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, dst);
                push_str(&mut body, param);
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
            }
            body.push(OP_END);

            let mut hdr = Vec::new();
            hdr.push(0);
            hdr.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for p in params {
                hdr.extend_from_slice(p.as_bytes());
                hdr.push(0);
            }
            hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());

            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method_name);
            buf.push(OP_DEFINE_FUNCTION);
            buf.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            buf.extend_from_slice(&hdr);
            buf.extend_from_slice(&body);
            buf.push(OP_SET_MEMBER);
        };

        let mut asm = Vec::new();
        init_child(&mut asm, &[], "menu");
        init_child(&mut asm, &["menu"], "pauseMenuDeco");
        init_child(&mut asm, &["menu"], "lobbyMenuDeco");
        init_child(&mut asm, &["menu"], "inner");
        set_num(&mut asm, &["menu", "inner"], "_x", 640);
        set_num(&mut asm, &["menu", "inner"], "_y", 360);
        init_child(&mut asm, &["menu", "inner"], "menuHeader");
        init_child(&mut asm, &["menu", "inner", "menuHeader"], "menuHeaderText");
        init_child(&mut asm, &["menu", "inner"], "tooltips");
        init_child(&mut asm, &["menu", "inner"], "playerList");
        init_child(&mut asm, &["menu", "inner", "playerList"], "moreUp");
        init_child(&mut asm, &["menu", "inner", "playerList"], "moreDown");

        define_recorder(
            &mut asm,
            &["menu"],
            "SetDecoVisible",
            &["lobby", "pause"],
            &[("rec_deco_lobby", "lobby"), ("rec_deco_pause", "pause")],
        );
        define_recorder(
            &mut asm,
            &["menu"],
            "tweenEnd",
            &["snap"],
            &[("rec_menu_tween_end", "snap")],
        );
        define_recorder(
            &mut asm,
            &["menu", "inner"],
            "gotoAndStop",
            &["aspect"],
            &[("rec_aspect", "aspect")],
        );
        define_recorder(
            &mut asm,
            &["menu", "inner", "playerList"],
            "beginConfigureRows",
            &["clr", "sticky"],
            &[("rec_pl_sticky", "sticky")],
        );
        define_recorder(
            &mut asm,
            &["menu", "inner", "playerList"],
            "configureHeaderInfoRow",
            &["idx", "tid", "party", "icon", "mission", "slots"],
            &[
                ("rec_pl_party", "party"),
                ("rec_pl_icon", "icon"),
                ("rec_pl_mission", "mission"),
                ("rec_pl_slots", "slots"),
            ],
        );
        define_recorder(
            &mut asm,
            &["menu", "inner", "playerList"],
            "configurePlayerInfoRow",
            &[
                "idx", "tid", "tag", "lv", "cls", "host", "ve", "vm", "vt", "pc", "cd", "q",
                "hub",
            ],
            &[
                ("rec_pl_name", "tag"),
                ("rec_pl_level", "lv"),
                ("rec_pl_host", "host"),
            ],
        );
        define_recorder(
            &mut asm,
            &["menu", "inner", "playerList"],
            "configureMessagePromptRow",
            &["idx", "tid", "txt"],
            &[("rec_pl_last_invite_idx", "idx"), ("rec_pl_invite_txt", "txt")],
        );
        define_recorder(
            &mut asm,
            &["menu", "inner", "playerList"],
            "endConfigureRows",
            &[],
            &[],
        );

        if include_list_and_motd {
            init_child(&mut asm, &["menu", "inner"], "list");
            set_num(&mut asm, &["menu", "inner", "list"], "_yrotation", 15);
            init_child(&mut asm, &["menu", "inner"], "messageOfTheDay");
            init_child(&mut asm, &["menu", "inner", "messageOfTheDay"], "inner");
            init_child(
                &mut asm,
                &["menu", "inner", "messageOfTheDay", "inner"],
                "motdHeader",
            );
            init_child(
                &mut asm,
                &["menu", "inner", "messageOfTheDay", "inner"],
                "motdBody",
            );

            define_recorder(&mut asm, &["menu", "inner", "list"], "ClearListItems", &[], &[]);
            define_recorder(
                &mut asm,
                &["menu", "inner", "list"],
                "AddListItem",
                &["cap", "dis", "isnew"],
                &[("rec_last_item", "cap")],
            );
            define_recorder(&mut asm, &["menu", "inner", "list"], "CommitListItems", &[], &[]);
        }

        asm.push(OP_STOP);
        asm.push(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(24.0),
            num_frames: 7,
        };
        let mut tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&asm),
            Tag::ShowFrame,
        ];
        for _ in 1..7 {
            tags.push(Tag::ShowFrame);
        }
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic pause SWF must serialize");
        out
    }

    fn build_minimal_empty_swf(frame_count: u16) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0x00);
        body.extend_from_slice(&[0x00, 24]);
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
    fn pause_menu_state_wraps_selection_and_maps_actions() {
        let mut state = PauseMenuState::default();
        assert!(!state.open);
        assert_eq!(state.entries.len(), 4);
        assert_eq!(state.selected_entry(), Some(PauseMenuEntry::Resume));
        assert_eq!(state.activate_selected(), Some(PauseMenuAction::Resume));

        // Wrap backwards from 0 -> 3 (`QuitToDesktop`, displayed as `"QUIT"`).
        state.move_selection(-1);
        assert_eq!(state.selected, 3);
        assert_eq!(state.selected_entry(), Some(PauseMenuEntry::QuitToDesktop));
        assert_eq!(state.activate_selected(), Some(PauseMenuAction::QuitToDesktop));
        assert_eq!(PauseMenuEntry::QuitToDesktop.label(), "QUIT");

        // Wrap forwards from 3 -> 0 (`Resume`).
        state.move_selection(1);
        assert_eq!(state.selected, 0);
        assert_eq!(state.selected_entry(), Some(PauseMenuEntry::Resume));

        // Jump by +2 -> `ReturnToSanctuary`, then -5 -> wraps via rem_euclid to 1 (`Options`).
        state.move_selection(2);
        assert_eq!(state.activate_selected(), Some(PauseMenuAction::ReturnToSanctuary));
        state.move_selection(-5);
        assert_eq!(state.selected, 1);
        assert_eq!(state.activate_selected(), Some(PauseMenuAction::ToggleOptionsHint));

        // Stock 5-entry BL2 Pause Menu list & order.
        let bl2_labels: Vec<&str> = PauseMenuEntry::BL2_PAUSE_ENTRIES
            .iter()
            .map(|e| e.label())
            .collect();
        assert_eq!(
            bl2_labels,
            vec!["RESUME", "NETWORK MODE", "OPTIONS", "ACHIEVEMENTS", "QUIT"]
        );
        let bl2_state = PauseMenuState::bl2_default();
        assert_eq!(bl2_state.entries.len(), 5);
        assert_eq!(bl2_state.selected_entry(), Some(PauseMenuEntry::Resume));

        // Empty list stays safe.
        state.entries.clear();
        state.move_selection(1);
        assert_eq!(state.selected, 0);
        assert_eq!(state.selected_entry(), None);
    }

    #[test]
    fn pause_format_helpers_match_bl2_layout_and_summary_parser() {
        // Header always reads clean "PAUSE" without map suffix.
        let hdr = format_pause_header_html("SynthSector_P");
        assert!(hdr.contains(">PAUSE<"), "expected clean PAUSE header, got {hdr}");
        assert!(!hdr.contains("SYNTHSECTOR"), "must not append map name: {hdr}");

        // Right-aligned 2-line tooltips.
        let tip = format_pause_tooltip_html(None);
        assert!(tip.contains("align=\"right\""), "expected right-aligned tooltips: {tip}");
        assert!(tip.contains("[Enter] Select   [Escape] Back"), "got {tip}");
        assert!(tip.contains("\n[N] Network Mode"), "expected 2-line tooltip: {tip}");

        assert_eq!(format_pause_slot_info(1, 4), "[1/4]");
        assert_eq!(format_pause_slot_info(0, 4), "[1/4]");
        assert_eq!(format_pause_slot_info(5, 4), "[4/4]");

        assert_eq!(
            parse_pause_player_summary("SynthAgent  |  Lv 12  |  $500  |  3 Eridium"),
            (Some("SynthAgent".to_string()), Some(12))
        );
        assert_eq!(
            parse_pause_player_summary("LV 8 Synth Runner"),
            (Some("Synth Runner".to_string()), Some(8))
        );
    }

    #[test]
    fn synthetic_pause_driver_boots_syncs_state_and_diff_skips() {
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic pause SWF");

        let mut driver = Bl2PauseMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("pause boot must succeed");
        assert!(driver.is_booted());
        assert!(report.has_menu);
        assert!(report.has_inner);
        assert!(report.has_list);
        assert!(report.has_header);
        assert!(report.has_tooltips);
        assert!(report.has_motd);
        assert!(report.has_player_list);
        assert_eq!(
            player.get_variable(handle, "rec_deco_lobby").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_deco_pause").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "menu.pauseMenuDeco._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "menu.lobbyMenuDeco._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.inner.messageOfTheDay._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_menu_tween_end").unwrap(),
            AsValue::Bool(true)
        );
        assert!((driver.menu_tilt().y_rotation_deg - 15.0).abs() < 0.01);

        let mut state = PauseMenuState::bl2_default()
            .with_active_mission("Synth Mission Alpha")
            .with_player("SynthRunner", 11)
            .with_party(1, 4, true);
        state.open = true;
        state.selected = 1;
        state.map_label = "Synth Sector <01>".to_string();
        state.status_note = Some("Options preview active".to_string());
        assert!(driver.sync_state(&mut player, &state).unwrap());

        assert_eq!(
            player.get_variable(handle, "menu._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.inner.messageOfTheDay._visible")
                .unwrap(),
            AsValue::Bool(false),
            "MOTD splatter must stay hidden on Pause Menu"
        );
        assert_eq!(
            player.get_variable(handle, "menu.inner.playerList._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_mission").unwrap(),
            AsValue::String("Synth Mission Alpha".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_slots").unwrap(),
            AsValue::String("[1/4]".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_name").unwrap(),
            AsValue::String("SynthRunner".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_level").unwrap(),
            AsValue::Number(11.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_host").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_last_invite_idx").unwrap(),
            AsValue::Number(4.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_invite_txt").unwrap(),
            AsValue::String("Invite friend...".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "menu.inner.list.selectedIndex").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_last_item").unwrap(),
            AsValue::String("QUIT".to_string())
        );
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains(">PAUSE<"), "got {s}"),
            other => panic!("expected header htmlText, got {other:?}"),
        }
        match player
            .get_variable(handle, "menu.inner.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("align=\"right\""), "expected right alignment, got {s}");
                assert!(s.contains("#A4E8F3"), "expected #A4E8F3 tooltip, got {s}");
                assert!(s.contains("size=\"15\""), "expected size=15 tooltip, got {s}");
                assert!(s.contains("[Escape] Back"), "expected back hint, got {s}");
                assert!(s.contains("[N] Network Mode"), "expected network hint, got {s}");
            }
            other => panic!("expected tooltips htmlText, got {other:?}"),
        }

        // Settle and verify 0 AVM1 calls on idle ticks.
        for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &state).unwrap());
        }
        assert!(!driver.needs_settle_frames());
        let calls_settled = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(!driver.sync_state(&mut player, &state).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_settled,
            "idle settled pause driver must issue 0 AVM1 calls"
        );

        // Move selection -> pushes update.
        state.move_selection(1);
        assert!(driver.sync_state(&mut player, &state).unwrap());
        assert_eq!(
            player.get_variable(handle, "menu.inner.list.selectedIndex").unwrap(),
            AsValue::Number(2.0)
        );
    }

    #[test]
    fn pause_menu_fast_warp_respawn_flag_defaults_false_and_triggers_diff_sync() {
        // Default and bl2_default both keep fast_warp_respawn = false and preserve stock BL2 entries.
        let def = PauseMenuState::default();
        assert!(!def.fast_warp_respawn);
        let bl2 = PauseMenuState::bl2_default();
        assert!(!bl2.fast_warp_respawn);
        assert_eq!(bl2.entries, PauseMenuEntry::BL2_PAUSE_ENTRIES.to_vec());

        // Builder sets fast_warp_respawn cleanly without altering BL2_PAUSE_ENTRIES.
        let mut state = PauseMenuState::bl2_default().with_fast_warp_respawn(true);
        assert!(state.fast_warp_respawn);
        assert_eq!(state.entries, PauseMenuEntry::BL2_PAUSE_ENTRIES.to_vec());
        state.open = true;

        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic pause SWF");
        let mut driver = Bl2PauseMovieDriver::new(handle);
        assert!(driver.sync_state(&mut player, &state).unwrap());

        for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &state).unwrap());
        }
        assert!(!driver.needs_settle_frames());

        // Toggling fast_warp_respawn invalidates the diff cache and triggers a fresh sync.
        state.fast_warp_respawn = false;
        assert!(driver.sync_state(&mut player, &state).unwrap());
    }

    #[test]
    fn pause_hit_test_click_selects_entries_and_rejects_closed_or_oob() {
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic pause SWF");
        let mut driver = Bl2PauseMovieDriver::new(handle);
        let mut state = PauseMenuState {
            open: true,
            ..PauseMenuState::default()
        };
        driver.sync_state(&mut player, &state).unwrap();

        for idx in 0..state.entries.len() {
            let cx = (0.5 * (FALLBACK_LIST_X0 + FALLBACK_LIST_X1)) / (PAUSE_STAGE_WIDTH as f32);
            let cy = (FALLBACK_LIST_Y0
                + (idx as f32) * FALLBACK_LIST_ROW_PITCH
                + 0.5 * FALLBACK_LIST_ROW_HEIGHT)
                / (PAUSE_STAGE_HEIGHT as f32);
            assert_eq!(driver.hit_test_click(cx, cy, &state), Some(idx));
        }

        // Outside list -> None; out-of-range / NaN -> None; closed menu -> None.
        assert_eq!(driver.hit_test_click(0.95, 0.95, &state), None);
        assert_eq!(driver.hit_test_click(f32::NAN, 0.3, &state), None);
        assert_eq!(driver.hit_test_click(-0.1, 0.3, &state), None);
        state.open = false;
        assert_eq!(driver.hit_test_click(0.25, 0.32, &state), None);
    }

    #[test]
    fn pause_driver_handles_missing_clips_and_broken_movie_gracefully() {
        let swf = build_synthetic_pause_swf(false);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/PartialPause.swf",
                swf,
            ))
            .expect("load partial pause SWF");
        let mut driver = Bl2PauseMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("partial pause SWF must boot");
        assert!(report.has_menu);
        assert!(!report.has_list);
        assert!(!report.has_motd);
        let state = PauseMenuState {
            open: true,
            ..PauseMenuState::default()
        };
        assert!(driver.sync_state(&mut player, &state).unwrap());

        // Broken 0-frame SWF -> returns error cleanly.
        let bad = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/Broken.swf",
                build_minimal_empty_swf(0),
            ))
            .expect("load empty SWF");
        let mut bad_driver = Bl2PauseMovieDriver::new(bad);
        assert!(bad_driver.boot(&mut player).is_err());
        assert!(!bad_driver.is_booted());
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages and runs headless Ruffle"]
    fn real_install_pause_movie_driver_boots_and_syncs_headless() {
        use std::path::PathBuf;
        let game_root = std::env::var_os("OPENWILLOW_BL2")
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
            .expect("Borderlands 2 install not found");
        let bundle = ow_assets::swf_movie::prepare_pause_menu_swf_bundle(&game_root)
            .expect("prepare_pause_menu_swf_bundle");
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new(
                    "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                    bundle.pause_swf,
                ),
                bundle.virtual_assets,
            )
            .expect("load real TitleMenusClik.swf");
        let mut driver = Bl2PauseMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("real pause boot");
        assert!(report.has_menu, "expected menu clip");
        assert!(report.has_inner, "expected menu.inner clip");
        assert!(report.has_list, "expected menu.inner.list clip");
        assert!(report.has_header, "expected menu.inner.menuHeader.menuHeaderText");
        assert!(report.has_tooltips, "expected menu.inner.tooltips");
        assert!(report.has_player_list, "expected menu.inner.playerList clip");

        let mut state = PauseMenuState::bl2_default()
            .with_active_mission("Synth Objective")
            .with_player("SynthHero", 8)
            .with_party(1, 4, true);
        state.open = true;
        assert!(driver.sync_state(&mut player, &state).unwrap());
        let _ = player.advance(handle, 1.0 / 24.0).unwrap();

        assert_eq!(
            player.get_variable(handle, "menu.pauseMenuDeco._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "menu.lobbyMenuDeco._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.inner.messageOfTheDay._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "menu.inner.playerList._visible").unwrap(),
            AsValue::Bool(true)
        );
        match player
            .get_variable(
                handle,
                "menu.inner.playerList.clipEntry0.headerInfo.slotInfo.text",
            )
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains("[1/4]"), "expected [1/4] slot info, got {s}"),
            other => panic!("expected playerList slotInfo string, got {other:?}"),
        }
        match player
            .get_variable(
                handle,
                "menu.inner.playerList.clipEntry1.playerInfo.level.text",
            )
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains('8'), "expected level 8, got {s}"),
            other => panic!("expected playerList level string, got {other:?}"),
        }
        match player
            .get_variable(
                handle,
                "menu.inner.playerList.clipEntry2.messagePrompt.inner.dispText.text",
            )
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("Invite friend..."), "expected Invite friend... row, got {s}")
            }
            other => panic!("expected invite prompt text, got {other:?}"),
        }
    }
}
