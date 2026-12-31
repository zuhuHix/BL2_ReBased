//! Owner: lane MENU-VP1 (`lane/menu-vp1-native-vendor-and-pause-movies`), lane
//! P3-PAUSE-AND-VENDOR-PARITY (`lane/p3-pause-and-vendor-parity`), lane
//! WB3-FRONTEND-MAIN-MENU-AND-CHARACTER-SELECT (`lane/wb3-frontend-main-menu-and-character-select`),
//! lane WD4 (`lane/wd4-transparent-frontend-backdrop-and-podium`), lane WE3
//! (`lane/we3-menumap-stage-extractor-and-camera`), lane POLISH-UI
//! (`lane/polish-home-menu-ui-focus-and-tilt`), lane PARTY-FONT-FIX
//! (`lane/polish-party-list-row-font-fix`), lane UI-PARITY-B
//! (`lane/ui-parity-b-title-menus-text-parity`), and lane WD-2
//! (`lane/wd-2-pause-options-menu`, Flaw #32: interactive Pause & Front-End Options submenu,
//! Quit confirmation modal, and zero-dependency `local/config/options.cfg` persistence).
//! Native Borderlands 2 Scaleform `UI_FrontEnd_TitleMenusClik.TitleMenusClik` Pause Menu and
//! Front-End Title Menu (`Continue`, `New Game`, `Select Character`, `Options`, `Quit`) driver
//! for `ow-host` over embedded Ruffle 0.7.1 (`crate::ui::RuffleMoviePlayer`) using
//! `ow_assets::swf_movie::PauseMenuSwfBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built cleanly from direct local observation of
//! `UI_FrontEnd_TitleMenusClik.TitleMenusClik` extracted from `Startup.upk` and live-confirmed
//! 2026-12-12 real-game Pause Menu capture (`local/realgame/full_parity_ref/03_real_pause_menu.png`):
//! - Root (`1280x720`, 7 frames; frame 7 stops): places `menu` (`FrontEndMenu`).
//! - `menu` (`FrontEndMenu`): `pauseMenuDeco` (dark vignette + scanline backdrop, visible in Pause),
//!   `lobbyMenuDeco` (12 frames: `"on"` at frame 1 places opaque black `Shape 77` + `logo`; `"fade"`
//!   at frame 2 hides `logo` and fades depth 1 out; `"off"` at frame 12 replaces depth 1 with
//!   transparent `Shape 158` at `alpha = 0`), `SetDecoVisible(bLobbyDecoVisible, bPauseDecoVisible)`,
//!   and `inner` (frame labels `"16x9"` and `"4x3"`).
//!   Inside `lobbyMenuDeco.logo` (21 frames), depth 1 also places opaque black `Shape 77` behind
//!   `bl2logo` (Character ID 156, imported as `"bl2 logo"` from `SharedWillowFrontEnd.swf`).
//!   Live-confirmed on `FrontendGFxMovie` (`Menumap`, 2026-12-13 `bl-sdk` probe): the Main Menu
//!   keeps `menu.lobbyMenuDeco._visible = false` (and `SetDecoVisible(false, false)`), switching
//!   `lobbyMenuDeco` to `"off"` and hiding `lobbyMenuDeco.logo` so the live 3D `Menumap` cliffside
//!   and center-stage Vault Hunter stand-in stay completely unobstructed (`96.61%` alpha == 0).
//! - `menu.inner`:
//!   - `menuHeader.menuHeaderText` (`EditText`): clean `"PAUSE"` heading above the cyan horizontal rule.
//!   - `list` (`ScrollingListSkinned` / `WillowScrollingList`): `ClearListItems()`,
//!     `AddListItem(caption, bDisabled, bNew)`, `CommitListItems()`, `selectedIndex`,
//!     `FocusFirstAvailableListItem()`, `_yrotation` (`15.0` deg in `menu.inner` DoAction).
//!     Stock BL2 Pause entry order (live-confirmed 2026-12-12): `RESUME`, `NETWORK MODE`, `OPTIONS`,
//!     `ACHIEVEMENTS`, `QUIT` (host displays `"SAVE & QUIT"` for `PauseMenuEntry::QuitToDesktop`
//!     to match save-and-return-to-Main-Menu wiring; `UNVERIFIED` label alignment).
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
//!   `"myParty"`, `"friendsOnly"`, `"offline"`, `"In"`, `"on"`, `"fade"`, `"off"`), `_yrotation`
//!   (`15.0`), `ImportAssets` `"bl2 logo"` (Character ID 156) and Sprite 157/159 `Shape 77` backing
//!   plates, and AS2 method signatures on `FrontEndMenu`, `WillowScrollingList`, and `PlayerListClip`.
//! - **UNVERIFIED** host stand-ins: `PauseMenuEntry::ALL` legacy 4-entry ordering for existing
//!   `play.rs` tests, `NetworkMode` / `Achievements` -> `PauseMenuAction::ToggleOptionsHint` action
//!   stand-in until Wave 2 wiring, `defaultClassIcon` empty-path class icon fallback, fallback
//!   click rects, 3D tilt focal length `1229.0`, and all Front-End Main Menu / Character Select
//!   state (`VaultHunterClass`, `FrontEndPodiumPreview`, `FrontEndPage`, `FrontEndMenuEntry`,
//!   `FrontEndMenuAction`, `FrontEndMenuState`, `sync_front_end` driver wiring, fallback camera
//!   synthesis when `CameraActor` is absent, `MenuStageLayout::camera_for_front_end` breathing
//!   sway / character-select orbit / options pan, and all WD-2 interactive Options & persistence
//!   defaults/ranges/layouts (`HostUserOptions`, `OptionsCategory`, `OptionsRow`, `OptionsMenuState`,
//!   `PauseMovieState`, `DEFAULT_KEYBIND_TABLE`, two-choice Quit confirmation modal rows, and
//!   `local/config/options.cfg` plain `key=value` persistence).
//! - Live-confirmed on `Menumap` (`FrontendGFxMovie`, 2026-12-13 `bl-sdk` probe): `"MAIN MENU"`
//!   header, `menu.lobbyMenuDeco._visible = false`, 2-line tooltips
//!   (`"[Enter] Select    [Escape] Back"` / `"[C] Select Character    [N] Network Mode"`),
//!   live `CameraActor_2` Matinee distance `184.4 UU` / `stand_in.z + 8.0` / `90.0°` H-FOV, and
//!   `PlayerStandIn_2` `-86.0 UU` mesh offset + `"Idle_Inventory"` animation.
//! - Observed on installed `Menumap.upk`: `WillowGame.PlayerStandIn` (`bIsPrimary`, `Location`,
//!   `Rotation`) and `Engine.CameraActor` (`Location`, `Rotation`, `FOVAngle` / `CameraComponent`)
//!   exports decoded at documented `PropertyPrefix::PlacedActor = 26` (`UNVERIFIED` as a rule of
//!   the running game).
//! - Per `AGENTS.md` rule 1, no game-derived menu prose or SWF bytes are embedded in this module;
//!   unit tests use clean-room synthetic SWFs and synthetic `PackageBuilder` fixtures only (rule 9).

use std::collections::BTreeMap;
use std::path::Path;

use ow_assets::placement::{direction_to_rotator, normalize, rotator_axes};
use ow_core::num::{cos_f64, round_half_even, sin_f64, sqrt_f64, trunc_i64_wrap_i32};
use ow_core::units::{ROTATOR_UNITS_PER_DEGREE, Rotator};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_package::tables::{RF_TEMPLATE_MASK, export_outer_template};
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
/// caching (`TitleMenusClik`'s `WillowScrollingListItemRendererMultiState` `"selected_over"`
/// highlight bar animates ~9 frames to frame 60 at 24 fps before stopping; `UNVERIFIED` host
/// choice).
pub const PAUSE_SETTLE_FRAMES: u8 = 10;

/// Default Y-axis 3D tilt in degrees (`menu.inner.list._yrotation = 15` live-confirmed in
/// `docs/verification/WAVE_DE_REALGAME_PARITY.md` and `TitleMenusClik` Sprite 171 DoAction).
pub const DEFAULT_PAUSE_Y_ROTATION_DEG: f64 = 15.0;

/// Default Y-axis 3D tilt in degrees for `menu.inner.menuHeader` (`4.0°` live-confirmed in
/// `docs/verification/WAVE_DE_REALGAME_PARITY.md` / `00b_menu.png`, keeping `"MAIN MENU"` and its
/// cyan streak gently angled while `menu.inner.list` tilts at `15.0°`).
pub const DEFAULT_HEADER_Y_ROTATION_DEG: f64 = 4.0;

/// Default normalized stage-Y split ratio separating `menu.inner.menuHeader` (`4.0°`) from
/// `menu.inner.list` (`15.0°`) on a `1280x720` stage (`85.0 / 720.0 ≈ 0.118`; `UNVERIFIED` host
/// split calibration).
pub const DEFAULT_HEADER_SPLIT_Y_RATIO: f32 = 85.0 / 720.0;

/// Observed `TitleMenusClik.swf` `PlayerListClip.setConnectionQuality` (`Sprite 152`, labels
/// `['none', 'three', 'two', 'one']`) frame label showing the full green signal bars next to
/// `[1/4]` (`00b_menu.png`).
pub const FRONT_END_CONNECTION_QUALITY_GREAT: &str = "three";

/// Observed `TitleMenusClik.swf` `menu.inner.messageOfTheDay` settled visible frame (`frame 15`
/// has `inner._alpha = 100.0` and `inner._y = 0.0`).
pub const FRONT_END_MOTD_VISIBLE_FRAME: f64 = 15.0;

/// Real Borderlands 2 Front-End Main Menu map package stem (`Menumap.upk`).
pub const FRONT_END_MENU_MAP_NAME: &str = "Menumap";

/// Default live gameplay map target when transitioning out of the Front-End menu (`Sanctuary_P`).
pub const DEFAULT_LIVE_PLAY_MAP_NAME: &str = "Sanctuary_P";

/// Default camera vertical/horizontal FOV angle in degrees when a `CameraActor` omits `FOVAngle`
/// and has no `CameraComponent` override (`UNVERIFIED` host stand-in).
const DEFAULT_MENU_CAMERA_FOV_DEG: f64 = 55.0;

/// Minimum forward-alignment dot product (`dot > 0.25`) for a `CameraActor` to count as facing
/// the selected primary `PlayerStandIn` (`UNVERIFIED` host heuristic).
const MENU_CAMERA_FACING_DOT_MIN: f64 = 0.25;

/// Framing distance in UU used when constructing a fallback camera for a map with `PlayerStandIn`
/// exports but no `CameraActor`, or a fallback stand-in for a camera-only map (`UNVERIFIED` host
/// stand-in).
const FALLBACK_MENU_CAMERA_DISTANCE_UU: f64 = 125.0;

/// Observed `TitleMenusClik.swf` `DefineEditText` id 168 (`menu.inner.menuHeader.menuHeaderText`,
/// placed in Sprite 169 at `(2.0, -15.55)` scale `1.0`): `font_id = 65` (`$WillowBody`, 293 full
/// glyphs imported from `gfxfontlib.swf`; `UI_FontsEn.FontsEn` exports `$WillowBody`,
/// `$WillowCompact`, and `$WillowTechNumbers` — there is no `$WillowHead` alias in `FontsEn`),
/// `font_height = 360 twips` (`18px`), `color = #A4E8F3`, `align = LEFT`, `use_outlines = true`.
/// Visual match confirmed against real BL2 captures `03_real_pause_menu.png` & `00b_menu.png`;
/// explicit Ruffle `htmlText` font disambiguation is `UNVERIFIED` in the running game (AI-assisted
/// (Antigravity / Gemini 4 Neon), Lane UI-PARITY-B).
const MENU_HEADER_FONT: &str = "$WillowBody";
const MENU_HEADER_COLOR: &str = "#A4E8F3";
const MENU_HEADER_SIZE: u32 = 18;

/// Universal footer tooltip text colour and size matching `TitleMenusClik.swf` `DefineEditText`
/// ids 165 (`16x9`) and 170 (`4x3`): `font_id = 65` (`$WillowBody`), `size = 15px` (300 twips),
/// `color = #A4E8F3`, `align = RIGHT`.
const TOOLTIP_COLOR: &str = "#A4E8F3";
const TOOLTIP_SIZE: u32 = 15;

/// Default `HeaderInfo.icon` frame label observed on `TitleMenusClik` Sprite 116
/// (`"public"`, `"inviteOnly"`, `"friendsOnly"`, `"lan"`, `"offline"`).
const DEFAULT_NETWORK_ICON_FRAME: &str = "friendsOnly";

/// Maximum open party invite rows displayed below the host player row in `playerList`
/// (live-confirmed 2026-12-12: 3 `"Invite friend..."` rows for a `[1/4]` solo session).
const MAX_PLAYER_LIST_INVITE_ROWS: u8 = 3;

/// Frame label on `menu.lobbyMenuDeco` (Sprite 159, frame 12) where its opaque black backing
/// shape (`Shape 77`) is replaced with transparent `Shape 158` (`alpha = 0.0`).
const FRONT_END_LOBBY_DECO_OFF_FRAME: &str = "off";

/// Legacy dynamic MovieClip instance name hidden if previously attached on `menu.lobbyMenuDeco`.
const FRONT_END_VAULT_LOGO_INSTANCE: &str = "owLogo";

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
    /// (`03_real_pause_menu.png`: `RESUME`, `NETWORK MODE`, `OPTIONS`, `ACHIEVEMENTS`, `QUIT`;
    /// host renders `QuitToDesktop` as `"SAVE & QUIT"` for Pause save-and-return clarity,
    /// `UNVERIFIED`).
    pub const BL2_PAUSE_ENTRIES: [Self; 5] = [
        PauseMenuEntry::Resume,
        PauseMenuEntry::NetworkMode,
        PauseMenuEntry::Options,
        PauseMenuEntry::Achievements,
        PauseMenuEntry::QuitToDesktop,
    ];

    /// Stock Borderlands 2 Pause Menu caption as observed live in `03_real_pause_menu.png`
    /// (`RESUME`, `NETWORK MODE`, `OPTIONS`, `ACHIEVEMENTS`, `QUIT`; host `label()` renders
    /// `QuitToDesktop` as `"SAVE & QUIT"` to reflect save-and-return-to-Main-Menu semantics).
    pub const fn stock_bl2_label(self) -> &'static str {
        match self {
            PauseMenuEntry::Resume => "RESUME",
            PauseMenuEntry::NetworkMode => "NETWORK MODE",
            PauseMenuEntry::Options => "OPTIONS",
            PauseMenuEntry::Achievements => "ACHIEVEMENTS",
            PauseMenuEntry::ReturnToSanctuary => "RETURN TO SANCTUARY",
            PauseMenuEntry::QuitToDesktop => "QUIT",
        }
    }

    /// Own-words contextual subtitle describing what this Pause Menu entry does (**UNVERIFIED**;
    /// zero verbatim game prose per `AGENTS.md` rule 1).
    pub const fn subtitle(self) -> &'static str {
        match self {
            PauseMenuEntry::Resume => "Return to active gameplay",
            PauseMenuEntry::NetworkMode => "Cycle party privacy (Offline, Friends, Invite, LAN, Public)",
            PauseMenuEntry::Options => "Adjust Gameplay, Video, Audio, and Keyboard / Mouse settings",
            PauseMenuEntry::Achievements => "View challenges and progression milestones",
            PauseMenuEntry::ReturnToSanctuary => "Warp back to the Sanctuary spawn point",
            PauseMenuEntry::QuitToDesktop => "Save progress and return to the Main Menu",
        }
    }

    /// Display caption pushed to `WillowScrollingList.AddListItem`.
    ///
    /// Pause mode renders `QuitToDesktop` as `"SAVE & QUIT"` (matching save-and-return-to-Main-Menu
    /// behaviour while keeping the `PauseMenuEntry::QuitToDesktop` / `PauseMenuAction::QuitToDesktop`
    /// variants backwards-compatible; `UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            PauseMenuEntry::Resume => "RESUME",
            PauseMenuEntry::NetworkMode => "NETWORK MODE",
            PauseMenuEntry::Options => "OPTIONS",
            PauseMenuEntry::Achievements => "ACHIEVEMENTS",
            PauseMenuEntry::ReturnToSanctuary => "RETURN TO SANCTUARY",
            PauseMenuEntry::QuitToDesktop => "SAVE & QUIT",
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
    /// Constructs a Pause Menu state populated with the 5-entry BL2 Pause list
    /// (`RESUME`, `NETWORK MODE`, `OPTIONS`, `ACHIEVEMENTS`, `SAVE & QUIT`) and `[1/4]` host defaults
    /// (`UNVERIFIED` stand-in session values until Wave 2 supplies live mission/player state).
    pub fn bl2_default() -> Self {
        Self {
            entries: PauseMenuEntry::BL2_PAUSE_ENTRIES.to_vec(),
            active_mission: Some("Plan B".to_string()),
            player_name: Some("Maya".to_string()),
            player_level: Some(8),
            class_icon: Some(VaultHunterClass::Siren.player_list_class_icon_url().to_string()),
            ..Self::default()
        }
    }

    /// Builder helper setting the `PlayerInfoClip` class icon movie path shown next to player
    /// level in top-right `playerList` (AI-assisted (Antigravity / Gemini 4 Neon), Lane
    /// UI-PARITY-B; `UNVERIFIED` live).
    pub fn with_class_icon(mut self, class_icon: impl Into<String>) -> Self {
        self.class_icon = Some(class_icon.into());
        self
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

    /// Returns the own-words contextual subtitle for [`Self::selected_entry`] (**UNVERIFIED**).
    pub fn selected_subtitle(&self) -> Option<&'static str> {
        self.selected_entry().map(PauseMenuEntry::subtitle)
    }

    /// Returns the [`PauseMenuAction`] for [`Self::selected_entry`].
    pub fn activate_selected(&self) -> Option<PauseMenuAction> {
        self.selected_entry().map(PauseMenuEntry::action)
    }

    /// Selects the first occurrence of `entry` inside [`Self::entries`], returning `true` when
    /// found (**UNVERIFIED** host navigation helper).
    pub fn select_entry(&mut self, entry: PauseMenuEntry) -> bool {
        if let Some(pos) = self.entries.iter().position(|e| *e == entry) {
            self.selected = pos;
            true
        } else {
            false
        }
    }

    /// Applies one unified keyboard/controller [`PauseNavInput`] with deterministic wraparound
    /// (**UNVERIFIED** host navigation helper).
    pub fn apply_nav_input(&mut self, input: PauseNavInput) -> Option<PauseMenuAction> {
        navigate_pause_state(self, input)
    }
}

// ------------------------------------------------------------------------------------------------ save & quit guard, options sliders & deterministic nav

/// Minimum vertical/horizontal FOV option slider value in degrees (**UNVERIFIED** host range).
pub const OPTION_FOV_MIN_DEG: f32 = 70.0;
/// Maximum vertical/horizontal FOV option slider value in degrees (**UNVERIFIED** host range).
pub const OPTION_FOV_MAX_DEG: f32 = 110.0;
/// Default FOV option slider value in degrees (**UNVERIFIED** host default).
pub const OPTION_FOV_DEFAULT_DEG: f32 = 90.0;

/// Minimum look sensitivity option slider multiplier (**UNVERIFIED** host range).
pub const OPTION_SENSITIVITY_MIN: f32 = 0.1;
/// Maximum look sensitivity option slider multiplier (**UNVERIFIED** host range).
pub const OPTION_SENSITIVITY_MAX: f32 = 10.0;
/// Default look sensitivity option slider multiplier (**UNVERIFIED** host default).
pub const OPTION_SENSITIVITY_DEFAULT: f32 = 1.0;

/// Minimum normalized audio volume slider value (`0.0` = muted; **UNVERIFIED** host range).
pub const OPTION_VOLUME_MIN: f32 = 0.0;
/// Maximum normalized audio volume slider value (`1.0` = 100%; **UNVERIFIED** host range).
pub const OPTION_VOLUME_MAX: f32 = 1.0;
/// Default normalized audio volume slider value (**UNVERIFIED** host default).
pub const OPTION_VOLUME_DEFAULT: f32 = 0.8;

/// Unified keyboard and gamepad navigation input for Pause and Front-End menus
/// (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PauseNavInput {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
    PageUp,
    PageDown,
}

/// Deterministic wraparound index calculation for keyboard/controller list navigation
/// (**UNVERIFIED** host helper).
///
/// Returns `0` when `len == 0`. Uses Euclidean remainder so negative and large `delta` values
/// wrap cleanly without underflow or overflow.
pub fn wrap_menu_index(current: usize, len: usize, delta: i32) -> usize {
    if len == 0 {
        return 0;
    }
    let clamped = current.min(len - 1) as i64;
    (clamped + i64::from(delta)).rem_euclid(len as i64) as usize
}

/// Deterministic wraparound index calculation that skips rows where `is_disabled(index)` is true
/// (**UNVERIFIED** host helper).
///
/// Returns `None` only when `len == 0` or every row is disabled.
pub fn wrap_enabled_menu_index(
    current: usize,
    len: usize,
    delta: i32,
    is_disabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let enabled_count = (0..len).filter(|&i| !is_disabled(i)).count();
    if enabled_count == 0 {
        return None;
    }
    let mut idx = current.min(len - 1);
    if delta == 0 {
        if !is_disabled(idx) {
            return Some(idx);
        }
        for offset in 1..len {
            let cand = (idx + offset) % len;
            if !is_disabled(cand) {
                return Some(cand);
            }
        }
        return None;
    }

    let step: i64 = if delta > 0 { 1 } else { -1 };
    let mut steps = (delta.unsigned_abs() as usize) % enabled_count;
    if steps == 0 && is_disabled(idx) {
        steps = 1;
    }
    for _ in 0..steps {
        let mut next = idx;
        for _ in 0..len {
            next = (next as i64 + step).rem_euclid(len as i64) as usize;
            if !is_disabled(next) {
                break;
            }
        }
        idx = next;
    }
    Some(idx)
}

/// Drives [`PauseMenuState`] from a unified keyboard/controller [`PauseNavInput`] with
/// deterministic wraparound (**UNVERIFIED** host helper).
///
/// Returns `None` when the pause menu is closed or when the input only moves focus.
pub fn navigate_pause_state(
    state: &mut PauseMenuState,
    input: PauseNavInput,
) -> Option<PauseMenuAction> {
    if !state.open {
        return None;
    }
    match input {
        PauseNavInput::Up => {
            state.selected = wrap_menu_index(state.selected, state.entries.len(), -1);
            None
        }
        PauseNavInput::Down => {
            state.selected = wrap_menu_index(state.selected, state.entries.len(), 1);
            None
        }
        PauseNavInput::PageUp => {
            state.selected = 0;
            None
        }
        PauseNavInput::PageDown => {
            state.selected = state.entries.len().saturating_sub(1);
            None
        }
        PauseNavInput::Left | PauseNavInput::Right => None,
        PauseNavInput::Confirm => state.activate_selected(),
        PauseNavInput::Back => Some(PauseMenuAction::Resume),
    }
}

/// Drives [`FrontEndMenuState`] from a unified keyboard/controller [`PauseNavInput`] with
/// deterministic wraparound and disabled-row skipping (**UNVERIFIED** host helper).
pub fn navigate_front_end_state(
    state: &mut FrontEndMenuState,
    input: PauseNavInput,
) -> Option<FrontEndMenuAction> {
    if !state.open {
        return None;
    }
    match input {
        PauseNavInput::Up => {
            state.move_selection(-1);
            None
        }
        PauseNavInput::Down => {
            state.move_selection(1);
            None
        }
        PauseNavInput::PageUp => {
            if let Some(first) =
                wrap_enabled_menu_index(0, state.entry_count(), 0, |i| state.is_entry_disabled(i))
            {
                state.selected_index = first;
            }
            None
        }
        PauseNavInput::PageDown => {
            let last_idx = state.entry_count().saturating_sub(1);
            if let Some(last) = wrap_enabled_menu_index(last_idx, state.entry_count(), 0, |i| {
                state.is_entry_disabled(i)
            }) {
                state.selected_index = last;
            }
            None
        }
        PauseNavInput::Left | PauseNavInput::Right => None,
        PauseNavInput::Confirm => state.activate_selected(),
        PauseNavInput::Back => state.back(),
    }
}

/// Network privacy mode selectable from the Pause `NETWORK MODE` entry, matching the 5 frame
/// labels observed on `TitleMenusClik` `HeaderInfo.icon` (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PauseNetworkMode {
    #[default]
    Offline,
    FriendsOnly,
    InviteOnly,
    Lan,
    Public,
}

impl PauseNetworkMode {
    /// Ordered cycle of network privacy modes (**UNVERIFIED** host order).
    pub const ALL: [Self; 5] = [
        Self::Offline,
        Self::FriendsOnly,
        Self::InviteOnly,
        Self::Lan,
        Self::Public,
    ];

    /// Observed `TitleMenusClik` `HeaderInfo.icon` frame label.
    pub const fn icon_frame(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::FriendsOnly => "friendsOnly",
            Self::InviteOnly => "inviteOnly",
            Self::Lan => "lan",
            Self::Public => "public",
        }
    }

    /// Own-words display label for Pause Menu network options (**UNVERIFIED**).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Offline => "OFFLINE",
            Self::FriendsOnly => "FRIENDS ONLY",
            Self::InviteOnly => "INVITE ONLY",
            Self::Lan => "LAN",
            Self::Public => "PUBLIC",
        }
    }

    /// Cycles deterministically with wraparound by `delta`.
    pub fn cycle(self, delta: i32) -> Self {
        let cur = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        let next = wrap_menu_index(cur, Self::ALL.len(), delta);
        Self::ALL[next]
    }
}

/// Save freshness status displayed inside the `Save & Quit` confirmation guard
/// (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PauseSaveStatus {
    #[default]
    SavedAtCheckpoint,
    UnsavedProgress,
    SavingDisabled,
}

impl PauseSaveStatus {
    /// Clean own-words description shown inside the `Save & Quit` confirmation prompt
    /// (**UNVERIFIED**; zero verbatim game text per `AGENTS.md` rule 1).
    pub const fn label(self) -> &'static str {
        match self {
            Self::SavedAtCheckpoint => "Progress saved at last checkpoint",
            Self::UnsavedProgress => "Unsaved progress will be saved on exit",
            Self::SavingDisabled => "Saving unavailable in this mode",
        }
    }
}

/// Focusable choice inside [`PauseSaveQuitConfirm`] (**UNVERIFIED** host stand-in).
/// Defaults to [`Self::Cancel`] so an accidental extra confirm never quits unexpectedly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PauseConfirmChoice {
    #[default]
    Cancel,
    Confirm,
}

impl PauseConfirmChoice {
    /// Flips between [`Self::Cancel`] and [`Self::Confirm`].
    pub const fn toggle(self) -> Self {
        match self {
            Self::Cancel => Self::Confirm,
            Self::Confirm => Self::Cancel,
        }
    }

    /// Own-words button label (**UNVERIFIED**).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cancel => "CANCEL",
            Self::Confirm => "SAVE & QUIT",
        }
    }
}

/// Outcome returned when handling input inside [`PauseSaveQuitConfirm`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PauseConfirmOutcome {
    Pending,
    Cancelled,
    ConfirmedQuit,
}

/// Additive confirmation-guard state for Pause `Save & Quit` (**UNVERIFIED** host stand-in;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Captures current map, character name/level, and save status as read-only display context
/// without mutating pause or gameplay state until the player explicitly confirms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseSaveQuitConfirm {
    pub open: bool,
    pub choice: PauseConfirmChoice,
    pub map_label: String,
    pub character_name: String,
    pub character_level: u32,
    pub save_status: PauseSaveStatus,
}

impl Default for PauseSaveQuitConfirm {
    fn default() -> Self {
        Self::closed()
    }
}

impl PauseSaveQuitConfirm {
    /// Returns a closed, inert confirmation guard.
    pub fn closed() -> Self {
        Self {
            open: false,
            choice: PauseConfirmChoice::Cancel,
            map_label: String::new(),
            character_name: String::new(),
            character_level: 1,
            save_status: PauseSaveStatus::SavedAtCheckpoint,
        }
    }

    /// Opens the `Save & Quit` confirmation guard by snapshotting read-only map, character, and
    /// level context from `state` without mutating `state` (**UNVERIFIED**).
    ///
    /// Initial focus is always [`PauseConfirmChoice::Cancel`].
    pub fn open_from_pause_state(state: &PauseMenuState, save_status: PauseSaveStatus) -> Self {
        let (_, _, player_name, player_level, _, _, _) = resolve_player_list_values(state);
        let map_label = {
            let trimmed = state.map_label.trim();
            if trimmed.is_empty() {
                "PANDORA".to_string()
            } else {
                trimmed.to_string()
            }
        };
        Self {
            open: true,
            choice: PauseConfirmChoice::Cancel,
            map_label,
            character_name: player_name,
            character_level: player_level.max(1),
            save_status,
        }
    }

    /// Moves focus between `Cancel` and `Confirm` with deterministic wraparound.
    pub fn move_choice(&mut self, delta: i32) {
        if !self.open || delta == 0 {
            return;
        }
        let cur = match self.choice {
            PauseConfirmChoice::Cancel => 0usize,
            PauseConfirmChoice::Confirm => 1usize,
        };
        let next = wrap_menu_index(cur, 2, delta);
        self.choice = if next == 0 {
            PauseConfirmChoice::Cancel
        } else {
            PauseConfirmChoice::Confirm
        };
    }

    /// Cancels and closes the confirmation guard without triggering a quit.
    pub fn cancel(&mut self) -> PauseConfirmOutcome {
        if !self.open {
            return PauseConfirmOutcome::Pending;
        }
        self.open = false;
        self.choice = PauseConfirmChoice::Cancel;
        PauseConfirmOutcome::Cancelled
    }

    /// Activates the currently focused choice (`Cancel` closes cleanly; `Confirm` emits
    /// [`PauseConfirmOutcome::ConfirmedQuit`]).
    pub fn confirm_current(&mut self) -> PauseConfirmOutcome {
        if !self.open {
            return PauseConfirmOutcome::Pending;
        }
        let chosen = self.choice;
        self.open = false;
        self.choice = PauseConfirmChoice::Cancel;
        match chosen {
            PauseConfirmChoice::Cancel => PauseConfirmOutcome::Cancelled,
            PauseConfirmChoice::Confirm => PauseConfirmOutcome::ConfirmedQuit,
        }
    }

    /// Handles one unified keyboard/controller [`PauseNavInput`] inside the confirmation guard.
    pub fn handle_nav_input(&mut self, input: PauseNavInput) -> PauseConfirmOutcome {
        if !self.open {
            return PauseConfirmOutcome::Pending;
        }
        match input {
            PauseNavInput::Left | PauseNavInput::Up => {
                self.move_choice(-1);
                PauseConfirmOutcome::Pending
            }
            PauseNavInput::Right | PauseNavInput::Down => {
                self.move_choice(1);
                PauseConfirmOutcome::Pending
            }
            PauseNavInput::PageUp => {
                self.choice = PauseConfirmChoice::Cancel;
                PauseConfirmOutcome::Pending
            }
            PauseNavInput::PageDown => {
                self.choice = PauseConfirmChoice::Confirm;
                PauseConfirmOutcome::Pending
            }
            PauseNavInput::Back => self.cancel(),
            PauseNavInput::Confirm => self.confirm_current(),
        }
    }

    /// Single-line own-words summary of map, character level, and save status (**UNVERIFIED**).
    pub fn summary_line(&self) -> String {
        format!(
            "{}  |  {} (Lv {})  |  {}",
            self.map_label,
            self.character_name,
            self.character_level,
            self.save_status.label()
        )
    }

    /// Formats a Flash-escaped `$WillowBody` HTML confirmation summary (**UNVERIFIED**).
    pub fn format_prompt_html(&self) -> String {
        let cancel_tag = if self.choice == PauseConfirmChoice::Cancel {
            "[CANCEL]"
        } else {
            "CANCEL"
        };
        let confirm_tag = if self.choice == PauseConfirmChoice::Confirm {
            "[SAVE & QUIT]"
        } else {
            "SAVE & QUIT"
        };
        format!(
            "<p align=\"center\"><font face=\"{MENU_HEADER_FONT}\" size=\"15\" color=\"{MENU_HEADER_COLOR}\">SAVE &amp; QUIT TO MAIN MENU?\n{}\n{}   |   {}</font></p>",
            escape_flash_html(&self.summary_line()),
            escape_flash_html(cancel_tag),
            escape_flash_html(confirm_tag),
        )
    }

    /// Opens the Quit confirmation modal from a [`FrontEndMenuState`], snapping read-only active
    /// character/class summary and defaulting focus to [`PauseConfirmChoice::Cancel`]
    /// (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn open_for_front_end(state: &FrontEndMenuState) -> Self {
        let preview = state.podium_preview();
        let (_, parsed_level) = parse_pause_player_summary(&state.saved_character_summary);
        let level = parsed_level
            .unwrap_or(if state.has_saved_session { 8 } else { 1 })
            .max(1);
        Self {
            open: true,
            choice: PauseConfirmChoice::Cancel,
            map_label: "MAIN MENU".to_string(),
            character_name: format!("{} ({})", preview.display_name, preview.class_title),
            character_level: level,
            save_status: if state.has_saved_session {
                PauseSaveStatus::SavedAtCheckpoint
            } else {
                PauseSaveStatus::SavingDisabled
            },
        }
    }

    /// Returns the two ordered modal button labels (`[Cancel, Confirm]`) for the given
    /// [`PauseQuitTarget`] (**UNVERIFIED** host stand-in).
    pub fn row_labels(&self, target: PauseQuitTarget) -> [String; 2] {
        [
            PauseConfirmChoice::Cancel.label().to_string(),
            target.confirm_button_label().to_string(),
        ]
    }

    /// Returns the active list row index (`0` = `Cancel`, `1` = `Confirm`).
    pub const fn selected_row_index(&self) -> usize {
        match self.choice {
            PauseConfirmChoice::Cancel => 0,
            PauseConfirmChoice::Confirm => 1,
        }
    }

    /// Updates focus from a hovered modal row index (`0` = `Cancel`, `1` = `Confirm`;
    /// **UNVERIFIED**).
    pub fn hover_row(&mut self, row: usize) -> Option<PauseConfirmChoice> {
        if !self.open {
            return None;
        }
        let next = match row {
            0 => PauseConfirmChoice::Cancel,
            1 => PauseConfirmChoice::Confirm,
            _ => return None,
        };
        self.choice = next;
        Some(next)
    }

    /// Handles a mouse click on modal row `0` (`Cancel`) or `1` (`Confirm`) (**UNVERIFIED**).
    pub fn click_row(&mut self, row: usize) -> Option<PauseConfirmOutcome> {
        self.hover_row(row)?;
        Some(self.confirm_current())
    }
}

fn clamp_option_f32(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_nan() {
        fallback.clamp(min, max)
    } else if value.is_infinite() {
        if value.is_sign_positive() { max } else { min }
    } else {
        value.clamp(min, max)
    }
}

/// Clamps an Options FOV slider value safely into `[OPTION_FOV_MIN_DEG, OPTION_FOV_MAX_DEG]`
/// (`70.0..=110.0`), guarding `NaN` -> default and `±Inf` -> endpoints (**UNVERIFIED**).
pub fn clamp_option_fov_deg(value: f32) -> f32 {
    clamp_option_f32(
        value,
        OPTION_FOV_MIN_DEG,
        OPTION_FOV_MAX_DEG,
        OPTION_FOV_DEFAULT_DEG,
    )
}

/// Clamps an Options look sensitivity slider value safely into
/// `[OPTION_SENSITIVITY_MIN, OPTION_SENSITIVITY_MAX]` (`0.1..=10.0`), guarding `NaN`/`±Inf`
/// (**UNVERIFIED**).
pub fn clamp_option_sensitivity(value: f32) -> f32 {
    clamp_option_f32(
        value,
        OPTION_SENSITIVITY_MIN,
        OPTION_SENSITIVITY_MAX,
        OPTION_SENSITIVITY_DEFAULT,
    )
}

/// Clamps an Options audio volume slider value safely into `[0.0, 1.0]`, guarding `NaN`/`±Inf`
/// (**UNVERIFIED**).
pub fn clamp_option_volume(value: f32) -> f32 {
    clamp_option_f32(
        value,
        OPTION_VOLUME_MIN,
        OPTION_VOLUME_MAX,
        OPTION_VOLUME_DEFAULT,
    )
}

/// Deterministically steps a bounded slider by `delta_steps * step_size` with NaN/Inf guards and
/// rounding to avoid cumulative floating-point drift (**UNVERIFIED** host helper).
pub fn step_clamped_slider(
    current: f32,
    delta_steps: i32,
    step_size: f32,
    min: f32,
    max: f32,
    fallback: f32,
) -> f32 {
    if !min.is_finite() || !max.is_finite() || min > max {
        return 0.0;
    }
    let safe_fallback = if fallback.is_finite() {
        fallback.clamp(min, max)
    } else {
        min
    };
    let base = clamp_option_f32(current, min, max, safe_fallback);
    if delta_steps == 0 || !step_size.is_finite() || step_size <= 0.0 {
        return base;
    }
    let next = f64::from(base) + f64::from(delta_steps) * f64::from(step_size);
    // Snap cleanly to 1/1000 precision so repeated 0.05/0.1 steps stay exact.
    let snapped = round_half_even(next * 1000.0) / 1000.0;
    (snapped as f32).clamp(min, max)
}

/// Maps a slider value onto a normalized `[0.0, 1.0]` bar fill fraction with NaN/Inf and
/// zero-span guards (**UNVERIFIED** host helper).
pub fn slider_normalized_ratio(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if !min.is_finite() || !max.is_finite() || max <= min {
        return 0.0;
    }
    let clamped = clamp_option_f32(value, min, max, fallback);
    ((clamped - min) / (max - min)).clamp(0.0, 1.0)
}

/// Bounded gameplay and audio Options sliders edited from the Pause Options panel
/// (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PauseOptionsSettings {
    pub fov_deg: f32,
    pub look_sensitivity: f32,
    pub master_volume: f32,
    pub sfx_volume: f32,
    pub music_volume: f32,
    pub voice_volume: f32,
}

impl Default for PauseOptionsSettings {
    fn default() -> Self {
        Self {
            fov_deg: OPTION_FOV_DEFAULT_DEG,
            look_sensitivity: OPTION_SENSITIVITY_DEFAULT,
            master_volume: OPTION_VOLUME_DEFAULT,
            sfx_volume: OPTION_VOLUME_DEFAULT,
            music_volume: OPTION_VOLUME_DEFAULT,
            voice_volume: OPTION_VOLUME_DEFAULT,
        }
    }
}

impl PauseOptionsSettings {
    /// Returns a guaranteed-finite, strictly bounded copy of every option slider.
    pub fn sanitized(self) -> Self {
        Self {
            fov_deg: clamp_option_fov_deg(self.fov_deg),
            look_sensitivity: clamp_option_sensitivity(self.look_sensitivity),
            master_volume: clamp_option_volume(self.master_volume),
            sfx_volume: clamp_option_volume(self.sfx_volume),
            music_volume: clamp_option_volume(self.music_volume),
            voice_volume: clamp_option_volume(self.voice_volume),
        }
    }

    /// Adjusts [`Self::fov_deg`] in `1.0°` increments within `[70.0, 110.0]` (**UNVERIFIED**).
    pub fn adjust_fov(&mut self, delta_steps: i32) -> f32 {
        self.fov_deg = step_clamped_slider(
            self.fov_deg,
            delta_steps,
            1.0,
            OPTION_FOV_MIN_DEG,
            OPTION_FOV_MAX_DEG,
            OPTION_FOV_DEFAULT_DEG,
        );
        self.fov_deg
    }

    /// Adjusts [`Self::look_sensitivity`] in `0.1` increments within `[0.1, 10.0]` (**UNVERIFIED**).
    pub fn adjust_sensitivity(&mut self, delta_steps: i32) -> f32 {
        self.look_sensitivity = step_clamped_slider(
            self.look_sensitivity,
            delta_steps,
            0.1,
            OPTION_SENSITIVITY_MIN,
            OPTION_SENSITIVITY_MAX,
            OPTION_SENSITIVITY_DEFAULT,
        );
        self.look_sensitivity
    }

    /// Adjusts [`Self::master_volume`] in `0.05` increments within `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn adjust_master_volume(&mut self, delta_steps: i32) -> f32 {
        self.master_volume = step_clamped_slider(
            self.master_volume,
            delta_steps,
            0.05,
            OPTION_VOLUME_MIN,
            OPTION_VOLUME_MAX,
            OPTION_VOLUME_DEFAULT,
        );
        self.master_volume
    }

    /// Adjusts [`Self::sfx_volume`] in `0.05` increments within `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn adjust_sfx_volume(&mut self, delta_steps: i32) -> f32 {
        self.sfx_volume = step_clamped_slider(
            self.sfx_volume,
            delta_steps,
            0.05,
            OPTION_VOLUME_MIN,
            OPTION_VOLUME_MAX,
            OPTION_VOLUME_DEFAULT,
        );
        self.sfx_volume
    }

    /// Adjusts [`Self::music_volume`] in `0.05` increments within `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn adjust_music_volume(&mut self, delta_steps: i32) -> f32 {
        self.music_volume = step_clamped_slider(
            self.music_volume,
            delta_steps,
            0.05,
            OPTION_VOLUME_MIN,
            OPTION_VOLUME_MAX,
            OPTION_VOLUME_DEFAULT,
        );
        self.music_volume
    }

    /// Adjusts [`Self::voice_volume`] in `0.05` increments within `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn adjust_voice_volume(&mut self, delta_steps: i32) -> f32 {
        self.voice_volume = step_clamped_slider(
            self.voice_volume,
            delta_steps,
            0.05,
            OPTION_VOLUME_MIN,
            OPTION_VOLUME_MAX,
            OPTION_VOLUME_DEFAULT,
        );
        self.voice_volume
    }
}

// ------------------------------------------------------------------------------------------------ WD-2 interactive options, persistence & PauseMovieState

/// Minimum live-adjustable FOV option in degrees (**UNVERIFIED** host range).
pub const HOST_OPTION_FOV_MIN_DEG: f32 = 70.0;
/// Maximum live-adjustable FOV option in degrees (**UNVERIFIED** host range).
pub const HOST_OPTION_FOV_MAX_DEG: f32 = 120.0;
/// Step increment for FOV slider adjustments in degrees (**UNVERIFIED** host step).
pub const HOST_OPTION_FOV_STEP_DEG: f32 = 2.0;
/// Default FOV option in degrees (**UNVERIFIED** host default).
pub const HOST_OPTION_FOV_DEFAULT_DEG: f32 = 90.0;

/// Minimum live-adjustable mouse look sensitivity multiplier (**UNVERIFIED** host range).
pub const HOST_OPTION_SENSITIVITY_MIN: f32 = 0.2;
/// Maximum live-adjustable mouse look sensitivity multiplier (**UNVERIFIED** host range).
pub const HOST_OPTION_SENSITIVITY_MAX: f32 = 3.0;
/// Step increment for mouse sensitivity slider adjustments (**UNVERIFIED** host step).
pub const HOST_OPTION_SENSITIVITY_STEP: f32 = 0.1;
/// Default mouse look sensitivity multiplier (**UNVERIFIED** host default).
pub const HOST_OPTION_SENSITIVITY_DEFAULT: f32 = 1.0;

/// Minimum normalized audio channel volume (`0.0` = muted; **UNVERIFIED** host range).
pub const HOST_OPTION_VOLUME_MIN: f32 = 0.0;
/// Maximum normalized audio channel volume (`1.0` = 100%; **UNVERIFIED** host range).
pub const HOST_OPTION_VOLUME_MAX: f32 = 1.0;
/// Step increment for audio channel volume sliders (**UNVERIFIED** host step).
pub const HOST_OPTION_VOLUME_STEP: f32 = 0.05;
/// Default Master volume (**UNVERIFIED** host default).
pub const HOST_OPTION_MASTER_VOLUME_DEFAULT: f32 = 0.85;
/// Default SFX volume (**UNVERIFIED** host default).
pub const HOST_OPTION_SFX_VOLUME_DEFAULT: f32 = 0.85;
/// Default Music volume (**UNVERIFIED** host default).
pub const HOST_OPTION_MUSIC_VOLUME_DEFAULT: f32 = 0.70;
/// Default Voice volume (**UNVERIFIED** host default).
pub const HOST_OPTION_VOICE_VOLUME_DEFAULT: f32 = 0.90;

/// Relative path to the host's user-editable plain-INI options file under ignored `local/`
/// (**UNVERIFIED** host persistence path).
pub const HOST_OPTIONS_DEFAULT_REL_PATH: &str = "local/config/options.cfg";

/// Rejects `NaN` / `±Inf` (falling back to `default`) and clamps finite values strictly into
/// `[min, max]` (**UNVERIFIED** host sanitization helper).
fn sanitize_host_option_f32(value: f32, min: f32, max: f32, default: f32) -> f32 {
    if !value.is_finite() {
        default.clamp(min, max)
    } else {
        value.clamp(min, max)
    }
}

fn step_host_option_slider(
    current: f32,
    delta_steps: i32,
    step_size: f32,
    min: f32,
    max: f32,
    default: f32,
) -> f32 {
    let base = sanitize_host_option_f32(current, min, max, default);
    if delta_steps == 0 || !step_size.is_finite() || step_size <= 0.0 {
        return base;
    }
    let next = f64::from(base) + f64::from(delta_steps) * f64::from(step_size);
    let snapped = round_half_even(next * 1000.0) / 1000.0;
    (snapped as f32).clamp(min, max)
}

fn parse_ini_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_ini_finite_f32(raw: &str, min: f32, max: f32) -> Option<f32> {
    let parsed = raw.trim().parse::<f32>().ok()?;
    parsed.is_finite().then(|| parsed.clamp(min, max))
}

fn format_fov_value(fov_deg: f32) -> String {
    let clamped = sanitize_host_option_f32(
        fov_deg,
        HOST_OPTION_FOV_MIN_DEG,
        HOST_OPTION_FOV_MAX_DEG,
        HOST_OPTION_FOV_DEFAULT_DEG,
    );
    let deg = round_half_even(f64::from(clamped)) as i32;
    format!("{deg} DEG")
}

fn format_sensitivity_value(sens: f32) -> String {
    let clamped = sanitize_host_option_f32(
        sens,
        HOST_OPTION_SENSITIVITY_MIN,
        HOST_OPTION_SENSITIVITY_MAX,
        HOST_OPTION_SENSITIVITY_DEFAULT,
    );
    let tenths = round_half_even(f64::from(clamped) * 10.0) as i32;
    let whole = tenths / 10;
    let frac = (tenths % 10).abs();
    format!("{whole}.{frac}x")
}

fn format_volume_percent_value(vol: f32, default: f32) -> String {
    let clamped = sanitize_host_option_f32(
        vol,
        HOST_OPTION_VOLUME_MIN,
        HOST_OPTION_VOLUME_MAX,
        default,
    );
    let pct = round_half_even(f64::from(clamped) * 100.0) as i32;
    format!("{pct}%")
}

/// Frame rate cap preset configurable live in `Options -> Video` and persisted in
/// `local/config/options.cfg` (**UNVERIFIED** host presentation setting).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FpsCapPreset {
    #[default]
    Uncapped,
    Fps60,
    Fps120,
    Fps144,
    Fps240,
    Fps360,
}

impl FpsCapPreset {
    pub const ALL: [Self; 6] = [
        Self::Uncapped,
        Self::Fps60,
        Self::Fps120,
        Self::Fps144,
        Self::Fps240,
        Self::Fps360,
    ];

    /// Target frame rate cap in FPS, or `None` when uncapped.
    pub const fn as_fps(self) -> Option<u32> {
        match self {
            Self::Uncapped => None,
            Self::Fps60 => Some(60),
            Self::Fps120 => Some(120),
            Self::Fps144 => Some(144),
            Self::Fps240 => Some(240),
            Self::Fps360 => Some(360),
        }
    }

    /// Uppercase UI label for the Video options row.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Uncapped => "UNCAPPED",
            Self::Fps60 => "60 FPS",
            Self::Fps120 => "120 FPS",
            Self::Fps144 => "144 FPS",
            Self::Fps240 => "240 FPS",
            Self::Fps360 => "360 FPS",
        }
    }

    /// Plain numeric token serialized into `options.cfg` (`0` = uncapped).
    pub const fn config_value(self) -> u32 {
        match self.as_fps() {
            Some(fps) => fps,
            None => 0,
        }
    }

    /// Parses a numeric FPS cap (snapping to the closest supported preset; `0` = uncapped).
    pub const fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::Uncapped,
            1..=90 => Self::Fps60,
            91..=132 => Self::Fps120,
            133..=192 => Self::Fps144,
            193..=300 => Self::Fps240,
            _ => Self::Fps360,
        }
    }

    /// Parses a config value token (`"uncapped"`, `"unlimited"`, `"0"`, `"60"`, `"120"`, `"144"`,
    /// `"240"`, `"360"`).
    pub fn parse_config_str(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        if lower == "uncapped" || lower == "unlimited" || lower == "off" || lower == "none" {
            return Some(Self::Uncapped);
        }
        let cleaned = lower.trim_end_matches("fps").trim();
        let num = cleaned.parse::<u32>().ok()?;
        Some(Self::from_u32(num))
    }

    /// Cycles cleanly through [`Self::ALL`] with wraparound.
    pub fn cycle(self, delta: i32) -> Self {
        let cur = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        let next = wrap_menu_index(cur, Self::ALL.len(), delta);
        Self::ALL[next]
    }
}

/// Shadow quality preset configurable live in `Options -> Video` and persisted in
/// `local/config/options.cfg` (**UNVERIFIED** host defaults matching current renderer defaults;
/// AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ShadowQualityPreset {
    Off,
    Low,
    Medium,
    #[default]
    High,
}

impl ShadowQualityPreset {
    pub const ALL: [Self; 4] = [Self::Off, Self::Low, Self::Medium, Self::High];

    /// Uppercase UI label for the Video options row.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Low => "LOW",
            Self::Medium => "MEDIUM",
            Self::High => "HIGH",
        }
    }

    /// Lowercase token serialized into `options.cfg`.
    pub const fn config_token(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Parses a config value token (`"off"`/`"0"`, `"low"`/`"1"`, `"medium"`/`"med"`/`"2"`,
    /// `"high"`/`"3"`). Returns `None` on unrecognized text so callers fall back to defaults.
    pub fn parse_config_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "disabled" | "0" => Some(Self::Off),
            "low" | "1" => Some(Self::Low),
            "medium" | "med" | "2" => Some(Self::Medium),
            "high" | "3" => Some(Self::High),
            _ => None,
        }
    }

    /// Cycles cleanly through [`Self::ALL`] with wraparound.
    pub fn cycle(self, delta: i32) -> Self {
        let cur = Self::ALL.iter().position(|p| *p == self).unwrap_or(3);
        let next = wrap_menu_index(cur, Self::ALL.len(), delta);
        Self::ALL[next]
    }
}

/// Supported internal 3D render-scale percentage presets (`50%`, `60%`, `75%`, `85%`, `100%`;
/// **UNVERIFIED** custom Rust-port setting).
pub const HOST_OPTION_RENDER_SCALE_PRESETS: [u32; 5] = [50, 60, 75, 85, 100];
/// Minimum internal 3D render-scale percentage (`50%`; **UNVERIFIED**).
pub const HOST_OPTION_RENDER_SCALE_MIN_PCT: u32 = 50;
/// Maximum internal 3D render-scale percentage (`100%`; **UNVERIFIED**).
pub const HOST_OPTION_RENDER_SCALE_MAX_PCT: u32 = 100;
/// Default internal 3D render-scale percentage on discrete GPUs (`100%`; **UNVERIFIED**).
pub const HOST_OPTION_RENDER_SCALE_DEFAULT_PCT: u32 = 100;
/// Default internal 3D render-scale percentage on integrated GPUs (`75%`; **UNVERIFIED**).
pub const HOST_OPTION_RENDER_SCALE_IGPU_PCT: u32 = 75;

fn sanitize_render_scale_pct(pct: u32) -> u32 {
    if pct == 0 {
        return HOST_OPTION_RENDER_SCALE_DEFAULT_PCT;
    }
    pct.clamp(
        HOST_OPTION_RENDER_SCALE_MIN_PCT,
        HOST_OPTION_RENDER_SCALE_MAX_PCT,
    )
}

fn cycle_render_scale_pct(current: u32, delta: i32) -> u32 {
    let clamped = sanitize_render_scale_pct(current);
    let nearest_idx = HOST_OPTION_RENDER_SCALE_PRESETS
        .iter()
        .enumerate()
        .min_by_key(|&(_, &p)| p.abs_diff(clamped))
        .map(|(i, _)| i)
        .unwrap_or(HOST_OPTION_RENDER_SCALE_PRESETS.len() - 1);
    let next_idx = wrap_menu_index(nearest_idx, HOST_OPTION_RENDER_SCALE_PRESETS.len(), delta);
    HOST_OPTION_RENDER_SCALE_PRESETS[next_idx]
}

/// Dynamic point/spot light budget preset configurable live in `Options -> Video` and persisted
/// in `local/config/options.cfg` (**UNVERIFIED** host performance setting).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DynamicLightsPreset {
    Low,
    Medium,
    #[default]
    High,
    Ultra,
}

impl DynamicLightsPreset {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    /// Maximum dynamic lights uploaded per frame (`8` / `16` / `32` / `64`).
    pub const fn max_lights(self) -> usize {
        match self {
            Self::Low => 8,
            Self::Medium => 16,
            Self::High => 32,
            Self::Ultra => 64,
        }
    }

    /// Uppercase UI label for the Video options row.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "LOW (8)",
            Self::Medium => "MEDIUM (16)",
            Self::High => "HIGH (32)",
            Self::Ultra => "ULTRA (64)",
        }
    }

    /// Lowercase token serialized into `options.cfg`.
    pub const fn config_token(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }

    /// Parses a config token (`low`/`8`, `medium`/`med`/`16`, `high`/`32`, `ultra`/`64`).
    pub fn parse_config_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" | "8" => Some(Self::Low),
            "medium" | "med" | "16" => Some(Self::Medium),
            "high" | "32" => Some(Self::High),
            "ultra" | "max" | "64" => Some(Self::Ultra),
            _ => None,
        }
    }

    /// Cycles cleanly through [`Self::ALL`] with wraparound.
    pub fn cycle(self, delta: i32) -> Self {
        let cur = Self::ALL.iter().position(|p| *p == self).unwrap_or(2);
        let next = wrap_menu_index(cur, Self::ALL.len(), delta);
        Self::ALL[next]
    }
}

/// Custom Rust-port GPU Fast Mode override (`Auto` follows hardware adapter detection; `Off`
/// forces full discrete-tier quality; `On` forces integrated fast-mode shaders/culling live;
/// **UNVERIFIED**).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GpuFastModePreset {
    #[default]
    Auto,
    Off,
    On,
}

impl GpuFastModePreset {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Off, Self::On];

    /// Uppercase UI label for the `Port / Engine` options row.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Off => "OFF",
            Self::On => "ON",
        }
    }

    /// Lowercase token serialized into `options.cfg`.
    pub const fn config_token(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::On => "on",
        }
    }

    /// Parses a config token (`auto`, `off`/`false`/`0`, `on`/`true`/`1`).
    pub fn parse_config_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "default" => Some(Self::Auto),
            "off" | "false" | "0" | "quality" | "full" => Some(Self::Off),
            "on" | "true" | "1" | "fast" => Some(Self::On),
            _ => None,
        }
    }

    /// Cycles cleanly through [`Self::ALL`] with wraparound.
    pub fn cycle(self, delta: i32) -> Self {
        let cur = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        let next = wrap_menu_index(cur, Self::ALL.len(), delta);
        Self::ALL[next]
    }
}

/// Custom Rust-port corner performance overlay mode (`Off`, `Fps`, `Detailed`; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FpsOverlayPreset {
    #[default]
    Off,
    Fps,
    Detailed,
}

impl FpsOverlayPreset {
    pub const ALL: [Self; 3] = [Self::Off, Self::Fps, Self::Detailed];

    /// Uppercase UI label for the `Port / Engine` options row.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Fps => "FPS",
            Self::Detailed => "DETAILED",
        }
    }

    /// Lowercase token serialized into `options.cfg`.
    pub const fn config_token(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fps => "fps",
            Self::Detailed => "detailed",
        }
    }

    /// Parses a config token (`off`/`0`, `fps`/`1`, `detailed`/`full`/`2`).
    pub fn parse_config_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "false" | "0" => Some(Self::Off),
            "fps" | "simple" | "1" | "true" => Some(Self::Fps),
            "detailed" | "full" | "perf" | "2" => Some(Self::Detailed),
            _ => None,
        }
    }

    /// Cycles cleanly through [`Self::ALL`] with wraparound.
    pub fn cycle(self, delta: i32) -> Self {
        let cur = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        let next = wrap_menu_index(cur, Self::ALL.len(), delta);
        Self::ALL[next]
    }
}

/// Remappable single-key PC input action stored in [`KeybindMap`]
/// (**UNVERIFIED** host keybind schema; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum KeybindAction {
    MoveForward = 0,
    MoveBack = 1,
    MoveLeft = 2,
    MoveRight = 3,
    Jump = 4,
    Crouch = 5,
    Sprint = 6,
    Reload = 7,
    Use = 8,
    ActionSkill = 9,
    Grenade = 10,
    Melee = 11,
    CycleWeapon = 12,
    WeaponInspect = 13,
    Inventory = 14,
    Skills = 15,
    Map = 16,
    MissionLog = 17,
    BadassRank = 18,
    Pause = 19,
}

impl KeybindAction {
    pub const COUNT: usize = 20;

    pub const ALL: [Self; Self::COUNT] = [
        Self::MoveForward,
        Self::MoveBack,
        Self::MoveLeft,
        Self::MoveRight,
        Self::Jump,
        Self::Crouch,
        Self::Sprint,
        Self::Reload,
        Self::Use,
        Self::ActionSkill,
        Self::Grenade,
        Self::Melee,
        Self::CycleWeapon,
        Self::WeaponInspect,
        Self::Inventory,
        Self::Skills,
        Self::Map,
        Self::MissionLog,
        Self::BadassRank,
        Self::Pause,
    ];

    /// Array index in [`KeybindMap`] (always `< Self::COUNT`).
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Plain lowercase config key persisted in `options.cfg`.
    pub const fn config_key(self) -> &'static str {
        match self {
            Self::MoveForward => "keybind_move_forward",
            Self::MoveBack => "keybind_move_back",
            Self::MoveLeft => "keybind_move_left",
            Self::MoveRight => "keybind_move_right",
            Self::Jump => "keybind_jump",
            Self::Crouch => "keybind_crouch",
            Self::Sprint => "keybind_sprint",
            Self::Reload => "keybind_reload",
            Self::Use => "keybind_use",
            Self::ActionSkill => "keybind_action_skill",
            Self::Grenade => "keybind_grenade",
            Self::Melee => "keybind_melee",
            Self::CycleWeapon => "keybind_cycle_weapon",
            Self::WeaponInspect => "keybind_weapon_inspect",
            Self::Inventory => "keybind_inventory",
            Self::Skills => "keybind_skills",
            Self::Map => "keybind_map",
            Self::MissionLog => "keybind_mission_log",
            Self::BadassRank => "keybind_badass_rank",
            Self::Pause => "keybind_pause",
        }
    }

    /// Parses a lowercase `options.cfg` key back to its [`KeybindAction`].
    pub fn from_config_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.config_key() == key)
    }

    /// Human-readable uppercase action caption.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MoveForward => "MOVE FORWARD",
            Self::MoveBack => "MOVE BACK",
            Self::MoveLeft => "MOVE LEFT",
            Self::MoveRight => "MOVE RIGHT",
            Self::Jump => "JUMP",
            Self::Crouch => "CROUCH",
            Self::Sprint => "SPRINT",
            Self::Reload => "RELOAD",
            Self::Use => "USE / VACUUM",
            Self::ActionSkill => "ACTION SKILL",
            Self::Grenade => "GRENADE",
            Self::Melee => "MELEE",
            Self::CycleWeapon => "CYCLE WEAPON",
            Self::WeaponInspect => "WEAPON INSPECT",
            Self::Inventory => "INVENTORY",
            Self::Skills => "SKILLS",
            Self::Map => "MAP",
            Self::MissionLog => "MISSION LOG",
            Self::BadassRank => "BADASS RANK",
            Self::Pause => "PAUSE / BACK",
        }
    }

    /// Default PC key assigned to this action (**UNVERIFIED** host defaults matching
    /// [`DEFAULT_KEYBIND_TABLE`]). Every action maps to a distinct default key.
    pub const fn default_key(self) -> KeybindCode {
        match self {
            Self::MoveForward => KeybindCode::W,
            Self::MoveBack => KeybindCode::S,
            Self::MoveLeft => KeybindCode::A,
            Self::MoveRight => KeybindCode::D,
            Self::Jump => KeybindCode::Space,
            Self::Crouch => KeybindCode::Ctrl,
            Self::Sprint => KeybindCode::Shift,
            Self::Reload => KeybindCode::R,
            Self::Use => KeybindCode::E,
            Self::ActionSkill => KeybindCode::F,
            Self::Grenade => KeybindCode::G,
            Self::Melee => KeybindCode::V,
            Self::CycleWeapon => KeybindCode::Q,
            Self::WeaponInspect => KeybindCode::T,
            Self::Inventory => KeybindCode::I,
            Self::Skills => KeybindCode::K,
            Self::Map => KeybindCode::M,
            Self::MissionLog => KeybindCode::L,
            Self::BadassRank => KeybindCode::J,
            Self::Pause => KeybindCode::Esc,
        }
    }
}

/// Bindable PC key or mouse button code for [`KeybindMap`]
/// (**UNVERIFIED** host keybind representation; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeybindCode {
    A, B, C, D, E, F, G, H, I, J, K, L, M,
    N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    Digit0, Digit1, Digit2, Digit3, Digit4,
    Digit5, Digit6, Digit7, Digit8, Digit9,
    Space,
    Enter,
    Tab,
    Esc,
    Backspace,
    Ctrl,
    Shift,
    Alt,
    Up,
    Down,
    Left,
    Right,
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    MouseLeft,
    MouseRight,
    MouseMiddle,
    Mouse4,
    Mouse5,
}

impl KeybindCode {
    /// Canonical uppercase display label and `options.cfg` token.
    pub const fn label(self) -> &'static str {
        match self {
            Self::A => "A", Self::B => "B", Self::C => "C", Self::D => "D",
            Self::E => "E", Self::F => "F", Self::G => "G", Self::H => "H",
            Self::I => "I", Self::J => "J", Self::K => "K", Self::L => "L",
            Self::M => "M", Self::N => "N", Self::O => "O", Self::P => "P",
            Self::Q => "Q", Self::R => "R", Self::S => "S", Self::T => "T",
            Self::U => "U", Self::V => "V", Self::W => "W", Self::X => "X",
            Self::Y => "Y", Self::Z => "Z",
            Self::Digit0 => "0", Self::Digit1 => "1", Self::Digit2 => "2",
            Self::Digit3 => "3", Self::Digit4 => "4", Self::Digit5 => "5",
            Self::Digit6 => "6", Self::Digit7 => "7", Self::Digit8 => "8",
            Self::Digit9 => "9",
            Self::Space => "Space",
            Self::Enter => "Enter",
            Self::Tab => "Tab",
            Self::Esc => "Esc",
            Self::Backspace => "Backspace",
            Self::Ctrl => "Ctrl",
            Self::Shift => "Shift",
            Self::Alt => "Alt",
            Self::Up => "Up",
            Self::Down => "Down",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::F1 => "F1", Self::F2 => "F2", Self::F3 => "F3", Self::F4 => "F4",
            Self::F5 => "F5", Self::F6 => "F6", Self::F7 => "F7", Self::F8 => "F8",
            Self::F9 => "F9", Self::F10 => "F10", Self::F11 => "F11", Self::F12 => "F12",
            Self::MouseLeft => "LMB",
            Self::MouseRight => "RMB",
            Self::MouseMiddle => "MMB",
            Self::Mouse4 => "Mouse4",
            Self::Mouse5 => "Mouse5",
        }
    }

    /// Parses a case-insensitive key token from `options.cfg`. Returns `None` on unknown tokens.
    pub fn parse_config_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "a" => Some(Self::A), "b" => Some(Self::B), "c" => Some(Self::C),
            "d" => Some(Self::D), "e" => Some(Self::E), "f" => Some(Self::F),
            "g" => Some(Self::G), "h" => Some(Self::H), "i" => Some(Self::I),
            "j" => Some(Self::J), "k" => Some(Self::K), "l" => Some(Self::L),
            "m" => Some(Self::M), "n" => Some(Self::N), "o" => Some(Self::O),
            "p" => Some(Self::P), "q" => Some(Self::Q), "r" => Some(Self::R),
            "s" => Some(Self::S), "t" => Some(Self::T), "u" => Some(Self::U),
            "v" => Some(Self::V), "w" => Some(Self::W), "x" => Some(Self::X),
            "y" => Some(Self::Y), "z" => Some(Self::Z),
            "0" | "digit0" => Some(Self::Digit0),
            "1" | "digit1" => Some(Self::Digit1),
            "2" | "digit2" => Some(Self::Digit2),
            "3" | "digit3" => Some(Self::Digit3),
            "4" | "digit4" => Some(Self::Digit4),
            "5" | "digit5" => Some(Self::Digit5),
            "6" | "digit6" => Some(Self::Digit6),
            "7" | "digit7" => Some(Self::Digit7),
            "8" | "digit8" => Some(Self::Digit8),
            "9" | "digit9" => Some(Self::Digit9),
            "space" | "spacebar" => Some(Self::Space),
            "enter" | "return" => Some(Self::Enter),
            "tab" => Some(Self::Tab),
            "esc" | "escape" => Some(Self::Esc),
            "backspace" | "bs" => Some(Self::Backspace),
            "ctrl" | "control" | "lctrl" | "rctrl" => Some(Self::Ctrl),
            "shift" | "lshift" | "rshift" => Some(Self::Shift),
            "alt" | "lalt" | "ralt" => Some(Self::Alt),
            "up" | "arrowup" => Some(Self::Up),
            "down" | "arrowdown" => Some(Self::Down),
            "left" | "arrowleft" => Some(Self::Left),
            "right" | "arrowright" => Some(Self::Right),
            "f1" => Some(Self::F1), "f2" => Some(Self::F2), "f3" => Some(Self::F3),
            "f4" => Some(Self::F4), "f5" => Some(Self::F5), "f6" => Some(Self::F6),
            "f7" => Some(Self::F7), "f8" => Some(Self::F8), "f9" => Some(Self::F9),
            "f10" => Some(Self::F10), "f11" => Some(Self::F11), "f12" => Some(Self::F12),
            "lmb" | "mouseleft" | "mouse1" => Some(Self::MouseLeft),
            "rmb" | "mouseright" | "mouse2" => Some(Self::MouseRight),
            "mmb" | "mousemiddle" | "mouse3" => Some(Self::MouseMiddle),
            "mouse4" | "mb4" => Some(Self::Mouse4),
            "mouse5" | "mb5" => Some(Self::Mouse5),
            _ => None,
        }
    }
}

/// Result of attempting to rebind a [`KeybindAction`] inside [`KeybindMap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeybindRebindOutcome {
    /// Action was already bound to `new_key`; map was not mutated.
    Unchanged,
    /// Action moved to an unused key without conflicting with any other action.
    Rebound {
        action: KeybindAction,
        previous_key: KeybindCode,
        new_key: KeybindCode,
    },
    /// `new_key` was already assigned to `swapped_with`; the two actions swapped keys so neither
    /// is left unbound.
    Swapped {
        action: KeybindAction,
        swapped_with: KeybindAction,
        previous_key: KeybindCode,
        new_key: KeybindCode,
    },
}

impl KeybindRebindOutcome {
    /// True if the rebind mutated the [`KeybindMap`].
    pub const fn changed(self) -> bool {
        !matches!(self, Self::Unchanged)
    }
}

/// Fixed-size, allocation-free, `Copy` keybind map supporting conflict-swapping rebinds and
/// clean reset-to-defaults (**UNVERIFIED** host keybind map; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeybindMap {
    bindings: [KeybindCode; KeybindAction::COUNT],
}

impl Default for KeybindMap {
    fn default() -> Self {
        Self::defaults()
    }
}

impl KeybindMap {
    /// Returns the default PC keybind mapping (all 20 actions mapped to distinct keys).
    pub const fn defaults() -> Self {
        Self {
            bindings: [
                KeybindCode::W,     // MoveForward
                KeybindCode::S,     // MoveBack
                KeybindCode::A,     // MoveLeft
                KeybindCode::D,     // MoveRight
                KeybindCode::Space, // Jump
                KeybindCode::Ctrl,  // Crouch
                KeybindCode::Shift, // Sprint
                KeybindCode::R,     // Reload
                KeybindCode::E,     // Use
                KeybindCode::F,     // ActionSkill
                KeybindCode::G,     // Grenade
                KeybindCode::V,     // Melee
                KeybindCode::Q,     // CycleWeapon
                KeybindCode::T,     // WeaponInspect
                KeybindCode::I,     // Inventory
                KeybindCode::K,     // Skills
                KeybindCode::M,     // Map
                KeybindCode::L,     // MissionLog
                KeybindCode::J,     // BadassRank
                KeybindCode::Esc,   // Pause
            ],
        }
    }

    /// Returns the currently bound [`KeybindCode`] for `action`.
    pub const fn get(&self, action: KeybindAction) -> KeybindCode {
        self.bindings[action.index()]
    }

    /// Finds the first [`KeybindAction`] currently bound to `key`, if any.
    pub fn find_action_for_key(&self, key: KeybindCode) -> Option<KeybindAction> {
        KeybindAction::ALL
            .into_iter()
            .find(|&a| self.bindings[a.index()] == key)
    }

    /// Rebinds `action` to `new_key`. If `new_key` is already bound to another action `B`, `B`
    /// is cleanly swapped to `action`'s previous key so no action is ever left unbound.
    pub fn rebind(&mut self, action: KeybindAction, new_key: KeybindCode) -> KeybindRebindOutcome {
        let idx = action.index();
        let previous_key = self.bindings[idx];
        if previous_key == new_key {
            return KeybindRebindOutcome::Unchanged;
        }
        if let Some(other) = KeybindAction::ALL
            .into_iter()
            .find(|&a| a != action && self.bindings[a.index()] == new_key)
        {
            self.bindings[other.index()] = previous_key;
            self.bindings[idx] = new_key;
            KeybindRebindOutcome::Swapped {
                action,
                swapped_with: other,
                previous_key,
                new_key,
            }
        } else {
            self.bindings[idx] = new_key;
            KeybindRebindOutcome::Rebound {
                action,
                previous_key,
                new_key,
            }
        }
    }

    /// Restores all bindings to [`Self::defaults`], returning `true` iff any binding changed.
    pub fn reset_defaults(&mut self) -> bool {
        let def = Self::defaults();
        let changed = *self != def;
        *self = def;
        changed
    }

    /// Returns `true` when every action holds a unique key code (zero duplicate bindings).
    pub fn all_unique(&self) -> bool {
        for i in 0..KeybindAction::COUNT {
            for j in (i + 1)..KeybindAction::COUNT {
                if self.bindings[i] == self.bindings[j] {
                    return false;
                }
            }
        }
        true
    }
}

/// Live-adjustable host user options persisted as plain `key=value` lines in
/// `local/config/options.cfg` (**UNVERIFIED** defaults, ranges, and persistence schema;
/// AI-assisted (Antigravity / Gemini 4 Neon), Lanes WD-2 & P5-04).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostUserOptions {
    /// Horizontal field of view in degrees (`70.0..=120.0`, step `2.0`, default `90.0`, `UNVERIFIED`).
    pub fov_deg: f32,
    /// Mouse look sensitivity multiplier (`0.2..=3.0`, step `0.1`, default `1.0`, `UNVERIFIED`).
    pub mouse_sensitivity: f32,
    /// Invert vertical mouse look axis (default `false`, `UNVERIFIED`).
    pub invert_y: bool,
    /// Default crouch behaviour (`false` = hold Ctrl; `true` = toggle Ctrl/C; `UNVERIFIED`).
    pub toggle_crouch: bool,
    /// Aim Down Sights / Zoom behaviour (`false` = hold RMB; `true` = toggle RMB; `UNVERIFIED`).
    pub toggle_ads: bool,
    /// Display mode (`false` = Windowed; `true` = Borderless Fullscreen; default `false`, `UNVERIFIED`).
    pub borderless_fullscreen: bool,
    /// Vertical sync presentation mode (default `true`, `UNVERIFIED`).
    pub vsync: bool,
    /// Live frame-rate cap preset (`Uncapped` / `60` / `120` / `144` / `240` / `360`; `UNVERIFIED`).
    pub fps_cap: FpsCapPreset,
    /// Internal 3D render scale percentage (`50` / `60` / `75` / `85` / `100`; default `100` dGPU,
    /// `75` iGPU; custom Rust-port setting, `UNVERIFIED`).
    pub render_scale_pct: u32,
    /// Master audio mixer gain (`0.0..=1.0`, step `0.05`, default `0.85`, `UNVERIFIED`).
    pub master_volume: f32,
    /// Sound effects mixer gain (`0.0..=1.0`, step `0.05`, default `0.85`, `UNVERIFIED`).
    pub sfx_volume: f32,
    /// Music mixer gain (`0.0..=1.0`, step `0.05`, default `0.70`, `UNVERIFIED`).
    pub music_volume: f32,
    /// Dialogue / voice mixer gain (`0.0..=1.0`, step `0.05`, default `0.90`, `UNVERIFIED`).
    pub voice_volume: f32,
    /// Display bottom-center NPC dialogue subtitles (default `true`, `UNVERIFIED`).
    pub subtitles_enabled: bool,
    /// Display floating combat damage numbers (default `true`, `UNVERIFIED`).
    pub damage_numbers_enabled: bool,
    /// Auto-pickup ammo, cash, Eridium, and health on walk-over (default `true`, `UNVERIFIED`).
    pub auto_pickup_enabled: bool,
    /// OpenWillow custom QOL Fast Warp respawn / Fast Travel timing mode (`false` = authentic
    /// Classic BL2 timings; `true` = Fast Warp; `UNVERIFIED`).
    pub fast_warp_respawn: bool,
    /// Skip startup 2K/Gearbox logo and New Game intro movies automatically (default `false`, `UNVERIFIED`).
    pub skip_intro_movies: bool,
    /// Screen-space ambient occlusion toggle (default `true` matching current renderer default; `UNVERIFIED`).
    pub ssao_enabled: bool,
    /// Post-process bloom toggle (default `true` matching current renderer default; `UNVERIFIED`).
    pub bloom_enabled: bool,
    /// Distance-based World Depth of Field toggle (default `true` dGPU, `false` iGPU; `UNVERIFIED`).
    pub dof_enabled: bool,
    /// Volumetric / sun light shafts toggle (default `true` dGPU, `false` iGPU; `UNVERIFIED`).
    pub light_shafts_enabled: bool,
    /// Cel/ink outline edge-pass toggle (default `true` matching current renderer default; `UNVERIFIED`).
    pub ink_outlines_enabled: bool,
    /// Shadow map quality preset (default `High` matching current renderer default; `UNVERIFIED`).
    pub shadow_quality: ShadowQualityPreset,
    /// Dynamic point/spot light budget preset (default `High` (32) dGPU, `Low` (8) iGPU; `UNVERIFIED`).
    pub dynamic_lights_budget: DynamicLightsPreset,
    /// Custom Rust-port GPU Fast Mode override (`Auto` / `Off` / `On`, default `Auto`; `UNVERIFIED`).
    pub gpu_fast_mode: GpuFastModePreset,
    /// Custom Rust-port 3D curved HUD visor perspective wrap toggle (default `true`; `UNVERIFIED`).
    pub hud_3d_wrap: bool,
    /// Custom Rust-port top-left FPS / performance overlay mode (`Off` / `Fps` / `Detailed`; `UNVERIFIED`).
    pub fps_overlay: FpsOverlayPreset,
    /// Interactive PC keybind mapping with conflict-swap rebinding (`UNVERIFIED`).
    pub keybinds: KeybindMap,
}

impl Default for HostUserOptions {
    fn default() -> Self {
        Self {
            fov_deg: HOST_OPTION_FOV_DEFAULT_DEG,
            mouse_sensitivity: HOST_OPTION_SENSITIVITY_DEFAULT,
            invert_y: false,
            toggle_crouch: false,
            toggle_ads: false,
            borderless_fullscreen: false,
            vsync: true,
            fps_cap: FpsCapPreset::Uncapped,
            render_scale_pct: HOST_OPTION_RENDER_SCALE_DEFAULT_PCT,
            master_volume: HOST_OPTION_MASTER_VOLUME_DEFAULT,
            sfx_volume: HOST_OPTION_SFX_VOLUME_DEFAULT,
            music_volume: HOST_OPTION_MUSIC_VOLUME_DEFAULT,
            voice_volume: HOST_OPTION_VOICE_VOLUME_DEFAULT,
            subtitles_enabled: true,
            damage_numbers_enabled: true,
            auto_pickup_enabled: true,
            fast_warp_respawn: false,
            skip_intro_movies: false,
            ssao_enabled: true,
            bloom_enabled: true,
            dof_enabled: true,
            light_shafts_enabled: true,
            ink_outlines_enabled: true,
            shadow_quality: ShadowQualityPreset::High,
            dynamic_lights_budget: DynamicLightsPreset::High,
            gpu_fast_mode: GpuFastModePreset::Auto,
            hud_3d_wrap: true,
            fps_overlay: FpsOverlayPreset::Off,
            keybinds: KeybindMap::default(),
        }
    }
}

impl HostUserOptions {
    /// Returns [`HostUserOptions`] adapted for `device_type` (**UNVERIFIED** host performance
    /// defaults). On integrated/software/virtual GPUs (`IntegratedGpu`, `Cpu`, `VirtualGpu`),
    /// starts with `ssao_enabled = false`, `bloom_enabled = false`, `dof_enabled = false`,
    /// `light_shafts_enabled = false`, `render_scale_pct = 75`,
    /// `shadow_quality = ShadowQualityPreset::Medium`, and
    /// `dynamic_lights_budget = DynamicLightsPreset::Low` so integrated GPU fast mode is preserved
    /// until the user explicitly toggles graphics options. On discrete or unknown GPUs, returns
    /// [`Self::default`] bit-identically.
    pub fn for_device_type(device_type: wgpu::DeviceType) -> Self {
        let mut opts = Self::default();
        if matches!(
            device_type,
            wgpu::DeviceType::IntegratedGpu
                | wgpu::DeviceType::Cpu
                | wgpu::DeviceType::VirtualGpu
        ) {
            opts.render_scale_pct = HOST_OPTION_RENDER_SCALE_IGPU_PCT;
            opts.ssao_enabled = false;
            opts.bloom_enabled = false;
            opts.dof_enabled = false;
            opts.light_shafts_enabled = false;
            opts.shadow_quality = ShadowQualityPreset::Medium;
            opts.dynamic_lights_budget = DynamicLightsPreset::Low;
        }
        opts
    }

    /// Resolves the default local options config path (`local/config/options.cfg`; **UNVERIFIED**).
    pub fn default_config_path() -> std::path::PathBuf {
        std::path::PathBuf::from("local")
            .join("config")
            .join("options.cfg")
    }

    /// Returns a strictly sanitized copy where any `NaN`/`±Inf` float is rejected back to its
    /// default and every finite float is clamped inside its documented valid range.
    pub fn sanitized(self) -> Self {
        Self {
            fov_deg: sanitize_host_option_f32(
                self.fov_deg,
                HOST_OPTION_FOV_MIN_DEG,
                HOST_OPTION_FOV_MAX_DEG,
                HOST_OPTION_FOV_DEFAULT_DEG,
            ),
            mouse_sensitivity: sanitize_host_option_f32(
                self.mouse_sensitivity,
                HOST_OPTION_SENSITIVITY_MIN,
                HOST_OPTION_SENSITIVITY_MAX,
                HOST_OPTION_SENSITIVITY_DEFAULT,
            ),
            invert_y: self.invert_y,
            toggle_crouch: self.toggle_crouch,
            toggle_ads: self.toggle_ads,
            borderless_fullscreen: self.borderless_fullscreen,
            vsync: self.vsync,
            fps_cap: self.fps_cap,
            render_scale_pct: sanitize_render_scale_pct(self.render_scale_pct),
            master_volume: sanitize_host_option_f32(
                self.master_volume,
                HOST_OPTION_VOLUME_MIN,
                HOST_OPTION_VOLUME_MAX,
                HOST_OPTION_MASTER_VOLUME_DEFAULT,
            ),
            sfx_volume: sanitize_host_option_f32(
                self.sfx_volume,
                HOST_OPTION_VOLUME_MIN,
                HOST_OPTION_VOLUME_MAX,
                HOST_OPTION_SFX_VOLUME_DEFAULT,
            ),
            music_volume: sanitize_host_option_f32(
                self.music_volume,
                HOST_OPTION_VOLUME_MIN,
                HOST_OPTION_VOLUME_MAX,
                HOST_OPTION_MUSIC_VOLUME_DEFAULT,
            ),
            voice_volume: sanitize_host_option_f32(
                self.voice_volume,
                HOST_OPTION_VOLUME_MIN,
                HOST_OPTION_VOLUME_MAX,
                HOST_OPTION_VOICE_VOLUME_DEFAULT,
            ),
            subtitles_enabled: self.subtitles_enabled,
            damage_numbers_enabled: self.damage_numbers_enabled,
            auto_pickup_enabled: self.auto_pickup_enabled,
            fast_warp_respawn: self.fast_warp_respawn,
            skip_intro_movies: self.skip_intro_movies,
            ssao_enabled: self.ssao_enabled,
            bloom_enabled: self.bloom_enabled,
            dof_enabled: self.dof_enabled,
            light_shafts_enabled: self.light_shafts_enabled,
            ink_outlines_enabled: self.ink_outlines_enabled,
            shadow_quality: self.shadow_quality,
            dynamic_lights_budget: self.dynamic_lights_budget,
            gpu_fast_mode: self.gpu_fast_mode,
            hud_3d_wrap: self.hud_3d_wrap,
            fps_overlay: self.fps_overlay,
            keybinds: self.keybinds,
        }
    }

    /// Serializes sanitized options into clean plain `key=value` lines with zero external
    /// crate dependencies (uses `{val:?}` float formatting to satisfy lint rule N6).
    pub fn to_ini_string(&self) -> String {
        let s = self.sanitized();
        let fov = s.fov_deg;
        let sens = s.mouse_sensitivity;
        let master = s.master_volume;
        let sfx = s.sfx_volume;
        let music = s.music_volume;
        let voice = s.voice_volume;
        let mut out = format!(
            "# OpenWillow host user options (UNVERIFIED)\n\
             fov_deg={fov:?}\n\
             mouse_sensitivity={sens:?}\n\
             invert_y={}\n\
             toggle_crouch={}\n\
             toggle_ads={}\n\
             borderless_fullscreen={}\n\
             vsync={}\n\
             fps_cap={}\n\
             render_scale_pct={}\n\
             master_volume={master:?}\n\
             sfx_volume={sfx:?}\n\
             music_volume={music:?}\n\
             voice_volume={voice:?}\n\
             subtitles_enabled={}\n\
             damage_numbers_enabled={}\n\
             auto_pickup_enabled={}\n\
             fast_warp_respawn={}\n\
             skip_intro_movies={}\n\
             ssao_enabled={}\n\
             bloom_enabled={}\n\
             dof_enabled={}\n\
             light_shafts_enabled={}\n\
             ink_outlines_enabled={}\n\
             shadow_quality={}\n\
             dynamic_lights_budget={}\n\
             gpu_fast_mode={}\n\
             hud_3d_wrap={}\n\
             fps_overlay={}\n",
            s.invert_y,
            s.toggle_crouch,
            s.toggle_ads,
            s.borderless_fullscreen,
            s.vsync,
            s.fps_cap.config_value(),
            s.render_scale_pct,
            s.subtitles_enabled,
            s.damage_numbers_enabled,
            s.auto_pickup_enabled,
            s.fast_warp_respawn,
            s.skip_intro_movies,
            s.ssao_enabled,
            s.bloom_enabled,
            s.dof_enabled,
            s.light_shafts_enabled,
            s.ink_outlines_enabled,
            s.shadow_quality.config_token(),
            s.dynamic_lights_budget.config_token(),
            s.gpu_fast_mode.config_token(),
            s.hud_3d_wrap,
            s.fps_overlay.config_token(),
        );
        for action in KeybindAction::ALL {
            out.push_str(action.config_key());
            out.push('=');
            out.push_str(s.keybinds.get(action).label());
            out.push('\n');
        }
        out
    }

    /// Parses plain `key=value` config text into sanitized [`HostUserOptions`].
    ///
    /// Missing keys, unknown keys, comments (`#` or `;`), optional single-word `[section]` lines,
    /// malformed values, `NaN`, and `±Inf` never panic: invalid/non-finite fields fall back to
    /// their defaults and finite out-of-range floats are clamped into valid bounds.
    pub fn parse_ini_str(text: &str) -> Self {
        let mut out = Self::default();
        let body = text.strip_prefix('\u{feff}').unwrap_or(text);
        for raw_line in body.lines() {
            let line = raw_line.trim();
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with(';')
                || (line.starts_with('[') && line.ends_with(']'))
            {
                continue;
            }
            let Some((raw_key, raw_val)) = line.split_once('=') else {
                continue;
            };
            let key = raw_key.trim().to_ascii_lowercase();
            // Strip optional trailing inline comments after value token.
            let val_no_comment = raw_val
                .split(['#', ';'])
                .next()
                .unwrap_or("")
                .trim();
            if val_no_comment.is_empty() {
                continue;
            }
            match key.as_str() {
                "fov_deg" | "fov" => {
                    if let Some(v) = parse_ini_finite_f32(
                        val_no_comment,
                        HOST_OPTION_FOV_MIN_DEG,
                        HOST_OPTION_FOV_MAX_DEG,
                    ) {
                        out.fov_deg = v;
                    }
                }
                "mouse_sensitivity" | "sensitivity" | "look_sensitivity" => {
                    if let Some(v) = parse_ini_finite_f32(
                        val_no_comment,
                        HOST_OPTION_SENSITIVITY_MIN,
                        HOST_OPTION_SENSITIVITY_MAX,
                    ) {
                        out.mouse_sensitivity = v;
                    }
                }
                "invert_y" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.invert_y = b;
                    }
                }
                "toggle_crouch" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.toggle_crouch = b;
                    }
                }
                "toggle_ads" | "toggle_zoom" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.toggle_ads = b;
                    }
                }
                "vsync" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.vsync = b;
                    }
                }
                "fps_cap" | "framerate_cap" | "max_fps" => {
                    if let Some(cap) = FpsCapPreset::parse_config_str(val_no_comment) {
                        out.fps_cap = cap;
                    }
                }
                "master_volume" => {
                    if let Some(v) = parse_ini_finite_f32(
                        val_no_comment,
                        HOST_OPTION_VOLUME_MIN,
                        HOST_OPTION_VOLUME_MAX,
                    ) {
                        out.master_volume = v;
                    }
                }
                "sfx_volume" => {
                    if let Some(v) = parse_ini_finite_f32(
                        val_no_comment,
                        HOST_OPTION_VOLUME_MIN,
                        HOST_OPTION_VOLUME_MAX,
                    ) {
                        out.sfx_volume = v;
                    }
                }
                "music_volume" => {
                    if let Some(v) = parse_ini_finite_f32(
                        val_no_comment,
                        HOST_OPTION_VOLUME_MIN,
                        HOST_OPTION_VOLUME_MAX,
                    ) {
                        out.music_volume = v;
                    }
                }
                "voice_volume" | "dialogue_volume" | "dialog_volume" => {
                    if let Some(v) = parse_ini_finite_f32(
                        val_no_comment,
                        HOST_OPTION_VOLUME_MIN,
                        HOST_OPTION_VOLUME_MAX,
                    ) {
                        out.voice_volume = v;
                    }
                }
                "subtitles_enabled" | "subtitles" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.subtitles_enabled = b;
                    }
                }
                "fast_warp_respawn" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.fast_warp_respawn = b;
                    }
                }
                "ssao_enabled" | "ssao" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.ssao_enabled = b;
                    }
                }
                "bloom_enabled" | "bloom" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.bloom_enabled = b;
                    }
                }
                "ink_outlines_enabled" | "ink_outlines" | "outlines_enabled" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.ink_outlines_enabled = b;
                    }
                }
                "shadow_quality" | "shadows" => {
                    if let Some(preset) = ShadowQualityPreset::parse_config_str(val_no_comment) {
                        out.shadow_quality = preset;
                    }
                }
                "borderless_fullscreen" | "borderless" | "fullscreen" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.borderless_fullscreen = b;
                    }
                }
                "render_scale_pct" | "render_scale" => {
                    let cleaned = val_no_comment.trim().trim_end_matches('%').trim();
                    if let Ok(pct) = cleaned.parse::<u32>() {
                        out.render_scale_pct = sanitize_render_scale_pct(pct);
                    }
                }
                "dof_enabled" | "dof" | "depth_of_field" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.dof_enabled = b;
                    }
                }
                "light_shafts_enabled" | "light_shafts" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.light_shafts_enabled = b;
                    }
                }
                "dynamic_lights_budget" | "dynamic_lights" => {
                    if let Some(preset) = DynamicLightsPreset::parse_config_str(val_no_comment) {
                        out.dynamic_lights_budget = preset;
                    }
                }
                "gpu_fast_mode" | "fast_mode" => {
                    if let Some(preset) = GpuFastModePreset::parse_config_str(val_no_comment) {
                        out.gpu_fast_mode = preset;
                    }
                }
                "hud_3d_wrap" | "hud_3d_warp" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.hud_3d_wrap = b;
                    }
                }
                "fps_overlay" | "fps_counter" | "perf_overlay" => {
                    if let Some(preset) = FpsOverlayPreset::parse_config_str(val_no_comment) {
                        out.fps_overlay = preset;
                    }
                }
                "damage_numbers_enabled" | "damage_numbers" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.damage_numbers_enabled = b;
                    }
                }
                "auto_pickup_enabled" | "auto_pickup" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.auto_pickup_enabled = b;
                    }
                }
                "skip_intro_movies" | "skip_intro" => {
                    if let Some(b) = parse_ini_bool(val_no_comment) {
                        out.skip_intro_movies = b;
                    }
                }
                other => {
                    if let Some(action) = KeybindAction::from_config_key(other)
                        && let Some(key_code) = KeybindCode::parse_config_str(val_no_comment)
                    {
                        let _ = out.keybinds.rebind(action, key_code);
                    }
                }
            }
        }
        out.sanitized()
    }

    /// Loads options from `path`, returning sanitized [`HostUserOptions::default`] cleanly without
    /// panicking if the file is missing, unreadable, invalid UTF-8, or corrupt.
    pub fn load_from_path(path: impl AsRef<std::path::Path>) -> Self {
        match std::fs::read_to_string(path.as_ref()) {
            Ok(text) => Self::parse_ini_str(&text),
            Err(_) => Self::default(),
        }
    }

    /// Returns the sibling `.bak` backup path for an options config file (e.g.
    /// `options.cfg` -> `options.cfg.bak`; `UNVERIFIED` host stand-in).
    pub fn backup_config_path(path: &std::path::Path) -> std::path::PathBuf {
        let mut os = path.as_os_str().to_os_string();
        os.push(".bak");
        std::path::PathBuf::from(os)
    }

    /// Loads options from `path`, falling back to its sibling `.bak` backup if the primary file
    /// is missing, empty, or invalid UTF-8. Returns `(options, recovered_from_backup)` cleanly
    /// without mutating disk or panicking (`UNVERIFIED` host stand-in).
    pub fn load_from_path_with_backup_fallback(path: impl AsRef<std::path::Path>) -> (Self, bool) {
        let path = path.as_ref();
        if let Ok(text) = std::fs::read_to_string(path)
            && !text.trim().is_empty()
        {
            return (Self::parse_ini_str(&text), false);
        }
        let bak = Self::backup_config_path(path);
        if let Ok(text) = std::fs::read_to_string(&bak)
            && !text.trim().is_empty()
        {
            return (Self::parse_ini_str(&text), true);
        }
        (Self::default(), false)
    }

    /// Exports sanitized options into a bounded key/value map suitable for persistence inside
    /// `ow_save::PlayerProfile::user_options` (`profile.owpf` `OWOP` section; `UNVERIFIED`).
    pub fn to_profile_options_map(&self) -> std::collections::BTreeMap<String, String> {
        let mut map = std::collections::BTreeMap::new();
        for line in self.to_ini_string().lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                if !key.is_empty() && !val.is_empty() {
                    map.insert(key.to_owned(), val.to_owned());
                }
            }
        }
        map
    }

    /// Reconstructs sanitized [`HostUserOptions`] from a key/value map stored in
    /// `ow_save::PlayerProfile::user_options` (`profile.owpf` `OWOP` section; `UNVERIFIED`).
    pub fn from_profile_options_map(
        map: &std::collections::BTreeMap<String, String>,
    ) -> Self {
        let mut text = String::new();
        for (k, v) in map {
            text.push_str(k);
            text.push('=');
            text.push_str(v);
            text.push('\n');
        }
        Self::parse_ini_str(&text)
    }

    /// Strict I/O variant of [`Self::load_from_path`] that surfaces filesystem read errors to
    /// callers while still sanitizing parsed values cleanly.
    pub fn try_load_from_path(path: impl AsRef<std::path::Path>) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path.as_ref())?;
        Ok(Self::parse_ini_str(&text))
    }

    /// Loads options from [`Self::default_config_path`] (`local/config/options.cfg`), falling back
    /// cleanly to defaults when absent.
    pub fn load_default() -> Self {
        Self::load_from_path(Self::default_config_path())
    }

    /// Persists sanitized options to `path` as plain `key=value` lines, creating missing parent
    /// directories, rotating a clean sibling `.bak` copy when the existing primary is valid non-empty
    /// UTF-8, and writing atomically via a unique sibling temp file + `sync_all()` + `rename()`.
    ///
    /// Never panics if the target path is unwritable or read-only; returns `Err(io::Error)` and
    /// cleans up any temporary file on failure without corrupting the existing primary or `.bak`.
    pub fn save_to_path(&self, path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        use std::io::Write as _;
        use std::sync::atomic::{AtomicU64, Ordering};

        static SAVE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let body = self.to_ini_string();
        let make_tmp = |target: &std::path::Path| -> std::path::PathBuf {
            let seq = SAVE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let file_name = target
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("options.cfg");
            let tmp_name = format!(".{file_name}.tmp.{}.{seq}", std::process::id());
            match target.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
                _ => std::path::PathBuf::from(tmp_name),
            }
        };

        let tmp_path = make_tmp(path);
        let write_tmp = |dst: &std::path::Path, bytes: &[u8]| -> std::io::Result<()> {
            let mut f = std::fs::File::create(dst)?;
            if let Err(err) = f.write_all(bytes) {
                drop(f);
                let _ = std::fs::remove_file(dst);
                return Err(err);
            }
            if let Err(err) = f.sync_all() {
                drop(f);
                let _ = std::fs::remove_file(dst);
                return Err(err);
            }
            Ok(())
        };

        write_tmp(&tmp_path, body.as_bytes())?;

        // Rotate valid non-empty existing primary -> sibling `.bak` before replacing primary;
        // never overwrite a clean `.bak` with truncated or invalid-UTF-8 garbage.
        if let Ok(existing) = std::fs::read_to_string(path)
            && !existing.trim().is_empty()
        {
            let bak_path = Self::backup_config_path(path);
            let bak_tmp = make_tmp(&bak_path);
            if write_tmp(&bak_tmp, existing.as_bytes()).is_ok()
                && std::fs::rename(&bak_tmp, &bak_path).is_err()
            {
                let _ = std::fs::remove_file(&bak_tmp);
            }
        }

        if let Err(rename_err) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(rename_err);
        }
        Ok(())
    }

    /// Saves options to [`Self::default_config_path`] (`local/config/options.cfg`).
    pub fn save_default(&self) -> std::io::Result<()> {
        self.save_to_path(Self::default_config_path())
    }

    /// Steps [`Self::fov_deg`] by `delta_steps * 2.0` within `[70.0, 110.0]`, returning `true`
    /// only when the sanitized value actually changed (**UNVERIFIED**).
    pub fn adjust_fov(&mut self, delta_steps: i32) -> bool {
        let before = sanitize_host_option_f32(
            self.fov_deg,
            HOST_OPTION_FOV_MIN_DEG,
            HOST_OPTION_FOV_MAX_DEG,
            HOST_OPTION_FOV_DEFAULT_DEG,
        );
        let after = step_host_option_slider(
            before,
            delta_steps,
            HOST_OPTION_FOV_STEP_DEG,
            HOST_OPTION_FOV_MIN_DEG,
            HOST_OPTION_FOV_MAX_DEG,
            HOST_OPTION_FOV_DEFAULT_DEG,
        );
        self.fov_deg = after;
        after.to_bits() != before.to_bits()
    }

    /// Steps [`Self::mouse_sensitivity`] by `delta_steps * 0.1` within `[0.2, 3.0]`, returning
    /// `true` only when the sanitized value actually changed (**UNVERIFIED**).
    pub fn adjust_mouse_sensitivity(&mut self, delta_steps: i32) -> bool {
        let before = sanitize_host_option_f32(
            self.mouse_sensitivity,
            HOST_OPTION_SENSITIVITY_MIN,
            HOST_OPTION_SENSITIVITY_MAX,
            HOST_OPTION_SENSITIVITY_DEFAULT,
        );
        let after = step_host_option_slider(
            before,
            delta_steps,
            HOST_OPTION_SENSITIVITY_STEP,
            HOST_OPTION_SENSITIVITY_MIN,
            HOST_OPTION_SENSITIVITY_MAX,
            HOST_OPTION_SENSITIVITY_DEFAULT,
        );
        self.mouse_sensitivity = after;
        after.to_bits() != before.to_bits()
    }

    /// Toggles [`Self::invert_y`] and returns `true`.
    pub fn toggle_invert_y(&mut self) -> bool {
        self.invert_y = !self.invert_y;
        true
    }

    /// Toggles [`Self::toggle_crouch`] and returns `true`.
    pub fn toggle_crouch_mode(&mut self) -> bool {
        self.toggle_crouch = !self.toggle_crouch;
        true
    }

    /// Toggles [`Self::toggle_ads`] (hold vs toggle Aim Down Sights / Zoom) and returns `true`.
    pub fn toggle_ads_mode(&mut self) -> bool {
        self.toggle_ads = !self.toggle_ads;
        true
    }

    /// Toggles [`Self::vsync`] and returns `true`.
    pub fn toggle_vsync(&mut self) -> bool {
        self.vsync = !self.vsync;
        true
    }

    /// Cycles [`Self::fps_cap`] by `delta` (`Uncapped -> 60 -> 120 -> 144 -> 240 -> 360`) and
    /// returns `true` when changed.
    pub fn cycle_fps_cap(&mut self, delta: i32) -> bool {
        let before = self.fps_cap;
        self.fps_cap = self.fps_cap.cycle(delta);
        self.fps_cap != before
    }

    /// Steps [`Self::master_volume`] by `delta_steps * 0.05` within `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn adjust_master_volume(&mut self, delta_steps: i32) -> bool {
        let before = sanitize_host_option_f32(
            self.master_volume,
            HOST_OPTION_VOLUME_MIN,
            HOST_OPTION_VOLUME_MAX,
            HOST_OPTION_MASTER_VOLUME_DEFAULT,
        );
        let after = step_host_option_slider(
            before,
            delta_steps,
            HOST_OPTION_VOLUME_STEP,
            HOST_OPTION_VOLUME_MIN,
            HOST_OPTION_VOLUME_MAX,
            HOST_OPTION_MASTER_VOLUME_DEFAULT,
        );
        self.master_volume = after;
        after.to_bits() != before.to_bits()
    }

    /// Steps [`Self::sfx_volume`] by `delta_steps * 0.05` within `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn adjust_sfx_volume(&mut self, delta_steps: i32) -> bool {
        let before = sanitize_host_option_f32(
            self.sfx_volume,
            HOST_OPTION_VOLUME_MIN,
            HOST_OPTION_VOLUME_MAX,
            HOST_OPTION_SFX_VOLUME_DEFAULT,
        );
        let after = step_host_option_slider(
            before,
            delta_steps,
            HOST_OPTION_VOLUME_STEP,
            HOST_OPTION_VOLUME_MIN,
            HOST_OPTION_VOLUME_MAX,
            HOST_OPTION_SFX_VOLUME_DEFAULT,
        );
        self.sfx_volume = after;
        after.to_bits() != before.to_bits()
    }

    /// Steps [`Self::music_volume`] by `delta_steps * 0.05` within `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn adjust_music_volume(&mut self, delta_steps: i32) -> bool {
        let before = sanitize_host_option_f32(
            self.music_volume,
            HOST_OPTION_VOLUME_MIN,
            HOST_OPTION_VOLUME_MAX,
            HOST_OPTION_MUSIC_VOLUME_DEFAULT,
        );
        let after = step_host_option_slider(
            before,
            delta_steps,
            HOST_OPTION_VOLUME_STEP,
            HOST_OPTION_VOLUME_MIN,
            HOST_OPTION_VOLUME_MAX,
            HOST_OPTION_MUSIC_VOLUME_DEFAULT,
        );
        self.music_volume = after;
        after.to_bits() != before.to_bits()
    }

    /// Steps [`Self::voice_volume`] by `delta_steps * 0.05` within `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn adjust_voice_volume(&mut self, delta_steps: i32) -> bool {
        let before = sanitize_host_option_f32(
            self.voice_volume,
            HOST_OPTION_VOLUME_MIN,
            HOST_OPTION_VOLUME_MAX,
            HOST_OPTION_VOICE_VOLUME_DEFAULT,
        );
        let after = step_host_option_slider(
            before,
            delta_steps,
            HOST_OPTION_VOLUME_STEP,
            HOST_OPTION_VOLUME_MIN,
            HOST_OPTION_VOLUME_MAX,
            HOST_OPTION_VOICE_VOLUME_DEFAULT,
        );
        self.voice_volume = after;
        after.to_bits() != before.to_bits()
    }

    /// Toggles [`Self::subtitles_enabled`] and returns `true`.
    pub fn toggle_subtitles(&mut self) -> bool {
        self.subtitles_enabled = !self.subtitles_enabled;
        true
    }

    /// Toggles [`Self::fast_warp_respawn`] and returns `true`.
    pub fn toggle_fast_warp_respawn(&mut self) -> bool {
        self.fast_warp_respawn = !self.fast_warp_respawn;
        true
    }

    /// Toggles [`Self::ssao_enabled`] and returns `true`.
    pub fn toggle_ssao(&mut self) -> bool {
        self.ssao_enabled = !self.ssao_enabled;
        true
    }

    /// Toggles [`Self::bloom_enabled`] and returns `true`.
    pub fn toggle_bloom(&mut self) -> bool {
        self.bloom_enabled = !self.bloom_enabled;
        true
    }

    /// Toggles [`Self::ink_outlines_enabled`] and returns `true`.
    pub fn toggle_ink_outlines(&mut self) -> bool {
        self.ink_outlines_enabled = !self.ink_outlines_enabled;
        true
    }

    /// Cycles [`Self::shadow_quality`] by `delta` (`Off -> Low -> Medium -> High`) and returns
    /// `true` when changed.
    pub fn cycle_shadow_quality(&mut self, delta: i32) -> bool {
        let before = self.shadow_quality;
        self.shadow_quality = self.shadow_quality.cycle(delta);
        self.shadow_quality != before
    }

    /// Toggles [`Self::borderless_fullscreen`] (`Windowed` / `Borderless Fullscreen`) and returns `true`.
    pub fn toggle_borderless_fullscreen(&mut self) -> bool {
        self.borderless_fullscreen = !self.borderless_fullscreen;
        true
    }

    /// Cycles [`Self::render_scale_pct`] across `[50, 60, 75, 85, 100]` and returns `true` when changed.
    pub fn cycle_render_scale(&mut self, delta: i32) -> bool {
        let before = sanitize_render_scale_pct(self.render_scale_pct);
        let after = cycle_render_scale_pct(before, delta);
        self.render_scale_pct = after;
        after != before
    }

    /// Toggles [`Self::dof_enabled`] (World Depth of Field) and returns `true`.
    pub fn toggle_dof(&mut self) -> bool {
        self.dof_enabled = !self.dof_enabled;
        true
    }

    /// Toggles [`Self::light_shafts_enabled`] (Volumetric / Sun Light Shafts) and returns `true`.
    pub fn toggle_light_shafts(&mut self) -> bool {
        self.light_shafts_enabled = !self.light_shafts_enabled;
        true
    }

    /// Cycles [`Self::dynamic_lights_budget`] (`Low (8)` .. `Ultra (64)`) and returns `true` when changed.
    pub fn cycle_dynamic_lights(&mut self, delta: i32) -> bool {
        let before = self.dynamic_lights_budget;
        self.dynamic_lights_budget = self.dynamic_lights_budget.cycle(delta);
        self.dynamic_lights_budget != before
    }

    /// Cycles [`Self::gpu_fast_mode`] (`Auto` / `Off` / `On`) and returns `true` when changed.
    pub fn cycle_gpu_fast_mode(&mut self, delta: i32) -> bool {
        let before = self.gpu_fast_mode;
        self.gpu_fast_mode = self.gpu_fast_mode.cycle(delta);
        self.gpu_fast_mode != before
    }

    /// Toggles [`Self::hud_3d_wrap`] (3D curved HUD visor perspective wrap) and returns `true`.
    pub fn toggle_hud_3d_wrap(&mut self) -> bool {
        self.hud_3d_wrap = !self.hud_3d_wrap;
        true
    }

    /// Cycles [`Self::fps_overlay`] (`Off` / `Fps` / `Detailed`) and returns `true` when changed.
    pub fn cycle_fps_overlay(&mut self, delta: i32) -> bool {
        let before = self.fps_overlay;
        self.fps_overlay = self.fps_overlay.cycle(delta);
        self.fps_overlay != before
    }

    /// Toggles [`Self::damage_numbers_enabled`] (floating combat damage numbers) and returns `true`.
    pub fn toggle_damage_numbers(&mut self) -> bool {
        self.damage_numbers_enabled = !self.damage_numbers_enabled;
        true
    }

    /// Toggles [`Self::auto_pickup_enabled`] (walk-over ammo & cash auto-pickup) and returns `true`.
    pub fn toggle_auto_pickup(&mut self) -> bool {
        self.auto_pickup_enabled = !self.auto_pickup_enabled;
        true
    }

    /// Toggles [`Self::skip_intro_movies`] (skip startup logo / New Game intro movies) and returns `true`.
    pub fn toggle_skip_intro_movies(&mut self) -> bool {
        self.skip_intro_movies = !self.skip_intro_movies;
        true
    }

    /// Rebinds `action` to `new_key` with conflict-swap semantics (no action is left unbound).
    pub fn rebind_key(
        &mut self,
        action: KeybindAction,
        new_key: KeybindCode,
    ) -> KeybindRebindOutcome {
        self.keybinds.rebind(action, new_key)
    }

    /// Resets all keybinds back to [`KeybindMap::defaults`], returning `true` iff any binding changed.
    pub fn reset_keybinds(&mut self) -> bool {
        self.keybinds.reset_defaults()
    }

    /// Resets every field back to [`Self::default`], returning `true` iff any value changed.
    pub fn reset_defaults(&mut self) -> bool {
        let before = self.sanitized();
        let def = Self::default();
        *self = def;
        before != def
    }

    /// Converts slider fields into legacy [`PauseOptionsSettings`] for backwards-compatible
    /// callers.
    pub fn to_pause_options_settings(&self) -> PauseOptionsSettings {
        let s = self.sanitized();
        PauseOptionsSettings {
            fov_deg: s.fov_deg,
            look_sensitivity: s.mouse_sensitivity,
            master_volume: s.master_volume,
            sfx_volume: s.sfx_volume,
            music_volume: s.music_volume,
            voice_volume: s.voice_volume,
        }
        .sanitized()
    }

    /// Applies slider values from legacy [`PauseOptionsSettings`], clamping strictly into
    /// [`HostUserOptions`] ranges.
    pub fn apply_pause_options_settings(&mut self, legacy: PauseOptionsSettings) {
        self.fov_deg = legacy.fov_deg;
        self.mouse_sensitivity = legacy.look_sensitivity;
        self.master_volume = legacy.master_volume;
        self.sfx_volume = legacy.sfx_volume;
        self.music_volume = legacy.music_volume;
        self.voice_volume = legacy.voice_volume;
        *self = self.sanitized();
    }
}

/// Explicit keyboard key inputs handled by [`PauseMovieState::handle_key_input`] and
/// [`OptionsMenuState::handle_key_input`] (`UNVERIFIED` host stand-in;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PauseMenuKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Space,
    Escape,
    Backspace,
    PageUp,
    PageDown,
    Tab,
    /// `[N]` Network Mode shortcut shown in live BL2 Pause Menu (`03_real_pause_menu.png`).
    NetworkMode,
}

impl PauseMenuKey {
    /// Maps a keyboard key onto its unified [`PauseNavInput`] equivalent.
    pub const fn to_nav_input(self) -> PauseNavInput {
        match self {
            Self::Up => PauseNavInput::Up,
            Self::Down => PauseNavInput::Down,
            Self::Left => PauseNavInput::Left,
            Self::Right => PauseNavInput::Right,
            Self::Enter | Self::Space => PauseNavInput::Confirm,
            Self::Escape | Self::Backspace => PauseNavInput::Back,
            Self::PageUp => PauseNavInput::PageUp,
            Self::PageDown | Self::Tab => PauseNavInput::PageDown,
            Self::NetworkMode => PauseNavInput::Confirm,
        }
    }
}

/// Category tab inside the interactive Pause & Front-End Options submenu matching real PC
/// Borderlands 2 (`Gameplay`, `Video`, `Audio`, `Keyboard / Mouse`; `UNVERIFIED` host layout;
/// AI-assisted (Antigravity / Gemini 4 Neon), Lane P5-04).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OptionsCategory {
    #[default]
    Gameplay,
    Video,
    Audio,
    KeyboardMouse,
    PortEngine,
}

impl OptionsCategory {
    /// Ordered Options tabs (`Gameplay`, `Video`, `Audio`, `Keyboard / Mouse`, `Port / Engine`;
    /// **UNVERIFIED**).
    pub const ALL: [Self; 5] = [
        Self::Gameplay,
        Self::Video,
        Self::Audio,
        Self::KeyboardMouse,
        Self::PortEngine,
    ];

    /// Short uppercase tab label (**UNVERIFIED**).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gameplay => "GAMEPLAY",
            Self::Video => "VIDEO",
            Self::Audio => "AUDIO",
            Self::KeyboardMouse => "KEYBOARD / MOUSE",
            Self::PortEngine => "PORT / ENGINE",
        }
    }

    /// Header text rendered into `menu.inner.menuHeader.menuHeaderText` (**UNVERIFIED**).
    pub const fn header_title(self) -> &'static str {
        match self {
            Self::Gameplay => "OPTIONS - GAMEPLAY",
            Self::Video => "OPTIONS - VIDEO",
            Self::Audio => "OPTIONS - AUDIO",
            Self::KeyboardMouse => "OPTIONS - KEYBOARD / MOUSE",
            Self::PortEngine => "OPTIONS - PORT / ENGINE",
        }
    }

    /// Deterministically cycles between categories with wraparound.
    pub fn cycle(self, delta: i32) -> Self {
        let cur = Self::ALL.iter().position(|c| *c == self).unwrap_or(0);
        let next = wrap_menu_index(cur, Self::ALL.len(), delta);
        Self::ALL[next]
    }
}

/// Single read-only keybind entry displayed in the Options `Keyboard / Mouse` reference view
/// (**UNVERIFIED** host keybindings; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeybindEntry {
    pub action: &'static str,
    pub binding: &'static str,
}

/// Read-only default PC Borderlands 2 / OpenWillow keybind reference table shown in
/// `Options -> Keyboard / Mouse` (**UNVERIFIED** host bindings aligned with `play/input.rs`).
pub const DEFAULT_KEYBIND_TABLE: [KeybindEntry; 15] = [
    KeybindEntry {
        action: "Move",
        binding: "WASD",
    },
    KeybindEntry {
        action: "Jump",
        binding: "Space",
    },
    KeybindEntry {
        action: "Crouch",
        binding: "Ctrl / C",
    },
    KeybindEntry {
        action: "Sprint",
        binding: "Shift",
    },
    KeybindEntry {
        action: "Fire / ADS",
        binding: "LMB / RMB",
    },
    KeybindEntry {
        action: "Reload",
        binding: "R",
    },
    KeybindEntry {
        action: "Use / Vacuum",
        binding: "E (Hold: Vacuum)",
    },
    KeybindEntry {
        action: "Action Skill",
        binding: "F",
    },
    KeybindEntry {
        action: "Grenade",
        binding: "G",
    },
    KeybindEntry {
        action: "Melee",
        binding: "V",
    },
    KeybindEntry {
        action: "Weapon Slots",
        binding: "1-4",
    },
    KeybindEntry {
        action: "Cycle Weapon",
        binding: "Q / Wheel",
    },
    KeybindEntry {
        action: "Weapon Inspect",
        binding: "T",
    },
    KeybindEntry {
        action: "ECHO Tabs",
        binding: "Tab / I / K / M / L / J",
    },
    KeybindEntry {
        action: "Pause / Back",
        binding: "Esc",
    },
];

/// Individual row inside the interactive Options list for the active [`OptionsCategory`]
/// (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptionsRow {
    CategoryTab,
    Fov,
    MouseSensitivity,
    InvertY,
    ToggleCrouch,
    ToggleAds,
    BorderlessFullscreen,
    Vsync,
    FpsCap,
    RenderScale,
    SsaoEnabled,
    BloomEnabled,
    DofEnabled,
    LightShaftsEnabled,
    InkOutlinesEnabled,
    ShadowQuality,
    DynamicLightsBudget,
    GpuFastMode,
    Hud3dWrap,
    FpsOverlay,
    DamageNumbersEnabled,
    AutoPickupEnabled,
    FastWarpRespawn,
    SkipIntroMovies,
    ResetDefaults,
    MasterVolume,
    SfxVolume,
    MusicVolume,
    VoiceVolume,
    SubtitlesEnabled,
    Keybind(usize),
    Back,
}

impl OptionsRow {
    /// True when this row is a numeric slider that supports Left/Right step adjustment.
    pub const fn is_slider(self) -> bool {
        matches!(
            self,
            Self::Fov
                | Self::MouseSensitivity
                | Self::MasterVolume
                | Self::SfxVolume
                | Self::MusicVolume
                | Self::VoiceVolume
        )
    }

    /// True when this row is a read-only informational keybind entry.
    pub const fn is_read_only(self) -> bool {
        matches!(self, Self::Keybind(_))
    }

    /// Own-words contextual subtitle describing this option row (**UNVERIFIED**).
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::CategoryTab => "Switch between Gameplay, Video, Audio, Keyboard / Mouse, and Port / Engine",
            Self::Fov => "Horizontal world Field of View (70 to 120 degrees)",
            Self::MouseSensitivity => "Mouse look turn sensitivity multiplier (0.2x to 3.0x)",
            Self::InvertY => "Invert vertical mouse look pitch axis",
            Self::ToggleCrouch => "Toggle crouch on press instead of holding Ctrl",
            Self::ToggleAds => "Toggle Aim Down Sights on click instead of holding RMB",
            Self::BorderlessFullscreen => "Switch between Windowed and Borderless Fullscreen display",
            Self::Vsync => "Synchronize presentation with monitor refresh rate",
            Self::FpsCap => "Limit maximum frame rate (Uncapped, 60, 120, 144, 240, or 360 FPS)",
            Self::RenderScale => "Internal 3D resolution scale (50%, 60%, 75%, 85%, or 100%)",
            Self::SsaoEnabled => "Toggle screen-space ambient occlusion shading",
            Self::BloomEnabled => "Toggle post-process highlight bloom glow",
            Self::DofEnabled => "Toggle distance-based world Depth of Field blur",
            Self::LightShaftsEnabled => "Toggle volumetric sun light shafts",
            Self::InkOutlinesEnabled => "Toggle cel-shaded ink outline edge pass",
            Self::ShadowQuality => "Select shadow map quality (Off, Low, Medium, or High)",
            Self::DynamicLightsBudget => "Maximum active dynamic lights per frame (Low 8 to Ultra 64)",
            Self::GpuFastMode => "Override integrated GPU fast mode (Auto, Off for full quality, or On)",
            Self::Hud3dWrap => "Toggle curved 3D visor perspective wrap on gameplay HUD",
            Self::FpsOverlay => "Show lightweight top-left FPS and render telemetry (Off, FPS, Detailed)",
            Self::DamageNumbersEnabled => "Display floating combat damage numbers on hits",
            Self::AutoPickupEnabled => "Automatically pick up nearby ammo, cash, and health on walk-over",
            Self::FastWarpRespawn => "Shorten respawn and Fast Travel tunnel timing (host QOL)",
            Self::SkipIntroMovies => "Skip startup logo and New Game intro movies automatically",
            Self::ResetDefaults => "Restore all Gameplay, Video, Audio, Input, and Port defaults",
            Self::MasterVolume => "Overall master audio volume (0% to 100%)",
            Self::SfxVolume => "Weapons, combat, UI, and world sound effects volume",
            Self::MusicVolume => "Zone exploration and combat music volume",
            Self::VoiceVolume => "NPC and ECHO dialogue voice volume",
            Self::SubtitlesEnabled => "Display spoken dialogue captions on screen",
            Self::Keybind(_) => "Default PC keyboard and mouse binding (read-only)",
            Self::Back => "Save options and return to the Pause Menu",
        }
    }
}

/// Action emitted by [`OptionsMenuState`] on keyboard or mouse interaction (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OptionsMenuAction {
    SwitchedCategory(OptionsCategory),
    OptionsChanged(HostUserOptions),
    Back,
}

/// Reusable interactive multi-category Options submenu controller shared by Pause and Front-End
/// menus (`Gameplay / Video`, `Audio`, `Controls`) with live slider/toggle adjustment, dirty
/// notification (`take_options_changed`), keyboard + mouse hover/click support, and optional
/// disk auto-persistence (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq)]
pub struct OptionsMenuState {
    pub category: OptionsCategory,
    pub selected: usize,
    pub options: HostUserOptions,
    pub config_path: Option<std::path::PathBuf>,
    options_dirty: bool,
    /// Tracks whether [`Self::options`] has unsaved changes awaiting persistence to
    /// [`Self::config_path`] (separate from `options_dirty` so live-apply drains never drop
    /// pending disk flushes and clean exits never touch disk; **UNVERIFIED**;
    /// AI-assisted (Antigravity / remote zuhuPC worker)).
    persist_dirty: bool,
    /// When `true` (default for standalone `OptionsMenuState::load_from_path` /
    /// `PauseMovieState::load_from_config`), mutations auto-flush immediately. When `false`
    /// (`set_options_persist_path`), edits mark `persist_dirty` and flush cleanly on Apply /
    /// Options-Back / Pause-close / Reset-Defaults without per-frame disk spam.
    auto_persist_on_edit: bool,
}

impl Default for OptionsMenuState {
    fn default() -> Self {
        Self::new(HostUserOptions::default())
    }
}

impl OptionsMenuState {
    /// Constructs an Options submenu seeded with sanitized `options` and no disk path attached.
    pub fn new(options: HostUserOptions) -> Self {
        Self {
            category: OptionsCategory::Gameplay,
            selected: 0,
            options: options.sanitized(),
            config_path: None,
            options_dirty: false,
            persist_dirty: false,
            auto_persist_on_edit: true,
        }
    }

    /// Attaches an auto-save config path (best-effort written on option changes and dirty exit).
    pub fn with_config_path(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.config_path = Some(path.into());
        self.auto_persist_on_edit = true;
        self
    }

    /// Configures an optional dirty-tracked options persistence path (`None` disables disk flush)
    /// without touching disk or marking options dirty. Edits accumulate in memory and flush
    /// atomically via [`HostUserOptions::save_to_path`] on [`Self::flush_options_if_dirty`],
    /// `ResetDefaults`, or leaving Options/Pause (**UNVERIFIED**;
    /// AI-assisted (Antigravity / remote zuhuPC worker)).
    pub fn set_options_persist_path(&mut self, path: Option<std::path::PathBuf>) {
        self.config_path = path;
        self.auto_persist_on_edit = false;
    }

    /// Returns the currently configured options persistence path, if any.
    pub fn options_persist_path(&self) -> Option<&std::path::Path> {
        self.config_path.as_deref()
    }

    /// Returns `true` when unsaved option edits are waiting to be flushed to disk.
    pub const fn is_persist_dirty(&self) -> bool {
        self.persist_dirty
    }

    /// Marks the current sanitized options as dirty for the next persistence flush.
    pub fn mark_persist_dirty(&mut self) {
        self.persist_dirty = true;
    }

    /// Clears the pending persistence dirty flag without writing to disk.
    pub fn clear_persist_dirty(&mut self) {
        self.persist_dirty = false;
    }

    /// Flushes sanitized [`Self::options`] atomically via [`HostUserOptions::save_to_path`] ONLY
    /// when `persist_dirty` is `true` and [`Self::config_path`] is set.
    ///
    /// Returns `Ok(false)` with zero disk I/O when clean or when no path is configured,
    /// `Ok(true)` after a clean write (clearing `persist_dirty`), and `Err(io::Error)` without
    /// panicking if the target path is unwritable.
    pub fn flush_options_if_dirty(&mut self) -> std::io::Result<bool> {
        if !self.persist_dirty {
            return Ok(false);
        }
        let Some(path) = self.config_path.as_deref() else {
            return Ok(false);
        };
        self.options.sanitized().save_to_path(path)?;
        self.persist_dirty = false;
        Ok(true)
    }

    /// Best-effort wrapper around [`Self::flush_options_if_dirty`] that gracefully ignores unset
    /// or unwritable paths with zero panics and zero disk writes when clean.
    pub fn flush_options_best_effort(&mut self) -> bool {
        if !self.persist_dirty || self.config_path.is_none() {
            return false;
        }
        self.flush_options_if_dirty().unwrap_or(false)
    }

    /// Loads options from `path` (falling back to defaults if absent/corrupt) and binds `path` for
    /// future persistence.
    pub fn load_from_path(path: impl Into<std::path::PathBuf>) -> Self {
        let path = path.into();
        let options = HostUserOptions::load_from_path(&path);
        Self::new(options).with_config_path(path)
    }

    /// Loads options from [`HostUserOptions::default_config_path`] (`local/config/options.cfg`)
    /// and binds that path for future persistence.
    pub fn load_default() -> Self {
        Self::load_from_path(HostUserOptions::default_config_path())
    }

    /// Returns the read-only Controls keybind reference table (**UNVERIFIED**).
    pub const fn keybind_table() -> &'static [KeybindEntry] {
        &DEFAULT_KEYBIND_TABLE
    }

    /// Returns the ordered [`OptionsRow`] list for [`Self::category`].
    pub fn rows(&self) -> Vec<OptionsRow> {
        match self.category {
            OptionsCategory::Gameplay => vec![
                OptionsRow::CategoryTab,
                OptionsRow::SubtitlesEnabled,
                OptionsRow::DamageNumbersEnabled,
                OptionsRow::AutoPickupEnabled,
                OptionsRow::ToggleCrouch,
                OptionsRow::ToggleAds,
                OptionsRow::ResetDefaults,
                OptionsRow::Back,
            ],
            OptionsCategory::Video => vec![
                OptionsRow::CategoryTab,
                OptionsRow::Fov,
                OptionsRow::BorderlessFullscreen,
                OptionsRow::Vsync,
                OptionsRow::FpsCap,
                OptionsRow::RenderScale,
                OptionsRow::SsaoEnabled,
                OptionsRow::BloomEnabled,
                OptionsRow::DofEnabled,
                OptionsRow::LightShaftsEnabled,
                OptionsRow::ShadowQuality,
                OptionsRow::DynamicLightsBudget,
                OptionsRow::InkOutlinesEnabled,
                OptionsRow::ResetDefaults,
                OptionsRow::Back,
            ],
            OptionsCategory::Audio => vec![
                OptionsRow::CategoryTab,
                OptionsRow::MasterVolume,
                OptionsRow::SfxVolume,
                OptionsRow::MusicVolume,
                OptionsRow::VoiceVolume,
                OptionsRow::SubtitlesEnabled,
                OptionsRow::Back,
            ],
            OptionsCategory::KeyboardMouse => {
                let mut rows = Vec::with_capacity(DEFAULT_KEYBIND_TABLE.len() + 6);
                rows.push(OptionsRow::CategoryTab);
                rows.push(OptionsRow::MouseSensitivity);
                rows.push(OptionsRow::InvertY);
                rows.push(OptionsRow::ToggleCrouch);
                rows.push(OptionsRow::ToggleAds);
                for idx in 0..DEFAULT_KEYBIND_TABLE.len() {
                    rows.push(OptionsRow::Keybind(idx));
                }
                rows.push(OptionsRow::Back);
                rows
            }
            OptionsCategory::PortEngine => vec![
                OptionsRow::CategoryTab,
                OptionsRow::GpuFastMode,
                OptionsRow::RenderScale,
                OptionsRow::FpsOverlay,
                OptionsRow::Hud3dWrap,
                OptionsRow::FastWarpRespawn,
                OptionsRow::SkipIntroMovies,
                OptionsRow::ResetDefaults,
                OptionsRow::Back,
            ],
        }
    }

    /// Number of rows displayed for any [`OptionsCategory`].
    pub const fn row_count_for_category(category: OptionsCategory) -> usize {
        match category {
            OptionsCategory::Gameplay => 8,
            OptionsCategory::Video => 15,
            OptionsCategory::Audio => 7,
            OptionsCategory::KeyboardMouse => DEFAULT_KEYBIND_TABLE.len() + 6,
            OptionsCategory::PortEngine => 9,
        }
    }

    /// Number of rows currently displayed in [`Self::category`].
    pub const fn row_count(&self) -> usize {
        Self::row_count_for_category(self.category)
    }

    /// Currently focused [`OptionsRow`], clamping safely to [`Self::row_count`].
    pub fn selected_row(&self) -> OptionsRow {
        let rows = self.rows();
        let idx = self.selected.min(rows.len().saturating_sub(1));
        rows[idx]
    }

    /// Moves focus directly to `target` if present in the active category, returning `true` when
    /// found.
    pub fn select_row(&mut self, target: OptionsRow) -> bool {
        if let Some(pos) = self.rows().iter().position(|r| *r == target) {
            self.selected = pos;
            true
        } else {
            false
        }
    }

    /// Switches directly to `category` and resets row focus cleanly to row `0` (`CategoryTab`).
    pub fn set_category(&mut self, category: OptionsCategory) {
        self.category = category;
        self.selected = 0;
    }

    /// Cycles [`Self::category`] by `delta` (`-1` / `+1`) with deterministic wraparound and resets
    /// row focus to `0` (`CategoryTab`).
    pub fn cycle_category(&mut self, delta: i32) -> OptionsCategory {
        self.category = self.category.cycle(delta);
        self.selected = 0;
        self.category
    }

    /// Formats the display caption for one [`OptionsRow`] given current [`Self::options`]
    /// (**UNVERIFIED**).
    pub fn format_row_label(&self, row: OptionsRow) -> String {
        let o = self.options.sanitized();
        let on_off = |b: bool| if b { "ON" } else { "OFF" };
        match row {
            OptionsRow::CategoryTab => format!("TAB: < {} >", self.category.label()),
            OptionsRow::Fov => format!("FOV: < {} >", format_fov_value(o.fov_deg)),
            OptionsRow::MouseSensitivity => {
                format!(
                    "MOUSE SENSITIVITY: < {} >",
                    format_sensitivity_value(o.mouse_sensitivity)
                )
            }
            OptionsRow::InvertY => format!("INVERT Y: {}", on_off(o.invert_y)),
            OptionsRow::ToggleCrouch => format!("TOGGLE CROUCH: {}", on_off(o.toggle_crouch)),
            OptionsRow::ToggleAds => format!("TOGGLE ADS: {}", on_off(o.toggle_ads)),
            OptionsRow::BorderlessFullscreen => format!(
                "DISPLAY MODE: {}",
                if o.borderless_fullscreen {
                    "BORDERLESS"
                } else {
                    "WINDOWED"
                }
            ),
            OptionsRow::Vsync => format!("VSYNC: {}", on_off(o.vsync)),
            OptionsRow::FpsCap => format!("FPS CAP: < {} >", o.fps_cap.label()),
            OptionsRow::RenderScale => format!("RENDER SCALE: < {}% >", o.render_scale_pct),
            OptionsRow::SsaoEnabled => format!("SSAO: {}", on_off(o.ssao_enabled)),
            OptionsRow::BloomEnabled => format!("BLOOM: {}", on_off(o.bloom_enabled)),
            OptionsRow::DofEnabled => format!("DEPTH OF FIELD: {}", on_off(o.dof_enabled)),
            OptionsRow::LightShaftsEnabled => {
                format!("LIGHT SHAFTS: {}", on_off(o.light_shafts_enabled))
            }
            OptionsRow::InkOutlinesEnabled => {
                format!("INK OUTLINES: {}", on_off(o.ink_outlines_enabled))
            }
            OptionsRow::ShadowQuality => {
                format!("SHADOW QUALITY: < {} >", o.shadow_quality.label())
            }
            OptionsRow::DynamicLightsBudget => {
                format!("DYNAMIC LIGHTS: < {} >", o.dynamic_lights_budget.label())
            }
            OptionsRow::GpuFastMode => {
                format!("GPU FAST MODE: < {} >", o.gpu_fast_mode.label())
            }
            OptionsRow::Hud3dWrap => format!("HUD 3D WRAP: {}", on_off(o.hud_3d_wrap)),
            OptionsRow::FpsOverlay => {
                format!("FPS & PERF OVERLAY: < {} >", o.fps_overlay.label())
            }
            OptionsRow::DamageNumbersEnabled => {
                format!("DAMAGE NUMBERS: {}", on_off(o.damage_numbers_enabled))
            }
            OptionsRow::AutoPickupEnabled => {
                format!("AUTO-PICKUP: {}", on_off(o.auto_pickup_enabled))
            }
            OptionsRow::FastWarpRespawn => {
                format!("FAST WARP RESPAWN: {}", on_off(o.fast_warp_respawn))
            }
            OptionsRow::SkipIntroMovies => {
                format!("SKIP INTRO MOVIES: {}", on_off(o.skip_intro_movies))
            }
            OptionsRow::ResetDefaults => "RESET TO DEFAULTS".to_string(),
            OptionsRow::MasterVolume => format!(
                "MASTER VOLUME: < {} >",
                format_volume_percent_value(o.master_volume, HOST_OPTION_MASTER_VOLUME_DEFAULT)
            ),
            OptionsRow::SfxVolume => format!(
                "SFX VOLUME: < {} >",
                format_volume_percent_value(o.sfx_volume, HOST_OPTION_SFX_VOLUME_DEFAULT)
            ),
            OptionsRow::MusicVolume => format!(
                "MUSIC VOLUME: < {} >",
                format_volume_percent_value(o.music_volume, HOST_OPTION_MUSIC_VOLUME_DEFAULT)
            ),
            OptionsRow::VoiceVolume => format!(
                "DIALOGUE VOLUME: < {} >",
                format_volume_percent_value(o.voice_volume, HOST_OPTION_VOICE_VOLUME_DEFAULT)
            ),
            OptionsRow::SubtitlesEnabled => {
                format!("SUBTITLES: {}", on_off(o.subtitles_enabled))
            }
            OptionsRow::Keybind(idx) => {
                if let Some(kb) = DEFAULT_KEYBIND_TABLE.get(idx) {
                    format!(
                        "{}: {}",
                        kb.action.to_ascii_uppercase(),
                        kb.binding.to_ascii_uppercase()
                    )
                } else {
                    String::new()
                }
            }
            OptionsRow::Back => "BACK".to_string(),
        }
    }

    /// Own-words contextual subtitle for [`Self::selected_row`] (**UNVERIFIED**).
    pub fn selected_subtitle(&self) -> &'static str {
        self.selected_row().subtitle()
    }

    /// Ordered display captions for the active [`Self::category`].
    pub fn row_labels(&self) -> Vec<String> {
        self.rows()
            .into_iter()
            .map(|r| self.format_row_label(r))
            .collect()
    }

    /// Header title for `menu.inner.menuHeader.menuHeaderText` (**UNVERIFIED**).
    pub const fn header_title(&self) -> &'static str {
        self.category.header_title()
    }

    /// Context-aware bottom-right 2-line `$WillowBody` tooltip HTML for `menu.inner.tooltips`
    /// (**UNVERIFIED**).
    pub fn tooltip_html(&self) -> String {
        let (line1, line2) = match self.selected_row() {
            OptionsRow::Keybind(_) => (
                "[Up/Down] Browse   [PgUp/PgDn] Tab",
                "[Escape / Backspace] Back",
            ),
            _ => (
                "[Left/Right] Adjust   [Enter/Space] Toggle   [PgUp/PgDn] Tab",
                "[Escape / Backspace] Back",
            ),
        };
        format!(
            "<p align=\"right\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}\n{}</font></p>",
            escape_flash_html(line1),
            escape_flash_html(line2),
        )
    }

    /// Compact summary lines shown in the top-right `playerList` card while browsing Options
    /// (**UNVERIFIED**).
    pub fn format_summary_lines(&self) -> (String, String, String) {
        let o = self.options.sanitized();
        let header = format!("OPTIONS: {}", self.category.label());
        let line1 = match self.category {
            OptionsCategory::Audio => format!(
                "VOL M:{} S:{} MU:{} D:{}",
                format_volume_percent_value(o.master_volume, HOST_OPTION_MASTER_VOLUME_DEFAULT),
                format_volume_percent_value(o.sfx_volume, HOST_OPTION_SFX_VOLUME_DEFAULT),
                format_volume_percent_value(o.music_volume, HOST_OPTION_MUSIC_VOLUME_DEFAULT),
                format_volume_percent_value(o.voice_volume, HOST_OPTION_VOICE_VOLUME_DEFAULT),
            ),
            OptionsCategory::KeyboardMouse => format!(
                "SENS {}  |  INV-Y {}  |  ADS {}",
                format_sensitivity_value(o.mouse_sensitivity),
                if o.invert_y { "ON" } else { "OFF" },
                if o.toggle_ads { "TOGGLE" } else { "HOLD" },
            ),
            OptionsCategory::Gameplay | OptionsCategory::Video => format!(
                "FOV {}  |  SCALE {}%  |  FPS {}",
                format_fov_value(o.fov_deg),
                o.render_scale_pct,
                o.fps_cap.label(),
            ),
            OptionsCategory::PortEngine => format!(
                "FAST {}  |  SCALE {}%  |  HUD 3D {}",
                o.gpu_fast_mode.label(),
                o.render_scale_pct,
                if o.hud_3d_wrap { "ON" } else { "OFF" },
            ),
        };
        let line2 = self.selected_subtitle().to_string();
        (header, line1, line2)
    }

    /// Returns `true` when options have changed since the last [`Self::take_options_changed`]
    /// drain.
    pub const fn is_options_dirty(&self) -> bool {
        self.options_dirty
    }

    /// Drains the live-change dirty flag, returning `Some(sanitized_options)` exactly once after
    /// any slider, toggle, or reset actually modified [`Self::options`].
    pub fn take_options_changed(&mut self) -> Option<HostUserOptions> {
        if self.options_dirty {
            self.options_dirty = false;
            Some(self.options.sanitized())
        } else {
            None
        }
    }

    /// Synchronizes external [`HostUserOptions`] into this submenu without marking dirty.
    pub fn set_options(&mut self, options: HostUserOptions) {
        self.options = options.sanitized();
        self.options_dirty = false;
    }

    /// Rebinds `action` to `new_key` with conflict-swap semantics, marking options dirty and
    /// triggering persistence if the binding changed.
    pub fn rebind_key(
        &mut self,
        action: KeybindAction,
        new_key: KeybindCode,
    ) -> KeybindRebindOutcome {
        let outcome = self.options.rebind_key(action, new_key);
        if outcome.changed() {
            let _ = self.record_option_mutation(true);
        }
        outcome
    }

    /// Resets all keybinds back to [`KeybindMap::defaults`], marking options dirty and
    /// triggering persistence if any binding changed.
    pub fn reset_keybinds(&mut self) -> bool {
        let changed = self.options.reset_keybinds();
        if changed {
            let _ = self.record_option_mutation(true);
        }
        changed
    }

    /// Explicitly persists [`Self::options`] to [`Self::config_path`] (or
    /// [`HostUserOptions::default_config_path`] if none is attached).
    pub fn save_options(&self) -> std::io::Result<()> {
        let target = self
            .config_path
            .clone()
            .unwrap_or_else(HostUserOptions::default_config_path);
        self.options.save_to_path(target)
    }

    fn record_option_mutation(&mut self, changed: bool) -> Option<OptionsMenuAction> {
        if !changed {
            return None;
        }
        self.options = self.options.sanitized();
        self.options_dirty = true;
        self.persist_dirty = true;
        if self.auto_persist_on_edit {
            let _ = self.flush_options_best_effort();
        }
        Some(OptionsMenuAction::OptionsChanged(self.options))
    }

    fn adjust_row(&mut self, row: OptionsRow, delta: i32) -> Option<OptionsMenuAction> {
        match row {
            OptionsRow::CategoryTab => {
                let next = self.cycle_category(delta);
                Some(OptionsMenuAction::SwitchedCategory(next))
            }
            OptionsRow::Fov => {
                let changed = self.options.adjust_fov(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::MouseSensitivity => {
                let changed = self.options.adjust_mouse_sensitivity(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::InvertY => {
                let changed = self.options.toggle_invert_y();
                self.record_option_mutation(changed)
            }
            OptionsRow::ToggleCrouch => {
                let changed = self.options.toggle_crouch_mode();
                self.record_option_mutation(changed)
            }
            OptionsRow::ToggleAds => {
                let changed = self.options.toggle_ads_mode();
                self.record_option_mutation(changed)
            }
            OptionsRow::BorderlessFullscreen => {
                let changed = self.options.toggle_borderless_fullscreen();
                self.record_option_mutation(changed)
            }
            OptionsRow::Vsync => {
                let changed = self.options.toggle_vsync();
                self.record_option_mutation(changed)
            }
            OptionsRow::FpsCap => {
                let changed = self.options.cycle_fps_cap(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::RenderScale => {
                let changed = self.options.cycle_render_scale(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::SsaoEnabled => {
                let changed = self.options.toggle_ssao();
                self.record_option_mutation(changed)
            }
            OptionsRow::BloomEnabled => {
                let changed = self.options.toggle_bloom();
                self.record_option_mutation(changed)
            }
            OptionsRow::DofEnabled => {
                let changed = self.options.toggle_dof();
                self.record_option_mutation(changed)
            }
            OptionsRow::LightShaftsEnabled => {
                let changed = self.options.toggle_light_shafts();
                self.record_option_mutation(changed)
            }
            OptionsRow::InkOutlinesEnabled => {
                let changed = self.options.toggle_ink_outlines();
                self.record_option_mutation(changed)
            }
            OptionsRow::ShadowQuality => {
                let changed = self.options.cycle_shadow_quality(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::DynamicLightsBudget => {
                let changed = self.options.cycle_dynamic_lights(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::GpuFastMode => {
                let changed = self.options.cycle_gpu_fast_mode(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::Hud3dWrap => {
                let changed = self.options.toggle_hud_3d_wrap();
                self.record_option_mutation(changed)
            }
            OptionsRow::FpsOverlay => {
                let changed = self.options.cycle_fps_overlay(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::DamageNumbersEnabled => {
                let changed = self.options.toggle_damage_numbers();
                self.record_option_mutation(changed)
            }
            OptionsRow::AutoPickupEnabled => {
                let changed = self.options.toggle_auto_pickup();
                self.record_option_mutation(changed)
            }
            OptionsRow::FastWarpRespawn => {
                let changed = self.options.toggle_fast_warp_respawn();
                self.record_option_mutation(changed)
            }
            OptionsRow::SkipIntroMovies => {
                let changed = self.options.toggle_skip_intro_movies();
                self.record_option_mutation(changed)
            }
            OptionsRow::MasterVolume => {
                let changed = self.options.adjust_master_volume(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::SfxVolume => {
                let changed = self.options.adjust_sfx_volume(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::MusicVolume => {
                let changed = self.options.adjust_music_volume(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::VoiceVolume => {
                let changed = self.options.adjust_voice_volume(delta);
                self.record_option_mutation(changed)
            }
            OptionsRow::SubtitlesEnabled => {
                let changed = self.options.toggle_subtitles();
                self.record_option_mutation(changed)
            }
            OptionsRow::ResetDefaults | OptionsRow::Keybind(_) | OptionsRow::Back => None,
        }
    }

    fn activate_row(&mut self, row: OptionsRow) -> Option<OptionsMenuAction> {
        match row {
            OptionsRow::CategoryTab => {
                let next = self.cycle_category(1);
                Some(OptionsMenuAction::SwitchedCategory(next))
            }
            OptionsRow::Fov
            | OptionsRow::MouseSensitivity
            | OptionsRow::InvertY
            | OptionsRow::ToggleCrouch
            | OptionsRow::ToggleAds
            | OptionsRow::BorderlessFullscreen
            | OptionsRow::Vsync
            | OptionsRow::FpsCap
            | OptionsRow::RenderScale
            | OptionsRow::SsaoEnabled
            | OptionsRow::BloomEnabled
            | OptionsRow::DofEnabled
            | OptionsRow::LightShaftsEnabled
            | OptionsRow::InkOutlinesEnabled
            | OptionsRow::ShadowQuality
            | OptionsRow::DynamicLightsBudget
            | OptionsRow::GpuFastMode
            | OptionsRow::Hud3dWrap
            | OptionsRow::FpsOverlay
            | OptionsRow::DamageNumbersEnabled
            | OptionsRow::AutoPickupEnabled
            | OptionsRow::FastWarpRespawn
            | OptionsRow::SkipIntroMovies
            | OptionsRow::MasterVolume
            | OptionsRow::SfxVolume
            | OptionsRow::MusicVolume
            | OptionsRow::VoiceVolume
            | OptionsRow::SubtitlesEnabled => self.adjust_row(row, 1),
            OptionsRow::ResetDefaults => {
                let changed = self.options.reset_defaults();
                let act = self.record_option_mutation(changed);
                if changed {
                    let _ = self.flush_options_best_effort();
                }
                act
            }
            OptionsRow::Keybind(_) => None,
            OptionsRow::Back => {
                let _ = self.flush_options_best_effort();
                Some(OptionsMenuAction::Back)
            }
        }
    }

    /// Handles one unified keyboard/controller [`PauseNavInput`] inside the Options submenu.
    pub fn handle_nav_input(&mut self, input: PauseNavInput) -> Option<OptionsMenuAction> {
        let len = self.row_count();
        match input {
            PauseNavInput::Up => {
                self.selected = wrap_menu_index(self.selected, len, -1);
                None
            }
            PauseNavInput::Down => {
                self.selected = wrap_menu_index(self.selected, len, 1);
                None
            }
            PauseNavInput::Left => {
                let row = self.selected_row();
                self.adjust_row(row, -1)
            }
            PauseNavInput::Right => {
                let row = self.selected_row();
                self.adjust_row(row, 1)
            }
            PauseNavInput::Confirm => {
                let row = self.selected_row();
                self.activate_row(row)
            }
            PauseNavInput::Back => {
                let _ = self.flush_options_best_effort();
                Some(OptionsMenuAction::Back)
            }
            PauseNavInput::PageUp => {
                let next = self.cycle_category(-1);
                Some(OptionsMenuAction::SwitchedCategory(next))
            }
            PauseNavInput::PageDown => {
                let next = self.cycle_category(1);
                Some(OptionsMenuAction::SwitchedCategory(next))
            }
        }
    }

    /// Handles an explicit [`PauseMenuKey`] inside the Options submenu.
    pub fn handle_key_input(&mut self, key: PauseMenuKey) -> Option<OptionsMenuAction> {
        self.handle_nav_input(key.to_nav_input())
    }

    /// Updates hover focus to `row` when in range `0..self.row_count()`.
    pub fn hover_row(&mut self, row: usize) -> Option<usize> {
        if row < self.row_count() {
            self.selected = row;
            Some(row)
        } else {
            None
        }
    }

    /// Resets transient navigation focus back to `Gameplay` row `0` and sanitizes all slider values
    /// without discarding persisted preferences (`UNVERIFIED` host reset helper).
    pub fn reset_navigation(&mut self) {
        self.category = OptionsCategory::Gameplay;
        self.selected = 0;
        self.options = self.options.sanitized();
    }

    /// Handles a mouse click on `row` with normalized horizontal click position `local_x_ratio`
    /// in `[0.0, 1.0]` inside the row's hit rect.
    ///
    /// On slider rows, the category tab row, and the `FpsCap` preset cycler, clicking the left
    /// third (`local_x_ratio < 0.35`) steps backward (`-1`), while clicking center/right (`>= 0.35`)
    /// steps forward (`+1`). Toggles flip immediately; read-only keybinds focus without mutating
    /// options.
    pub fn click_row(&mut self, row: usize, local_x_ratio: f32) -> Option<OptionsMenuAction> {
        self.hover_row(row)?;
        let target = self.selected_row();
        let x_ratio = if local_x_ratio.is_finite() {
            local_x_ratio.clamp(0.0, 1.0)
        } else {
            0.5
        };
        if matches!(
            target,
            OptionsRow::CategoryTab
                | OptionsRow::FpsCap
                | OptionsRow::RenderScale
                | OptionsRow::ShadowQuality
                | OptionsRow::DynamicLightsBudget
                | OptionsRow::GpuFastMode
                | OptionsRow::FpsOverlay
        ) || target.is_slider()
        {
            let delta = if x_ratio < 0.35 { -1 } else { 1 };
            self.adjust_row(target, delta)
        } else {
            self.activate_row(target)
        }
    }
}

/// Quit destination label used by the two-choice Quit Confirmation modal (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PauseQuitTarget {
    #[default]
    SaveAndQuitToTitle,
    QuitToTitle,
    QuitToDesktop,
}

impl PauseQuitTarget {
    /// Header text rendered while the confirmation modal is active (**UNVERIFIED**).
    pub const fn header_title(self) -> &'static str {
        match self {
            Self::SaveAndQuitToTitle => "CONFIRM SAVE & QUIT",
            Self::QuitToTitle => "CONFIRM QUIT TO TITLE",
            Self::QuitToDesktop => "CONFIRM QUIT",
        }
    }

    /// Explicit confirmation button label (**UNVERIFIED**).
    pub const fn confirm_button_label(self) -> &'static str {
        match self {
            Self::SaveAndQuitToTitle => "CONFIRM SAVE & QUIT",
            Self::QuitToTitle => "CONFIRM QUIT TO TITLE",
            Self::QuitToDesktop => "CONFIRM QUIT",
        }
    }
}

/// Active view inside [`PauseMovieState`] (**UNVERIFIED** host stand-in;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PauseMoviePage {
    #[default]
    Root,
    Options,
    QuitConfirm,
}

/// Action emitted by [`PauseMovieState`] on keyboard or mouse interaction (**UNVERIFIED** host
/// stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PauseMovieAction {
    Resume,
    ReturnToSanctuary,
    NetworkModeChanged(PauseNetworkMode),
    ShowAchievementsHint,
    OpenedOptions,
    SwitchedOptionsCategory(OptionsCategory),
    OptionsChanged(HostUserOptions),
    ClosedOptions,
    OpenedQuitConfirm,
    CancelledQuitConfirm,
    ConfirmQuit(PauseQuitTarget),
}

impl PauseMovieAction {
    /// Maps terminal gameplay-level pause outcomes onto legacy [`PauseMenuAction`] for callers
    /// that route through `execute_pause_action` (**UNVERIFIED**).
    pub const fn to_legacy_pause_action(self) -> Option<PauseMenuAction> {
        match self {
            Self::Resume => Some(PauseMenuAction::Resume),
            Self::ReturnToSanctuary => Some(PauseMenuAction::ReturnToSanctuary),
            Self::ConfirmQuit(_) => Some(PauseMenuAction::QuitToDesktop),
            Self::ShowAchievementsHint => Some(PauseMenuAction::ToggleOptionsHint),
            _ => None,
        }
    }
}

/// Full interactive Pause & Options movie state combining top-level [`PauseMenuState`],
/// multi-category [`OptionsMenuState`] (`Gameplay / Video`, `Audio`, `Controls`), two-choice
/// [`PauseSaveQuitConfirm`] modal, and live dirty [`HostUserOptions`] emission
/// (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon), Lane WD-2).
#[derive(Debug, Clone, PartialEq)]
pub struct PauseMovieState {
    pub pause: PauseMenuState,
    pub page: PauseMoviePage,
    pub options_menu: OptionsMenuState,
    pub quit_confirm: PauseSaveQuitConfirm,
    pub quit_target: PauseQuitTarget,
    pub network_mode: PauseNetworkMode,
    pub save_status: PauseSaveStatus,
}

impl Default for PauseMovieState {
    fn default() -> Self {
        Self::from_pause_state(PauseMenuState::default(), HostUserOptions::default())
    }
}

impl PauseMovieState {
    /// Constructs a [`PauseMovieState`] using the 5-entry BL2 Pause list
    /// (`RESUME`, `NETWORK MODE`, `OPTIONS`, `ACHIEVEMENTS`, `SAVE & QUIT`) and default
    /// [`HostUserOptions`] (**UNVERIFIED**).
    pub fn bl2_default() -> Self {
        Self::from_pause_state(PauseMenuState::bl2_default(), HostUserOptions::default())
    }

    /// Constructs a [`PauseMovieState`] from an explicit [`PauseMenuState`] and
    /// [`HostUserOptions`].
    pub fn from_pause_state(mut pause: PauseMenuState, options: HostUserOptions) -> Self {
        let sanitized = options.sanitized();
        pause.fast_warp_respawn = sanitized.fast_warp_respawn;
        Self {
            pause,
            page: PauseMoviePage::Root,
            options_menu: OptionsMenuState::new(sanitized),
            quit_confirm: PauseSaveQuitConfirm::closed(),
            quit_target: PauseQuitTarget::SaveAndQuitToTitle,
            network_mode: PauseNetworkMode::FriendsOnly,
            save_status: PauseSaveStatus::UnsavedProgress,
        }
    }

    /// Loads [`HostUserOptions`] from `path` (falling back to defaults if missing/corrupt) and
    /// binds `path` for automatic persistence on changes.
    pub fn load_from_config(path: impl Into<std::path::PathBuf>) -> Self {
        let path = path.into();
        let loaded = HostUserOptions::load_from_path(&path);
        let mut state = Self::from_pause_state(PauseMenuState::bl2_default(), loaded);
        state.options_menu.config_path = Some(path);
        state
    }

    /// Loads [`HostUserOptions`] from [`HostUserOptions::default_config_path`]
    /// (`local/config/options.cfg`) and binds that path for persistence.
    pub fn load_with_default_config() -> Self {
        Self::load_from_config(HostUserOptions::default_config_path())
    }

    /// Builder replacing initial [`HostUserOptions`] without marking dirty.
    pub fn with_options(mut self, options: HostUserOptions) -> Self {
        self.set_options(options);
        self
    }

    /// Builder attaching an options persistence path.
    pub fn with_config_path(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.options_menu.config_path = Some(path.into());
        self
    }

    /// Builder setting the quit confirmation target wording.
    pub fn with_quit_target(mut self, target: PauseQuitTarget) -> Self {
        self.quit_target = target;
        self
    }

    /// Builder setting the save freshness status displayed in the quit confirmation modal.
    pub fn with_save_status(mut self, status: PauseSaveStatus) -> Self {
        self.save_status = status;
        self
    }

    /// True when the Pause Menu (or any of its submenus/modals) is open.
    pub const fn is_open(&self) -> bool {
        self.pause.open
    }

    /// Opens the Pause Menu at its top-level `Root` page with `RESUME` focused and all modal
    /// sub-panels cleanly reset (`UNVERIFIED` host lifecycle helper).
    pub fn open_pause(&mut self) {
        self.pause.open = true;
        self.pause.selected = 0;
        self.pause.status_note = None;
        self.page = PauseMoviePage::Root;
        self.options_menu.reset_navigation();
        self.pause.fast_warp_respawn = self.options_menu.options.fast_warp_respawn;
        self.quit_confirm = PauseSaveQuitConfirm::closed();
    }

    /// Closes the Pause Menu, flushes any pending dirty options cleanly (no-op if clean or path
    /// unset), and resets modal sub-panels (`Options` category/focus, `QuitConfirm`, and
    /// transient status note) while preserving persistent user options (`UNVERIFIED` host
    /// lifecycle helper).
    pub fn close_pause(&mut self) {
        let _ = self.options_menu.flush_options_best_effort();
        self.pause.open = false;
        self.pause.selected = 0;
        self.pause.status_note = None;
        self.page = PauseMoviePage::Root;
        self.options_menu.reset_navigation();
        self.pause.fast_warp_respawn = self.options_menu.options.fast_warp_respawn;
        self.quit_confirm = PauseSaveQuitConfirm::closed();
    }

    /// Resets transient pause, options sub-tab, and quit-confirm state on map transition while
    /// flushing any dirty options and preserving persistent user options, config path, network
    /// mode, and quit target (**UNVERIFIED** host lifecycle helper so menus never reopen stuck
    /// on a sub-tab).
    pub fn reset_for_map_transition(&mut self, map_label: impl Into<String>) {
        let _ = self.options_menu.flush_options_best_effort();
        self.pause.open = false;
        self.pause.selected = 0;
        self.pause.map_label = map_label.into();
        self.pause.status_note = None;
        self.page = PauseMoviePage::Root;
        self.options_menu.reset_navigation();
        self.pause.fast_warp_respawn = self.options_menu.options.fast_warp_respawn;
        self.quit_confirm = PauseSaveQuitConfirm::closed();
    }

    /// Sanitizes every slider/toggle inside [`Self::options_menu`] (guarding `NaN`, `±Inf`, and
    /// out-of-range values) and synchronizes `pause.fast_warp_respawn`, returning the sanitized
    /// [`HostUserOptions`] (`UNVERIFIED` host validation helper).
    pub fn validate_options(&mut self) -> HostUserOptions {
        let sanitized = self.options_menu.options.sanitized();
        self.options_menu.options = sanitized;
        self.pause.fast_warp_respawn = sanitized.fast_warp_respawn;
        sanitized
    }

    /// Opens the interactive Options submenu directly (ensuring `pause.open = true`).
    pub fn open_options(&mut self) {
        self.pause.open = true;
        self.page = PauseMoviePage::Options;
        self.options_menu.selected = 0;
        self.quit_confirm = PauseSaveQuitConfirm::closed();
    }

    /// Opens the two-choice Quit Confirmation modal (`Cancel` focused by default).
    pub fn open_quit_confirm(&mut self, save_status: PauseSaveStatus) {
        self.pause.open = true;
        self.save_status = save_status;
        self.page = PauseMoviePage::QuitConfirm;
        self.quit_confirm = PauseSaveQuitConfirm::open_from_pause_state(&self.pause, save_status);
    }

    /// Borrows the current [`HostUserOptions`].
    pub const fn options(&self) -> &HostUserOptions {
        &self.options_menu.options
    }

    /// Updates [`HostUserOptions`] externally without firing a dirty change event.
    pub fn set_options(&mut self, options: HostUserOptions) {
        let sanitized = options.sanitized();
        self.options_menu.set_options(sanitized);
        self.pause.fast_warp_respawn = sanitized.fast_warp_respawn;
    }

    /// Returns `true` when [`HostUserOptions`] changed since the last
    /// [`Self::take_options_changed`] call.
    pub const fn is_options_dirty(&self) -> bool {
        self.options_menu.is_options_dirty()
    }

    /// Drains the live options dirty flag so `play.rs` can immediately apply updated FOV,
    /// sensitivity, VSync, subtitles, and audio mixer volumes without restarting.
    pub fn take_options_changed(&mut self) -> Option<HostUserOptions> {
        self.options_menu.take_options_changed()
    }

    /// Rebinds `action` to `new_key` with conflict-swap semantics via [`OptionsMenuState`].
    pub fn rebind_key(
        &mut self,
        action: KeybindAction,
        new_key: KeybindCode,
    ) -> KeybindRebindOutcome {
        self.options_menu.rebind_key(action, new_key)
    }

    /// Resets all keybinds back to [`KeybindMap::defaults`] via [`OptionsMenuState`].
    pub fn reset_keybinds(&mut self) -> bool {
        self.options_menu.reset_keybinds()
    }

    /// Persists [`HostUserOptions`] to the attached `config_path` (or `local/config/options.cfg`).
    pub fn save_options(&self) -> std::io::Result<()> {
        self.options_menu.save_options()
    }

    /// Configures an optional dirty-tracked options persistence path on the embedded
    /// [`OptionsMenuState`] without writing immediately (**UNVERIFIED**).
    pub fn set_options_persist_path(&mut self, path: Option<std::path::PathBuf>) {
        self.options_menu.set_options_persist_path(path);
    }

    /// Returns the configured options persistence path, if any.
    pub fn options_persist_path(&self) -> Option<&std::path::Path> {
        self.options_menu.options_persist_path()
    }

    /// Returns `true` when options edits are waiting for disk persistence.
    pub const fn is_persist_dirty(&self) -> bool {
        self.options_menu.is_persist_dirty()
    }

    /// Flushes options atomically via [`HostUserOptions::save_to_path`] only when dirty and a
    /// persistence path is configured.
    pub fn flush_options_if_dirty(&mut self) -> std::io::Result<bool> {
        self.options_menu.flush_options_if_dirty()
    }

    /// Best-effort flush of dirty options ignoring unset or unwritable paths with zero panics.
    pub fn flush_options_best_effort(&mut self) -> bool {
        self.options_menu.flush_options_best_effort()
    }

    /// Active Options submenu category (`Gameplay / Video`, `Audio`, or `Controls`).
    pub const fn options_category(&self) -> OptionsCategory {
        self.options_menu.category
    }

    /// Switches the active Options category and resets focus to row `0`.
    pub fn set_options_category(&mut self, category: OptionsCategory) {
        self.options_menu.set_category(category);
    }

    /// Cycles the active Options category by `delta`.
    pub fn cycle_options_category(&mut self, delta: i32) -> OptionsCategory {
        self.options_menu.cycle_category(delta)
    }

    /// Currently focused [`OptionsRow`] when on [`PauseMoviePage::Options`].
    pub fn selected_options_row(&self) -> Option<OptionsRow> {
        matches!(self.page, PauseMoviePage::Options).then(|| self.options_menu.selected_row())
    }

    /// Focuses `row` when on [`PauseMoviePage::Options`].
    pub fn select_options_row(&mut self, row: OptionsRow) -> bool {
        matches!(self.page, PauseMoviePage::Options) && self.options_menu.select_row(row)
    }

    /// Read-only Controls keybind reference table (**UNVERIFIED**).
    pub const fn keybind_table(&self) -> &'static [KeybindEntry] {
        OptionsMenuState::keybind_table()
    }

    /// Active heading written into `menu.inner.menuHeader.menuHeaderText`.
    pub const fn header_title(&self) -> &'static str {
        match self.page {
            PauseMoviePage::Root => "PAUSE",
            PauseMoviePage::Options => self.options_menu.header_title(),
            PauseMoviePage::QuitConfirm => self.quit_target.header_title(),
        }
    }

    /// Formats the active page header in `$WillowBody` `18px` `#A4E8F3` HTML (**UNVERIFIED**).
    pub fn format_header_html(&self) -> String {
        format!(
            "<p align=\"left\"><font face=\"{MENU_HEADER_FONT}\" size=\"{MENU_HEADER_SIZE}\" color=\"{MENU_HEADER_COLOR}\">{}</font></p>",
            escape_flash_html(self.header_title()),
        )
    }

    /// Ordered row captions displayed in `menu.inner.list` for the active [`Self::page`].
    pub fn visible_row_labels(&self) -> Vec<String> {
        match self.page {
            PauseMoviePage::Root => self
                .pause
                .entries
                .iter()
                .map(|e| e.label().to_string())
                .collect(),
            PauseMoviePage::Options => self.options_menu.row_labels(),
            PauseMoviePage::QuitConfirm => self.quit_confirm.row_labels(self.quit_target).to_vec(),
        }
    }

    /// Number of selectable rows displayed in `menu.inner.list` for the active [`Self::page`].
    pub fn visible_row_count(&self) -> usize {
        match self.page {
            PauseMoviePage::Root => self.pause.entries.len(),
            PauseMoviePage::Options => self.options_menu.row_count(),
            PauseMoviePage::QuitConfirm => 2,
        }
    }

    /// Currently highlighted row index inside `menu.inner.list` for the active [`Self::page`].
    pub fn selected_row_index(&self) -> usize {
        match self.page {
            PauseMoviePage::Root => self
                .pause
                .selected
                .min(self.pause.entries.len().saturating_sub(1)),
            PauseMoviePage::Options => self
                .options_menu
                .selected
                .min(self.options_menu.row_count().saturating_sub(1)),
            PauseMoviePage::QuitConfirm => self.quit_confirm.selected_row_index(),
        }
    }

    /// Context-aware bottom-right 2-line tooltip HTML for the active [`Self::page`].
    pub fn tooltip_html(&self) -> String {
        match self.page {
            PauseMoviePage::Root => format_pause_tooltip_html(self.pause.status_note.as_deref()),
            PauseMoviePage::Options => self.options_menu.tooltip_html(),
            PauseMoviePage::QuitConfirm => format!(
                "<p align=\"right\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}\n{}</font></p>",
                escape_flash_html("[Up/Down] Choose   [Enter] Confirm"),
                escape_flash_html("[Escape / Backspace] Cancel"),
            ),
        }
    }

    fn activate_root_entry(&mut self, entry: PauseMenuEntry) -> Option<PauseMovieAction> {
        match entry {
            PauseMenuEntry::Resume => {
                self.close_pause();
                Some(PauseMovieAction::Resume)
            }
            PauseMenuEntry::NetworkMode => {
                self.network_mode = self.network_mode.cycle(1);
                self.pause.network_icon = Some(self.network_mode.icon_frame().to_string());
                self.pause.status_note = Some(format!("Network: {}", self.network_mode.label()));
                Some(PauseMovieAction::NetworkModeChanged(self.network_mode))
            }
            PauseMenuEntry::Options => {
                self.page = PauseMoviePage::Options;
                self.options_menu.selected = 0;
                Some(PauseMovieAction::OpenedOptions)
            }
            PauseMenuEntry::Achievements => {
                self.pause.status_note = Some("Challenges & Achievements".to_string());
                Some(PauseMovieAction::ShowAchievementsHint)
            }
            PauseMenuEntry::ReturnToSanctuary => {
                self.close_pause();
                Some(PauseMovieAction::ReturnToSanctuary)
            }
            PauseMenuEntry::QuitToDesktop => {
                self.open_quit_confirm(self.save_status);
                Some(PauseMovieAction::OpenedQuitConfirm)
            }
        }
    }

    fn map_options_action(&mut self, act: OptionsMenuAction) -> PauseMovieAction {
        match act {
            OptionsMenuAction::SwitchedCategory(cat) => {
                PauseMovieAction::SwitchedOptionsCategory(cat)
            }
            OptionsMenuAction::OptionsChanged(opts) => {
                self.pause.fast_warp_respawn = opts.fast_warp_respawn;
                PauseMovieAction::OptionsChanged(opts)
            }
            OptionsMenuAction::Back => {
                self.page = PauseMoviePage::Root;
                let _ = self.pause.select_entry(PauseMenuEntry::Options);
                PauseMovieAction::ClosedOptions
            }
        }
    }

    fn map_quit_confirm_outcome(
        &mut self,
        outcome: PauseConfirmOutcome,
    ) -> Option<PauseMovieAction> {
        match outcome {
            PauseConfirmOutcome::Pending => None,
            PauseConfirmOutcome::Cancelled => {
                self.page = PauseMoviePage::Root;
                let _ = self.pause.select_entry(PauseMenuEntry::QuitToDesktop);
                Some(PauseMovieAction::CancelledQuitConfirm)
            }
            PauseConfirmOutcome::ConfirmedQuit => {
                self.close_pause();
                Some(PauseMovieAction::ConfirmQuit(self.quit_target))
            }
        }
    }

    /// Handles one unified keyboard/controller [`PauseNavInput`] across `Root`, `Options`, and
    /// `QuitConfirm`.
    pub fn handle_nav_input(&mut self, input: PauseNavInput) -> Option<PauseMovieAction> {
        if !self.pause.open {
            return None;
        }
        match self.page {
            PauseMoviePage::Root => match input {
                PauseNavInput::Up => {
                    self.pause.move_selection(-1);
                    None
                }
                PauseNavInput::Down => {
                    self.pause.move_selection(1);
                    None
                }
                PauseNavInput::PageUp => {
                    self.pause.selected = 0;
                    None
                }
                PauseNavInput::PageDown => {
                    self.pause.selected = self.pause.entries.len().saturating_sub(1);
                    None
                }
                PauseNavInput::Left | PauseNavInput::Right => None,
                PauseNavInput::Confirm => {
                    let entry = self.pause.selected_entry()?;
                    self.activate_root_entry(entry)
                }
                PauseNavInput::Back => {
                    self.close_pause();
                    Some(PauseMovieAction::Resume)
                }
            },
            PauseMoviePage::Options => self
                .options_menu
                .handle_nav_input(input)
                .map(|act| self.map_options_action(act)),
            PauseMoviePage::QuitConfirm => {
                let outcome = self.quit_confirm.handle_nav_input(input);
                self.map_quit_confirm_outcome(outcome)
            }
        }
    }

    /// Own-words contextual subtitle for the active [`Self::page`] and focused row (**UNVERIFIED**).
    pub fn selected_subtitle(&self) -> &'static str {
        match self.page {
            PauseMoviePage::Root => self
                .pause
                .selected_subtitle()
                .unwrap_or("Pause menu"),
            PauseMoviePage::Options => self.options_menu.selected_subtitle(),
            PauseMoviePage::QuitConfirm => self.quit_confirm.save_status.label(),
        }
    }

    /// Handles an explicit keyboard [`PauseMenuKey`] across `Root`, `Options`, and `QuitConfirm`.
    pub fn handle_key_input(&mut self, key: PauseMenuKey) -> Option<PauseMovieAction> {
        if !self.pause.open {
            return None;
        }
        if matches!(key, PauseMenuKey::NetworkMode) {
            return if matches!(self.page, PauseMoviePage::Root) {
                self.activate_root_entry(PauseMenuEntry::NetworkMode)
            } else {
                None
            };
        }
        self.handle_nav_input(key.to_nav_input())
    }

    /// Updates hover focus to `row` on the active [`Self::page`].
    pub fn hover_row(&mut self, row: usize) -> Option<usize> {
        if !self.pause.open {
            return None;
        }
        match self.page {
            PauseMoviePage::Root => {
                if row < self.pause.entries.len() {
                    self.pause.selected = row;
                    Some(row)
                } else {
                    None
                }
            }
            PauseMoviePage::Options => self.options_menu.hover_row(row),
            PauseMoviePage::QuitConfirm => self.quit_confirm.hover_row(row).map(|_| row),
        }
    }

    /// Handles a mouse click on `row` with horizontal position `local_x_ratio` in `[0.0, 1.0]`.
    pub fn click_row(&mut self, row: usize, local_x_ratio: f32) -> Option<PauseMovieAction> {
        if !self.pause.open {
            return None;
        }
        match self.page {
            PauseMoviePage::Root => {
                self.hover_row(row)?;
                let entry = self.pause.selected_entry()?;
                self.activate_root_entry(entry)
            }
            PauseMoviePage::Options => self
                .options_menu
                .click_row(row, local_x_ratio)
                .map(|act| self.map_options_action(act)),
            PauseMoviePage::QuitConfirm => {
                let outcome = self.quit_confirm.click_row(row)?;
                self.map_quit_confirm_outcome(outcome)
            }
        }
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

// ------------------------------------------------------------------------------------------------ front-end state types

/// Borderlands 2 Vault Hunter class roster metadata for the Front-End Character Select menu
/// (`UNVERIFIED` host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VaultHunterClass {
    #[default]
    Siren,
    Commando,
    Gunzerker,
    Assassin,
    Mechromancer,
    Psycho,
}

/// Front-End 3D character podium preview metadata for all 6 Borderlands 2 Vault Hunter classes
/// (`UNVERIFIED` host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrontEndPodiumPreview {
    pub class: VaultHunterClass,
    pub display_name: &'static str,
    pub class_title: &'static str,
    pub action_skill_name: &'static str,
    pub skill_trees: [&'static str; 3],
    pub accent_rgb: [f32; 3],
    pub camera_yaw_offset_deg: f32,
}

impl VaultHunterClass {
    /// Ordered roster of all six Vault Hunters (`UNVERIFIED` host ordering).
    pub const ALL: [Self; 6] = [
        Self::Siren,
        Self::Commando,
        Self::Gunzerker,
        Self::Assassin,
        Self::Mechromancer,
        Self::Psycho,
    ];

    /// Character display name (`UNVERIFIED` host stand-in metadata).
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Siren => "Maya",
            Self::Commando => "Axton",
            Self::Gunzerker => "Salvador",
            Self::Assassin => "Zer0",
            Self::Mechromancer => "Gaige",
            Self::Psycho => "Krieg",
        }
    }

    /// Character class title (`UNVERIFIED` host stand-in metadata).
    pub const fn class_title(self) -> &'static str {
        match self {
            Self::Siren => "Siren",
            Self::Commando => "Commando",
            Self::Gunzerker => "Gunzerker",
            Self::Assassin => "Assassin",
            Self::Mechromancer => "Mechromancer",
            Self::Psycho => "Psycho",
        }
    }

    /// Signature action skill name (`UNVERIFIED` host stand-in metadata).
    pub const fn action_skill_name(self) -> &'static str {
        match self {
            Self::Siren => "Phaselock",
            Self::Commando => "Sabre Turret",
            Self::Gunzerker => "Gunzerking",
            Self::Assassin => "Decepti0n",
            Self::Mechromancer => "Deathtrap",
            Self::Psycho => "Buzz Axe Rampage",
        }
    }

    /// UE3 character class definition path (`UNVERIFIED` host stand-in metadata).
    pub const fn character_class_path(self) -> &'static str {
        match self {
            Self::Siren => "GD_Siren.Character.CharClass_Siren",
            Self::Commando => "GD_Soldier.Character.CharClass_Soldier",
            Self::Gunzerker => "GD_Mercenary.Character.CharClass_Mercenary",
            Self::Assassin => "GD_Assassin.Character.CharClass_Assassin",
            Self::Mechromancer => "GD_Tulip_Mechromancer.Character.CharClass_Mechromancer",
            Self::Psycho => "GD_Lilac_Psycho.Character.CharClass_Psycho",
        }
    }

    /// Whether this Vault Hunter is playable in the current vertical slice (`Siren` / Maya only;
    /// other Vault Hunters are preview-only per `AGENTS.md` vertical-slice priority; `UNVERIFIED`).
    pub const fn playable_in_vertical_slice(self) -> bool {
        matches!(self, Self::Siren)
    }

    /// Relative lowercase virtual SWF URL passed to `TitleMenusClik.swf`'s
    /// `PlayerInfoClip.setClassIcon` (`clip.loadMovie(...)`, resolved relative to
    /// `ui_front_end_titlemenusclik/titlemenusclik.swf` inside `RuffleMoviePlayer`'s virtual asset
    /// sandbox so both Windows and case-sensitive Linux resolve cleanly).
    ///
    /// Observed in `Startup.upk` (`UI_CharacterIcons.{Siren,Soldier,Gunzerker,Assassin}Icon`),
    /// `DLC/Tulip/.../Tulip_Startup_SF.upk` (`UI_Tulip_CharacterIcons.MechromancerIcon`), and
    /// `DLC/Lilac/.../Lilac_Startup_SF.upk` (`UI_Lilac_CharacterIcons.PsychoIcon`); live
    /// `03_real_pause_menu.png` & `00b_menu.png` confirm `SirenIcon` (`52x44`) next to level;
    /// Ruffle relative URL loading is `UNVERIFIED` in the running game (AI-assisted (Antigravity /
    /// Gemini 4 Neon), Lane UI-PARITY-B).
    pub const fn player_list_class_icon_url(self) -> &'static str {
        match self {
            Self::Siren => "../ui_charactericons/sirenicon.swf",
            Self::Commando => "../ui_charactericons/soldiericon.swf",
            Self::Gunzerker => "../ui_charactericons/gunzerkericon.swf",
            Self::Assassin => "../ui_charactericons/assassinicon.swf",
            Self::Mechromancer => "../ui_tulip_charactericons/mechromancericon.swf",
            Self::Psycho => "../ui_lilac_charactericons/psychoicon.swf",
        }
    }

    /// Returns Front-End 3D character podium preview metadata (skill tree names, host accent RGB,
    /// and podium camera yaw offset) for this Vault Hunter (`UNVERIFIED` host stand-in).
    pub const fn podium_preview(self) -> FrontEndPodiumPreview {
        match self {
            Self::Siren => FrontEndPodiumPreview {
                class: Self::Siren,
                display_name: "Maya",
                class_title: "Siren",
                action_skill_name: "Phaselock",
                skill_trees: ["Motion", "Harmony", "Cataclysm"],
                accent_rgb: [0.18, 0.72, 0.96],
                camera_yaw_offset_deg: 0.0,
            },
            Self::Commando => FrontEndPodiumPreview {
                class: Self::Commando,
                display_name: "Axton",
                class_title: "Commando",
                action_skill_name: "Sabre Turret",
                skill_trees: ["Guerrilla", "Gunpowder", "Survival"],
                accent_rgb: [0.35, 0.72, 0.34],
                camera_yaw_offset_deg: 12.0,
            },
            Self::Gunzerker => FrontEndPodiumPreview {
                class: Self::Gunzerker,
                display_name: "Salvador",
                class_title: "Gunzerker",
                action_skill_name: "Gunzerking",
                skill_trees: ["Gun Lust", "Rampage", "Brawn"],
                accent_rgb: [0.95, 0.58, 0.14],
                camera_yaw_offset_deg: -12.0,
            },
            Self::Assassin => FrontEndPodiumPreview {
                class: Self::Assassin,
                display_name: "Zer0",
                class_title: "Assassin",
                action_skill_name: "Decepti0n",
                skill_trees: ["Sniping", "Cunning", "Bloodshed"],
                accent_rgb: [0.76, 0.28, 0.92],
                camera_yaw_offset_deg: 18.0,
            },
            Self::Mechromancer => FrontEndPodiumPreview {
                class: Self::Mechromancer,
                display_name: "Gaige",
                class_title: "Mechromancer",
                action_skill_name: "Deathtrap",
                skill_trees: [
                    "Best Friends Forever",
                    "Little Big Trouble",
                    "Ordered Chaos",
                ],
                accent_rgb: [0.96, 0.80, 0.16],
                camera_yaw_offset_deg: -18.0,
            },
            Self::Psycho => FrontEndPodiumPreview {
                class: Self::Psycho,
                display_name: "Krieg",
                class_title: "Psycho",
                action_skill_name: "Buzz Axe Rampage",
                skill_trees: ["Bloodlust", "Mania", "Hellborn"],
                accent_rgb: [0.92, 0.22, 0.18],
                camera_yaw_offset_deg: 24.0,
            },
        }
    }
}

/// Active sub-page inside the native Borderlands 2 Front-End Title Menu
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FrontEndPage {
    #[default]
    Main,
    SelectCharacter,
    Options,
    NetworkOptions,
    Extras,
    Mods,
}

impl FrontEndPage {
    /// Clean heading written into `menu.inner.menuHeader.menuHeaderText`.
    ///
    /// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `FrontendGFxMovie` /
    /// `UI_FrontEnd_TitleMenusClik.TitleMenusClik`): `menu.inner.menuHeader.menuHeaderText.htmlText`
    /// displays `"MAIN MENU"` on the Main Menu page.
    pub const fn header_title(self) -> &'static str {
        match self {
            Self::Main => "MAIN MENU",
            Self::SelectCharacter => "SELECT CHARACTER",
            Self::Options => "OPTIONS",
            Self::NetworkOptions => "NETWORK OPTIONS",
            Self::Extras => "EXTRAS",
            Self::Mods => "MODS",
        }
    }
}

/// Top-level entry on the authentic Borderlands 2 PC Front-End Main Menu
/// (order matches live PC captures `00b_menu.png` / `00_menu_after_enter2.png`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FrontEndMenuEntry {
    Continue,
    NewGame,
    Matchmaking,
    NetworkOptions,
    Social,
    SelectCharacter,
    Options,
    Extras,
    Mods,
    Quit,
}

impl FrontEndMenuEntry {
    /// Ordered top-level entries on the Borderlands 2 PC Front-End Main Menu.
    pub const ALL: [Self; 10] = [
        Self::Continue,
        Self::NewGame,
        Self::Matchmaking,
        Self::NetworkOptions,
        Self::Social,
        Self::SelectCharacter,
        Self::Options,
        Self::Extras,
        Self::Mods,
        Self::Quit,
    ];

    /// Zero-based index of this entry inside [`Self::ALL`].
    pub const fn index(self) -> usize {
        match self {
            Self::Continue => 0,
            Self::NewGame => 1,
            Self::Matchmaking => 2,
            Self::NetworkOptions => 3,
            Self::Social => 4,
            Self::SelectCharacter => 5,
            Self::Options => 6,
            Self::Extras => 7,
            Self::Mods => 8,
            Self::Quit => 9,
        }
    }

    /// Display caption pushed to `WillowScrollingList.AddListItem`.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Continue => "CONTINUE",
            Self::NewGame => "NEW GAME",
            Self::Matchmaking => "MATCHMAKING",
            Self::NetworkOptions => "NETWORK OPTIONS",
            Self::Social => "SOCIAL",
            Self::SelectCharacter => "SELECT CHARACTER",
            Self::Options => "OPTIONS",
            Self::Extras => "EXTRAS",
            Self::Mods => "MODS",
            Self::Quit => "QUIT",
        }
    }
}

/// Loads localized Main Menu entry captions from the user's installed `WillowMenu.int` when
/// available using a single-handle bounded read (`<= 4 MiB`; returns an empty map if absent,
/// falling back cleanly to [`FrontEndMenuEntry::label`]; zero game text stored in source per
/// `AGENTS.md` rule 1; `UNVERIFIED` key mapping).
pub fn load_front_end_labels_from_cooked(cooked_dir: &Path) -> BTreeMap<FrontEndMenuEntry, String> {
    use std::io::Read as _;
    const MAX_INT_BYTES: u64 = 4 * 1024 * 1024;
    let mut out = BTreeMap::new();
    let Some(willow_game_dir) = cooked_dir.parent() else {
        return out;
    };
    let int_dir = willow_game_dir.join("Localization").join("INT");
    let path = ow_core::install::resolve_child(&int_dir, "WillowMenu.int")
        .ok()
        .flatten()
        .unwrap_or_else(|| int_dir.join("WillowMenu.int"));
    let Ok(file) = std::fs::File::open(&path) else {
        return out;
    };
    let Ok(meta) = file.metadata() else {
        return out;
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_INT_BYTES {
        return out;
    }
    let mut raw = Vec::with_capacity((meta.len().min(MAX_INT_BYTES)) as usize);
    if file
        .take(MAX_INT_BYTES.saturating_add(1))
        .read_to_end(&mut raw)
        .is_err()
        || (raw.len() as u64) > MAX_INT_BYTES
    {
        return out;
    }
    let text = if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&raw).into_owned()
    };
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if val.is_empty() || val.contains('<') || val.len() > 36 {
            continue;
        }
        if section == "lobby" {
            match key.as_str() {
                "selchar" => {
                    out.entry(FrontEndMenuEntry::SelectCharacter)
                        .or_insert_with(|| val.to_ascii_uppercase());
                }
                _ => {}
            }
        } else if section == "networkoptionsgfxmovie" && key == "titletext" {
            // Keep "NETWORK OPTIONS" canonical on Main Menu; store only if concise.
            let _ = val;
        } else if section == "dlgexitlobby" && key == "quit" {
            out.entry(FrontEndMenuEntry::Quit)
                .or_insert_with(|| val.to_ascii_uppercase());
        }
    }
    out
}

/// Action emitted when the player interacts with the Front-End Title Menu
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontEndMenuAction {
    ContinueSession { save_slot: u32 },
    OpenNewGame,
    StartNewGame { class: VaultHunterClass },
    OpenMatchmaking,
    OpenNetworkOptions,
    CycleNetworkMode,
    SetNetworkMode { mode: PauseNetworkMode },
    OpenSocial,
    OpenSelectCharacter,
    SelectVaultHunter { class: VaultHunterClass },
    OpenOptions,
    OpenExtras,
    OpenMods,
    ToggleFastWarpRespawn,
    BackToMain,
    Quit,
}

/// Plain-data Front-End Title Menu & Character Select state synchronized into
/// [`Bl2PauseMovieDriver::sync_front_end`] (`UNVERIFIED` host stand-in;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontEndMenuState {
    pub open: bool,
    pub page: FrontEndPage,
    pub selected_index: usize,
    pub selected_class: VaultHunterClass,
    pub has_saved_session: bool,
    pub saved_slot_id: u32,
    pub saved_character_summary: String,
    pub fast_warp_respawn: bool,
    pub status_hint: Option<String>,
    /// Legacy flag retained for API compatibility; `NEW GAME` on `FrontEndPage::Main` now
    /// directly emits [`FrontEndMenuAction::StartNewGame`] without an intermediate fake
    /// character list inside `TitleMenusClik`.
    pub new_game_select: bool,
    /// Active network privacy mode shown in top-right `playerList` and cycled via `[N]` or
    /// `NETWORK OPTIONS` (`UNVERIFIED` host stand-in).
    pub network_mode: PauseNetworkMode,
    /// Active mission title displayed in the top-right `playerList` header bar (falls back
    /// cleanly to `"Windshear Waste"` when a save exists or `"Borderlands 2"` otherwise).
    pub active_mission_name: String,
    /// Number of loaded/active mods reported by `mod_sdk` for the `MODS` menu entry.
    pub loaded_mods_count: usize,
    /// Clean non-copyrighted MOTD header text shown in bottom-left `menu.inner.messageOfTheDay`.
    pub motd_header: String,
    /// Clean non-copyrighted MOTD body text shown in bottom-left `menu.inner.messageOfTheDay`.
    pub motd_body: String,
    /// Optional localized Main Menu caption overrides read at runtime from `WillowMenu.int`.
    pub localized_labels: BTreeMap<FrontEndMenuEntry, String>,
    /// Non-blocking New Game intro-video handoff state (`Idle` / `Playing` / `Skipped` /
    /// `Completed` / `FallbackUnavailable`; **UNVERIFIED** host flow state;
    /// AI-assisted (Antigravity / remote zuhuPC worker)).
    pub intro_transition: crate::bink_video::IntroVideoTransitionState,
}

impl Default for FrontEndMenuState {
    fn default() -> Self {
        Self::new(false)
    }
}

impl FrontEndMenuState {
    /// Creates a Front-End Title Menu state (`UNVERIFIED` host stand-in).
    ///
    /// When `has_saved_session` is `false`, `"CONTINUE"` is disabled and `selected_index`
    /// defaults to `1` (`"NEW GAME"`). When `true`, `selected_index` defaults to `0`
    /// (`"CONTINUE"`).
    pub fn new(has_saved_session: bool) -> Self {
        Self {
            open: true,
            page: FrontEndPage::Main,
            selected_index: if has_saved_session { 0 } else { 1 },
            selected_class: VaultHunterClass::Siren,
            has_saved_session,
            saved_slot_id: if has_saved_session { 1 } else { 0 },
            saved_character_summary: if has_saved_session {
                "LV 8 Siren - Sanctuary".to_string()
            } else {
                String::new()
            },
            fast_warp_respawn: false,
            status_hint: None,
            new_game_select: false,
            network_mode: PauseNetworkMode::Offline,
            active_mission_name: if has_saved_session {
                "Windshear Waste".to_string()
            } else {
                "Borderlands 2".to_string()
            },
            loaded_mods_count: 0,
            motd_header: "OpenWillow Engine".to_string(),
            motd_body: "Live 3D Menumap active. Press [N] for Network Mode or [C] to select a character."
                .to_string(),
            localized_labels: BTreeMap::new(),
            intro_transition: crate::bink_video::IntroVideoTransitionState::Idle,
        }
    }

    /// Header title for the current menu page.
    pub const fn header_title(&self) -> &'static str {
        self.page.header_title()
    }

    /// Resolves the localized or default label for one top-level Main Menu entry.
    pub fn entry_label(&self, entry: FrontEndMenuEntry) -> String {
        if let Some(loc) = self.localized_labels.get(&entry) {
            return loc.clone();
        }
        entry.label().to_string()
    }

    /// Returns the ordered display captions for the current [`Self::page`]
    /// (`UNVERIFIED` host stand-in).
    pub fn entries(&self) -> Vec<String> {
        match self.page {
            FrontEndPage::Main => FrontEndMenuEntry::ALL
                .iter()
                .map(|&entry| self.entry_label(entry))
                .collect(),
            FrontEndPage::SelectCharacter => VaultHunterClass::ALL
                .iter()
                .map(|class| {
                    if class.playable_in_vertical_slice() {
                        format!(
                            "{} - {}",
                            class.display_name().to_ascii_uppercase(),
                            class.class_title().to_ascii_uppercase(),
                        )
                    } else {
                        format!(
                            "{} - {} (PREVIEW)",
                            class.display_name().to_ascii_uppercase(),
                            class.class_title().to_ascii_uppercase(),
                        )
                    }
                })
                .collect(),
            FrontEndPage::Options => OptionsMenuState::default().row_labels(),
            FrontEndPage::NetworkOptions => {
                let mut rows: Vec<String> = PauseNetworkMode::ALL
                    .iter()
                    .map(|mode| {
                        if *mode == self.network_mode {
                            format!("{} [ACTIVE]", mode.label())
                        } else {
                            mode.label().to_string()
                        }
                    })
                    .collect();
                rows.push("BACK".to_string());
                rows
            }
            FrontEndPage::Extras => vec![
                "CREDITS (OPENWILLOW)".to_string(),
                "SHIFT STATUS: OFFLINE".to_string(),
                "BACK".to_string(),
            ],
            FrontEndPage::Mods => vec![
                format!("LOADED MODS: {}", self.loaded_mods_count),
                "MOD SDK: READY".to_string(),
                "BACK".to_string(),
            ],
        }
    }

    /// Number of entries currently shown on [`Self::page`].
    pub const fn entry_count(&self) -> usize {
        match self.page {
            FrontEndPage::Main => FrontEndMenuEntry::ALL.len(),
            FrontEndPage::SelectCharacter => VaultHunterClass::ALL.len(),
            FrontEndPage::Options => OptionsMenuState::row_count_for_category(OptionsCategory::Gameplay),
            FrontEndPage::NetworkOptions => PauseNetworkMode::ALL.len() + 1,
            FrontEndPage::Extras => 3,
            FrontEndPage::Mods => 3,
        }
    }

    /// Whether row `index` on the current [`Self::page`] is disabled (`"CONTINUE"` when
    /// `!self.has_saved_session`; `UNVERIFIED` host stand-in).
    pub const fn is_entry_disabled(&self, index: usize) -> bool {
        matches!(self.page, FrontEndPage::Main) && index == 0 && !self.has_saved_session
    }

    /// Cycles [`Self::network_mode`] cleanly (for `[N]` hotkey and `NETWORK OPTIONS`) and updates
    /// [`Self::status_hint`].
    pub fn cycle_network_mode(&mut self) -> PauseNetworkMode {
        self.network_mode = match self.network_mode {
            PauseNetworkMode::Offline => PauseNetworkMode::Lan,
            PauseNetworkMode::Lan => PauseNetworkMode::FriendsOnly,
            PauseNetworkMode::FriendsOnly => PauseNetworkMode::Public,
            PauseNetworkMode::InviteOnly => PauseNetworkMode::Public,
            PauseNetworkMode::Public => PauseNetworkMode::Offline,
        };
        self.status_hint = Some(format!("Network Mode: {}", self.network_mode.label()));
        self.network_mode
    }

    /// Moves [`Self::selected_index`] by `delta` (`-1` up, `+1` down), wrapping cleanly and
    /// skipping disabled rows (such as `"CONTINUE"` when `!self.has_saved_session`).
    pub fn move_selection(&mut self, delta: i32) {
        let len = self.entry_count();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        let mut idx = self.selected_index.min(len - 1);
        if delta == 0 {
            if self.is_entry_disabled(idx) {
                for offset in 1..len {
                    let cand = (idx + offset) % len;
                    if !self.is_entry_disabled(cand) {
                        idx = cand;
                        break;
                    }
                }
            }
            self.selected_index = idx;
            return;
        }

        let enabled_count = (0..len).filter(|&i| !self.is_entry_disabled(i)).count();
        if enabled_count == 0 {
            self.selected_index = idx;
            return;
        }

        let step: i64 = if delta > 0 { 1 } else { -1 };
        let mut steps = (delta.unsigned_abs() as usize) % enabled_count;
        if steps == 0 && self.is_entry_disabled(idx) {
            steps = 1;
        }
        for _ in 0..steps {
            let mut next = idx;
            for _ in 0..len {
                next = (next as i64 + step).rem_euclid(len as i64) as usize;
                if !self.is_entry_disabled(next) {
                    break;
                }
            }
            idx = next;
        }
        self.selected_index = idx;
    }

    /// Activates the currently selected row on [`Self::page`], transitioning sub-pages or
    /// mutating state as needed and returning the resulting [`FrontEndMenuAction`].
    pub fn activate_selected(&mut self) -> Option<FrontEndMenuAction> {
        match self.page {
            FrontEndPage::Main => {
                let idx = self.selected_index.min(FrontEndMenuEntry::ALL.len() - 1);
                match FrontEndMenuEntry::ALL[idx] {
                    FrontEndMenuEntry::Continue => {
                        if !self.has_saved_session {
                            return None;
                        }
                        Some(FrontEndMenuAction::ContinueSession {
                            save_slot: self.saved_slot_id,
                        })
                    }
                    FrontEndMenuEntry::NewGame => {
                        self.new_game_select = false;
                        self.status_hint = None;
                        Some(FrontEndMenuAction::StartNewGame {
                            class: self.selected_class,
                        })
                    }
                    FrontEndMenuEntry::Matchmaking => {
                        self.status_hint = Some(format!(
                            "Matchmaking unavailable ({} mode)",
                            self.network_mode.label()
                        ));
                        Some(FrontEndMenuAction::OpenMatchmaking)
                    }
                    FrontEndMenuEntry::NetworkOptions => {
                        self.page = FrontEndPage::NetworkOptions;
                        self.selected_index = PauseNetworkMode::ALL
                            .iter()
                            .position(|m| *m == self.network_mode)
                            .unwrap_or(0);
                        self.status_hint =
                            Some(format!("Network Mode: {}", self.network_mode.label()));
                        Some(FrontEndMenuAction::OpenNetworkOptions)
                    }
                    FrontEndMenuEntry::Social => {
                        self.status_hint =
                            Some("Social / SHiFT services unavailable offline".to_string());
                        Some(FrontEndMenuAction::OpenSocial)
                    }
                    FrontEndMenuEntry::SelectCharacter => {
                        self.page = FrontEndPage::SelectCharacter;
                        self.new_game_select = false;
                        self.selected_index = VaultHunterClass::ALL
                            .iter()
                            .position(|c| *c == self.selected_class)
                            .unwrap_or(0);
                        Some(FrontEndMenuAction::OpenSelectCharacter)
                    }
                    FrontEndMenuEntry::Options => {
                        self.page = FrontEndPage::Options;
                        self.new_game_select = false;
                        self.selected_index = 0;
                        Some(FrontEndMenuAction::OpenOptions)
                    }
                    FrontEndMenuEntry::Extras => {
                        self.page = FrontEndPage::Extras;
                        self.selected_index = 0;
                        self.status_hint = Some("OpenWillow Engine — Offline Extras".to_string());
                        Some(FrontEndMenuAction::OpenExtras)
                    }
                    FrontEndMenuEntry::Mods => {
                        self.page = FrontEndPage::Mods;
                        self.selected_index = 0;
                        self.status_hint = Some(if self.loaded_mods_count == 0 {
                            "No mods loaded (mod_sdk ready)".to_string()
                        } else {
                            format!("{} active mod(s) loaded via mod_sdk", self.loaded_mods_count)
                        });
                        Some(FrontEndMenuAction::OpenMods)
                    }
                    FrontEndMenuEntry::Quit => Some(FrontEndMenuAction::Quit),
                }
            }
            FrontEndPage::SelectCharacter => {
                let idx = self.selected_index.min(VaultHunterClass::ALL.len() - 1);
                let class = VaultHunterClass::ALL[idx];
                self.selected_class = class;
                self.new_game_select = false;
                self.status_hint = Some(if class.playable_in_vertical_slice() {
                    format!(
                        "Selected {} ({} - {})",
                        class.display_name(),
                        class.class_title(),
                        class.action_skill_name(),
                    )
                } else {
                    format!(
                        "{} ({}) preview only in vertical slice",
                        class.display_name(),
                        class.class_title(),
                    )
                });
                Some(FrontEndMenuAction::SelectVaultHunter { class })
            }
            FrontEndPage::Options => {
                if self.selected_index + 1 >= self.entry_count() {
                    self.back()
                } else {
                    Some(FrontEndMenuAction::OpenOptions)
                }
            }
            FrontEndPage::NetworkOptions => {
                if let Some(&mode) = PauseNetworkMode::ALL.get(self.selected_index) {
                    self.network_mode = mode;
                    self.status_hint = Some(format!("Network Mode: {}", mode.label()));
                    Some(FrontEndMenuAction::SetNetworkMode { mode })
                } else {
                    self.back()
                }
            }
            FrontEndPage::Extras | FrontEndPage::Mods => {
                if self.selected_index + 1 >= self.entry_count() {
                    self.back()
                } else {
                    None
                }
            }
        }
    }

    /// Returns the currently highlighted Vault Hunter while on [`FrontEndPage::SelectCharacter`],
    /// or [`Self::selected_class`] on all other Front-End pages (`UNVERIFIED` host stand-in).
    pub const fn active_preview_class(&self) -> VaultHunterClass {
        match self.page {
            FrontEndPage::SelectCharacter => {
                if self.selected_index < VaultHunterClass::ALL.len() {
                    VaultHunterClass::ALL[self.selected_index]
                } else {
                    self.selected_class
                }
            }
            FrontEndPage::Main
            | FrontEndPage::Options
            | FrontEndPage::NetworkOptions
            | FrontEndPage::Extras
            | FrontEndPage::Mods => self.selected_class,
        }
    }

    /// Returns the [`FrontEndPodiumPreview`] for the currently displayed Vault Hunter on the
    /// Front-End character podium (`UNVERIFIED` host stand-in).
    pub const fn podium_preview(&self) -> FrontEndPodiumPreview {
        self.active_preview_class().podium_preview()
    }

    /// Resets transient Front-End menu navigation, sub-page, selection, and hints cleanly when
    /// returning to the Main Menu from gameplay or cancelling Character Select so starting a fresh
    /// New Game carries zero stale menu state (`UNVERIFIED` host re-entry helper).
    pub fn reset_for_main_menu(&mut self, has_saved_session: bool) {
        self.open = true;
        self.page = FrontEndPage::Main;
        self.has_saved_session = has_saved_session;
        self.selected_index = if has_saved_session { 0 } else { 1 };
        self.selected_class = VaultHunterClass::Siren;
        self.new_game_select = false;
        self.status_hint = None;
        self.intro_transition.reset();
    }

    /// Navigates back from a sub-page to [`FrontEndPage::Main`],
    /// returning `Some(FrontEndMenuAction::BackToMain)`, or `None` when already on `Main`.
    pub fn back(&mut self) -> Option<FrontEndMenuAction> {
        let target_entry = match self.page {
            FrontEndPage::Main => return None,
            FrontEndPage::SelectCharacter => FrontEndMenuEntry::SelectCharacter,
            FrontEndPage::Options => FrontEndMenuEntry::Options,
            FrontEndPage::NetworkOptions => FrontEndMenuEntry::NetworkOptions,
            FrontEndPage::Extras => FrontEndMenuEntry::Extras,
            FrontEndPage::Mods => FrontEndMenuEntry::Mods,
        };
        self.page = FrontEndPage::Main;
        self.new_game_select = false;
        self.status_hint = None;
        self.selected_index = target_entry.index();
        Some(FrontEndMenuAction::BackToMain)
    }
}

// ------------------------------------------------------------------------------------------------ menu stage extractor

/// Returns `true` when `map_name` refers to Borderlands 2's Front-End Main Menu map
/// (`Menumap` or `Menumap_P`), stripping any `/` or `\` directory prefixes and any
/// case-insensitive `.upk` suffix.
pub fn is_front_end_menu_map(map_name: &str) -> bool {
    let trimmed = map_name.trim();
    let file = trimmed.rsplit(['/', '\\']).next().unwrap_or("");
    let lower = file.to_ascii_lowercase();
    let stem = lower.strip_suffix(".upk").unwrap_or(&lower);
    matches!(stem, "menumap" | "menumap_p")
}

/// One non-template `WillowGame.PlayerStandIn` slot extracted from a Front-End menu map package
/// (e.g. `Menumap.upk`) at `PropertyPrefix::PlacedActor = 26`.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuStandInSlot {
    pub name: String,
    pub is_primary: bool,
    pub location: [f64; 3],
    pub rotation: Rotator,
}

/// One `Engine.CameraActor` pose extracted from a Front-End menu map package at
/// `PropertyPrefix::PlacedActor = 26` (or synthesized as a fallback when no `CameraActor` is
/// present).
#[derive(Debug, Clone, PartialEq)]
pub struct MenuCameraPose {
    pub name: String,
    pub location: [f64; 3],
    pub rotation: Rotator,
    pub fov_deg: f64,
}

/// Package-driven Front-End menu stage layout extracted from `Menumap.upk`: the selected camera
/// rig, the primary Vault Hunter stand-in slot, and all non-template `PlayerStandIn` slots.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuStageLayout {
    pub camera: MenuCameraPose,
    pub primary_stand_in: MenuStandInSlot,
    pub stand_ins: Vec<MenuStandInSlot>,
}

fn deg_to_rotator_units(deg: f64) -> i32 {
    if !deg.is_finite() {
        return 0;
    }
    trunc_i64_wrap_i32(round_half_even(deg * ROTATOR_UNITS_PER_DEGREE))
}

fn stage_prop_vec3_f64(entries: &[PropEntry], name: &str) -> Option<[f64; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|e| e.name == k).map(|e| &e.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(f64::from(*v)),
        _ => None,
    };
    Some([axis("X")?, axis("Y")?, axis("Z")?])
}

fn stage_prop_rotator(entries: &[PropEntry], name: &str) -> Option<Rotator> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|e| e.name == k).map(|e| &e.value) {
        Some(PropValue::Int(v)) => Some(*v),
        _ => None,
    };
    Some(Rotator::new(axis("Pitch")?, axis("Yaw")?, axis("Roll")?))
}

fn stage_prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn stage_prop_float(entries: &[PropEntry], name: &str) -> Option<f32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn stage_prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn extract_camera_fov_deg(pkg: &Package, cam_export_idx: i32, actor_entries: &[PropEntry]) -> f64 {
    let valid_fov = |v: f32| (v.is_finite() && v > 0.0 && v < 180.0).then_some(f64::from(v));

    if let Some(fov) = stage_prop_float(actor_entries, "FOVAngle").and_then(valid_fov) {
        return fov;
    }

    let comp_ref = stage_prop_object(actor_entries, "CameraComponent")
        .filter(|&r| r > 0)
        .or_else(|| {
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            (1..=count).find(|&idx| {
                pkg.object(idx).is_ok_and(|e| {
                    e.outer == cam_export_idx
                        && e.class != 0
                        && pkg
                            .object(e.class)
                            .ok()
                            .is_some_and(|c| c.name.eq_ignore_ascii_case("CameraComponent"))
                })
            })
        });

    if let Some(comp_idx) = comp_ref
        && let Ok(comp_tagged) = props::read_tagged(
            pkg,
            comp_idx,
            PropertyPrefix::Component.bytes(),
            &NoArrayTypes,
        )
        && let Some(fov) = stage_prop_float(&comp_tagged.entries, "FOVAngle")
            .or_else(|| stage_prop_float(&comp_tagged.entries, "FieldOfView"))
            .and_then(valid_fov)
    {
        return fov;
    }

    DEFAULT_MENU_CAMERA_FOV_DEG
}

fn select_menu_camera(
    cameras: &[MenuCameraPose],
    primary: &MenuStandInSlot,
) -> Option<MenuCameraPose> {
    let mut best_facing: Option<(f64, usize)> = None;
    let mut best_any: Option<(f64, usize)> = None;

    for (idx, cam) in cameras.iter().enumerate() {
        if !cam.location.iter().all(|v| v.is_finite()) || !cam.fov_deg.is_finite() {
            continue;
        }
        let dx = primary.location[0] - cam.location[0];
        let dy = primary.location[1] - cam.location[1];
        let dz = primary.location[2] - cam.location[2];
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() {
            continue;
        }

        if best_any.is_none_or(|(best_d2, _)| dist_sq < best_d2) {
            best_any = Some((dist_sq, idx));
        }

        let dist = sqrt_f64(dist_sq);
        if dist > 1e-6 {
            let fwd = rotator_axes(cam.rotation)[0];
            let dot = (fwd[0] * dx + fwd[1] * dy + fwd[2] * dz) / dist;
            if dot.is_finite()
                && dot > MENU_CAMERA_FACING_DOT_MIN
                && best_facing.is_none_or(|(best_d2, _)| dist_sq < best_d2)
            {
                best_facing = Some((dist_sq, idx));
            }
        }
    }

    best_facing
        .or(best_any)
        .map(|(_, idx)| cameras[idx].clone())
}

fn fallback_camera_for_stand_in(primary: &MenuStandInSlot) -> MenuCameraPose {
    let stand_in_fwd = rotator_axes(primary.rotation)[0];
    let cam_loc = [
        primary.location[0] + stand_in_fwd[0] * FALLBACK_MENU_CAMERA_DISTANCE_UU,
        primary.location[1] + stand_in_fwd[1] * FALLBACK_MENU_CAMERA_DISTANCE_UU,
        primary.location[2] + stand_in_fwd[2] * FALLBACK_MENU_CAMERA_DISTANCE_UU,
    ];
    let to_stand_in = [
        (-stand_in_fwd[0]) as f32,
        (-stand_in_fwd[1]) as f32,
        (-stand_in_fwd[2]) as f32,
    ];
    MenuCameraPose {
        name: "FallbackMenuCamera".to_string(),
        location: cam_loc,
        rotation: normalize(direction_to_rotator(to_stand_in)),
        fov_deg: DEFAULT_MENU_CAMERA_FOV_DEG,
    }
}

fn fallback_stand_in_for_camera(cam: &MenuCameraPose) -> MenuStandInSlot {
    let cam_fwd = rotator_axes(cam.rotation)[0];
    let stand_in_loc = [
        cam.location[0] + cam_fwd[0] * FALLBACK_MENU_CAMERA_DISTANCE_UU,
        cam.location[1] + cam_fwd[1] * FALLBACK_MENU_CAMERA_DISTANCE_UU,
        cam.location[2] + cam_fwd[2] * FALLBACK_MENU_CAMERA_DISTANCE_UU,
    ];
    let to_cam = [(-cam_fwd[0]) as f32, (-cam_fwd[1]) as f32, (-cam_fwd[2]) as f32];
    MenuStandInSlot {
        name: "FallbackPlayerStandIn".to_string(),
        is_primary: true,
        location: stand_in_loc,
        rotation: normalize(direction_to_rotator(to_cam)),
    }
}

/// Extracts the Front-End menu stage layout (`WillowGame.PlayerStandIn` slots and
/// `Engine.CameraActor` camera rig) directly from a decoded UE3 map [`Package`] (such as
/// `Menumap.upk`) using documented `PropertyPrefix::PlacedActor = 26` and [`NoArrayTypes`].
///
/// Template exports (`RF_TEMPLATE_MASK` or `Default__` in the export/outer chain) and corrupt
/// actor payloads are skipped cleanly without panicking. Returns `None` when the package contains
/// neither valid `PlayerStandIn` nor valid `CameraActor` exports.
pub fn extract_menu_stage_from_package(pkg: &Package) -> Option<MenuStageLayout> {
    let mut stand_ins: Vec<MenuStandInSlot> = Vec::new();
    let mut cameras: Vec<MenuCameraPose> = Vec::new();

    for (zero_idx, export) in pkg.exports.iter().enumerate() {
        let Ok(export_idx) = i32::try_from(zero_idx + 1) else {
            break;
        };
        if export.class == 0 {
            continue;
        }
        let Ok(path) = pkg.path_of(export_idx) else {
            continue;
        };
        if (export.object_flags & RF_TEMPLATE_MASK) != 0
            || export_outer_template(&pkg.exports, export_idx).unwrap_or(false)
            || path.split('.').any(|seg| seg.starts_with("Default__"))
        {
            continue;
        }

        let Ok(class_obj) = pkg.object(export.class) else {
            continue;
        };
        let is_stand_in = class_obj.name.eq_ignore_ascii_case("PlayerStandIn");
        let is_camera = !is_stand_in && class_obj.name.eq_ignore_ascii_case("CameraActor");
        if !is_stand_in && !is_camera {
            continue;
        }

        let Ok(tagged) = props::read_tagged(
            pkg,
            export_idx,
            PropertyPrefix::PlacedActor.bytes(),
            &NoArrayTypes,
        ) else {
            continue;
        };

        let location = stage_prop_vec3_f64(&tagged.entries, "Location").unwrap_or([0.0; 3]);
        if !location.iter().all(|v| v.is_finite()) {
            continue;
        }
        let rotation = stage_prop_rotator(&tagged.entries, "Rotation").unwrap_or_default();

        if is_stand_in {
            let is_primary = stage_prop_bool(&tagged.entries, "bIsPrimary").unwrap_or(false);
            stand_ins.push(MenuStandInSlot {
                name: export.name.clone(),
                is_primary,
                location,
                rotation,
            });
        } else {
            let fov_deg = extract_camera_fov_deg(pkg, export_idx, &tagged.entries);
            cameras.push(MenuCameraPose {
                name: export.name.clone(),
                location,
                rotation,
                fov_deg,
            });
        }
    }

    if stand_ins.is_empty() && cameras.is_empty() {
        return None;
    }

    if !stand_ins.is_empty() {
        let primary_stand_in = stand_ins
            .iter()
            .find(|slot| slot.is_primary)
            .cloned()
            .unwrap_or_else(|| stand_ins[0].clone());
        let camera = select_menu_camera(&cameras, &primary_stand_in)
            .unwrap_or_else(|| fallback_camera_for_stand_in(&primary_stand_in));
        Some(MenuStageLayout {
            camera,
            primary_stand_in,
            stand_ins,
        })
    } else {
        let camera = cameras[0].clone();
        let primary_stand_in = fallback_stand_in_for_camera(&camera);
        Some(MenuStageLayout {
            camera,
            primary_stand_in,
            stand_ins,
        })
    }
}

impl MenuStageLayout {
    /// Computes the live animated Front-End home-screen camera `(location, rotation, fov_deg)`
    /// from the package-extracted stage layout (`UNVERIFIED` host stand-in; AI-assisted
    /// (Antigravity / Gemini 4 Neon)).
    ///
    /// - [`FrontEndPage::Main`]: uses [`Self::camera`] with gentle breathing sway
    ///   (`±1.5 UU`, `±0.25°`).
    /// - [`FrontEndPage::SelectCharacter`]: shifts ~12% closer toward [`Self::primary_stand_in`]
    ///   and applies a subtle hero-framing yaw orbit driven by `preview.camera_yaw_offset_deg` so
    ///   cycling through all 6 Vault Hunters feels alive.
    /// - [`FrontEndPage::Options`]: subtly widens FOV and pans slightly right so the character
    ///   podium stays visible beside the options menu.
    ///
    /// Non-finite `time_s` values (NaN / ±inf) are sanitized cleanly to `0.0`.
    pub fn camera_for_front_end(
        &self,
        page: FrontEndPage,
        preview: &FrontEndPodiumPreview,
        time_s: f64,
    ) -> ([f64; 3], Rotator, f64) {
        let t = if time_s.is_finite() { time_s } else { 0.0 };
        let sanitize_v3 = |v: [f64; 3]| -> [f64; 3] {
            [
                if v[0].is_finite() { v[0] } else { 0.0 },
                if v[1].is_finite() { v[1] } else { 0.0 },
                if v[2].is_finite() { v[2] } else { 0.0 },
            ]
        };

        let mut base_loc = sanitize_v3(self.camera.location);
        let stand_in_loc = sanitize_v3(self.primary_stand_in.location);
        let base_rot = normalize(self.camera.rotation);
        let mut base_fov = if self.camera.fov_deg.is_finite()
            && self.camera.fov_deg > 1.0
            && self.camera.fov_deg < 179.0
        {
            self.camera.fov_deg
        } else {
            DEFAULT_MENU_CAMERA_FOV_DEG
        };

        // Live `Menumap` Matinee camera calibration (confirmed in running `Borderlands2.exe`
        // 2026-12-13 `bl-sdk` probe): in `Menumap.upk` at rest (pre-Matinee), `CameraActor_2` sits
        // ~114 UU from `PlayerStandIn_2`, whereas live `Menumap` places `CameraActor_2` at
        // `[27269.742, 3572.062, 24280.83]` (`184.4 UU` horizontal from `PlayerStandIn_2`,
        // `Z = stand_in.z + 8.0`, `Pitch = +11.25 deg (2048)`, `Yaw = +112.5 deg (20480)`,
        // `FOVAngle = 90.0 deg` horizontal -> `58.7155 deg` vertical at 16:9).
        let dx = base_loc[0] - stand_in_loc[0];
        let dy = base_loc[1] - stand_in_loc[1];
        let horiz_dist = sqrt_f64(dx * dx + dy * dy);
        if horiz_dist > 1.0 && horiz_dist < 160.0 {
            let pull_x = dx / horiz_dist;
            let pull_y = dy / horiz_dist;
            base_loc = [
                stand_in_loc[0] + pull_x * 184.4,
                stand_in_loc[1] + pull_y * 184.4,
                stand_in_loc[2] + 8.0,
            ];
            base_fov = 90.0;
        }

        let [_cam_fwd, cam_right, cam_up] = rotator_axes(base_rot);

        // Gentle breathing sway (±1.5 UU lateral, ±0.9 UU vertical, ±0.25° yaw, ±0.15° pitch).
        let sway_right = sin_f64(t * 0.55) * 1.5;
        let sway_up = cos_f64(t * 0.80) * 0.9;
        let sway_yaw_deg = sin_f64(t * 0.45) * 0.25;
        let sway_pitch_deg = cos_f64(t * 0.65) * 0.15;

        match page {
            FrontEndPage::Main => {
                let loc = [
                    base_loc[0] + cam_right[0] * sway_right + cam_up[0] * sway_up,
                    base_loc[1] + cam_right[1] * sway_right + cam_up[1] * sway_up,
                    base_loc[2] + cam_right[2] * sway_right + cam_up[2] * sway_up,
                ];
                let rot = normalize(Rotator::new(
                    base_rot.pitch.wrapping_add(deg_to_rotator_units(sway_pitch_deg)),
                    base_rot.yaw.wrapping_add(deg_to_rotator_units(sway_yaw_deg)),
                    base_rot.roll,
                ));
                (loc, rot, base_fov)
            }
            FrontEndPage::SelectCharacter => {
                let raw_yaw = f64::from(preview.camera_yaw_offset_deg);
                let hero_yaw_deg = if raw_yaw.is_finite() {
                    raw_yaw.clamp(-45.0, 45.0) * 0.35
                } else {
                    0.0
                };
                let orbit_rad = hero_yaw_deg * (std::f64::consts::PI / 180.0);
                let (so, co) = (sin_f64(orbit_rad), cos_f64(orbit_rad));

                let scale = 1.0 - 0.12;
                let rx = (base_loc[0] - stand_in_loc[0]) * scale;
                let ry = (base_loc[1] - stand_in_loc[1]) * scale;
                let rz = (base_loc[2] - stand_in_loc[2]) * scale;

                let orbited_x = stand_in_loc[0] + (rx * co - ry * so);
                let orbited_y = stand_in_loc[1] + (rx * so + ry * co);
                let orbited_z = stand_in_loc[2] + rz;

                let hero_rot = normalize(Rotator::new(
                    base_rot.pitch.wrapping_add(deg_to_rotator_units(sway_pitch_deg)),
                    base_rot
                        .yaw
                        .wrapping_add(deg_to_rotator_units(hero_yaw_deg + sway_yaw_deg)),
                    base_rot.roll,
                ));
                let [_hfwd, hright, hup] = rotator_axes(hero_rot);
                let loc = [
                    orbited_x + hright[0] * (sway_right * 0.75) + hup[0] * (sway_up * 0.75),
                    orbited_y + hright[1] * (sway_right * 0.75) + hup[1] * (sway_up * 0.75),
                    orbited_z + hright[2] * (sway_right * 0.75) + hup[2] * (sway_up * 0.75),
                ];
                let fov = (base_fov - 2.0).clamp(25.0, 120.0);
                (loc, hero_rot, fov)
            }
            FrontEndPage::Options
            | FrontEndPage::NetworkOptions
            | FrontEndPage::Extras
            | FrontEndPage::Mods => {
                let right_shift_uu = 10.0 + sway_right;
                let loc = [
                    base_loc[0] + cam_right[0] * right_shift_uu + cam_up[0] * sway_up,
                    base_loc[1] + cam_right[1] * right_shift_uu + cam_up[1] * sway_up,
                    base_loc[2] + cam_right[2] * right_shift_uu + cam_up[2] * sway_up,
                ];
                let rot = normalize(Rotator::new(
                    base_rot.pitch.wrapping_add(deg_to_rotator_units(sway_pitch_deg)),
                    base_rot
                        .yaw
                        .wrapping_add(deg_to_rotator_units(2.5 + sway_yaw_deg)),
                    base_rot.roll,
                ));
                let fov = (base_fov + 4.0).clamp(25.0, 120.0);
                (loc, rot, fov)
            }
        }
    }

    /// Returns the world-space location of [`Self::primary_stand_in`] for placing the 3rd-person
    /// Vault Hunter mesh cleanly on the podium.
    pub fn primary_podium_feet_location(&self) -> [f64; 3] {
        self.primary_stand_in.location
    }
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
/// `TitleMenusClik.swf` `DefineEditText` id 168 (`$WillowBody`, `size="18"`, `color="#A4E8F3"`,
/// `align="left"`) and 2026-12-12 real-game Pause capture (`03_real_pause_menu.png`).
///
/// AI-assisted (Antigravity / Gemini 4 Neon), Lane UI-PARITY-B.
pub fn format_pause_header_html(_map_label: &str) -> String {
    format!(
        "<p align=\"left\"><font face=\"{MENU_HEADER_FONT}\" size=\"{MENU_HEADER_SIZE}\" color=\"{MENU_HEADER_COLOR}\">PAUSE</font></p>"
    )
}

/// Formats the Front-End Title Menu heading (`"MAIN MENU"`, `"SELECT CHARACTER"`, or `"OPTIONS"`)
/// for `menu.inner.menuHeader.menuHeaderText`, matching `TitleMenusClik.swf` `DefineEditText` id
/// 168 (`$WillowBody`, `size="18"`, `color="#A4E8F3"`, `align="left"`) and `00b_menu.png`.
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `FrontendGFxMovie`):
/// `"MAIN MENU"`. AI-assisted (Antigravity / Gemini 4 Neon), Lane UI-PARITY-B.
pub fn format_front_end_header_html(page: FrontEndPage) -> String {
    format!(
        "<p align=\"left\"><font face=\"{MENU_HEADER_FONT}\" size=\"{MENU_HEADER_SIZE}\" color=\"{MENU_HEADER_COLOR}\">{}</font></p>",
        escape_flash_html(page.header_title()),
    )
}

/// Normalizes a caller-supplied `PlayerInfoClip` class-icon movie path (`"UI_CharacterIcons/SirenIcon.swf"`,
/// `"/ package/UI_CharacterIcons/SirenIcon"`, or `"../ui_charactericons/sirenicon.swf"`) into a
/// lowercase relative URL from `ui_front_end_titlemenusclik/` for Ruffle's `NullNavigatorBackend`
/// (preserving `"default"` and empty strings verbatim; AI-assisted (Antigravity / Gemini 4 Neon),
/// Lane UI-PARITY-B; `UNVERIFIED` live).
pub fn normalize_class_icon_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.eq_ignore_ascii_case("default") {
        return "default".to_string();
    }
    if trimmed.contains(':')
        || trimmed.contains('\0')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return String::new();
    }
    const BASE_MOVIE: &str = "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf";
    let resolved = if trimmed.starts_with("../") || trimmed.starts_with("..\\") {
        crate::ui::resolve_virtual_asset_path(BASE_MOVIE, trimmed)
    } else {
        crate::ui::normalize_virtual_asset_key(trimmed)
    };
    let Ok(mut key) = resolved else {
        return String::new();
    };
    if !key.ends_with(".swf") {
        key.push_str(".swf");
    }
    crate::ui::VirtualAssetTable::relative_url_from(BASE_MOVIE, &key)
}

/// Infers a Vault Hunter `PlayerInfoClip` class-icon SWF URL from a player/character display label
/// when `PauseMenuState::class_icon` is `None`, defaulting cleanly to Maya (`SirenIcon`) for the
/// vertical slice (AI-assisted (Antigravity / Gemini 4 Neon), Lane UI-PARITY-B; `UNVERIFIED`).
pub fn infer_class_icon_url_from_name(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.contains("axton") || lower.contains("commando") || lower.contains("soldier") {
        VaultHunterClass::Commando.player_list_class_icon_url()
    } else if lower.contains("salvador") || lower.contains("gunzerker") || lower.contains("merc") {
        VaultHunterClass::Gunzerker.player_list_class_icon_url()
    } else if lower.contains("zer0") || lower.contains("zero") || lower.contains("assassin") {
        VaultHunterClass::Assassin.player_list_class_icon_url()
    } else if lower.contains("gaige") || lower.contains("mechro") {
        VaultHunterClass::Mechromancer.player_list_class_icon_url()
    } else if lower.contains("krieg") || lower.contains("psycho") {
        VaultHunterClass::Psycho.player_list_class_icon_url()
    } else {
        VaultHunterClass::Siren.player_list_class_icon_url()
    }
}

/// Formats the right-aligned 2-line `#A4E8F3` `SIZE="15"` footer tooltip HTML for
/// `menu.inner.tooltips` in Front-End Title Menu mode.
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `FrontendGFxMovie`):
/// line 1 `"[Enter] Select    [Escape] Back"`, line 2 `"[C] Select Character    [N] Network Mode"`.
pub fn format_front_end_tooltip_html(status_hint: Option<&str>) -> String {
    let line1 = "[Enter] Select    [Escape] Back";
    let line2 = status_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("[C] Select Character    [N] Network Mode    [M] Mods");
    format!(
        "<p align=\"right\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}\n{}</font></p>",
        escape_flash_html(line1),
        escape_flash_html(line2),
    )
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

/// Formats a `menu.inner.playerList` player-plate gamertag (`clipEntryN.playerInfo.gamertag`)
/// with the exported `"$WillowBody"` font (`DefineFont3` id 65, 293 full glyphs) so Ruffle 0.7.1
/// does not resolve plain `"WillowBody"` to `TitleMenusClik.swf`'s 11-glyph local subset
/// (`DefineFont3` id 6, `" STaelmptx"`).
///
/// Matches `TitleMenusClik.swf` `DefineEditText` id 122 (`ALIGN="LEFT"`, `SIZE="15"`,
/// `COLOR="#DBF3F6"`; Ruffle font-export disambiguation is `UNVERIFIED` in the running game;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn format_player_list_gamertag_html(text: &str) -> String {
    format!(
        "<p align=\"left\"><font face=\"$WillowBody\" size=\"15\" color=\"#DBF3F6\">{}</font></p>",
        escape_flash_html(text),
    )
}

/// Formats a `menu.inner.playerList` message prompt row (`clipEntryN.messagePrompt.inner.dispText`)
/// with the exported `"$WillowBody"` font (`DefineFont3` id 65, 293 full glyphs) so Ruffle 0.7.1
/// does not resolve plain `"WillowBody"` to `TitleMenusClik.swf`'s 11-glyph local subset
/// (`DefineFont3` id 6, `" STaelmptx"`).
///
/// Matches `TitleMenusClik.swf` `DefineEditText` id 145 (`ALIGN="CENTER"`, `SIZE="15"`,
/// `COLOR="#FFFFFF"`; Ruffle font-export disambiguation is `UNVERIFIED` in the running game;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn format_player_list_prompt_html(text: &str) -> String {
    format!(
        "<p align=\"center\"><font face=\"$WillowBody\" size=\"15\" color=\"#FFFFFF\">{}</font></p>",
        escape_flash_html(text),
    )
}

/// Formats the top-right lobby header line in `menu.inner.playerList` for Front-End mode.
///
/// Matches live `00b_menu.png` / `00_menu_after_enter2.png`: on the Main Menu, displays the active
/// mission name (`state.active_mission_name`, falling back cleanly to `"Windshear Waste"` when a
/// save exists or `"Borderlands 2"` otherwise) instead of `"Maya - Siren"`. On
/// [`FrontEndPage::SelectCharacter`], displays `"<DisplayName> - <ClassTitle>"` so cycling all 6
/// Vault Hunters updates the lobby header immediately.
pub fn format_front_end_lobby_header(state: &FrontEndMenuState) -> String {
    let preview = state.podium_preview();
    let class_banner = format!("{} - {}", preview.display_name, preview.class_title);
    if matches!(state.page, FrontEndPage::SelectCharacter) {
        return class_banner;
    }
    let mission = state.active_mission_name.trim();
    if !mission.is_empty() {
        return mission.to_string();
    }
    if state.has_saved_session {
        "Windshear Waste".to_string()
    } else {
        "Borderlands 2".to_string()
    }
}

/// Default character width limit per line for wrapped bottom-left MOTD body text
/// (`menu.inner.messageOfTheDay.inner.motdBody`; fits inside the left 45% tilted column at
/// `$WillowBody` size `13`; **UNVERIFIED** host UI layout constant).
pub const FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE: usize = 44;

/// Maximum wrapped line count for bottom-left MOTD body text so it never overflows downward into
/// the bottom-left logo / version footer band (**UNVERIFIED** host UI layout constant).
pub const FRONT_END_MOTD_BODY_MAX_LINES: usize = 3;

/// Formats the bottom-left Message of the Day header HTML (`menu.inner.messageOfTheDay.inner.motdHeader`)
/// in exported `$WillowBody` gold (`#FFCC00`).
pub fn format_motd_header_html(header: &str) -> String {
    let text = header.trim();
    let shown = if text.is_empty() {
        "OpenWillow Engine"
    } else {
        text
    };
    format!(
        "<p align=\"left\"><font face=\"$WillowBody\" size=\"16\" color=\"#FFCC00\">{}</font></p>",
        escape_flash_html(shown),
    )
}

/// Word-wraps and line-clamps bottom-left MOTD body text into at most `max_lines` lines of at most
/// `max_chars_per_line` Unicode scalar values so `motdBody` stays inside its left-column safe box
/// (**UNVERIFIED** host UI layout helper).
pub fn wrap_and_clamp_motd_body(body: &str, max_chars_per_line: usize, max_lines: usize) -> String {
    let trimmed = body.trim();
    let source = if trimmed.is_empty() {
        "Press [N] for Network Mode or [C] to select a character."
    } else {
        trimmed
    };
    if max_chars_per_line == 0 || max_lines == 0 {
        return String::new();
    }

    let mut lines: Vec<String> = Vec::new();
    let mut truncated = false;

    'outer: for raw_line in source.lines() {
        let mut current = String::new();
        let mut current_len = 0usize;
        let words: Vec<&str> = raw_line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        for word in words {
            let word_len = word.chars().count();
            if current_len == 0 {
                if word_len <= max_chars_per_line {
                    current.push_str(word);
                    current_len = word_len;
                } else {
                    for ch in word.chars() {
                        if current_len >= max_chars_per_line {
                            if lines.len() + 1 >= max_lines {
                                lines.push(current);
                                truncated = true;
                                break 'outer;
                            }
                            lines.push(current);
                            current = String::new();
                            current_len = 0;
                        }
                        current.push(ch);
                        current_len += 1;
                    }
                }
            } else if current_len + 1 + word_len <= max_chars_per_line {
                current.push(' ');
                current.push_str(word);
                current_len += 1 + word_len;
            } else {
                if lines.len() + 1 >= max_lines {
                    lines.push(current);
                    truncated = true;
                    break 'outer;
                }
                lines.push(current);
                current = String::new();
                current_len = 0;
                if word_len <= max_chars_per_line {
                    current.push_str(word);
                    current_len = word_len;
                } else {
                    for ch in word.chars() {
                        if current_len >= max_chars_per_line {
                            if lines.len() + 1 >= max_lines {
                                lines.push(current);
                                truncated = true;
                                break 'outer;
                            }
                            lines.push(current);
                            current = String::new();
                            current_len = 0;
                        }
                        current.push(ch);
                        current_len += 1;
                    }
                }
            }
        }
        if current_len > 0 {
            if lines.len() >= max_lines {
                truncated = true;
                break;
            }
            lines.push(current);
        }
    }

    if truncated {
        if let Some(last) = lines.last_mut() {
            let keep = max_chars_per_line.saturating_sub(3);
            let mut clipped: String = last.chars().take(keep).collect();
            clipped.push_str("...");
            *last = clipped;
        }
    }

    lines.join("\n")
}

/// Formats the bottom-left Message of the Day body HTML (`menu.inner.messageOfTheDay.inner.motdBody`)
/// in exported `$WillowBody` pale cyan (`#E2F6FF`), wrapped and clamped inside the safe column
/// box (`FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE` x `FRONT_END_MOTD_BODY_MAX_LINES`;
/// **UNVERIFIED** host UI layout calibration).
pub fn format_motd_body_html(body: &str) -> String {
    let wrapped = wrap_and_clamp_motd_body(
        body,
        FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE,
        FRONT_END_MOTD_BODY_MAX_LINES,
    );
    let escaped_lines: Vec<String> = wrapped.lines().map(escape_flash_html).collect();
    let html_body = escaped_lines.join("<br/>");
    format!(
        "<p align=\"left\"><font face=\"$WillowBody\" size=\"13\" color=\"#E2F6FF\">{html_body}</font></p>",
    )
}

/// Pixel alpha & visibility summary for a rendered `RGBA8` Scaleform UI frame
/// (`UNVERIFIED` host diagnostic helper).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrontEndFrameAlphaStats {
    pub total_pixels: usize,
    pub transparent_pixels: usize,
    pub opaque_pixels: usize,
    pub visible_color_pixels: usize,
}

impl FrontEndFrameAlphaStats {
    /// Fraction of pixels with `alpha == 0` in `[0.0, 1.0]` (`0.0` when empty).
    pub fn transparent_ratio(&self) -> f64 {
        if self.total_pixels == 0 {
            0.0
        } else {
            self.transparent_pixels as f64 / self.total_pixels as f64
        }
    }

    /// Percentage of pixels with `alpha == 0` in `[0.0, 100.0]`.
    pub fn transparent_percent(&self) -> f64 {
        self.transparent_ratio() * 100.0
    }
}

/// Computes [`FrontEndFrameAlphaStats`] from a tightly packed `RGBA8` pixel buffer.
pub fn analyze_front_end_rgba_alpha(rgba: &[u8]) -> FrontEndFrameAlphaStats {
    let mut stats = FrontEndFrameAlphaStats::default();
    for px in rgba.chunks_exact(4) {
        stats.total_pixels += 1;
        let a = px[3];
        if a == 0 {
            stats.transparent_pixels += 1;
        } else {
            if a == u8::MAX {
                stats.opaque_pixels += 1;
            }
            if px[0] > 80 || px[1] > 80 || px[2] > 80 {
                stats.visible_color_pixels += 1;
            }
        }
    }
    stats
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
    let class_icon = match state.class_icon.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => normalize_class_icon_url(raw),
        _ => infer_class_icon_url_from_name(&player_name).to_string(),
    };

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

fn hash_front_end_state(state: &FrontEndMenuState) -> u64 {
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
    mix(
        &mut h,
        &[match state.page {
            FrontEndPage::Main => 1,
            FrontEndPage::SelectCharacter => 2,
            FrontEndPage::Options => 3,
            FrontEndPage::NetworkOptions => 4,
            FrontEndPage::Extras => 5,
            FrontEndPage::Mods => 6,
        }],
    );
    mix(&mut h, &(state.selected_index as u64).to_le_bytes());
    mix(
        &mut h,
        &[match state.selected_class {
            VaultHunterClass::Siren => 1,
            VaultHunterClass::Commando => 2,
            VaultHunterClass::Gunzerker => 3,
            VaultHunterClass::Assassin => 4,
            VaultHunterClass::Mechromancer => 5,
            VaultHunterClass::Psycho => 6,
        }],
    );
    mix(&mut h, &[u8::from(state.has_saved_session)]);
    mix(&mut h, &state.saved_slot_id.to_le_bytes());
    mix(&mut h, state.saved_character_summary.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, &[u8::from(state.fast_warp_respawn)]);
    mix_opt(&mut h, state.status_hint.as_deref());
    mix(&mut h, &[u8::from(state.new_game_select)]);
    mix(
        &mut h,
        &[match state.network_mode {
            PauseNetworkMode::Offline => 1,
            PauseNetworkMode::FriendsOnly => 2,
            PauseNetworkMode::InviteOnly => 3,
            PauseNetworkMode::Lan => 4,
            PauseNetworkMode::Public => 5,
        }],
    );
    mix(&mut h, state.active_mission_name.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, &(state.loaded_mods_count as u64).to_le_bytes());
    mix(&mut h, state.motd_header.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, state.motd_body.as_bytes());
    mix(&mut h, &[0xff]);
    for (k, v) in &state.localized_labels {
        mix(&mut h, &[k.index() as u8]);
        mix(&mut h, v.as_bytes());
        mix(&mut h, &[0xff]);
    }
    h
}

fn fnv_mix(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn hash_host_user_options(h: &mut u64, opts: &HostUserOptions) {
    let s = opts.sanitized();
    fnv_mix(h, &s.fov_deg.to_bits().to_le_bytes());
    fnv_mix(h, &s.mouse_sensitivity.to_bits().to_le_bytes());
    fnv_mix(
        h,
        &[
            u8::from(s.invert_y),
            u8::from(s.toggle_crouch),
            u8::from(s.toggle_ads),
            u8::from(s.borderless_fullscreen),
            u8::from(s.vsync),
            u8::from(s.subtitles_enabled),
            u8::from(s.damage_numbers_enabled),
            u8::from(s.auto_pickup_enabled),
            u8::from(s.fast_warp_respawn),
            u8::from(s.skip_intro_movies),
            u8::from(s.ssao_enabled),
            u8::from(s.bloom_enabled),
            u8::from(s.dof_enabled),
            u8::from(s.light_shafts_enabled),
            u8::from(s.ink_outlines_enabled),
            u8::from(s.hud_3d_wrap),
        ],
    );
    fnv_mix(h, &s.master_volume.to_bits().to_le_bytes());
    fnv_mix(h, &s.sfx_volume.to_bits().to_le_bytes());
    fnv_mix(h, &s.music_volume.to_bits().to_le_bytes());
    fnv_mix(h, &s.voice_volume.to_bits().to_le_bytes());
    fnv_mix(h, &s.fps_cap.config_value().to_le_bytes());
    fnv_mix(h, &s.render_scale_pct.to_le_bytes());
    fnv_mix(h, s.shadow_quality.config_token().as_bytes());
    fnv_mix(h, s.dynamic_lights_budget.config_token().as_bytes());
    fnv_mix(h, s.gpu_fast_mode.config_token().as_bytes());
    fnv_mix(h, s.fps_overlay.config_token().as_bytes());
}

fn hash_options_menu_state(h: &mut u64, menu: &OptionsMenuState) {
    fnv_mix(
        h,
        &[match menu.category {
            OptionsCategory::Gameplay => 1,
            OptionsCategory::Video => 2,
            OptionsCategory::Audio => 3,
            OptionsCategory::KeyboardMouse => 4,
            OptionsCategory::PortEngine => 5,
        }],
    );
    fnv_mix(h, &(menu.selected as u64).to_le_bytes());
    hash_host_user_options(h, &menu.options);
}

/// Computes a stable FNV-1a hash of an [`OptionsMenuState`] (category, selection, and all live
/// [`HostUserOptions`] fields) for UI diff-invalidation (**UNVERIFIED**).
pub fn options_menu_state_hash(menu: &OptionsMenuState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    hash_options_menu_state(&mut h, menu);
    h
}

fn hash_quit_confirm(h: &mut u64, confirm: &PauseSaveQuitConfirm) {
    fnv_mix(h, &[u8::from(confirm.open)]);
    fnv_mix(
        h,
        &[match confirm.choice {
            PauseConfirmChoice::Cancel => 0,
            PauseConfirmChoice::Confirm => 1,
        }],
    );
    fnv_mix(h, confirm.map_label.as_bytes());
    fnv_mix(h, &[0xff]);
    fnv_mix(h, confirm.character_name.as_bytes());
    fnv_mix(h, &[0xff]);
    fnv_mix(h, &confirm.character_level.to_le_bytes());
    fnv_mix(
        h,
        &[match confirm.save_status {
            PauseSaveStatus::SavedAtCheckpoint => 1,
            PauseSaveStatus::UnsavedProgress => 2,
            PauseSaveStatus::SavingDisabled => 3,
        }],
    );
}

fn hash_pause_movie_state(state: &PauseMovieState) -> u64 {
    let mut h = hash_pause_state(&state.pause);
    fnv_mix(
        &mut h,
        &[match state.page {
            PauseMoviePage::Root => 1,
            PauseMoviePage::Options => 2,
            PauseMoviePage::QuitConfirm => 3,
        }],
    );
    fnv_mix(
        &mut h,
        &[match state.quit_target {
            PauseQuitTarget::SaveAndQuitToTitle => 1,
            PauseQuitTarget::QuitToTitle => 2,
            PauseQuitTarget::QuitToDesktop => 3,
        }],
    );
    fnv_mix(
        &mut h,
        &[match state.network_mode {
            PauseNetworkMode::Offline => 1,
            PauseNetworkMode::FriendsOnly => 2,
            PauseNetworkMode::InviteOnly => 3,
            PauseNetworkMode::Lan => 4,
            PauseNetworkMode::Public => 5,
        }],
    );
    fnv_mix(
        &mut h,
        &[match state.save_status {
            PauseSaveStatus::SavedAtCheckpoint => 1,
            PauseSaveStatus::UnsavedProgress => 2,
            PauseSaveStatus::SavingDisabled => 3,
        }],
    );
    hash_options_menu_state(&mut h, &state.options_menu);
    hash_quit_confirm(&mut h, &state.quit_confirm);
    h
}

fn hash_str_slice(parts: &[&str], nums: &[u64]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in parts {
        fnv_mix(&mut h, s.as_bytes());
        fnv_mix(&mut h, &[0xff]);
    }
    for n in nums {
        fnv_mix(&mut h, &n.to_le_bytes());
    }
    h
}

fn fallback_row_rect(idx: usize, count: usize) -> [f32; 4] {
    if count <= 9 {
        let y0 = FALLBACK_LIST_Y0 + (idx as f32) * FALLBACK_LIST_ROW_PITCH;
        [
            FALLBACK_LIST_X0,
            y0,
            FALLBACK_LIST_X1,
            y0 + FALLBACK_LIST_ROW_HEIGHT,
        ]
    } else {
        let start_y = 120.0_f32;
        let avail_h = (PAUSE_STAGE_HEIGHT as f32) - start_y - 40.0;
        let pitch = (avail_h / (count as f32)).clamp(20.0, FALLBACK_LIST_ROW_PITCH);
        let height = (pitch * 0.85).max(16.0);
        let y0 = start_y + (idx as f32) * pitch;
        [FALLBACK_LIST_X0, y0, FALLBACK_LIST_X1, y0 + height]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleMenuMode {
    Pause,
    FrontEnd,
    PauseInteractive,
    FrontEndInteractive,
}

// ------------------------------------------------------------------------------------------------ Bl2PauseMovieDriver

/// Backwards-compatible alias for [`Bl2PauseMovieDriver`].
pub type Bl2PauseDriver = Bl2PauseMovieDriver;

/// Backwards-compatible Front-End Title Menu driver alias for [`Bl2PauseMovieDriver`].
pub type Bl2FrontEndMovieDriver = Bl2PauseMovieDriver;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct OptionalClipFlags {
    has_lobby_deco: bool,
    has_pause_deco: bool,
    has_lobby_logo: bool,
    has_pl_more_up: bool,
    has_pl_more_down: bool,
}

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native
/// `UI_FrontEnd_TitleMenusClik.TitleMenusClik` Pause Menu and Front-End Title Menu running inside
/// [`RuffleMoviePlayer`].
pub struct Bl2PauseMovieDriver {
    movie: MovieHandle,
    booted: bool,
    boot_report: PauseBootReport,
    optional_clips: OptionalClipFlags,
    header_tilt: Menu3dTilt,
    header_split_y_ratio: f32,
    tilt: Menu3dTilt,
    active_mode: Option<TitleMenuMode>,
    last_entries: Vec<PauseMenuEntry>,
    last_front_end_items: Vec<(String, bool)>,
    last_interactive_items: Vec<(String, bool)>,
    entry_hit_rects: Vec<[f32; 4]>,
    raw_entry_hit_rects: Vec<[f32; 4]>,
    last_state_hash: Option<u64>,
    last_front_end_hash: Option<u64>,
    last_interactive_hash: Option<u64>,
    cached_menu_visible: Option<bool>,
    cached_deco_visible: Option<(bool, bool)>,
    cached_lobby_transparent: bool,
    cached_motd_hidden: bool,
    cached_motd_hash: Option<u64>,
    cached_header_html: Option<String>,
    cached_tooltip_html: Option<String>,
    cached_player_list_hash: Option<u64>,
    cached_selected_index: Option<usize>,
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
            optional_clips: OptionalClipFlags::default(),
            header_tilt: Menu3dTilt::from_movie_pose(
                DEFAULT_HEADER_Y_ROTATION_DEG,
                96.5,
                72.3,
            ),
            header_split_y_ratio: DEFAULT_HEADER_SPLIT_Y_RATIO,
            tilt: Menu3dTilt::from_movie_pose(
                DEFAULT_PAUSE_Y_ROTATION_DEG,
                PAUSE_STAGE_WIDTH * 0.5,
                PAUSE_STAGE_HEIGHT * 0.5,
            ),
            active_mode: None,
            last_entries: Vec::new(),
            last_front_end_items: Vec::new(),
            last_interactive_items: Vec::new(),
            entry_hit_rects: Vec::new(),
            raw_entry_hit_rects: Vec::new(),
            last_state_hash: None,
            last_front_end_hash: None,
            last_interactive_hash: None,
            cached_menu_visible: None,
            cached_deco_visible: None,
            cached_lobby_transparent: false,
            cached_motd_hidden: false,
            cached_motd_hash: None,
            cached_header_html: None,
            cached_tooltip_html: None,
            cached_player_list_hash: None,
            cached_selected_index: None,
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

    /// Current stage-space 3D tilt for `menu.inner.menuHeader` (`4.0°`, live-confirmed).
    pub const fn header_tilt(&self) -> Menu3dTilt {
        self.header_tilt
    }

    /// Normalized stage-Y split separating `menu.inner.menuHeader` (`4.0°`) from
    /// `menu.inner.list` (`15.0°`).
    pub const fn header_split_y_ratio(&self) -> f32 {
        self.header_split_y_ratio
    }

    /// Current stage-space 3D tilt (`menu.inner.list._yrotation`, `15.0°`).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// True when the loaded `TitleMenusClik.swf` exposes `menu.pauseMenuDeco` (used by
    /// `PlayUiLayer` to composite the dark pause backdrop flat behind the 3D-tilted menu column).
    pub const fn has_pause_deco(&self) -> bool {
        self.optional_clips.has_pause_deco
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
        let has_lobby_deco = has_menu && self.clip_exists(player, "menu.lobbyMenuDeco")?;
        let has_pause_deco = has_menu && self.clip_exists(player, "menu.pauseMenuDeco")?;
        let has_lobby_logo =
            has_lobby_deco && self.clip_exists(player, "menu.lobbyMenuDeco.logo")?;
        let has_pl_more_up =
            has_player_list && self.clip_exists(player, "menu.inner.playerList.moreUp")?;
        let has_pl_more_down =
            has_player_list && self.clip_exists(player, "menu.inner.playerList.moreDown")?;

        if has_menu {
            let _ = self.invoke_raw(
                player,
                "menu.SetDecoVisible",
                &[AsValue::Bool(false), AsValue::Bool(true)],
            );
            if has_lobby_deco {
                let _ = self.set_bool(player, "menu.lobbyMenuDeco._visible", false);
            }
            if has_pause_deco {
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
        self.optional_clips = OptionalClipFlags {
            has_lobby_deco,
            has_pause_deco,
            has_lobby_logo,
            has_pl_more_up,
            has_pl_more_down,
        };
        self.cached_deco_visible = has_menu.then_some((false, true));
        self.cached_motd_hidden = has_motd;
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
    /// skipped via diff-caching (issuing **0 AVM1 calls** once settled or closed).
    pub fn sync_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMenuState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.boot(player)?;
        }

        let mode_switched = self.active_mode != Some(TitleMenuMode::Pause);
        if mode_switched {
            self.invalidate_mode_caches();
        }

        let state_hash = hash_pause_state(state);
        let state_changed = mode_switched || self.last_state_hash != Some(state_hash);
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
                let early_settle =
                    self.settle_frames_remaining >= PAUSE_SETTLE_FRAMES.saturating_sub(2);
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if early_settle && state.open && !state.entries.is_empty() {
                    let clamped = state.selected.min(state.entries.len() - 1);
                    self.ensure_selected_renderer_focused(player, clamped);
                }
                if self.settle_frames_remaining == 0 {
                    self.finish_intro_tweens(player);
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets(player, state)?;
                }
            }
            return Ok(false);
        }

        let layout_changed = self.sync_state_inner(player, state)?;
        self.active_mode = Some(TitleMenuMode::Pause);
        self.last_state_hash = Some(state_hash);
        if !state.open {
            self.entry_hit_rects.clear();
            self.settle_frames_remaining = 0;
            return Ok(true);
        }
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        if layout_changed || self.entry_hit_rects.len() != state.entries.len() {
            self.finish_intro_tweens(player);
            self.update_3d_tilt(player)?;
            self.refresh_hit_targets(player, state)?;
        }
        Ok(true)
    }

    /// Diff-pushes `state` into the booted `TitleMenusClik` movie in Lobby / Front-End Title Menu
    /// mode (`SetDecoVisible(false, false)`; `UNVERIFIED` host stand-in).
    ///
    /// Switching between [`Self::sync_front_end`] and [`Self::sync_state`] cleanly invalidates
    /// cached state hashes, list items, and deco flags so neither mode leaves stale state.
    pub fn sync_front_end(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FrontEndMenuState,
    ) -> Result<(), MovieError> {
        if !self.booted {
            self.boot(player)?;
        }

        let mode_switched = self.active_mode != Some(TitleMenuMode::FrontEnd);
        if mode_switched {
            self.invalidate_mode_caches();
        }

        let state_hash = hash_front_end_state(state);
        let state_changed = mode_switched || self.last_front_end_hash != Some(state_hash);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(());
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        if !state_changed {
            if frame_advanced {
                let early_settle =
                    self.settle_frames_remaining >= PAUSE_SETTLE_FRAMES.saturating_sub(2);
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if early_settle && state.open && !self.last_front_end_items.is_empty() {
                    let clamped = state
                        .selected_index
                        .min(self.last_front_end_items.len() - 1);
                    self.ensure_selected_renderer_focused(player, clamped);
                }
                if self.settle_frames_remaining == 0 {
                    self.finish_intro_tweens(player);
                    if self.boot_report.has_player_list && state.open {
                        let _ = self.invoke_raw(
                            player,
                            "menu.inner.playerList.setConnectionQuality",
                            &[AsValue::String(FRONT_END_CONNECTION_QUALITY_GREAT.to_string())],
                        );
                    }
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets_for_count(player, state.open, state.entry_count())?;
                }
            }
            return Ok(());
        }

        let layout_changed = self.sync_front_end_inner(player, state)?;
        self.active_mode = Some(TitleMenuMode::FrontEnd);
        self.last_front_end_hash = Some(state_hash);
        if !state.open {
            self.entry_hit_rects.clear();
            self.settle_frames_remaining = 0;
            return Ok(());
        }
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        if layout_changed || self.entry_hit_rects.len() != state.entry_count() {
            self.finish_intro_tweens(player);
            self.update_3d_tilt(player)?;
            self.refresh_hit_targets_for_count(player, state.open, state.entry_count())?;
        }
        Ok(())
    }

    fn invalidate_mode_caches(&mut self) {
        self.last_state_hash = None;
        self.last_front_end_hash = None;
        self.last_interactive_hash = None;
        self.last_entries.clear();
        self.last_front_end_items.clear();
        self.last_interactive_items.clear();
        self.cached_menu_visible = None;
        self.cached_deco_visible = None;
        self.cached_lobby_transparent = false;
        self.cached_motd_hidden = false;
        self.cached_motd_hash = None;
        self.cached_header_html = None;
        self.cached_tooltip_html = None;
        self.cached_player_list_hash = None;
        self.cached_selected_index = None;
    }

    /// Diff-pushes an interactive [`PauseMovieState`] (`Root`, `Options` across `Gameplay` /
    /// `Video` / `Audio` / `Keyboard / Mouse`, or two-choice `QuitConfirm` modal) into the booted
    /// `TitleMenusClik` movie (`UNVERIFIED` host stand-in; AI-assisted (Antigravity / Gemini 4 Neon),
    /// Lanes WD-2 & P5-04).
    ///
    /// Returns `Ok(true)` when state changed and was pushed into AVM1, or `Ok(false)` when skipped
    /// via diff-caching (**0 AVM1 calls** once settled or closed).
    pub fn sync_pause_movie(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMovieState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.boot(player)?;
        }

        let mode_switched = self.active_mode != Some(TitleMenuMode::PauseInteractive);
        if mode_switched {
            self.invalidate_mode_caches();
        }

        let state_hash = hash_pause_movie_state(state);
        let state_changed = mode_switched || self.last_interactive_hash != Some(state_hash);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(false);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        let count = state.visible_row_count();
        if !state_changed {
            if frame_advanced {
                let early_settle =
                    self.settle_frames_remaining >= PAUSE_SETTLE_FRAMES.saturating_sub(2);
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if early_settle && state.pause.open && count > 0 {
                    self.ensure_selected_renderer_focused(player, state.selected_row_index());
                }
                if self.settle_frames_remaining == 0 {
                    self.finish_intro_tweens(player);
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets_for_count(player, state.pause.open, count)?;
                }
            }
            return Ok(false);
        }

        let layout_changed = self.sync_pause_movie_inner(player, state)?;
        self.active_mode = Some(TitleMenuMode::PauseInteractive);
        self.last_interactive_hash = Some(state_hash);
        if !state.pause.open {
            self.entry_hit_rects.clear();
            self.settle_frames_remaining = 0;
            return Ok(true);
        }
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        if layout_changed || self.entry_hit_rects.len() != count {
            self.finish_intro_tweens(player);
            self.update_3d_tilt(player)?;
            self.refresh_hit_targets_for_count(player, state.pause.open, count)?;
        }
        Ok(true)
    }

    /// Diff-pushes a Front-End Title Menu state augmented with the full multi-category
    /// [`OptionsMenuState`] (when `fe.page == FrontEndPage::Options`) and optional two-choice
    /// [`PauseSaveQuitConfirm`] modal (`UNVERIFIED` host stand-in; Lane WD-2).
    ///
    /// When neither `quit_confirm` is open nor `fe.page == FrontEndPage::Options`, delegates cleanly
    /// to [`Self::sync_front_end`].
    pub fn sync_front_end_with_options(
        &mut self,
        player: &mut RuffleMoviePlayer,
        fe: &FrontEndMenuState,
        options_menu: &OptionsMenuState,
        quit_confirm: Option<&PauseSaveQuitConfirm>,
    ) -> Result<bool, MovieError> {
        let confirm_open = quit_confirm.is_some_and(|c| c.open);
        if !confirm_open && fe.page != FrontEndPage::Options {
            let before = self.avm_calls_total;
            self.sync_front_end(player, fe)?;
            return Ok(self.avm_calls_total != before);
        }

        if !self.booted {
            self.boot(player)?;
        }

        let mode_switched = self.active_mode != Some(TitleMenuMode::FrontEndInteractive);
        if mode_switched {
            self.invalidate_mode_caches();
        }

        let mut h = hash_front_end_state(fe);
        hash_options_menu_state(&mut h, options_menu);
        if let Some(c) = quit_confirm {
            fnv_mix(&mut h, &[1]);
            hash_quit_confirm(&mut h, c);
        } else {
            fnv_mix(&mut h, &[0]);
        }

        let state_changed = mode_switched || self.last_interactive_hash != Some(h);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(false);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        let (count, selected_idx) = if let Some(c) = quit_confirm.filter(|c| c.open) {
            (2usize, c.selected_row_index())
        } else {
            (
                options_menu.row_count(),
                options_menu
                    .selected
                    .min(options_menu.row_count().saturating_sub(1)),
            )
        };

        if !state_changed {
            if frame_advanced {
                let early_settle =
                    self.settle_frames_remaining >= PAUSE_SETTLE_FRAMES.saturating_sub(2);
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if early_settle && fe.open && count > 0 {
                    self.ensure_selected_renderer_focused(player, selected_idx);
                }
                if self.settle_frames_remaining == 0 {
                    self.finish_intro_tweens(player);
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets_for_count(player, fe.open, count)?;
                }
            }
            return Ok(false);
        }

        let layout_changed =
            self.sync_front_end_interactive_inner(player, fe, options_menu, quit_confirm)?;
        self.active_mode = Some(TitleMenuMode::FrontEndInteractive);
        self.last_interactive_hash = Some(h);
        if !fe.open {
            self.entry_hit_rects.clear();
            self.settle_frames_remaining = 0;
            return Ok(true);
        }
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        if layout_changed || self.entry_hit_rects.len() != count {
            self.finish_intro_tweens(player);
            self.update_3d_tilt(player)?;
            self.refresh_hit_targets_for_count(player, fe.open, count)?;
        }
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
        self.hit_test_list_row(state.open, state.entries.len(), norm_x, norm_y)
    }

    /// Updates hover selection inside [`PauseMovieState`] (`Root`, `Options`, or `QuitConfirm`)
    /// for normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn pause_movie_hover_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &mut PauseMovieState,
    ) -> Option<usize> {
        let (idx, _) = self.hit_test_list_row_with_ratio(
            state.pause.open,
            state.visible_row_count(),
            norm_x,
            norm_y,
        )?;
        state.hover_row(idx)
    }

    /// Handles a mouse click inside [`PauseMovieState`] (`Root`, `Options`, or `QuitConfirm`) at
    /// normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]`, passing horizontal row
    /// ratio so clicking the left/right side of a slider or tab steps backward/forward
    /// (**UNVERIFIED**).
    pub fn pause_movie_click_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &mut PauseMovieState,
    ) -> Option<PauseMovieAction> {
        let (idx, local_x_ratio) = self.hit_test_list_row_with_ratio(
            state.pause.open,
            state.visible_row_count(),
            norm_x,
            norm_y,
        )?;
        state.click_row(idx, local_x_ratio)
    }

    /// Read-only hover hit-test inside a standalone [`OptionsMenuState`] (e.g. Front-End Options)
    /// without mutating `options_menu.selected`, preventing drawer-vs-world snap-back flicker
    /// (**UNVERIFIED**).
    pub fn front_end_options_hover_index_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &OptionsMenuState,
    ) -> Option<usize> {
        let (idx, _) = self.hit_test_list_row_with_ratio(
            true,
            options_menu.row_count(),
            norm_x,
            norm_y,
        )?;
        (idx < options_menu.row_count()).then_some(idx)
    }

    /// Updates hover selection inside a standalone [`OptionsMenuState`] (e.g. Front-End Options)
    /// for normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn front_end_options_hover_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &mut OptionsMenuState,
    ) -> Option<usize> {
        let idx = self.front_end_options_hover_index_at(norm_x, norm_y, options_menu)?;
        options_menu.hover_row(idx)
    }

    /// Handles a mouse click inside a standalone [`OptionsMenuState`] (e.g. Front-End Options) at
    /// normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn front_end_options_click_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &mut OptionsMenuState,
    ) -> Option<OptionsMenuAction> {
        let (idx, local_x_ratio) = self.hit_test_list_row_with_ratio(
            true,
            options_menu.row_count(),
            norm_x,
            norm_y,
        )?;
        options_menu.click_row(idx, local_x_ratio)
    }

    /// Updates hover choice inside a two-choice [`PauseSaveQuitConfirm`] modal at normalized
    /// viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn quit_confirm_hover_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        confirm: &mut PauseSaveQuitConfirm,
    ) -> Option<PauseConfirmChoice> {
        let (idx, _) = self.hit_test_list_row_with_ratio(confirm.open, 2, norm_x, norm_y)?;
        confirm.hover_row(idx)
    }

    /// Handles a mouse click inside a two-choice [`PauseSaveQuitConfirm`] modal at normalized
    /// viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn quit_confirm_click_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        confirm: &mut PauseSaveQuitConfirm,
    ) -> Option<PauseConfirmOutcome> {
        let (idx, _) = self.hit_test_list_row_with_ratio(confirm.open, 2, norm_x, norm_y)?;
        confirm.click_row(idx)
    }

    /// Read-only Front-End hover hit-test for normalized viewport coordinates `(norm_x, norm_y)`
    /// without mutating `state.selected_index`, preventing drawer-vs-world snap-back flicker
    /// (**UNVERIFIED**).
    pub fn front_end_hover_index_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &FrontEndMenuState,
    ) -> Option<usize> {
        let idx = self.hit_test_list_row(state.open, state.entry_count(), norm_x, norm_y)?;
        if state.is_entry_disabled(idx) {
            return None;
        }
        Some(idx)
    }

    /// Updates Front-End hover selection for normalized viewport coordinates `(norm_x, norm_y)` in
    /// `[0.0, 1.0]`, reusing the driver's projected list bounds (`UNVERIFIED` host stand-in).
    ///
    /// Disabled rows (such as `"CONTINUE"` when `!state.has_saved_session`) are ignored.
    pub fn front_end_hover_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FrontEndMenuState,
    ) -> Option<usize> {
        let idx = self.front_end_hover_index_at(norm_x, norm_y, state)?;
        state.selected_index = idx;
        Some(idx)
    }

    /// Handles a Front-End mouse click at normalized viewport coordinates `(norm_x, norm_y)` in
    /// `[0.0, 1.0]`, reusing the driver's projected list bounds (`UNVERIFIED` host stand-in).
    ///
    /// Disabled rows (such as `"CONTINUE"` when `!state.has_saved_session`) return `None`.
    pub fn front_end_click_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FrontEndMenuState,
    ) -> Option<FrontEndMenuAction> {
        let idx = self.hit_test_list_row(state.open, state.entry_count(), norm_x, norm_y)?;
        if state.is_entry_disabled(idx) {
            return None;
        }
        state.selected_index = idx;
        state.activate_selected()
    }

    fn hit_test_list_row(
        &self,
        open: bool,
        count: usize,
        norm_x: f32,
        norm_y: f32,
    ) -> Option<usize> {
        self.hit_test_list_row_with_ratio(open, count, norm_x, norm_y)
            .map(|(idx, _)| idx)
    }

    fn hit_test_list_row_with_ratio(
        &self,
        open: bool,
        count: usize,
        norm_x: f32,
        norm_y: f32,
    ) -> Option<(usize, f32)> {
        if !open
            || count == 0
            || !norm_x.is_finite()
            || !norm_y.is_finite()
            || !(0.0..=1.0).contains(&norm_x)
            || !(0.0..=1.0).contains(&norm_y)
        {
            return None;
        }
        let stage_x = norm_x * (PAUSE_STAGE_WIDTH as f32);
        let stage_y = norm_y * (PAUSE_STAGE_HEIGHT as f32);

        // Exact inverse-perspective hit-testing: unproject tilted stage coordinates back into
        // flat movie space so adjacent 15°-tilted rows have ZERO AABB overlap.
        if self.raw_entry_hit_rects.len() == count && self.tilt.is_active() {
            let (mx_f64, my_f64) = self
                .tilt
                .to_movie(f64::from(stage_x), f64::from(stage_y));
            let (mx, my) = (mx_f64 as f32, my_f64 as f32);
            for (idx, rect) in self.raw_entry_hit_rects.iter().enumerate() {
                if point_in_rect(mx, my, *rect) {
                    let ratio = ((mx - rect[0]) / (rect[2] - rect[0]).max(1.0)).clamp(0.0, 1.0);
                    return Some((idx, ratio));
                }
            }
            return None;
        }

        if self.entry_hit_rects.len() == count {
            for (idx, rect) in self.entry_hit_rects.iter().enumerate() {
                if point_in_rect(stage_x, stage_y, *rect) {
                    let ratio = ((stage_x - rect[0]) / (rect[2] - rect[0]).max(1.0)).clamp(0.0, 1.0);
                    return Some((idx, ratio));
                }
            }
            return None;
        }

        // Fallback deterministic row boxes if hit-testing is queried before first sync.
        for idx in 0..count {
            let rect = fallback_row_rect(idx, count);
            if point_in_rect(stage_x, stage_y, rect) {
                let ratio = ((stage_x - rect[0]) / (rect[2] - rect[0]).max(1.0)).clamp(0.0, 1.0);
                return Some((idx, ratio));
            }
        }
        None
    }

    /// Pushes `menu._visible` and deco visibility only when changed from cached AVM1 state,
    /// returning `Ok(Some(layout_changed))` when open, or `Ok(None)` when the menu is closed.
    fn sync_menu_visibility_and_deco(
        &mut self,
        player: &mut RuffleMoviePlayer,
        open: bool,
        lobby_deco: bool,
        pause_deco: bool,
        transparent_front_end: bool,
    ) -> Result<Option<bool>, MovieError> {
        let mut layout_changed = false;
        if self.boot_report.has_menu {
            if self.cached_menu_visible != Some(open) {
                let _ = self.set_bool(player, "menu._visible", open);
                self.cached_menu_visible = Some(open);
                layout_changed = true;
            }
            if !open {
                return Ok(None);
            }
            let target_deco = (lobby_deco, pause_deco);
            if self.cached_deco_visible != Some(target_deco) {
                let _ = self.invoke_raw(
                    player,
                    "menu.SetDecoVisible",
                    &[AsValue::Bool(lobby_deco), AsValue::Bool(pause_deco)],
                );
                if self.optional_clips.has_lobby_deco {
                    if transparent_front_end && !self.cached_lobby_transparent {
                        self.configure_transparent_front_end_backdrop(player)?;
                        self.cached_lobby_transparent = true;
                    }
                    let _ = self.set_bool(player, "menu.lobbyMenuDeco._visible", lobby_deco);
                }
                if self.optional_clips.has_pause_deco {
                    let _ = self.set_bool(player, "menu.pauseMenuDeco._visible", pause_deco);
                }
                self.cached_deco_visible = Some(target_deco);
                layout_changed = true;
            } else if transparent_front_end
                && self.optional_clips.has_lobby_deco
                && !self.cached_lobby_transparent
            {
                self.configure_transparent_front_end_backdrop(player)?;
                let _ = self.set_bool(player, "menu.lobbyMenuDeco._visible", lobby_deco);
                self.cached_lobby_transparent = true;
                layout_changed = true;
            }
        } else if !open {
            self.cached_menu_visible = Some(false);
            return Ok(None);
        }
        Ok(Some(layout_changed))
    }

    fn sync_header_if_changed(
        &mut self,
        player: &mut RuffleMoviePlayer,
        header_html: String,
    ) -> bool {
        if !self.boot_report.has_header {
            return false;
        }
        if self.cached_header_html.as_deref() == Some(header_html.as_str()) {
            return false;
        }
        let _ = self.set_bool(player, "menu.inner.menuHeader.menuHeaderText.embedFonts", true);
        let _ = self.set_html_text(player, "menu.inner.menuHeader.menuHeaderText", &header_html);
        self.cached_header_html = Some(header_html);
        true
    }

    fn sync_motd_hidden_if_needed(&mut self, player: &mut RuffleMoviePlayer) {
        if self.boot_report.has_motd && !self.cached_motd_hidden {
            let _ = self.set_bool(player, "menu.inner.messageOfTheDay._visible", false);
            let _ = self.set_bool(player, "menu.inner.messageOfTheDay.inner._visible", false);
            self.cached_motd_hidden = true;
            self.cached_motd_hash = None;
        }
    }

    /// Displays Borderlands 2's bottom-left blue ink-splatter Message of the Day panel
    /// (`menu.inner.messageOfTheDay`) on `FrontEndPage::Main` at frame 15 (`_alpha = 100`) with
    /// `$WillowBody` embedded fonts (`00b_menu.png`; own-words OpenWillow status content).
    fn sync_motd_for_front_end(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FrontEndMenuState,
    ) {
        if !self.boot_report.has_motd {
            return;
        }
        if !matches!(state.page, FrontEndPage::Main) {
            self.sync_motd_hidden_if_needed(player);
            return;
        }
        let header_html = format_motd_header_html(&state.motd_header);
        let body_html = format_motd_body_html(&state.motd_body);
        let h = hash_str_slice(&[&header_html, &body_html], &[1]);
        if !self.cached_motd_hidden && self.cached_motd_hash == Some(h) {
            return;
        }
        let motd = "menu.inner.messageOfTheDay";
        let _ = self.set_bool(player, &format!("{motd}._visible"), true);
        let _ = self.invoke_raw(
            player,
            &format!("{motd}.gotoAndStop"),
            &[AsValue::Number(FRONT_END_MOTD_VISIBLE_FRAME)],
        );
        let _ = self.set_bool(player, &format!("{motd}.inner._visible"), true);
        let _ = self.set_number(player, &format!("{motd}.inner._alpha"), 100.0);
        let hdr_path = format!("{motd}.inner.motdHeader");
        let _ = self.set_bool(player, &format!("{hdr_path}.embedFonts"), true);
        let _ = self.set_html_text(player, &hdr_path, &header_html);
        let body_path = format!("{motd}.inner.motdBody");
        let _ = self.set_bool(player, &format!("{body_path}.embedFonts"), true);
        let _ = self.set_bool(player, &format!("{body_path}.multiline"), true);
        let _ = self.set_bool(player, &format!("{body_path}.wordWrap"), true);
        let _ = self.set_html_text(player, &body_path, &body_html);
        self.cached_motd_hidden = false;
        self.cached_motd_hash = Some(h);
    }

    fn sync_tooltips_if_changed(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tip_html: String,
    ) {
        if !self.boot_report.has_tooltips {
            return;
        }
        if self.cached_tooltip_html.as_deref() == Some(tip_html.as_str()) {
            return;
        }
        let _ = self.set_bool(player, "menu.inner.tooltips.embedFonts", true);
        let _ = self.set_html_text(player, "menu.inner.tooltips", &tip_html);
        self.cached_tooltip_html = Some(tip_html);
    }

    fn hide_player_list_scroll_arrows(&mut self, player: &mut RuffleMoviePlayer) {
        if self.optional_clips.has_pl_more_up {
            let _ = self.set_bool(player, "menu.inner.playerList.moreUp._visible", false);
        }
        if self.optional_clips.has_pl_more_down {
            let _ = self.set_bool(player, "menu.inner.playerList.moreDown._visible", false);
        }
    }

    fn sync_pause_movie_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMovieState,
    ) -> Result<bool, MovieError> {
        if matches!(state.page, PauseMoviePage::Root) {
            self.last_interactive_items.clear();
            return self.sync_state_inner(player, &state.pause);
        }
        // Clear root list cache so returning from Options / QuitConfirm back to Root rebuilds
        // `menu.inner.list` cleanly.
        self.last_entries.clear();

        let Some(mut layout_changed) =
            self.sync_menu_visibility_and_deco(player, state.pause.open, false, true, false)?
        else {
            return Ok(false);
        };

        if self.sync_header_if_changed(player, state.format_header_html()) {
            layout_changed = true;
        }

        if self.boot_report.has_list {
            let items: Vec<(String, bool)> = state
                .visible_row_labels()
                .into_iter()
                .map(|label| (label, false))
                .collect();
            let items_rebuilt = self.last_interactive_items != items;
            if items_rebuilt {
                let _ = self.invoke_raw(player, "menu.inner.list.ClearListItems", &[]);
                for (caption, disabled) in &items {
                    let _ = self.invoke_raw(
                        player,
                        "menu.inner.list.AddListItem",
                        &[
                            AsValue::String(caption.clone()),
                            AsValue::Bool(*disabled),
                            AsValue::Bool(false),
                        ],
                    );
                }
                let _ = self.invoke_raw(player, "menu.inner.list.CommitListItems", &[]);
                self.last_interactive_items = items;
                self.cached_selected_index = None;
                layout_changed = true;
            }
            if !self.last_interactive_items.is_empty() {
                let clamped = state
                    .selected_row_index()
                    .min(self.last_interactive_items.len() - 1);
                if items_rebuilt || self.cached_selected_index != Some(clamped) {
                    self.focus_and_select_list_item(player, clamped, items_rebuilt);
                    self.cached_selected_index = Some(clamped);
                }
            }
        }

        self.sync_motd_hidden_if_needed(player);

        if self.boot_report.has_player_list {
            match state.page {
                PauseMoviePage::Options => {
                    let (hdr, line1, line2) = state.options_menu.format_summary_lines();
                    self.sync_info_card_player_list(
                        player,
                        &hdr,
                        &line1,
                        &line2,
                        &state.pause,
                    )?;
                }
                PauseMoviePage::QuitConfirm => {
                    let hdr = state.quit_target.header_title();
                    let line1 = state.quit_confirm.summary_line();
                    let line2 = state.quit_confirm.save_status.label();
                    self.sync_info_card_player_list(
                        player,
                        hdr,
                        &line1,
                        line2,
                        &state.pause,
                    )?;
                }
                PauseMoviePage::Root => {
                    self.sync_player_list(player, &state.pause)?;
                }
            }
        }

        self.sync_tooltips_if_changed(player, state.tooltip_html());

        Ok(layout_changed)
    }

    fn sync_front_end_interactive_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        fe: &FrontEndMenuState,
        options_menu: &OptionsMenuState,
        quit_confirm: Option<&PauseSaveQuitConfirm>,
    ) -> Result<bool, MovieError> {
        let Some(mut layout_changed) =
            self.sync_menu_visibility_and_deco(player, fe.open, false, false, true)?
        else {
            return Ok(false);
        };

        let active_confirm = quit_confirm.filter(|c| c.open);
        let (header_title, items, selected_idx, tip_html) = if let Some(confirm) = active_confirm {
            let labels = confirm.row_labels(PauseQuitTarget::QuitToDesktop);
            let tip = format!(
                "<p align=\"right\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}\n{}</font></p>",
                escape_flash_html("[Up/Down] Choose   [Enter] Confirm"),
                escape_flash_html("[Escape / Backspace] Cancel"),
            );
            (
                PauseQuitTarget::QuitToDesktop.header_title(),
                vec![(labels[0].clone(), false), (labels[1].clone(), false)],
                confirm.selected_row_index(),
                tip,
            )
        } else {
            let rows: Vec<(String, bool)> = options_menu
                .row_labels()
                .into_iter()
                .map(|label| (label, false))
                .collect();
            let sel = options_menu
                .selected
                .min(rows.len().saturating_sub(1));
            (
                options_menu.header_title(),
                rows,
                sel,
                options_menu.tooltip_html(),
            )
        };

        let header_html = format!(
            "<p align=\"left\"><font face=\"{MENU_HEADER_FONT}\" size=\"{MENU_HEADER_SIZE}\" color=\"{MENU_HEADER_COLOR}\">{}</font></p>",
            escape_flash_html(header_title),
        );
        if self.sync_header_if_changed(player, header_html) {
            layout_changed = true;
        }

        if self.boot_report.has_list {
            let items_rebuilt = self.last_interactive_items != items;
            if items_rebuilt {
                let _ = self.invoke_raw(player, "menu.inner.list.ClearListItems", &[]);
                for (caption, disabled) in &items {
                    let _ = self.invoke_raw(
                        player,
                        "menu.inner.list.AddListItem",
                        &[
                            AsValue::String(caption.clone()),
                            AsValue::Bool(*disabled),
                            AsValue::Bool(false),
                        ],
                    );
                }
                let _ = self.invoke_raw(player, "menu.inner.list.CommitListItems", &[]);
                self.last_interactive_items = items;
                self.cached_selected_index = None;
                layout_changed = true;
            }
            if !self.last_interactive_items.is_empty() {
                let clamped = selected_idx.min(self.last_interactive_items.len() - 1);
                if items_rebuilt || self.cached_selected_index != Some(clamped) {
                    self.focus_and_select_list_item(player, clamped, items_rebuilt);
                    self.cached_selected_index = Some(clamped);
                }
            }
        }

        self.sync_motd_hidden_if_needed(player);

        if self.boot_report.has_player_list {
            self.sync_front_end_player_list(player, fe)?;
        }

        self.sync_tooltips_if_changed(player, tip_html);

        Ok(layout_changed)
    }

    fn sync_info_card_player_list(
        &mut self,
        player: &mut RuffleMoviePlayer,
        header_title: &str,
        primary_line: &str,
        secondary_line: &str,
        pause: &PauseMenuState,
    ) -> Result<(), MovieError> {
        let (_, slot_info, _, player_level, _, network_icon, class_icon) =
            resolve_player_list_values(pause);
        let pl_hash = hash_str_slice(
            &[
                "info",
                header_title,
                primary_line,
                secondary_line,
                &slot_info,
                &network_icon,
                &class_icon,
            ],
            &[u64::from(player_level), u64::from(pause.is_host)],
        );
        if self.cached_player_list_hash == Some(pl_hash) {
            return Ok(());
        }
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
            &[AsValue::Bool(true), AsValue::Number(3.0)],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configureHeaderInfoRow"),
            &[
                AsValue::Number(0.0),
                AsValue::Number(0.0),
                AsValue::String("myParty".to_string()),
                AsValue::String(network_icon),
                AsValue::String(header_title.to_string()),
                AsValue::String(slot_info),
            ],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configurePlayerInfoRow"),
            &[
                AsValue::Number(1.0),
                AsValue::Number(1.0),
                AsValue::String(primary_line.to_string()),
                AsValue::Number(f64::from(player_level)),
                AsValue::String(class_icon),
                AsValue::Bool(pause.is_host),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Number(0.0),
                AsValue::Bool(false),
            ],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configureMessagePromptRow"),
            &[
                AsValue::Number(2.0),
                AsValue::Number(2.0),
                AsValue::String(secondary_line.to_string()),
            ],
        );
        let _ = self.invoke_raw(player, &format!("{pl}.endConfigureRows"), &[]);
        self.apply_player_list_row_fonts(player, primary_line, &[(2, secondary_line)])?;
        self.hide_player_list_scroll_arrows(player);
        self.cached_player_list_hash = Some(pl_hash);
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- internal sync

    fn finish_intro_tweens(&mut self, player: &mut RuffleMoviePlayer) {
        for clip in [
            "menu",
            "menu.pauseMenuDeco",
            "menu.lobbyMenuDeco",
            "menu.inner",
            "menu.inner.menuHeader",
            "menu.inner.list",
            "menu.inner.playerList",
        ] {
            let _ = self.invoke_raw(player, &format!("{clip}.tweenEnd"), &[AsValue::Bool(true)]);
        }
    }

    /// Activates CLIK focus on `menu.inner.list` (`WillowScrollingList`) and selects `index` so
    /// the active row's `WillowScrollingListItemRendererMultiState` transitions into `"over"` /
    /// `"selected_over"` with Borderlands 2's bright gold (`#FFCC00`) glow bar and chevron.
    ///
    /// Matches `WillowGame.upk` `FrontendGFxMovie.Start` (`TheList.SetFocused(1)` -> `focused = 1`,
    /// `FocusFirstAvailableListItem()`) plus CLIK `displayFocus = true` (observed on installed
    /// `TitleMenusClik.swf` in Ruffle 0.7.1; `UNVERIFIED` as a live `bl-sdk` rule; AI-assisted
    /// (Antigravity / Gemini 4 Neon)).
    fn focus_and_select_list_item(
        &mut self,
        player: &mut RuffleMoviePlayer,
        index: usize,
        items_rebuilt: bool,
    ) {
        if !self.boot_report.has_list {
            return;
        }
        if items_rebuilt {
            let _ = self.invoke_raw(player, "menu.inner.list.validateNow", &[]);
            let _ = self.invoke_raw(player, "menu.inner.list.FocusFirstAvailableListItem", &[]);
        }
        let _ = self.set_number(player, "menu.inner.list.focused", 1.0);
        let _ = self.set_bool(player, "menu.inner.list.displayFocus", true);
        let _ = self.set_number(player, "menu.inner.list.selectedIndex", index as f64);
        let _ = self.invoke_raw(player, "menu.inner.list.changeFocus", &[]);
    }

    /// Re-asserts CLIK focus on `menu.inner.list` during early settle ticks if newly attached
    /// `WillowScrollingList` item renderers finished `onLoad` in unfocused `"up"` state (avoiding
    /// restarting the `"selected_over"` highlight tween once already in `"over"`).
    fn ensure_selected_renderer_focused(&mut self, player: &mut RuffleMoviePlayer, index: usize) {
        if !self.boot_report.has_list {
            return;
        }
        let state_path = format!("menu.inner.list.renderers.{index}.state");
        let cur_state = player.get_variable(self.movie, &state_path).ok();
        self.avm_calls_total += 1;
        if matches!(cur_state, Some(AsValue::String(ref s)) if s == "over") {
            return;
        }
        let _ = self.set_number(player, "menu.inner.list.focused", 1.0);
        let _ = self.set_bool(player, "menu.inner.list.displayFocus", true);
        let _ = self.set_number(player, "menu.inner.list.selectedIndex", index as f64);
        let _ = self.invoke_raw(player, "menu.inner.list.changeFocus", &[]);
        // Also ensure the active renderer itself receives `displayFocus = true` if `changeFocus`
        // ran before `onLoad` finished on a freshly committed list.
        let disp_path = format!("menu.inner.list.renderers.{index}.displayFocus");
        if matches!(cur_state, Some(AsValue::String(_))) {
            let _ = self.set_bool(player, &disp_path, true);
        }
    }

    fn sync_state_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMenuState,
    ) -> Result<bool, MovieError> {
        let Some(mut layout_changed) =
            self.sync_menu_visibility_and_deco(player, state.open, false, true, false)?
        else {
            return Ok(false);
        };

        // 1. Header (`menu.inner.menuHeader.menuHeaderText`): clean "PAUSE" in `$WillowBody`
        //    (`size="18"`, `#A4E8F3`, matching `DefineEditText` id 168 & `03_real_pause_menu.png`).
        if self.sync_header_if_changed(player, format_pause_header_html(&state.map_label)) {
            layout_changed = true;
        }

        // 2. Scrolling list (`menu.inner.list` — `WillowScrollingList`).
        if self.boot_report.has_list {
            let items_rebuilt = self.last_entries != state.entries;
            if items_rebuilt {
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
                self.cached_selected_index = None;
                layout_changed = true;
            }
            if !state.entries.is_empty() {
                let clamped = state.selected.min(state.entries.len() - 1);
                if items_rebuilt || self.cached_selected_index != Some(clamped) {
                    self.focus_and_select_list_item(player, clamped, items_rebuilt);
                    self.cached_selected_index = Some(clamped);
                }
            }
        }

        // 3. Message of the Day (`menu.inner.messageOfTheDay`): ALWAYS hidden in Pause Menu
        //    (Main Menu only; live-confirmed 2026-12-12 `03_real_pause_menu.png`).
        self.sync_motd_hidden_if_needed(player);

        // 4. Top-right session roster (`menu.inner.playerList` — `PlayerListClip`):
        //    active mission + `[1/4]` header, host player plate with level & crown, and up to
        //    3 `"Invite friend..."` rows (live-confirmed 2026-12-12 `03_real_pause_menu.png`).
        if self.boot_report.has_player_list {
            self.sync_player_list(player, state)?;
        }

        // 5. Right-aligned 2-line `#A4E8F3` `SIZE="15"` footer tooltips (`menu.inner.tooltips`).
        self.sync_tooltips_if_changed(player, format_pause_tooltip_html(state.status_note.as_deref()));

        Ok(layout_changed)
    }

    fn sync_front_end_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FrontEndMenuState,
    ) -> Result<bool, MovieError> {
        // Match live `FrontendGFxMovie` on `Menumap` (confirmed in running `Borderlands2.exe`
        // 2026-12-13 `bl-sdk` probe): `menu.lobbyMenuDeco._visible = false` and
        // `menu.pauseMenuDeco._visible = false`, leaving the full live 3D `Menumap` cliffside
        // and center-stage Vault Hunter stand-in completely unobstructed with zero opaque
        // `Shape 77` backing plates or floating splash logo.
        let Some(mut layout_changed) =
            self.sync_menu_visibility_and_deco(player, state.open, false, false, true)?
        else {
            return Ok(false);
        };

        // 1. Header (`menu.inner.menuHeader.menuHeaderText`): page heading in `$WillowBody`
        //    (`size="18"`, `#A4E8F3`, matching `DefineEditText` id 168 & `00b_menu.png`).
        let header_html = format!(
            "<p align=\"left\"><font face=\"{MENU_HEADER_FONT}\" size=\"{MENU_HEADER_SIZE}\" color=\"{MENU_HEADER_COLOR}\">{}</font></p>",
            escape_flash_html(state.header_title()),
        );
        if self.sync_header_if_changed(player, header_html) {
            layout_changed = true;
        }

        // 2. Scrolling list (`menu.inner.list` — `WillowScrollingList`).
        if self.boot_report.has_list {
            let items: Vec<(String, bool)> = state
                .entries()
                .into_iter()
                .enumerate()
                .map(|(idx, caption)| (caption, state.is_entry_disabled(idx)))
                .collect();
            let items_rebuilt = self.last_front_end_items != items;
            if items_rebuilt {
                let _ = self.invoke_raw(player, "menu.inner.list.ClearListItems", &[]);
                for (caption, disabled) in &items {
                    let _ = self.invoke_raw(
                        player,
                        "menu.inner.list.AddListItem",
                        &[
                            AsValue::String(caption.clone()),
                            AsValue::Bool(*disabled),
                            AsValue::Bool(false),
                        ],
                    );
                }
                let _ = self.invoke_raw(player, "menu.inner.list.CommitListItems", &[]);
                self.last_front_end_items = items;
                self.cached_selected_index = None;
                layout_changed = true;
            }
            if !self.last_front_end_items.is_empty() {
                let clamped = state
                    .selected_index
                    .min(self.last_front_end_items.len() - 1);
                if items_rebuilt || self.cached_selected_index != Some(clamped) {
                    self.focus_and_select_list_item(player, clamped, items_rebuilt);
                    self.cached_selected_index = Some(clamped);
                }
            }
        }

        // 3. Message of the Day (`menu.inner.messageOfTheDay`): shown in bottom-left on Main Menu
        //    (matching `00b_menu.png`), hidden on sub-pages & Pause Menu.
        self.sync_motd_for_front_end(player, state);

        // 4. Top-right active mission, green 4-bar connection quality, and Vault Hunter roster.
        if self.boot_report.has_player_list {
            self.sync_front_end_player_list(player, state)?;
        }

        // 5. Right-aligned 2-line `#A4E8F3` `SIZE="15"` footer tooltips (`menu.inner.tooltips`).
        let tip_hint = if state.page == FrontEndPage::Main {
            None
        } else {
            state.status_hint.as_deref()
        };
        self.sync_tooltips_if_changed(player, format_front_end_tooltip_html(tip_hint));

        Ok(layout_changed)
    }

    /// Strips the opaque black `Shape 77` backing plates from `menu.lobbyMenuDeco` (Sprite 159)
    /// and `menu.lobbyMenuDeco.logo` (Sprite 157) and keeps `menu.lobbyMenuDeco` hidden on the live
    /// `Menumap` Main Menu, matching live `FrontendGFxMovie` (`menu.lobbyMenuDeco._visible = false`,
    /// confirmed in running `Borderlands2.exe` 2026-12-13 `bl-sdk` probe).
    fn configure_transparent_front_end_backdrop(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<(), MovieError> {
        // 1. Switch `menu.lobbyMenuDeco` to frame `"off"` (frame 12), replacing its depth-1
        //    opaque black `Shape 77` with transparent `Shape 158` (`alpha = 0.0`).
        let _ = self.invoke_raw(
            player,
            "menu.lobbyMenuDeco.gotoAndStop",
            &[AsValue::String(FRONT_END_LOBBY_DECO_OFF_FRAME.to_string())],
        );
        // 2. Hide `menu.lobbyMenuDeco.logo` (Sprite 157), which also places opaque black
        //    `Shape 77` at depth 1 behind `bl2logo`.
        if self.optional_clips.has_lobby_logo {
            let _ = self.set_bool(player, "menu.lobbyMenuDeco.logo._visible", false);
        }
        // 3. If a prior standalone `owLogo` instance was attached, hide it too so the live 3D
        //    `Menumap` backdrop stays 1:1 clean like real `FrontendGFxMovie`.
        let logo_path = format!("menu.lobbyMenuDeco.{FRONT_END_VAULT_LOGO_INSTANCE}");
        if self.clip_exists(player, &logo_path)? {
            let _ = self.set_bool(player, &format!("{logo_path}._visible"), false);
        }
        // 4. Guard against any direct `bl2logo` child remaining visible on `lobbyMenuDeco` and
        //    double-drawing over the bottom-left footer / MOTD band.
        if self.clip_exists(player, "menu.lobbyMenuDeco.bl2logo")? {
            let _ = self.set_bool(player, "menu.lobbyMenuDeco.bl2logo._visible", false);
        }
        Ok(())
    }

    fn sync_front_end_player_list(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FrontEndMenuState,
    ) -> Result<(), MovieError> {
        let preview = state.podium_preview();
        let display_class = preview.class;
        let header_summary = format_front_end_lobby_header(state);
        let (parsed_name, parsed_level) = parse_pause_player_summary(&state.saved_character_summary);
        let level = if state.has_saved_session {
            parsed_level.unwrap_or(8)
        } else {
            parsed_level.unwrap_or(1)
        };
        let player_tag = if matches!(state.page, FrontEndPage::SelectCharacter) {
            format!("{} ({})", preview.display_name, preview.class_title)
        } else {
            parsed_name
                .map(|n| n.trim().to_string())
                .filter(|n| {
                    !n.is_empty()
                        && !n.eq_ignore_ascii_case("Siren - Sanctuary")
                        && !n.eq_ignore_ascii_case("Maya - Siren")
                })
                .unwrap_or_else(|| preview.display_name.to_string())
        };
        let class_icon = display_class.player_list_class_icon_url();
        let network_icon = state.network_mode.icon_frame();
        let is_char_select = matches!(state.page, FrontEndPage::SelectCharacter);
        let skill_line = if display_class.playable_in_vertical_slice() {
            format!("Action Skill: {}", preview.action_skill_name)
        } else {
            format!("Action Skill: {} (Preview)", preview.action_skill_name)
        };
        let pl_hash = hash_str_slice(
            &[
                "front_end",
                &header_summary,
                &player_tag,
                class_icon,
                network_icon,
                if is_char_select { &skill_line } else { "" },
            ],
            &[u64::from(level), u64::from(is_char_select)],
        );
        if self.cached_player_list_hash == Some(pl_hash) {
            return Ok(());
        }

        let pl = "menu.inner.playerList";
        let _ = self.set_bool(player, &format!("{pl}._visible"), true);
        let _ = self.invoke_raw(player, &format!("{pl}.show"), &[]);
        // Live-confirmed BL2 `00b_menu.png`: restore the green 4-bar signal indicator next to `[1/4]`.
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.setConnectionQuality"),
            &[AsValue::String(FRONT_END_CONNECTION_QUALITY_GREAT.to_string())],
        );
        // Live-confirmed BL2 `00b_menu.png`: Front-End `MAIN MENU` displays the exact 4-slot party
        // card (header + active player row with glowing class icon & level + 3 `"Invite friend..."`
        // rows = 5 total rows). On `SELECT CHARACTER`, keep a compact 3-row preview card showing
        // the highlighted Vault Hunter's Action Skill cleanly (AI-assisted (Antigravity / Gemini 4
        // Neon), Lane UI-PARITY-B; `SelectCharacter` card layout is `UNVERIFIED`).
        let total_rows = if is_char_select {
            3.0
        } else {
            f64::from(2u8.saturating_add(MAX_PLAYER_LIST_INVITE_ROWS))
        };
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.beginConfigureRows"),
            &[AsValue::Bool(true), AsValue::Number(total_rows)],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configureHeaderInfoRow"),
            &[
                AsValue::Number(0.0),
                AsValue::Number(0.0),
                AsValue::String("myParty".to_string()),
                AsValue::String(network_icon.to_string()),
                AsValue::String(header_summary),
                AsValue::String(format_pause_slot_info(1, 4)),
            ],
        );
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configurePlayerInfoRow"),
            &[
                AsValue::Number(1.0),
                AsValue::Number(1.0),
                AsValue::String(player_tag.clone()),
                AsValue::Number(f64::from(level)),
                AsValue::String(class_icon.to_string()),
                AsValue::Bool(true),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Bool(false),
                AsValue::Number(0.0),
                AsValue::Bool(false),
            ],
        );
        let mut prompt_rows: Vec<(u8, &str)> = Vec::new();
        if is_char_select {
            let _ = self.invoke_raw(
                player,
                &format!("{pl}.configureMessagePromptRow"),
                &[
                    AsValue::Number(2.0),
                    AsValue::Number(2.0),
                    AsValue::String(skill_line.clone()),
                ],
            );
            prompt_rows.push((2, skill_line.as_str()));
        } else {
            for idx in 0..MAX_PLAYER_LIST_INVITE_ROWS {
                let row_idx = 2u8.saturating_add(idx);
                let _ = self.invoke_raw(
                    player,
                    &format!("{pl}.configureMessagePromptRow"),
                    &[
                        AsValue::Number(f64::from(row_idx)),
                        AsValue::Number(2.0),
                        AsValue::String("Invite friend...".to_string()),
                    ],
                );
                prompt_rows.push((row_idx, "Invite friend..."));
            }
        }
        let _ = self.invoke_raw(player, &format!("{pl}.endConfigureRows"), &[]);
        // Live-confirmed BL2 `00b_menu.png`: invoke `setConnectionQuality("great")` AFTER
        // `endConfigureRows()` so the header row's green 4-bar signal indicator is not reset by
        // `beginConfigureRows` / `configureHeaderInfoRow`.
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.setConnectionQuality"),
            &[AsValue::String(FRONT_END_CONNECTION_QUALITY_GREAT.to_string())],
        );
        for cq_path in [
            format!("{pl}.clipEntry0.connectionQuality"),
            format!("{pl}.clipEntry0.headerInfo.connectionQuality"),
            format!("{pl}.connectionQuality"),
        ] {
            if self.clip_exists(player, &cq_path)? {
                let _ = self.set_bool(player, &format!("{cq_path}._visible"), true);
                let _ = self.invoke_raw(
                    player,
                    &format!("{cq_path}.gotoAndStop"),
                    &[AsValue::String(FRONT_END_CONNECTION_QUALITY_GREAT.to_string())],
                );
            }
        }
        self.apply_player_list_row_fonts(player, &player_tag, &prompt_rows)?;
        self.hide_player_list_scroll_arrows(player);
        self.cached_player_list_hash = Some(pl_hash);
        Ok(())
    }

    fn sync_player_list(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMenuState,
    ) -> Result<(), MovieError> {
        let (mission, slot_info, player_name, player_level, invite_rows, network_icon, class_icon) =
            resolve_player_list_values(state);
        let pl_hash = hash_str_slice(
            &[
                "pause",
                &mission,
                &slot_info,
                &player_name,
                &network_icon,
                &class_icon,
            ],
            &[
                u64::from(player_level),
                u64::from(invite_rows),
                u64::from(state.is_host),
            ],
        );
        if self.cached_player_list_hash == Some(pl_hash) {
            return Ok(());
        }

        let pl = "menu.inner.playerList";
        let _ = self.set_bool(player, &format!("{pl}._visible"), true);
        let _ = self.invoke_raw(player, &format!("{pl}.show"), &[]);
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.setConnectionQuality"),
            &[AsValue::String("none".to_string())],
        );
        // Configure all active Pause roster rows (header + host player plate + open invite rows)
        // so `PlayerListClip` displays every row cleanly (observed in Ruffle 0.7.1; `UNVERIFIED`).
        let total_rows = f64::from(2u8.saturating_add(invite_rows));
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.beginConfigureRows"),
            &[AsValue::Bool(true), AsValue::Number(total_rows)],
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
                AsValue::String(player_name.clone()),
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
        let mut prompt_rows: Vec<(u8, &str)> = Vec::with_capacity(usize::from(invite_rows));
        for idx in 0..invite_rows {
            let row_idx = 2u8.saturating_add(idx);
            let _ = self.invoke_raw(
                player,
                &format!("{pl}.configureMessagePromptRow"),
                &[
                    AsValue::Number(f64::from(row_idx)),
                    AsValue::Number(2.0),
                    AsValue::String("Invite friend...".to_string()),
                ],
            );
            prompt_rows.push((row_idx, "Invite friend..."));
        }
        let _ = self.invoke_raw(player, &format!("{pl}.endConfigureRows"), &[]);
        self.apply_player_list_row_fonts(player, &player_name, &prompt_rows)?;
        self.hide_player_list_scroll_arrows(player);
        self.cached_player_list_hash = Some(pl_hash);
        Ok(())
    }

    /// Re-applies `html = true`, `embedFonts = true`, and explicit `face="$WillowBody"` HTML onto
    /// `playerList` rows (`clipEntry1.playerInfo.gamertag` and `clipEntryN.messagePrompt.inner.dispText`).
    ///
    /// Observed on installed `TitleMenusClik.swf` in Ruffle 0.7.1: `PlayerListClip`'s AS2 assigns
    /// plain `.text`, which causes Ruffle to resolve the font family name `"WillowBody"` to the
    /// SWF's first `DefineFont3` of that name (`id=6`, 11 glyphs `" STaelmptx"`) instead of the
    /// full-charset exported font (`id=65`, `ExportAsset "$WillowBody"`, 293 glyphs). Explicitly
    /// writing `face="$WillowBody"` via `htmlText` selects `id=65` directly so every glyph renders
    /// crisply in BL2's native `WillowBody` font (`UNVERIFIED` in the running game; AI-assisted
    /// (Antigravity / Gemini 4 Neon)).
    fn apply_player_list_row_fonts(
        &mut self,
        player: &mut RuffleMoviePlayer,
        gamertag_text: &str,
        prompt_rows: &[(u8, &str)],
    ) -> Result<(), MovieError> {
        let pl = "menu.inner.playerList";
        let gamertag_path = format!("{pl}.clipEntry1.playerInfo.gamertag");
        if self.clip_exists(player, &gamertag_path)? {
            let _ = self.set_bool(player, &format!("{gamertag_path}.embedFonts"), true);
            let html = format_player_list_gamertag_html(gamertag_text);
            let _ = self.set_html_text(player, &gamertag_path, &html);
        }
        // Align the gold host crown (`partyLeaderIcon`) cleanly beside the player row instead of
        // letting its default `(-6.7, -8.95)` offset overlap the top-left header border.
        let crown_path = format!("{pl}.clipEntry1.playerInfo.partyLeaderIcon");
        if self.clip_exists(player, &crown_path)? {
            let _ = self.set_number(player, &format!("{crown_path}._x"), -16.0);
            let _ = self.set_number(player, &format!("{crown_path}._y"), 5.5);
        }
        for &(row_idx, prompt_text) in prompt_rows {
            let disp_path = format!("{pl}.clipEntry{row_idx}.messagePrompt.inner.dispText");
            if self.clip_exists(player, &disp_path)? {
                let _ = self.set_bool(player, &format!("{disp_path}.embedFonts"), true);
                let html = format_player_list_prompt_html(prompt_text);
                let _ = self.set_html_text(player, &disp_path, &html);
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
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_PAUSE_Y_ROTATION_DEG
        };

        // Anchor the left-column 3D tilt at `menu.inner.list`'s real `_root` registration X
        // (`menu._x + menu.inner._x + menu.inner.list._x ≈ 96.5` in `TitleMenusClik.swf`) and
        // mid-stage Y (`~320.0`) so the active highlight chevron (`x ≈ 30`) never clips off the
        // left viewport edge and the vertical perspective horizon sits near menu center rather
        // than local `menu.inner._y = 5.65` (`UNVERIFIED` host projection calibration).
        let menu_x = if self.boot_report.has_menu {
            self.get_number(player, "menu._x")?
        } else {
            f64::NAN
        };
        let menu_y = if self.boot_report.has_menu {
            self.get_number(player, "menu._y")?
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
        let list_x = if self.boot_report.has_list {
            self.get_number(player, "menu.inner.list._x")?
        } else {
            f64::NAN
        };

        let root_list_x = if menu_x.is_finite() && list_x.is_finite() {
            menu_x + if ox.is_finite() { ox } else { 0.0 } + list_x
        } else {
            f64::NAN
        };
        let x = if root_list_x.is_finite() && (20.0..=PAUSE_STAGE_WIDTH * 0.5).contains(&root_list_x)
        {
            root_list_x
        } else if ox.is_finite() && ox.abs() > 0.01 {
            ox
        } else {
            PAUSE_STAGE_WIDTH * 0.5
        };
        let y = if menu_y.is_finite() && list_x.is_finite() {
            let inner_y = if oy.is_finite() { oy } else { 0.0 };
            (menu_y + inner_y + 135.0).clamp(160.0, PAUSE_STAGE_HEIGHT - 160.0)
        } else if oy.is_finite() && oy >= 100.0 && oy <= PAUSE_STAGE_HEIGHT - 100.0 {
            oy
        } else {
            PAUSE_STAGE_HEIGHT * 0.5
        };
        let hdr_yrot = if self.boot_report.has_header {
            self.get_number(player, "menu.inner.menuHeader._yrotation")?
        } else {
            f64::NAN
        };
        let hdr_deg = if hdr_yrot.is_finite() && hdr_yrot.abs() > 0.01 {
            hdr_yrot
        } else {
            DEFAULT_HEADER_Y_ROTATION_DEG
        };
        let hdr_y_local = if self.boot_report.has_header {
            self.get_number(player, "menu.inner.menuHeader._y")?
        } else {
            f64::NAN
        };
        let list_y_local = if self.boot_report.has_list {
            self.get_number(player, "menu.inner.list._y")?
        } else {
            f64::NAN
        };
        let inner_y_val = if oy.is_finite() { oy } else { 0.0 };
        let hdr_anchor_y = if menu_y.is_finite() && hdr_y_local.is_finite() {
            (menu_y + inner_y_val + hdr_y_local).clamp(40.0, PAUSE_STAGE_HEIGHT * 0.30)
        } else {
            72.3
        };
        if menu_y.is_finite() && list_y_local.is_finite() {
            // Split right between the bottom of `menuHeader`'s cyan bar and the top of row 0 in
            // `menu.inner.list` (`menu_y + inner_y + list_y + 5.0 ≈ 85.75` on `720px` stage).
            let split_px = (menu_y + inner_y_val + list_y_local + 5.0)
                .clamp(60.0, PAUSE_STAGE_HEIGHT * 0.25);
            self.header_split_y_ratio = (split_px / PAUSE_STAGE_HEIGHT) as f32;
        } else {
            self.header_split_y_ratio = DEFAULT_HEADER_SPLIT_Y_RATIO;
        }
        self.header_tilt = Menu3dTilt::from_movie_pose(hdr_deg, x, hdr_anchor_y);
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    fn refresh_hit_targets(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &PauseMenuState,
    ) -> Result<(), MovieError> {
        self.refresh_hit_targets_for_count(player, state.open, state.entries.len())
    }

    fn refresh_hit_targets_for_count(
        &mut self,
        player: &mut RuffleMoviePlayer,
        open: bool,
        count: usize,
    ) -> Result<(), MovieError> {
        self.entry_hit_rects.clear();
        self.raw_entry_hit_rects.clear();
        if !open || count == 0 {
            return Ok(());
        }

        // Measure EVERY `WillowScrollingList` item renderer (`menu.inner.list.renderers.{idx}`)
        // individually and compute actual per-row stride from consecutive renderers or
        // `menu.inner.list.rowHeight` rather than compounding a single renderer's height.
        // Store unturned movie-space rects in `raw_entry_hit_rects` for exact inverse-perspective
        // hit-testing (`self.tilt.to_movie`) AND projected AABBs in `entry_hit_rects`.
        if self.boot_report.has_list {
            let mut measured: Vec<Option<ClipBounds>> = vec![None; count];
            let mut best_slot: Option<(usize, ClipBounds)> = None;
            for (idx, slot) in measured.iter_mut().enumerate() {
                let path = format!("menu.inner.list.renderers.{idx}");
                if let Some(b) = self.read_bounds_root(player, &path)?
                    && b.width() > 20.0
                    && b.height() > 10.0
                    && b.height() < 80.0
                {
                    *slot = Some(b);
                    let replace = match best_slot {
                        None => true,
                        Some((_, prev)) => b.height() < prev.height(),
                    };
                    if replace {
                        best_slot = Some((idx, b));
                    }
                }
            }
            if let Some((ref_idx, ref_b)) = best_slot {
                let mut strides: Vec<f64> = Vec::new();
                let mut prev_valid: Option<(usize, ClipBounds)> = None;
                for (idx, opt_b) in measured.iter().enumerate() {
                    if let Some(b) = *opt_b {
                        if let Some((pi, pb)) = prev_valid {
                            let step = (b.y_min - pb.y_min) / ((idx - pi) as f64);
                            if step.is_finite() && step > 10.0 && step < 100.0 {
                                strides.push(step);
                            }
                        }
                        prev_valid = Some((idx, b));
                    }
                }
                let row_height_prop = self.get_number(player, "menu.inner.list.rowHeight")?;
                let y_stride = if !strides.is_empty() {
                    strides.sort_by(|a, b| a.total_cmp(b));
                    strides[strides.len() / 2]
                } else if row_height_prop.is_finite()
                    && row_height_prop > 10.0
                    && row_height_prop < 100.0
                {
                    row_height_prop
                } else {
                    ref_b.height()
                };
                let slot_h = ref_b.height().min(y_stride * 0.96).max(8.0);
                let y_start = ref_b.y_min - (ref_idx as f64) * y_stride;
                for (idx, opt_b) in measured.iter().enumerate() {
                    let slot = match *opt_b {
                        // Use exact measured unfocused bounds directly; when focused glow expands
                        // height beyond `1.08 * ref_b.height()`, anchor on the uniform stride.
                        Some(b) if b.height() <= ref_b.height() * 1.08 => ClipBounds {
                            x_min: b.x_min,
                            y_min: b.y_min,
                            x_max: b.x_max,
                            y_max: b.y_min + slot_h,
                        },
                        _ => {
                            let y0 = y_start + (idx as f64) * y_stride;
                            ClipBounds {
                                x_min: ref_b.x_min,
                                y_min: y0,
                                x_max: ref_b.x_max,
                                y_max: y0 + slot_h,
                            }
                        }
                    };
                    self.raw_entry_hit_rects.push([
                        slot.x_min as f32,
                        slot.y_min as f32,
                        slot.x_max as f32,
                        slot.y_max as f32,
                    ]);
                    self.entry_hit_rects.push(self.tilt.project_rect_f32(slot));
                }
                return Ok(());
            }
        }

        let list_bounds = if self.boot_report.has_list {
            self.read_bounds_root(player, "menu.inner.list")?
        } else {
            None
        };

        if let Some(b) = list_bounds
            && b.width() > 20.0
            && b.height() > 20.0
        {
            let row_count_raw = self.get_number(player, "menu.inner.list.rowCount")?;
            let denom = if row_count_raw.is_finite() && row_count_raw >= (count as f64) {
                row_count_raw as f32
            } else {
                count as f32
            };
            let projected = self.tilt.project_rect_f32(b);
            let total_h = (projected[3] - projected[1]).max(1.0);
            let row_h = (total_h / denom).min(FALLBACK_LIST_ROW_PITCH);
            for idx in 0..count {
                let y0 = projected[1] + (idx as f32) * row_h;
                let y1 = y0 + row_h * 0.92;
                self.entry_hit_rects
                    .push([projected[0], y0, projected[2], y1]);
            }
            return Ok(());
        }

        for idx in 0..count {
            self.entry_hit_rects.push(fallback_row_rect(idx, count));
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

// ------------------------------------------------------------------------------------------------ real UI_Options.Options SWF bundle & driver

/// Converted native Borderlands 2 `UI_Options.Options` SWF movie + shared Scaleform virtual asset
/// map (`gfxfontlib.swf`, `SharedComponents/ConsoleComponents.swf`,
/// `SharedWillowComponents/SharedWillowComponents.swf`, and `Options_I1B.tga` textures inlined).
///
/// Extracted at runtime from the player's own `Startup.upk` (zero game payloads committed;
/// AI-assisted (Antigravity / Gemini 4 Neon); `UNVERIFIED` AS2 row-method wiring).
#[derive(Debug, Clone)]
pub struct OptionsMenuSwfBundle {
    pub options_swf: Vec<u8>,
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
}

/// Extracts and converts Borderlands 2's real `UI_Options.Options` Scaleform movie from
/// `Startup.upk` inside `cooked_dir`, reusing shared font/component virtual assets when provided
/// (or extracting them cleanly from `Startup.upk` + `WillowGame.upk` via `prepare_pause_menu_swf_bundle`).
pub fn prepare_options_swf_bundle(
    cooked_dir: &Path,
    shared_virtual_assets: Option<&BTreeMap<String, Vec<u8>>>,
) -> Result<OptionsMenuSwfBundle, String> {
    let startup_path = ow_core::install::resolve_or_join(cooked_dir, "Startup.upk")
        .map_err(|e| format!("resolving Startup.upk for UI_Options.Options: {e}"))?;
    let startup = Package::load(&startup_path)
        .map_err(|e| format!("loading Startup.upk for UI_Options.Options: {e}"))?;
    let exp_idx = ow_assets::swf_movie::find_swf_movie(&startup, "UI_Options.Options")
        .map_err(|e| format!("searching Startup.upk for UI_Options.Options: {e}"))?
        .ok_or_else(|| "UI_Options.Options SwfMovie export not found in Startup.upk".to_string())?;
    let extracted = ow_assets::swf_movie::extract_swf_movie_cached(&startup, exp_idx)
        .map_err(|e| format!("extracting UI_Options.Options payload: {e}"))?;
    let textures = ow_assets::swf_movie::extract_swf_movie_textures(&startup, &extracted, cooked_dir)
        .map_err(|e| format!("extracting UI_Options.Options textures: {e}"))?;

    let mut virtual_assets = match shared_virtual_assets {
        Some(existing) => existing.clone(),
        None => {
            if let Some(game_root) = cooked_dir.parent().and_then(|p| p.parent()) {
                ow_assets::swf_movie::prepare_pause_menu_swf_bundle(game_root)
                    .map(|b| b.virtual_assets)
                    .unwrap_or_default()
            } else {
                BTreeMap::new()
            }
        }
    };
    if let Some(fonts) = virtual_assets.get("gfxfontlib.swf").cloned() {
        virtual_assets
            .entry("UI_Options/gfxfontlib.swf".to_string())
            .or_insert(fonts);
    }

    let opts = ow_assets::swf_movie::ConvertOptions {
        textures: &textures,
        localization: None,
        font_libraries: None,
    };
    let converted = ow_assets::swf_movie::convert_gfx_to_swf(&extracted.raw_data, &opts)
        .map_err(|e| format!("converting UI_Options.Options GFX->SWF: {e}"))?;

    Ok(OptionsMenuSwfBundle {
        options_swf: converted.bytes,
        virtual_assets,
    })
}

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native `UI_Options.Options` movie
/// running inside [`RuffleMoviePlayer`] (`menu.header.headerText`, `menu.list`, `menu.optionsHints`,
/// `menu.tooltips`, `menu.pauseMenuDeco`; `UNVERIFIED` host AS2 wiring; AI-assisted (Antigravity /
/// Gemini 4 Neon)).
pub struct Bl2OptionsMovieDriver {
    movie: MovieHandle,
    booted: bool,
    has_menu: bool,
    has_header: bool,
    has_list: bool,
    has_tooltips: bool,
    has_hints: bool,
    has_pause_deco: bool,
    last_state_hash: Option<u64>,
    last_category: Option<OptionsCategory>,
    last_row_labels: Vec<String>,
    last_selected: Option<usize>,
    /// `(logical_row_index, stage_rect_f32)` hit targets for the currently visible rows (accounting
    /// for `menu.list.scrollPosition` on real `UI_Options.Options` SWFs, or fallback rects in tests).
    visible_hit_rects: Vec<(usize, [f32; 4])>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2OptionsMovieDriver {
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            has_menu: false,
            has_header: false,
            has_list: false,
            has_tooltips: false,
            has_hints: false,
            has_pause_deco: false,
            last_state_hash: None,
            last_category: None,
            last_row_labels: Vec::new(),
            last_selected: None,
            visible_hit_rects: Vec::new(),
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    pub fn boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        if self.booted {
            return Ok(());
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
                "UI_Options.Options did not finish loading frames within boot budget".to_string(),
            ));
        }
        let total = self.get_number(player, "_totalframes")?;
        if total.is_finite() && total > 1.0 {
            let target = total.round().min(7.0);
            let _ = self.invoke_raw(player, "gotoAndStop", &[AsValue::Number(target)]);
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        self.has_menu = self.clip_exists(player, "menu")?;
        self.has_header = self.has_menu && self.clip_exists(player, "menu.header.headerText")?;
        self.has_list = self.has_menu && self.clip_exists(player, "menu.list")?;
        self.has_tooltips = self.has_menu && self.clip_exists(player, "menu.tooltips")?;
        self.has_hints = self.has_menu && self.clip_exists(player, "menu.optionsHints")?;
        self.has_pause_deco = self.has_menu && self.clip_exists(player, "menu.pauseMenuDeco")?;
        if self.has_pause_deco {
            // Keep `menu.pauseMenuDeco` hidden on live Front-End `Menumap` so the narrow 1080 px
            // dark backing box never clips on 16:9 viewports (`02_menumap_options_open.png`).
            let _ = self.set_bool(player, "menu.pauseMenuDeco._visible", false);
        }
        self.booted = true;
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        self.last_frames_stepped = player.frames_stepped(self.movie).unwrap_or(0);
        Ok(())
    }

    pub fn sync_options(
        &mut self,
        player: &mut RuffleMoviePlayer,
        options_menu: &OptionsMenuState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.boot(player)?;
        }
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        hash_options_menu_state(&mut h, options_menu);
        let state_changed = self.last_state_hash != Some(h);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(false);
        }
        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        let rows = options_menu.rows();
        let labels = options_menu.row_labels();
        let selected = options_menu.selected.min(rows.len().saturating_sub(1));

        if !state_changed {
            if frame_advanced {
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if self.has_list && !rows.is_empty() {
                    let _ = self.set_number(player, "menu.list.focused", 1.0);
                    let _ = self.set_bool(player, "menu.list.displayFocus", true);
                    let _ = self.set_number(player, "menu.list.selectedIndex", selected as f64);
                    let _ = self.invoke_raw(
                        player,
                        "menu.list.scrollToIndex",
                        &[AsValue::Number(selected as f64)],
                    );
                }
                let _ = self.refresh_hit_targets(player, rows.len());
            }
            return Ok(false);
        }

        if self.has_menu {
            let _ = self.set_bool(player, "menu._visible", true);
        }
        if self.has_pause_deco {
            // Keep `menu.pauseMenuDeco` hidden on live Front-End `Menumap` so the narrow 1080 px
            // dark backing box never clips on 16:9 viewports (`02_menumap_options_open.png`).
            let _ = self.set_bool(player, "menu.pauseMenuDeco._visible", false);
        }
        if self.has_header {
            let header_html = format!(
                "<p align=\"left\"><font face=\"{MENU_HEADER_FONT}\" size=\"{MENU_HEADER_SIZE}\" color=\"{MENU_HEADER_COLOR}\">{}</font></p>",
                escape_flash_html(options_menu.header_title()),
            );
            let _ = self.set_bool(player, "menu.header.headerText.embedFonts", true);
            let _ = self.set_html_text(player, "menu.header.headerText", &header_html);
        }

        if self.has_list {
            let rebuilt = self.last_row_labels != labels;
            let same_tab_value_edit = rebuilt
                && self.last_category == Some(options_menu.category)
                && self.last_row_labels.len() == labels.len()
                && !labels.is_empty();
            let saved_scroll = if same_tab_value_edit {
                let s = self.get_number(player, "menu.list.scrollPosition")?;
                if s.is_finite() && s >= 0.0 {
                    Some(s)
                } else {
                    None
                }
            } else {
                None
            };
            if rebuilt {
                let _ = self.invoke_raw(player, "menu.list.ClearListItems", &[]);
                for label in &labels {
                    let _ = self.invoke_raw(
                        player,
                        "menu.list.AddListItem",
                        &[
                            AsValue::String(label.clone()),
                            AsValue::Bool(false),
                            AsValue::Bool(false),
                        ],
                    );
                }
                let _ = self.invoke_raw(player, "menu.list.CommitListItems", &[]);
                let _ = self.invoke_raw(player, "menu.list.validateNow", &[]);
                if same_tab_value_edit {
                    // Never jump/flash to row 0 when adjusting a slider or toggle in-place:
                    // restore scrollPosition and immediately re-select `selected` below.
                    if let Some(scroll) = saved_scroll {
                        let _ = self.set_number(player, "menu.list.scrollPosition", scroll);
                    }
                } else {
                    let _ = self.invoke_raw(player, "menu.list.FocusFirstAvailableListItem", &[]);
                }
                self.last_row_labels = labels;
                self.last_category = Some(options_menu.category);
                self.last_selected = None;
            }
            if !rows.is_empty() && (rebuilt || self.last_selected != Some(selected)) {
                let _ = self.set_number(player, "menu.list.focused", 1.0);
                let _ = self.set_bool(player, "menu.list.displayFocus", true);
                let _ = self.set_number(player, "menu.list.selectedIndex", selected as f64);
                let _ = self.invoke_raw(
                    player,
                    "menu.list.scrollToIndex",
                    &[AsValue::Number(selected as f64)],
                );
                let _ = self.invoke_raw(player, "menu.list.changeFocus", &[]);
                self.last_selected = Some(selected);
            }
        }

        if self.has_hints {
            let hint_html = format!(
                "<p align=\"left\"><font face=\"$WillowBody\" size=\"15\" color=\"#E6F2FA\">{}</font></p>",
                escape_flash_html(options_menu.selected_subtitle()),
            );
            let _ = self.set_bool(player, "menu.optionsHints._visible", true);
            let _ = self.set_bool(player, "menu.optionsHints.embedFonts", true);
            let _ = self.set_html_text(player, "menu.optionsHints", &hint_html);
        }

        if self.has_tooltips {
            let tip_html = options_menu.tooltip_html();
            let _ = self.set_bool(player, "menu.tooltips.embedFonts", true);
            let _ = self.set_html_text(player, "menu.tooltips", &tip_html);
        }

        let _ = self.refresh_hit_targets(player, rows.len());

        self.last_state_hash = Some(h);
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        Ok(true)
    }

    fn refresh_hit_targets(
        &mut self,
        player: &mut RuffleMoviePlayer,
        row_count: usize,
    ) -> Result<(), MovieError> {
        self.visible_hit_rects.clear();
        if row_count == 0 {
            return Ok(());
        }
        if self.has_list {
            let scroll_raw = self.get_number(player, "menu.list.scrollPosition")?;
            let scroll_pos = if scroll_raw.is_finite() && scroll_raw >= 0.0 {
                (scroll_raw.round() as usize).min(row_count.saturating_sub(1))
            } else {
                0
            };
            let max_probe = row_count.min(24);
            let mut measured: Vec<(usize, ClipBounds)> = Vec::new();
            let mut min_h = f64::INFINITY;
            for vis_idx in 0..max_probe {
                let logical_idx = scroll_pos + vis_idx;
                if logical_idx >= row_count {
                    break;
                }
                let path = format!("menu.list.renderers.{vis_idx}");
                if let Some(b) = self.read_bounds_root(player, &path)?
                    && b.width() > 20.0
                    && b.height() > 8.0
                    && b.height() < 100.0
                {
                    if b.height() < min_h {
                        min_h = b.height();
                    }
                    measured.push((vis_idx, b));
                } else if !measured.is_empty() {
                    break;
                }
            }
            if !measured.is_empty() {
                let mut strides: Vec<f64> = Vec::new();
                for pair in measured.windows(2) {
                    let (i0, b0) = pair[0];
                    let (i1, b1) = pair[1];
                    let step = (b1.y_min - b0.y_min) / ((i1 - i0) as f64);
                    if step.is_finite() && step > 8.0 && step < 100.0 {
                        strides.push(step);
                    }
                }
                let row_h_prop = self.get_number(player, "menu.list.rowHeight")?;
                let y_stride = if !strides.is_empty() {
                    strides.sort_by(|a, b| a.total_cmp(b));
                    strides[strides.len() / 2]
                } else if row_h_prop.is_finite() && row_h_prop > 8.0 && row_h_prop < 100.0 {
                    row_h_prop
                } else {
                    min_h
                };
                let slot_h = min_h.min(y_stride * 0.96).max(8.0);
                let (ref_vis, ref_b) = measured
                    .iter()
                    .copied()
                    .min_by(|a, b| a.1.height().total_cmp(&b.1.height()))
                    .unwrap_or(measured[0]);
                let y_start = ref_b.y_min - (ref_vis as f64) * y_stride;
                for (vis_idx, b) in measured {
                    let logical_idx = scroll_pos + vis_idx;
                    if logical_idx >= row_count {
                        break;
                    }
                    let rect = if b.height() <= min_h * 1.08 {
                        [
                            b.x_min as f32,
                            b.y_min as f32,
                            b.x_max as f32,
                            (b.y_min + slot_h) as f32,
                        ]
                    } else {
                        let y0 = y_start + (vis_idx as f64) * y_stride;
                        [
                            ref_b.x_min as f32,
                            y0 as f32,
                            ref_b.x_max as f32,
                            (y0 + slot_h) as f32,
                        ]
                    };
                    self.visible_hit_rects.push((logical_idx, rect));
                }
                return Ok(());
            }
        }
        for idx in 0..row_count {
            self.visible_hit_rects
                .push((idx, fallback_row_rect(idx, row_count)));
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

    /// Read-only hover hit-test returning the logical row index without mutating
    /// `options_menu.selected`, preventing drawer-vs-world snap-back flicker (**UNVERIFIED**).
    pub fn hover_index_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &OptionsMenuState,
    ) -> Option<usize> {
        if !norm_x.is_finite()
            || !norm_y.is_finite()
            || !(0.0..=1.0).contains(&norm_x)
            || !(0.0..=1.0).contains(&norm_y)
        {
            return None;
        }
        let sx = norm_x * (PAUSE_STAGE_WIDTH as f32);
        let sy = norm_y * (PAUSE_STAGE_HEIGHT as f32);
        let row_count = options_menu.row_count();
        if !self.visible_hit_rects.is_empty() {
            for &(logical_idx, rect) in &self.visible_hit_rects {
                if logical_idx < row_count && point_in_rect(sx, sy, rect) {
                    return Some(logical_idx);
                }
            }
            return None;
        }
        for idx in 0..row_count {
            let rect = fallback_row_rect(idx, row_count);
            if point_in_rect(sx, sy, rect) {
                return Some(idx);
            }
        }
        None
    }

    pub fn hover_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &mut OptionsMenuState,
    ) -> Option<usize> {
        let idx = self.hover_index_at(norm_x, norm_y, options_menu)?;
        options_menu.hover_row(idx)
    }

    pub fn click_at(
        &self,
        norm_x: f32,
        norm_y: f32,
        options_menu: &mut OptionsMenuState,
    ) -> Option<OptionsMenuAction> {
        if !norm_x.is_finite()
            || !norm_y.is_finite()
            || !(0.0..=1.0).contains(&norm_x)
            || !(0.0..=1.0).contains(&norm_y)
        {
            return None;
        }
        let sx = norm_x * (PAUSE_STAGE_WIDTH as f32);
        let sy = norm_y * (PAUSE_STAGE_HEIGHT as f32);
        let row_count = options_menu.row_count();
        if !self.visible_hit_rects.is_empty() {
            for &(logical_idx, rect) in &self.visible_hit_rects {
                if logical_idx < row_count && point_in_rect(sx, sy, rect) {
                    let w = (rect[2] - rect[0]).max(1.0);
                    let ratio = ((sx - rect[0]) / w).clamp(0.0, 1.0);
                    return options_menu.click_row(logical_idx, ratio);
                }
            }
            return None;
        }
        for idx in 0..row_count {
            let rect = fallback_row_rect(idx, row_count);
            if point_in_rect(sx, sy, rect) {
                let w = (rect[2] - rect[0]).max(1.0);
                let ratio = ((sx - rect[0]) / w).clamp(0.0, 1.0);
                return options_menu.click_row(idx, ratio);
            }
        }
        None
    }

    fn clip_exists(&mut self, player: &mut RuffleMoviePlayer, path: &str) -> Result<bool, MovieError> {
        let name = player.get_variable(self.movie, &format!("{path}._name"))?;
        self.avm_calls_total += 1;
        if matches!(name, AsValue::String(ref s) if !s.is_empty()) {
            return Ok(true);
        }
        let x = player.get_variable(self.movie, &format!("{path}._x"))?;
        self.avm_calls_total += 1;
        Ok(matches!(x, AsValue::Number(n) if n.is_finite()))
    }

    fn invoke_raw(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        self.avm_calls_total += 1;
        player.invoke(self.movie, path, args)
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

    fn set_html_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        html: &str,
    ) -> Result<(), MovieError> {
        let _ = player.set_variable(self.movie, &format!("{path}.html"), AsValue::Bool(true));
        self.avm_calls_total += 1;
        player.set_variable(
            self.movie,
            &format!("{path}.htmlText"),
            AsValue::String(html.to_string()),
        )?;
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

// ------------------------------------------------------------------------------------------------
// Wave 23 Shell UX Polish: Typed Audio Mixer Sliders & Accessibility Options (`UNVERIFIED`)
// ------------------------------------------------------------------------------------------------

/// Minimum integer slider value (`0` = muted; **UNVERIFIED** host UI range).
pub const AUDIO_SLIDER_MIN: u8 = 0;
/// Maximum integer slider value (`100` = full linear gain; **UNVERIFIED** host UI range).
pub const AUDIO_SLIDER_MAX: u8 = 100;
/// Default master audio slider value matching [`HOST_OPTION_MASTER_VOLUME_DEFAULT`] (**UNVERIFIED**).
pub const AUDIO_SLIDER_DEFAULT_MASTER: u8 = 85;
/// Default music audio slider value matching [`HOST_OPTION_MUSIC_VOLUME_DEFAULT`] (**UNVERIFIED**).
pub const AUDIO_SLIDER_DEFAULT_MUSIC: u8 = 70;
/// Default SFX audio slider value matching [`HOST_OPTION_SFX_VOLUME_DEFAULT`] (**UNVERIFIED**).
pub const AUDIO_SLIDER_DEFAULT_SFX: u8 = 85;
/// Default dialogue audio slider value matching [`HOST_OPTION_VOICE_VOLUME_DEFAULT`] (**UNVERIFIED**).
pub const AUDIO_SLIDER_DEFAULT_DIALOGUE: u8 = 90;

/// Minimum accessibility FOV slider value in degrees (**UNVERIFIED** host range).
pub const ACCESSIBILITY_FOV_MIN_DEG: f32 = 70.0;
/// Maximum accessibility FOV slider value in degrees (**UNVERIFIED** host range).
pub const ACCESSIBILITY_FOV_MAX_DEG: f32 = 110.0;
/// Default accessibility FOV slider value in degrees (**UNVERIFIED** host default).
pub const ACCESSIBILITY_FOV_DEFAULT_DEG: f32 = 90.0;
/// Minimum camera shake scale (`0.0` = disabled; **UNVERIFIED** host range).
pub const ACCESSIBILITY_CAMERA_SHAKE_MIN: f32 = 0.0;
/// Maximum camera shake scale (`1.0` = full shake; **UNVERIFIED** host range).
pub const ACCESSIBILITY_CAMERA_SHAKE_MAX: f32 = 1.0;
/// Default camera shake scale (**UNVERIFIED** host default).
pub const ACCESSIBILITY_CAMERA_SHAKE_DEFAULT: f32 = 1.0;

/// Identifies one typed mixer slider channel in [`AudioMixerSliders`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioMixerChannel {
    Master,
    Music,
    Sfx,
    Dialogue,
}

impl AudioMixerChannel {
    /// All four mixer channels in display order.
    pub const ALL: [Self; 4] = [Self::Master, Self::Music, Self::Sfx, Self::Dialogue];

    /// Display label for options rows (**UNVERIFIED** host copy).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Master => "MASTER VOLUME",
            Self::Music => "MUSIC VOLUME",
            Self::Sfx => "SFX VOLUME",
            Self::Dialogue => "DIALOGUE VOLUME",
        }
    }
}

/// Converts a `0..=100` integer slider value into a finite linear gain in `0.0..=1.0` (**UNVERIFIED**).
pub fn linear_gain_from_slider(value: u8) -> f32 {
    let clamped = value.min(AUDIO_SLIDER_MAX);
    let gain = f32::from(clamped) / f32::from(AUDIO_SLIDER_MAX);
    if gain.is_finite() {
        gain.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn slider_from_linear_gain(gain: f32, default_slider: u8) -> u8 {
    if !gain.is_finite() {
        return default_slider.min(AUDIO_SLIDER_MAX);
    }
    let scaled = gain.clamp(0.0, 1.0) * f32::from(AUDIO_SLIDER_MAX);
    let rounded = (scaled + 0.5).floor();
    if rounded.is_finite() {
        (rounded as i32).clamp(i32::from(AUDIO_SLIDER_MIN), i32::from(AUDIO_SLIDER_MAX)) as u8
    } else {
        default_slider.min(AUDIO_SLIDER_MAX)
    }
}

/// Typed `0..=100` audio mixer slider state with finite linear gain conversion (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioMixerSliders {
    master: u8,
    music: u8,
    sfx: u8,
    dialogue: u8,
}

impl Default for AudioMixerSliders {
    fn default() -> Self {
        Self {
            master: AUDIO_SLIDER_DEFAULT_MASTER,
            music: AUDIO_SLIDER_DEFAULT_MUSIC,
            sfx: AUDIO_SLIDER_DEFAULT_SFX,
            dialogue: AUDIO_SLIDER_DEFAULT_DIALOGUE,
        }
    }
}

impl AudioMixerSliders {
    /// Creates clamped `0..=100` mixer sliders.
    pub const fn new(master: u8, music: u8, sfx: u8, dialogue: u8) -> Self {
        Self {
            master: if master > AUDIO_SLIDER_MAX {
                AUDIO_SLIDER_MAX
            } else {
                master
            },
            music: if music > AUDIO_SLIDER_MAX {
                AUDIO_SLIDER_MAX
            } else {
                music
            },
            sfx: if sfx > AUDIO_SLIDER_MAX {
                AUDIO_SLIDER_MAX
            } else {
                sfx
            },
            dialogue: if dialogue > AUDIO_SLIDER_MAX {
                AUDIO_SLIDER_MAX
            } else {
                dialogue
            },
        }
    }

    pub const fn master(&self) -> u8 {
        self.master
    }

    pub const fn music(&self) -> u8 {
        self.music
    }

    pub const fn sfx(&self) -> u8 {
        self.sfx
    }

    pub const fn dialogue(&self) -> u8 {
        self.dialogue
    }

    /// Reads the `0..=100` integer slider value for `channel`.
    pub const fn get(&self, channel: AudioMixerChannel) -> u8 {
        match channel {
            AudioMixerChannel::Master => self.master,
            AudioMixerChannel::Music => self.music,
            AudioMixerChannel::Sfx => self.sfx,
            AudioMixerChannel::Dialogue => self.dialogue,
        }
    }

    /// Sets `channel` to `value`, clamped into `0..=100`.
    pub fn set(&mut self, channel: AudioMixerChannel, value: u8) {
        let clamped = value.min(AUDIO_SLIDER_MAX);
        match channel {
            AudioMixerChannel::Master => self.master = clamped,
            AudioMixerChannel::Music => self.music = clamped,
            AudioMixerChannel::Sfx => self.sfx = clamped,
            AudioMixerChannel::Dialogue => self.dialogue = clamped,
        }
    }

    /// Nudges `channel` by `delta` and clamps cleanly into `0..=100`.
    pub fn adjust(&mut self, channel: AudioMixerChannel, delta: i16) {
        let cur = i16::from(self.get(channel));
        let next = cur
            .saturating_add(delta)
            .clamp(i16::from(AUDIO_SLIDER_MIN), i16::from(AUDIO_SLIDER_MAX)) as u8;
        self.set(channel, next);
    }

    /// Returns the raw finite linear gain (`0.0..=1.0`) for `channel`.
    pub fn channel_gain(&self, channel: AudioMixerChannel) -> f32 {
        linear_gain_from_slider(self.get(channel))
    }

    /// Returns the effective finite linear gain (`0.0..=1.0`) with master attenuation applied to
    /// `Music`, `Sfx`, and `Dialogue`.
    pub fn effective_gain(&self, channel: AudioMixerChannel) -> f32 {
        let g = self.channel_gain(channel);
        if channel == AudioMixerChannel::Master {
            return g;
        }
        let m = self.channel_gain(AudioMixerChannel::Master);
        let prod = m * g;
        if prod.is_finite() {
            prod.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Returns `[master, music, sfx, dialogue]` raw linear gains (`0.0..=1.0`).
    pub fn all_gains(&self) -> [f32; 4] {
        [
            self.channel_gain(AudioMixerChannel::Master),
            self.channel_gain(AudioMixerChannel::Music),
            self.channel_gain(AudioMixerChannel::Sfx),
            self.channel_gain(AudioMixerChannel::Dialogue),
        ]
    }

    /// Returns `[master, music_eff, sfx_eff, dialogue_eff]` master-multiplied linear gains.
    pub fn effective_gains(&self) -> [f32; 4] {
        [
            self.effective_gain(AudioMixerChannel::Master),
            self.effective_gain(AudioMixerChannel::Music),
            self.effective_gain(AudioMixerChannel::Sfx),
            self.effective_gain(AudioMixerChannel::Dialogue),
        ]
    }

    /// Converts sanitized [`HostUserOptions`] volume floats into `0..=100` integer sliders.
    pub fn from_host_options(opts: &HostUserOptions) -> Self {
        Self::new(
            slider_from_linear_gain(opts.master_volume, AUDIO_SLIDER_DEFAULT_MASTER),
            slider_from_linear_gain(opts.music_volume, AUDIO_SLIDER_DEFAULT_MUSIC),
            slider_from_linear_gain(opts.sfx_volume, AUDIO_SLIDER_DEFAULT_SFX),
            slider_from_linear_gain(opts.voice_volume, AUDIO_SLIDER_DEFAULT_DIALOGUE),
        )
    }

    /// Writes finite linear gain curves back into `opts`.
    pub fn apply_to_host_options(&self, opts: &mut HostUserOptions) {
        opts.master_volume = self.channel_gain(AudioMixerChannel::Master);
        opts.music_volume = self.channel_gain(AudioMixerChannel::Music);
        opts.sfx_volume = self.channel_gain(AudioMixerChannel::Sfx);
        opts.voice_volume = self.channel_gain(AudioMixerChannel::Dialogue);
    }
}

/// Typed gameplay & accessibility settings (`fov_deg: 70..=110`, `camera_shake_scale: 0.0..=1.0`,
/// `subtitles_enabled`; **UNVERIFIED** host defaults and ranges).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GameplayAccessibilityOptions {
    pub fov_deg: f32,
    pub camera_shake_scale: f32,
    pub subtitles_enabled: bool,
}

impl Default for GameplayAccessibilityOptions {
    fn default() -> Self {
        Self {
            fov_deg: ACCESSIBILITY_FOV_DEFAULT_DEG,
            camera_shake_scale: ACCESSIBILITY_CAMERA_SHAKE_DEFAULT,
            subtitles_enabled: true,
        }
    }
}

impl GameplayAccessibilityOptions {
    /// Creates sanitized gameplay accessibility options, replacing `NaN`/`±Inf` with defaults
    /// and clamping finite inputs inside their documented ranges.
    pub fn new(fov_deg: f32, camera_shake_scale: f32, subtitles_enabled: bool) -> Self {
        Self {
            fov_deg,
            camera_shake_scale,
            subtitles_enabled,
        }
        .sanitized()
    }

    /// Returns a strictly finite, range-clamped copy.
    pub fn sanitized(self) -> Self {
        Self {
            fov_deg: sanitize_host_option_f32(
                self.fov_deg,
                ACCESSIBILITY_FOV_MIN_DEG,
                ACCESSIBILITY_FOV_MAX_DEG,
                ACCESSIBILITY_FOV_DEFAULT_DEG,
            ),
            camera_shake_scale: sanitize_host_option_f32(
                self.camera_shake_scale,
                ACCESSIBILITY_CAMERA_SHAKE_MIN,
                ACCESSIBILITY_CAMERA_SHAKE_MAX,
                ACCESSIBILITY_CAMERA_SHAKE_DEFAULT,
            ),
            subtitles_enabled: self.subtitles_enabled,
        }
    }

    /// Sets `fov_deg` safely (non-finite resets to default; finite clamps to `70.0..=110.0`).
    pub fn set_fov_deg(&mut self, fov_deg: f32) {
        self.fov_deg = sanitize_host_option_f32(
            fov_deg,
            ACCESSIBILITY_FOV_MIN_DEG,
            ACCESSIBILITY_FOV_MAX_DEG,
            ACCESSIBILITY_FOV_DEFAULT_DEG,
        );
    }

    /// Nudges `fov_deg` by a finite `delta_deg`, clamped to `70.0..=110.0`.
    pub fn adjust_fov_deg(&mut self, delta_deg: f32) {
        if !delta_deg.is_finite() {
            return;
        }
        let base = sanitize_host_option_f32(
            self.fov_deg,
            ACCESSIBILITY_FOV_MIN_DEG,
            ACCESSIBILITY_FOV_MAX_DEG,
            ACCESSIBILITY_FOV_DEFAULT_DEG,
        );
        self.set_fov_deg(base + delta_deg);
    }

    /// Sets `camera_shake_scale` safely (non-finite resets to default; finite clamps to `0.0..=1.0`).
    pub fn set_camera_shake_scale(&mut self, scale: f32) {
        self.camera_shake_scale = sanitize_host_option_f32(
            scale,
            ACCESSIBILITY_CAMERA_SHAKE_MIN,
            ACCESSIBILITY_CAMERA_SHAKE_MAX,
            ACCESSIBILITY_CAMERA_SHAKE_DEFAULT,
        );
    }

    /// Nudges `camera_shake_scale` by a finite `delta`, clamped to `0.0..=1.0`.
    pub fn adjust_camera_shake_scale(&mut self, delta: f32) {
        if !delta.is_finite() {
            return;
        }
        let base = sanitize_host_option_f32(
            self.camera_shake_scale,
            ACCESSIBILITY_CAMERA_SHAKE_MIN,
            ACCESSIBILITY_CAMERA_SHAKE_MAX,
            ACCESSIBILITY_CAMERA_SHAKE_DEFAULT,
        );
        self.set_camera_shake_scale(base + delta);
    }

    /// Scales a raw camera shake magnitude by `camera_shake_scale`, returning `0.0` for non-finite inputs.
    pub fn scale_shake(&self, raw_shake: f32) -> f32 {
        if !raw_shake.is_finite() {
            return 0.0;
        }
        let scale = self.sanitized().camera_shake_scale;
        let scaled = raw_shake * scale;
        if scaled.is_finite() { scaled } else { 0.0 }
    }

    /// Extracts sanitized FOV and subtitle settings from [`HostUserOptions`] (camera shake uses
    /// [`ACCESSIBILITY_CAMERA_SHAKE_DEFAULT`] until persisted).
    pub fn from_host_options(opts: &HostUserOptions) -> Self {
        Self::new(
            opts.fov_deg,
            ACCESSIBILITY_CAMERA_SHAKE_DEFAULT,
            opts.subtitles_enabled,
        )
    }

    /// Writes sanitized `fov_deg` and `subtitles_enabled` back into `opts`.
    pub fn apply_to_host_options(&self, opts: &mut HostUserOptions) {
        let s = self.sanitized();
        opts.fov_deg = s.fov_deg;
        opts.subtitles_enabled = s.subtitles_enabled;
    }
}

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
        init_child(&mut asm, &["menu", "lobbyMenuDeco"], "logo");
        init_child(&mut asm, &["menu"], "inner");
        set_num(&mut asm, &["menu", "inner"], "_x", 640);
        set_num(&mut asm, &["menu", "inner"], "_y", 360);
        init_child(&mut asm, &["menu", "inner"], "menuHeader");
        init_child(&mut asm, &["menu", "inner", "menuHeader"], "menuHeaderText");
        init_child(&mut asm, &["menu", "inner"], "tooltips");
        init_child(&mut asm, &["menu", "inner"], "playerList");
        init_child(&mut asm, &["menu", "inner", "playerList"], "moreUp");
        init_child(&mut asm, &["menu", "inner", "playerList"], "moreDown");
        init_child(&mut asm, &["menu", "inner", "playerList"], "clipEntry1");
        init_child(&mut asm, &["menu", "inner", "playerList", "clipEntry1"], "playerInfo");
        init_child(
            &mut asm,
            &["menu", "inner", "playerList", "clipEntry1", "playerInfo"],
            "gamertag",
        );
        for row in ["clipEntry2", "clipEntry3", "clipEntry4"] {
            init_child(&mut asm, &["menu", "inner", "playerList"], row);
            init_child(&mut asm, &["menu", "inner", "playerList", row], "messagePrompt");
            init_child(
                &mut asm,
                &["menu", "inner", "playerList", row, "messagePrompt"],
                "inner",
            );
            init_child(
                &mut asm,
                &["menu", "inner", "playerList", row, "messagePrompt", "inner"],
                "dispText",
            );
        }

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
            &["menu", "lobbyMenuDeco"],
            "gotoAndStop",
            &["frame"],
            &[("rec_lobby_frame", "frame")],
        );
        {
            // menu.lobbyMenuDeco.attachMovie(linkage, inst, depth) records args & creates child
            let mut body = Vec::new();
            for &(dst, param) in &[
                ("rec_attach_linkage", "linkage"),
                ("rec_attach_name", "inst"),
                ("rec_attach_depth", "depth"),
            ] {
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, dst);
                push_str(&mut body, param);
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
            }
            // _root.menu.lobbyMenuDeco[inst] = {}
            push_str(&mut body, "_root");
            body.push(OP_GET_VAR);
            push_str(&mut body, "menu");
            body.push(OP_GET_MEMBER);
            push_str(&mut body, "lobbyMenuDeco");
            body.push(OP_GET_MEMBER);
            push_str(&mut body, "inst");
            body.push(OP_GET_VAR);
            push_i32(&mut body, 0);
            body.push(OP_INIT_OBJECT);
            body.push(OP_SET_MEMBER);
            body.push(OP_END);

            let params = ["linkage", "inst", "depth"];
            let mut hdr = Vec::new();
            hdr.push(0);
            hdr.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for p in params {
                hdr.extend_from_slice(p.as_bytes());
                hdr.push(0);
            }
            hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());

            push_str(&mut asm, "_root");
            asm.push(OP_GET_VAR);
            for seg in ["menu", "lobbyMenuDeco"] {
                push_str(&mut asm, seg);
                asm.push(OP_GET_MEMBER);
            }
            push_str(&mut asm, "attachMovie");
            asm.push(OP_DEFINE_FUNCTION);
            asm.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            asm.extend_from_slice(&hdr);
            asm.extend_from_slice(&body);
            asm.push(OP_SET_MEMBER);
        }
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
                ("rec_pl_class_icon", "cls"),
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

            init_child(&mut asm, &[], "rec_list_disabled");
            define_recorder(&mut asm, &["menu", "inner", "list"], "ClearListItems", &[], &[]);
            {
                let mut body = Vec::new();
                // _root.rec_last_item = cap
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, "rec_last_item");
                push_str(&mut body, "cap");
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
                // _root.rec_list_disabled[cap] = dis
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, "rec_list_disabled");
                body.push(OP_GET_MEMBER);
                push_str(&mut body, "cap");
                body.push(OP_GET_VAR);
                push_str(&mut body, "dis");
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
                body.push(OP_END);

                let params = ["cap", "dis", "isnew"];
                let mut hdr = Vec::new();
                hdr.push(0);
                hdr.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for p in params {
                    hdr.extend_from_slice(p.as_bytes());
                    hdr.push(0);
                }
                hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());

                push_str(&mut asm, "_root");
                asm.push(OP_GET_VAR);
                for seg in ["menu", "inner", "list"] {
                    push_str(&mut asm, seg);
                    asm.push(OP_GET_MEMBER);
                }
                push_str(&mut asm, "AddListItem");
                asm.push(OP_DEFINE_FUNCTION);
                asm.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
                asm.extend_from_slice(&hdr);
                asm.extend_from_slice(&body);
                asm.push(OP_SET_MEMBER);
            }
            define_recorder(&mut asm, &["menu", "inner", "list"], "CommitListItems", &[], &[]);
            {
                // menu.inner.list.FocusFirstAvailableListItem() sets _root.rec_focus_first = 1
                let mut body = Vec::new();
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, "rec_focus_first");
                push_i32(&mut body, 1);
                body.push(OP_SET_MEMBER);
                body.push(OP_END);

                let mut hdr = Vec::new();
                hdr.push(0);
                hdr.extend_from_slice(&0u16.to_le_bytes());
                hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());

                push_str(&mut asm, "_root");
                asm.push(OP_GET_VAR);
                for seg in ["menu", "inner", "list"] {
                    push_str(&mut asm, seg);
                    asm.push(OP_GET_MEMBER);
                }
                push_str(&mut asm, "FocusFirstAvailableListItem");
                asm.push(OP_DEFINE_FUNCTION);
                asm.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
                asm.extend_from_slice(&hdr);
                asm.extend_from_slice(&body);
                asm.push(OP_SET_MEMBER);
            }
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

        // Wrap backwards from 0 -> 3 (`QuitToDesktop`, displayed as `"SAVE & QUIT"`).
        state.move_selection(-1);
        assert_eq!(state.selected, 3);
        assert_eq!(state.selected_entry(), Some(PauseMenuEntry::QuitToDesktop));
        assert_eq!(state.activate_selected(), Some(PauseMenuAction::QuitToDesktop));
        assert_eq!(PauseMenuEntry::QuitToDesktop.label(), "SAVE & QUIT");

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

        // 5-entry BL2 Pause Menu list & order (`SAVE & QUIT` for Pause save-and-return).
        let bl2_labels: Vec<&str> = PauseMenuEntry::BL2_PAUSE_ENTRIES
            .iter()
            .map(|e| e.label())
            .collect();
        assert_eq!(
            bl2_labels,
            vec!["RESUME", "NETWORK MODE", "OPTIONS", "ACHIEVEMENTS", "SAVE & QUIT"]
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
        // Header always reads clean "PAUSE" without map suffix, matching `DefineEditText` id 168
        // (`$WillowBody`, `size="18"`, `color="#A4E8F3"`, `align="left"`).
        let hdr = format_pause_header_html("SynthSector_P");
        assert!(hdr.contains(">PAUSE<"), "expected clean PAUSE header, got {hdr}");
        assert!(hdr.contains("face=\"$WillowBody\""), "expected $WillowBody header font, got {hdr}");
        assert!(hdr.contains("size=\"18\""), "expected size=18 header, got {hdr}");
        assert!(hdr.contains("color=\"#A4E8F3\""), "expected #A4E8F3 header color, got {hdr}");
        assert!(!hdr.contains("SYNTHSECTOR"), "must not append map name: {hdr}");

        for (page, expected) in [
            (FrontEndPage::Main, "MAIN MENU"),
            (FrontEndPage::SelectCharacter, "SELECT CHARACTER"),
            (FrontEndPage::Options, "OPTIONS"),
        ] {
            let fe_hdr = format_front_end_header_html(page);
            assert!(fe_hdr.contains("face=\"$WillowBody\""), "got {fe_hdr}");
            assert!(fe_hdr.contains("size=\"18\""), "got {fe_hdr}");
            assert!(fe_hdr.contains("color=\"#A4E8F3\""), "got {fe_hdr}");
            assert!(fe_hdr.contains(&format!(">{expected}<")), "got {fe_hdr}");
        }

        // Right-aligned 2-line tooltips.
        let tip = format_pause_tooltip_html(None);
        assert!(tip.contains("align=\"right\""), "expected right-aligned tooltips: {tip}");
        assert!(tip.contains("[Enter] Select   [Escape] Back"), "got {tip}");
        assert!(tip.contains("\n[N] Network Mode"), "expected 2-line tooltip: {tip}");

        assert_eq!(format_pause_slot_info(1, 4), "[1/4]");
        assert_eq!(format_pause_slot_info(0, 4), "[1/4]");
        assert_eq!(format_pause_slot_info(5, 4), "[4/4]");

        // Player-list row HTML helpers explicitly target exported `$WillowBody` & escape HTML.
        let gt_html = format_player_list_gamertag_html("Synth <A&B>");
        assert!(gt_html.contains("face=\"$WillowBody\""), "got {gt_html}");
        assert!(gt_html.contains("size=\"15\""), "got {gt_html}");
        assert!(gt_html.contains("color=\"#DBF3F6\""), "got {gt_html}");
        assert!(gt_html.contains("Synth &lt;A&amp;B&gt;"), "got {gt_html}");
        let pr_html = format_player_list_prompt_html("Action Skill: Phaselock");
        assert!(pr_html.contains("align=\"center\""), "got {pr_html}");
        assert!(pr_html.contains("face=\"$WillowBody\""), "got {pr_html}");
        assert!(pr_html.contains("size=\"15\""), "got {pr_html}");
        assert!(pr_html.contains("color=\"#FFFFFF\""), "got {pr_html}");
        assert!(pr_html.contains("Action Skill: Phaselock"), "got {pr_html}");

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
            AsValue::String("SAVE & QUIT".to_string())
        );
        // Pause playerList rows explicitly bind `$WillowBody` HTML with embedFonts=true.
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "menu.inner.playerList.clipEntry1.playerInfo.gamertag.embedFonts"
                )
                .unwrap(),
            AsValue::Bool(true)
        );
        match player
            .get_variable(
                handle,
                "menu.inner.playerList.clipEntry1.playerInfo.gamertag.htmlText",
            )
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("face=\"$WillowBody\""), "got {s}");
                assert!(s.contains("SynthRunner"), "got {s}");
            }
            other => panic!("expected gamertag htmlText, got {other:?}"),
        }
        for row in 2..=4 {
            assert_eq!(
                player
                    .get_variable(
                        handle,
                        &format!(
                            "menu.inner.playerList.clipEntry{row}.messagePrompt.inner.dispText.embedFonts"
                        ),
                    )
                    .unwrap(),
                AsValue::Bool(true)
            );
            match player
                .get_variable(
                    handle,
                    &format!(
                        "menu.inner.playerList.clipEntry{row}.messagePrompt.inner.dispText.htmlText"
                    ),
                )
                .unwrap()
            {
                AsValue::String(s) => {
                    assert!(s.contains("face=\"$WillowBody\""), "got {s}");
                    assert!(s.contains("Invite friend..."), "got {s}");
                }
                other => panic!("expected row {row} dispText htmlText, got {other:?}"),
            }
        }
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
    fn front_end_menu_state_navigation_character_select_options_and_back() {
        // Without a saved session, Continue is disabled and default selection is NewGame (1).
        let mut no_save = FrontEndMenuState::new(false);
        assert!(no_save.open);
        assert_eq!(no_save.page, FrontEndPage::Main);
        assert_eq!(no_save.selected_index, 1);
        assert!(no_save.is_entry_disabled(0));
        assert!(!no_save.is_entry_disabled(1));
        assert_eq!(
            no_save.entries(),
            vec![
                "CONTINUE",
                "NEW GAME",
                "MATCHMAKING",
                "NETWORK OPTIONS",
                "SOCIAL",
                "SELECT CHARACTER",
                "OPTIONS",
                "EXTRAS",
                "MODS",
                "QUIT",
            ]
        );
        // Selecting NEW GAME directly emits StartNewGame { class } (zero fake TitleMenusClik char-select page!).
        assert_eq!(
            no_save.activate_selected(),
            Some(FrontEndMenuAction::StartNewGame {
                class: VaultHunterClass::Siren,
            })
        );
        assert_eq!(no_save.page, FrontEndPage::Main);
        assert!(!no_save.new_game_select);

        // Wrapping up from NewGame (1) skips disabled Continue (0) and lands on Quit (9).
        no_save.move_selection(-1);
        assert_eq!(no_save.selected_index, 9);
        assert_eq!(no_save.activate_selected(), Some(FrontEndMenuAction::Quit));
        // Wrapping down from Quit (9) skips disabled Continue (0) and lands on NewGame (1).
        no_save.move_selection(1);
        assert_eq!(no_save.selected_index, 1);
        // Forcing index 0 while disabled cannot activate Continue.
        no_save.selected_index = 0;
        assert_eq!(no_save.activate_selected(), None);
        assert_eq!(no_save.back(), None);

        // With a saved session, Continue (0) is enabled and selected by default.
        let mut with_save = FrontEndMenuState::new(true);
        assert_eq!(with_save.selected_index, 0);
        assert!(!with_save.is_entry_disabled(0));
        assert_eq!(with_save.saved_slot_id, 1);
        assert_eq!(
            with_save.activate_selected(),
            Some(FrontEndMenuAction::ContinueSession { save_slot: 1 })
        );

        // Open Select Character (index 5) and traverse all 6 VaultHunterClass variants.
        with_save.move_selection(5);
        assert_eq!(with_save.selected_index, 5);
        assert_eq!(
            with_save.activate_selected(),
            Some(FrontEndMenuAction::OpenSelectCharacter)
        );
        assert_eq!(with_save.page, FrontEndPage::SelectCharacter);
        assert_eq!(with_save.entries().len(), 6);

        let expected_roster = [
            (
                VaultHunterClass::Siren,
                "Maya",
                "Siren",
                "Phaselock",
                "GD_Siren.Character.CharClass_Siren",
                true,
            ),
            (
                VaultHunterClass::Commando,
                "Axton",
                "Commando",
                "Sabre Turret",
                "GD_Soldier.Character.CharClass_Soldier",
                false,
            ),
            (
                VaultHunterClass::Gunzerker,
                "Salvador",
                "Gunzerker",
                "Gunzerking",
                "GD_Mercenary.Character.CharClass_Mercenary",
                false,
            ),
            (
                VaultHunterClass::Assassin,
                "Zer0",
                "Assassin",
                "Decepti0n",
                "GD_Assassin.Character.CharClass_Assassin",
                false,
            ),
            (
                VaultHunterClass::Mechromancer,
                "Gaige",
                "Mechromancer",
                "Deathtrap",
                "GD_Tulip_Mechromancer.Character.CharClass_Mechromancer",
                false,
            ),
            (
                VaultHunterClass::Psycho,
                "Krieg",
                "Psycho",
                "Buzz Axe Rampage",
                "GD_Lilac_Psycho.Character.CharClass_Psycho",
                false,
            ),
        ];

        for (idx, (cls, name, title, skill, path, playable)) in expected_roster.into_iter().enumerate() {
            assert_eq!(with_save.selected_index, idx);
            assert_eq!(cls.display_name(), name);
            assert_eq!(cls.class_title(), title);
            assert_eq!(cls.action_skill_name(), skill);
            assert_eq!(cls.character_class_path(), path);
            assert_eq!(cls.playable_in_vertical_slice(), playable);
            assert_eq!(
                with_save.activate_selected(),
                Some(FrontEndMenuAction::SelectVaultHunter { class: cls })
            );
            assert_eq!(with_save.selected_class, cls);
            with_save.move_selection(1);
        }
        // Wrapped back to index 0 (`Siren`).
        assert_eq!(with_save.selected_index, 0);
        assert_eq!(
            with_save.activate_selected(),
            Some(FrontEndMenuAction::SelectVaultHunter {
                class: VaultHunterClass::Siren,
            })
        );

        // Back from SelectCharacter returns to Main on index 5 (`SELECT CHARACTER`).
        assert_eq!(with_save.back(), Some(FrontEndMenuAction::BackToMain));
        assert_eq!(with_save.page, FrontEndPage::Main);
        assert_eq!(with_save.selected_index, 5);

        // Open Options (index 6) and verify real multi-category Options rows (not the 2-row stub!).
        with_save.move_selection(1);
        assert_eq!(
            with_save.activate_selected(),
            Some(FrontEndMenuAction::OpenOptions)
        );
        assert_eq!(with_save.page, FrontEndPage::Options);
        assert!(with_save.entries().len() >= 6);
        assert!(!with_save.entries()[0].contains("FAST WARP RESPAWN"));
        // Selecting BACK row returns to Main on index 6 (`OPTIONS`).
        with_save.selected_index = with_save.entry_count() - 1;
        assert_eq!(with_save.activate_selected(), Some(FrontEndMenuAction::BackToMain));
        assert_eq!(with_save.page, FrontEndPage::Main);
        assert_eq!(with_save.selected_index, 6);
    }

    #[test]
    fn synthetic_front_end_sync_sets_lobby_deco_headers_list_hit_testing_and_transitions_to_pause() {
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic TitleMenusClik SWF");

        let mut driver = Bl2PauseDriver::new(handle);
        let mut fe = FrontEndMenuState::new(false);
        fe.saved_character_summary = "LV 1 Synth Runner".to_string();

        // 1. Sync in Front-End Main mode (no save -> CONTINUE disabled, NEW GAME selected).
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync_front_end Main");
        assert!(driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "rec_deco_lobby").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_deco_pause").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "menu.lobbyMenuDeco._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "menu.pauseMenuDeco._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_list_disabled.CONTINUE").unwrap(),
            AsValue::Bool(true),
            "CONTINUE must be disabled when !has_saved_session"
        );
        assert_eq!(
            player.get_variable(handle, "rec_list_disabled.QUIT").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_last_item").unwrap(),
            AsValue::String("QUIT".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "menu.inner.list.selectedIndex").unwrap(),
            AsValue::Number(1.0)
        );
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains(">MAIN MENU<"), "got {s}"),
            other => panic!("expected Main header htmlText, got {other:?}"),
        }
        assert_eq!(
            player.get_variable(handle, "rec_pl_mission").unwrap(),
            AsValue::String("Borderlands 2".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_name").unwrap(),
            AsValue::String("Synth Runner".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_class_icon").unwrap(),
            AsValue::String("../ui_charactericons/sirenicon.swf".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_sticky").unwrap(),
            AsValue::Number(5.0),
            "Front-End Main playerList must configure header + host + 3 invite rows (5 total)"
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_last_invite_idx").unwrap(),
            AsValue::Number(4.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_invite_txt").unwrap(),
            AsValue::String("Invite friend...".to_string())
        );
        match player
            .get_variable(
                handle,
                "menu.inner.playerList.clipEntry1.playerInfo.gamertag.htmlText",
            )
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("face=\"$WillowBody\""), "got {s}");
                assert!(s.contains("Synth Runner"), "got {s}");
            }
            other => panic!("expected Front-End gamertag htmlText, got {other:?}"),
        }
        for row in 2..=4 {
            match player
                .get_variable(
                    handle,
                    &format!(
                        "menu.inner.playerList.clipEntry{row}.messagePrompt.inner.dispText.htmlText"
                    ),
                )
                .unwrap()
            {
                AsValue::String(s) => {
                    assert!(s.contains("face=\"$WillowBody\""), "got {s}");
                    assert!(s.contains("Invite friend..."), "got {s}");
                }
                other => panic!("expected Front-End row {row} dispText htmlText, got {other:?}"),
            }
        }
        match player
            .get_variable(handle, "menu.inner.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("[Enter] Select    [Escape] Back"), "got {s}");
                assert!(s.contains("[C] Select Character    [N] Network Mode"), "got {s}");
            }
            other => panic!("expected tooltips htmlText, got {other:?}"),
        }

        // Settle and verify 0 AVM1 calls while idle in Front-End mode.
        for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            driver.sync_front_end(&mut player, &fe).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let idle_calls = driver.avm_calls_total();
        for _ in 0..4 {
            driver.sync_front_end(&mut player, &fe).unwrap();
        }
        assert_eq!(
            driver.avm_calls_total(),
            idle_calls,
            "idle settled front-end driver must issue 0 AVM1 calls"
        );

        // 2. Mouse hover & click hit-testing reusing list bounds.
        let rects = driver.entry_hit_rects().to_vec();
        assert_eq!(rects.len(), FrontEndMenuEntry::ALL.len());
        let row_center = |idx: usize| -> (f32, f32) {
            let r = rects[idx];
            (
                (0.5 * (r[0] + r[2])) / (PAUSE_STAGE_WIDTH as f32),
                (0.5 * (r[1] + r[3])) / (PAUSE_STAGE_HEIGHT as f32),
            )
        };
        // Row 0 (`CONTINUE`) is disabled when !has_saved_session.
        let (x0, y0) = row_center(0);
        assert_eq!(driver.front_end_hover_at(x0, y0, &mut fe), None);
        assert_eq!(driver.front_end_click_at(x0, y0, &mut fe), None);
        // Hover & click Row 5 (`SELECT CHARACTER`) -> transitions to SelectCharacter page.
        let (x5, y5) = row_center(5);
        assert_eq!(driver.front_end_hover_at(x5, y5, &mut fe), Some(5));
        assert_eq!(fe.selected_index, 5);
        assert_eq!(
            driver.front_end_click_at(x5, y5, &mut fe),
            Some(FrontEndMenuAction::OpenSelectCharacter)
        );
        assert_eq!(fe.page, FrontEndPage::SelectCharacter);

        // 3. Sync SelectCharacter header & list + previewed Vault Hunter in playerList.
        fe.move_selection(1); // Axton (Commando)
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync_front_end SelectCharacter");
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains(">SELECT CHARACTER<"), "got {s}"),
            other => panic!("expected SelectCharacter header htmlText, got {other:?}"),
        }
        assert_eq!(
            player.get_variable(handle, "rec_pl_name").unwrap(),
            AsValue::String("Axton (Commando)".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_invite_txt").unwrap(),
            AsValue::String("Action Skill: Sabre Turret (Preview)".to_string())
        );

        // 4. Sync Options header & list.
        assert_eq!(fe.back(), Some(FrontEndMenuAction::BackToMain));
        fe.has_saved_session = true;
        fe.move_selection(1); // Options (3)
        assert_eq!(
            fe.activate_selected(),
            Some(FrontEndMenuAction::OpenOptions)
        );
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync_front_end Options");
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains(">OPTIONS<"), "got {s}"),
            other => panic!("expected Options header htmlText, got {other:?}"),
        }

        // 5. Seamlessly switch to Pause mode (`sync_state`) -> invalidates caches & flips deco!
        let mut pause = PauseMenuState::bl2_default()
            .with_active_mission("Synth Mission Beta")
            .with_player("SynthHero", 9);
        pause.open = true;
        assert!(driver.sync_state(&mut player, &pause).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_deco_lobby").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_deco_pause").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "menu.lobbyMenuDeco._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "menu.pauseMenuDeco._visible").unwrap(),
            AsValue::Bool(true)
        );
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains(">PAUSE<"), "got {s}"),
            other => panic!("expected Pause header htmlText, got {other:?}"),
        }
        assert_eq!(
            player.get_variable(handle, "rec_pl_mission").unwrap(),
            AsValue::String("Synth Mission Beta".to_string())
        );

        // 6. Switch back to Front-End with saved session enabled -> CONTINUE enabled again!
        assert_eq!(fe.back(), Some(FrontEndMenuAction::BackToMain));
        fe.selected_index = 0;
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync_front_end return from Pause");
        assert_eq!(
            player.get_variable(handle, "rec_deco_lobby").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_deco_pause").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_list_disabled.CONTINUE").unwrap(),
            AsValue::Bool(false),
            "CONTINUE must be enabled when has_saved_session is true"
        );
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains(">MAIN MENU<"), "got {s}"),
            other => panic!("expected Main header htmlText, got {other:?}"),
        }

        // 7. Out-of-bounds, NaN, and closed Front-End hit-testing reject cleanly, and closing
        //    sets `menu._visible = false`.
        assert_eq!(driver.front_end_hover_at(0.95, 0.95, &mut fe), None);
        assert_eq!(driver.front_end_hover_at(f32::NAN, 0.3, &mut fe), None);
        assert_eq!(driver.front_end_click_at(-0.1, 0.3, &mut fe), None);
        fe.open = false;
        driver.sync_front_end(&mut player, &fe).unwrap();
        assert_eq!(
            player.get_variable(handle, "menu._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert!(driver.entry_hit_rects().is_empty());
        assert_eq!(driver.front_end_click_at(x5, y5, &mut fe), None);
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
                "menu.inner.playerList.clipEntry1.playerInfo.gamertag.htmlText",
            )
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("$WillowBody"), "expected $WillowBody gamertag font, got {s}");
                assert!(s.contains("SynthHero"), "expected SynthHero gamertag, got {s}");
            }
            other => panic!("expected playerList gamertag htmlText, got {other:?}"),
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
        match player
            .get_variable(
                handle,
                "menu.inner.playerList.clipEntry2.messagePrompt.inner.dispText.htmlText",
            )
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("$WillowBody"), "expected $WillowBody prompt font, got {s}");
            }
            other => panic!("expected invite prompt htmlText, got {other:?}"),
        }
    }

    #[test]
    fn front_end_podium_preview_covers_all_six_classes_and_cycles_cleanly() {
        let expected = [
            (
                VaultHunterClass::Siren,
                "Maya",
                "Siren",
                "Phaselock",
                ["Motion", "Harmony", "Cataclysm"],
            ),
            (
                VaultHunterClass::Commando,
                "Axton",
                "Commando",
                "Sabre Turret",
                ["Guerrilla", "Gunpowder", "Survival"],
            ),
            (
                VaultHunterClass::Gunzerker,
                "Salvador",
                "Gunzerker",
                "Gunzerking",
                ["Gun Lust", "Rampage", "Brawn"],
            ),
            (
                VaultHunterClass::Assassin,
                "Zer0",
                "Assassin",
                "Decepti0n",
                ["Sniping", "Cunning", "Bloodshed"],
            ),
            (
                VaultHunterClass::Mechromancer,
                "Gaige",
                "Mechromancer",
                "Deathtrap",
                [
                    "Best Friends Forever",
                    "Little Big Trouble",
                    "Ordered Chaos",
                ],
            ),
            (
                VaultHunterClass::Psycho,
                "Krieg",
                "Psycho",
                "Buzz Axe Rampage",
                ["Bloodlust", "Mania", "Hellborn"],
            ),
        ];

        assert_eq!(VaultHunterClass::ALL.len(), 6);
        let mut fe = FrontEndMenuState::new(true);
        assert_eq!(fe.podium_preview(), VaultHunterClass::Siren.podium_preview());

        // Enter Select Character (index 5) and cycle through all 6 classes.
        fe.move_selection(5);
        assert_eq!(
            fe.activate_selected(),
            Some(FrontEndMenuAction::OpenSelectCharacter)
        );
        assert_eq!(fe.page, FrontEndPage::SelectCharacter);

        for (idx, (cls, name, title, skill, trees)) in expected.into_iter().enumerate() {
            assert_eq!(fe.selected_index, idx);
            let direct = cls.podium_preview();
            let live = fe.podium_preview();
            assert_eq!(live, direct);
            assert_eq!(live.class, cls);
            assert_eq!(live.display_name, name);
            assert_eq!(live.class_title, title);
            assert_eq!(live.action_skill_name, skill);
            assert_eq!(live.skill_trees, trees);
            for c in live.accent_rgb {
                assert!(c.is_finite() && (0.0..=1.0).contains(&c));
            }
            assert!(live.camera_yaw_offset_deg.is_finite());
            assert_eq!(
                format_front_end_lobby_header(&fe),
                format!("{name} - {title}")
            );
            fe.move_selection(1);
        }

        // Wrapped back to Maya (index 0).
        assert_eq!(fe.selected_index, 0);
        assert_eq!(fe.podium_preview().class, VaultHunterClass::Siren);
    }

    #[test]
    fn front_end_backdrop_transparency_and_lobby_header_update_on_class_switch() {
        // Pure RGBA alpha analyzer unit checks (synthetic pixel buffers).
        let empty = analyze_front_end_rgba_alpha(&[]);
        assert_eq!(empty.total_pixels, 0);
        assert_eq!(empty.transparent_ratio(), 0.0);
        assert_eq!(empty.transparent_percent(), 0.0);

        // 3 transparent pixels + 1 bright yellow opaque logo pixel = 75% transparent.
        let synthetic_rgba: [u8; 16] = [
            0, 0, 0, 0, // transparent
            0, 0, 0, 0, // transparent
            0, 0, 0, 0, // transparent
            255, 200, 20, 255, // opaque bright Vault logo pixel
        ];
        let stats = analyze_front_end_rgba_alpha(&synthetic_rgba);
        assert_eq!(stats.total_pixels, 4);
        assert_eq!(stats.transparent_pixels, 3);
        assert_eq!(stats.opaque_pixels, 1);
        assert_eq!(stats.visible_color_pixels, 1);
        assert!((stats.transparent_ratio() - 0.75).abs() < 1e-6);
        assert!((stats.transparent_percent() - 75.0).abs() < 1e-4);

        // Synthetic Bl2FrontEndMovieDriver verifies transparent lobby backdrop & 6-class lobby headers.
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic SWF");
        let mut driver = Bl2FrontEndMovieDriver::new(handle);
        let mut fe = FrontEndMenuState::new(true);

        driver.sync_front_end(&mut player, &fe).expect("sync Main");
        assert_eq!(
            player.get_variable(handle, "rec_lobby_frame").unwrap(),
            AsValue::String(FRONT_END_LOBBY_DECO_OFF_FRAME.to_string()),
            "Front-End mode must advance lobbyMenuDeco to transparent 'off' frame"
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco._visible")
                .unwrap(),
            AsValue::Bool(false),
            "Front-End mode must hide lobbyMenuDeco matching live FrontendGFxMovie"
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco.logo._visible")
                .unwrap(),
            AsValue::Bool(false),
            "Front-End mode must hide lobbyMenuDeco.logo containing opaque black Shape 77"
        );

        // Open Select Character (index 5) and verify all 6 classes update the player row while
        // keeping the authentic active mission header on the top-right Party Card.
        fe.move_selection(5);
        assert_eq!(
            fe.activate_selected(),
            Some(FrontEndMenuAction::OpenSelectCharacter)
        );
        let expected_headers = [
            ("Maya - Siren", "Maya (Siren)"),
            ("Axton - Commando", "Axton (Commando)"),
            ("Salvador - Gunzerker", "Salvador (Gunzerker)"),
            ("Zer0 - Assassin", "Zer0 (Assassin)"),
            ("Gaige - Mechromancer", "Gaige (Mechromancer)"),
            ("Krieg - Psycho", "Krieg (Psycho)"),
        ];
        for (hdr, tag) in expected_headers {
            driver
                .sync_front_end(&mut player, &fe)
                .expect("sync SelectCharacter class");
            assert_eq!(
                player.get_variable(handle, "rec_pl_mission").unwrap(),
                AsValue::String(hdr.to_string()),
                "top-right lobby header must update to {hdr} on SelectCharacter"
            );
            assert_eq!(
                player.get_variable(handle, "rec_pl_name").unwrap(),
                AsValue::String(tag.to_string())
            );
            fe.move_selection(1);
        }

        // Confirm Zer0 (index 3) and return to Main: player row retains "Zer0 (Assassin)".
        fe.selected_index = 3;
        assert_eq!(
            fe.activate_selected(),
            Some(FrontEndMenuAction::SelectVaultHunter {
                class: VaultHunterClass::Assassin,
            })
        );
        assert_eq!(fe.back(), Some(FrontEndMenuAction::BackToMain));
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync Main after selecting Zer0");
        assert_eq!(
            player.get_variable(handle, "rec_pl_mission").unwrap(),
            AsValue::String("Windshear Waste".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_name").unwrap(),
            AsValue::String("Zer0".to_string())
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages and renders TitleMenusClik.swf via wgpu Ruffle"]
    fn real_install_front_end_renders_transparent_backdrop_and_vault_logo() {
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};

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
        let rewritten = crate::ui::rewrite_swf_stage_rect(
            &bundle.pause_swf,
            PAUSE_STAGE_WIDTH as u32,
            PAUSE_STAGE_HEIGHT as u32,
        )
        .unwrap_or(bundle.pause_swf);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                ..Default::default()
            },
        ))
        .or_else(|_| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
                ..Default::default()
            }))
        })
        .expect("wgpu adapter required for front-end render test");
        let (device, queue) = crate::executor::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("front_end transparency verification"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            },
        ))
        .expect("wgpu device");
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("RuffleMoviePlayer::new_wgpu");
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new(
                    "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                    rewritten,
                ),
                bundle.virtual_assets,
            )
            .expect("load real TitleMenusClik.swf");
        let _ = player.set_scale_mode(handle, crate::ui::UiScaleMode::ExactFit);

        let mut driver = Bl2FrontEndMovieDriver::new(handle);
        let mut fe = FrontEndMenuState::new(true);
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync_front_end Main");
        for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).expect("advance");
            driver
                .sync_front_end(&mut player, &fe)
                .expect("settle sync_front_end");
        }

        // Verify transparent backdrop clip state on the real SWF matching live `FrontendGFxMovie`.
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco._currentframe")
                .unwrap(),
            AsValue::Number(12.0),
            "lobbyMenuDeco must rest on frame 12 ('off') without Shape 77"
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco._visible")
                .unwrap(),
            AsValue::Bool(false),
            "lobbyMenuDeco must stay hidden on live Menumap Main Menu"
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco.logo._visible")
                .unwrap(),
            AsValue::Bool(false),
            "lobbyMenuDeco.logo (with opaque Shape 77) must stay hidden"
        );

        // Render and read back the 1280x720 RGBA8 frame from Ruffle's wgpu texture.
        let tex = player
            .render_to_texture(handle)
            .expect("render_to_texture");
        let unpadded = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("front_end transparency readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(enc.finish()));
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let mapped = slice.get_mapped_range().unwrap();
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            let start = y * padded as usize;
            rgba.extend_from_slice(&mapped[start..start + unpadded as usize]);
        }
        drop(mapped);
        buf.unmap();

        let stats = analyze_front_end_rgba_alpha(&rgba);
        let pct_bp = (stats.transparent_pixels * 10_000) / stats.total_pixels.max(1);
        println!(
            "FRONT-END RGBA STATS (1280x720): total={} transparent={} ({}.{:02}%) opaque={} visible_color={}",
            stats.total_pixels,
            stats.transparent_pixels,
            pct_bp / 100,
            pct_bp % 100,
            stats.opaque_pixels,
            stats.visible_color_pixels,
        );
        assert_eq!(stats.total_pixels, (w * h) as usize);
        assert!(
            stats.visible_color_pixels > 5_000,
            "expected crisp visible Main Menu text & chrome pixels, got {}",
            stats.visible_color_pixels
        );
        assert!(
            stats.transparent_ratio() >= 0.85,
            "expected >= 85% fully transparent (alpha == 0) pixels over live 3D Menumap, got {}.{:02}%",
            pct_bp / 100,
            pct_bp % 100
        );

        // Verify cycling all 6 classes in Select Character updates the real SWF's top-right header.
        fe.move_selection(2);
        assert_eq!(
            fe.activate_selected(),
            Some(FrontEndMenuAction::OpenSelectCharacter)
        );
        for expected in [
            "Maya - Siren",
            "Axton - Commando",
            "Salvador - Gunzerker",
            "Zer0 - Assassin",
            "Gaige - Mechromancer",
            "Krieg - Psycho",
        ] {
            driver
                .sync_front_end(&mut player, &fe)
                .expect("sync SelectCharacter");
            let _ = player.advance(handle, 1.0 / 24.0).expect("advance");
            match player
                .get_variable(
                    handle,
                    "menu.inner.playerList.clipEntry0.headerInfo.missionName.text",
                )
                .unwrap()
            {
                AsValue::String(s) => assert!(
                    s.contains(expected),
                    "expected playerList header '{expected}', got '{s}'"
                ),
                other => {
                    // Fallback check: verify playerInfo row updated if header text field name differs.
                    let tag = player
                        .get_variable(
                            handle,
                            "menu.inner.playerList.clipEntry1.playerInfo.playerName.text",
                        )
                        .unwrap();
                    panic!("expected header text for '{expected}', got header={other:?}, player={tag:?}");
                }
            }
            fe.move_selection(1);
        }

        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu validation errors: {:?}",
            errors.lock().unwrap()
        );
    }

    // -------------------------------------------------------------------------------------------- WE3 menu stage tests

    fn vec3_bytes(v: [f32; 3]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        for c in v {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out
    }

    fn rotator_bytes(r: Rotator) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        out.extend_from_slice(&r.pitch.to_le_bytes());
        out.extend_from_slice(&r.yaw.to_le_bytes());
        out.extend_from_slice(&r.roll.to_le_bytes());
        out
    }

    fn placed_actor_payload(b: &mut ow_package::testkit::PackageBuilder, tags: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        for tag in tags {
            out.extend_from_slice(tag);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn component_payload(b: &mut ow_package::testkit::PackageBuilder, tags: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0u8; PropertyPrefix::Component.bytes()];
        for tag in tags {
            out.extend_from_slice(tag);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn build_test_pkg(b: &mut ow_package::testkit::PackageBuilder, name: &str) -> Package {
        let bytes = b.build();
        Package::from_decoded(std::path::PathBuf::new(), name.to_string(), bytes)
            .expect("synthetic package must parse")
    }

    #[test]
    fn is_front_end_menu_map_matches_paths_and_case() {
        assert_eq!(FRONT_END_MENU_MAP_NAME, "Menumap");
        assert_eq!(DEFAULT_LIVE_PLAY_MAP_NAME, "Sanctuary_P");
        assert!(is_front_end_menu_map(FRONT_END_MENU_MAP_NAME));
        assert!(!is_front_end_menu_map(DEFAULT_LIVE_PLAY_MAP_NAME));

        for yes in [
            "Menumap",
            "menumap",
            "MENUMAP",
            "MenuMap_P",
            "menumap_p",
            "path/to/Menumap.upk",
            "path/to/menumap_p.UPK",
            r"C:\Games\BL2\WillowGame\CookedPCConsole\MenuMap.upk",
            "  /cooked/MenuMap.UPK  ",
        ] {
            assert!(is_front_end_menu_map(yes), "expected true for {yes:?}");
        }

        for no in [
            "Sanctuary_P",
            "Sanctuary_P.upk",
            "",
            "   ",
            "Menumap/",
            "Menumap\\",
            "Menumap_Extra",
            "MyMenumap.upk",
        ] {
            assert!(!is_front_end_menu_map(no), "expected false for {no:?}");
        }
    }

    #[test]
    fn extract_menu_stage_picks_primary_stand_in_and_closest_facing_camera() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_stand_in = b.add_import("Core", "Class", pkg_willow, "PlayerStandIn");
        let cls_camera = b.add_import("Core", "Class", pkg_engine, "CameraActor");

        // Template Default__ PlayerStandIn (must be skipped even with bIsPrimary = true).
        let t_default_si = {
            let tags = vec![
                b.bool_tag("bIsPrimary", true),
                b.struct_tag("Location", "Vector", &vec3_bytes([0.0, 0.0, 0.0])),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        b.add_export(cls_stand_in, "Default__PlayerStandIn", t_default_si);

        // Archetype flagged PlayerStandIn (must be skipped).
        let t_arch_si = {
            let tags = vec![
                b.bool_tag("bIsPrimary", true),
                b.struct_tag("Location", "Vector", &vec3_bytes([10.0, 10.0, 10.0])),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        let mut arch_exp = Export::new(cls_stand_in, "PlayerStandIn_Arch", t_arch_si);
        arch_exp.flags = RF_TEMPLATE_MASK;
        b.add_export_with(arch_exp);

        // Real stand-ins: _0 (non-primary), _1 (primary), _2 (non-primary).
        let si0 = {
            let tags = vec![
                b.bool_tag("bIsPrimary", false),
                b.struct_tag("Location", "Vector", &vec3_bytes([1000.0, 0.0, 0.0])),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        let mut e_si0 = Export::new(cls_stand_in, "PlayerStandIn", si0);
        e_si0.number = 1; // prints as PlayerStandIn_0
        b.add_export_with(e_si0);

        let si1 = {
            let tags = vec![
                b.bool_tag("bIsPrimary", true),
                b.struct_tag("Location", "Vector", &vec3_bytes([200.0, 300.0, 50.0])),
                b.struct_tag("Rotation", "Rotator", &rotator_bytes(Rotator::new(0, 16384, 0))),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        let mut e_si1 = Export::new(cls_stand_in, "PlayerStandIn", si1);
        e_si1.number = 2; // prints as PlayerStandIn_1
        b.add_export_with(e_si1);

        let si2 = {
            let tags = vec![
                b.bool_tag("bIsPrimary", false),
                b.struct_tag("Location", "Vector", &vec3_bytes([240.0, 300.0, 50.0])),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        let mut e_si2 = Export::new(cls_stand_in, "PlayerStandIn", si2);
        e_si2.number = 3; // prints as PlayerStandIn_2
        b.add_export_with(e_si2);

        // Default__CameraActor right in front of primary (must be skipped).
        let t_default_cam = {
            let tags = vec![
                b.struct_tag("Location", "Vector", &vec3_bytes([200.0, 310.0, 50.0])),
                b.struct_tag("Rotation", "Rotator", &rotator_bytes(Rotator::new(0, -16384, 0))),
                b.float_tag("FOVAngle", 40.0),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        b.add_export(cls_camera, "Default__CameraActor", t_default_cam);

        // CameraActor_0: closer (20 UU) but facing AWAY from primary (yaw +16384 = +Y).
        let cam0 = {
            let tags = vec![
                b.struct_tag("Location", "Vector", &vec3_bytes([200.0, 320.0, 50.0])),
                b.struct_tag("Rotation", "Rotator", &rotator_bytes(Rotator::new(0, 16384, 0))),
                b.float_tag("FOVAngle", 80.0),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        let mut e_cam0 = Export::new(cls_camera, "CameraActor", cam0);
        e_cam0.number = 1;
        b.add_export_with(e_cam0);

        // CameraActor_1: distant (500 UU) facing primary (yaw -16384 = -Y).
        let cam1 = {
            let tags = vec![
                b.struct_tag("Location", "Vector", &vec3_bytes([200.0, 800.0, 50.0])),
                b.struct_tag("Rotation", "Rotator", &rotator_bytes(Rotator::new(0, -16384, 0))),
                b.float_tag("FOVAngle", 70.0),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        let mut e_cam1 = Export::new(cls_camera, "CameraActor", cam1);
        e_cam1.number = 2;
        b.add_export_with(e_cam1);

        // CameraActor_2: closer facing camera (120 UU along +Y, facing -Y toward primary).
        let cam2 = {
            let tags = vec![
                b.struct_tag("Location", "Vector", &vec3_bytes([200.0, 420.0, 50.0])),
                b.struct_tag("Rotation", "Rotator", &rotator_bytes(Rotator::new(0, -16384, 0))),
                b.float_tag("FOVAngle", 62.5),
            ];
            placed_actor_payload(&mut b, &tags)
        };
        let mut e_cam2 = Export::new(cls_camera, "CameraActor", cam2);
        e_cam2.number = 3;
        b.add_export_with(e_cam2);

        let pkg = build_test_pkg(&mut b, "SyntheticMenumap");
        let layout = extract_menu_stage_from_package(&pkg).expect("must extract menu stage");

        assert_eq!(layout.stand_ins.len(), 3, "template stand-ins must be excluded");
        assert_eq!(layout.primary_stand_in.name, "PlayerStandIn_1");
        assert!(layout.primary_stand_in.is_primary);
        assert_eq!(layout.primary_podium_feet_location(), [200.0, 300.0, 50.0]);
        assert_eq!(layout.primary_stand_in.rotation, Rotator::new(0, 16384, 0));

        assert_eq!(layout.camera.name, "CameraActor_2");
        assert_eq!(layout.camera.location, [200.0, 420.0, 50.0]);
        assert_eq!(layout.camera.rotation, Rotator::new(0, -16384, 0));
        assert_eq!(layout.camera.fov_deg, 62.5);
    }

    #[test]
    fn extract_menu_stage_handles_fallbacks_component_fov_and_empty_or_corrupt_packages() {
        use ow_package::testkit::{Export, PackageBuilder};

        // 1. Empty package -> None.
        let mut empty_b = PackageBuilder::new_empty();
        let empty_pkg = build_test_pkg(&mut empty_b, "EmptyMap");
        assert!(extract_menu_stage_from_package(&empty_pkg).is_none());

        // 2. Corrupt/truncated payloads only -> None (must not panic).
        let mut corrupt_b = PackageBuilder::new_empty();
        let pkg_w = corrupt_b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_e = corrupt_b.add_import("Core", "Package", 0, "Engine");
        let cls_si = corrupt_b.add_import("Core", "Class", pkg_w, "PlayerStandIn");
        let cls_cam = corrupt_b.add_import("Core", "Class", pkg_e, "CameraActor");
        corrupt_b.add_export(cls_si, "PlayerStandIn_Bad", vec![0u8; 8]); // < 26 bytes
        corrupt_b.add_export(cls_cam, "CameraActor_Bad", vec![0xffu8; 40]); // invalid FName
        let corrupt_pkg = build_test_pkg(&mut corrupt_b, "CorruptMap");
        assert!(extract_menu_stage_from_package(&corrupt_pkg).is_none());

        // 3. No bIsPrimary=true -> falls back to first stand-in; CameraComponent FOV fallback.
        let mut comp_b = PackageBuilder::new_empty();
        let pe = comp_b.add_import("Core", "Package", 0, "Engine");
        let pw = comp_b.add_import("Core", "Package", 0, "WillowGame");
        let c_si = comp_b.add_import("Core", "Class", pw, "PlayerStandIn");
        let c_cam = comp_b.add_import("Core", "Class", pe, "CameraActor");
        let c_comp = comp_b.add_import("Core", "Class", pe, "CameraComponent");

        let si_payload = {
            let tags = vec![comp_b.struct_tag("Location", "Vector", &vec3_bytes([0.0, 0.0, 0.0]))];
            placed_actor_payload(&mut comp_b, &tags)
        };
        comp_b.add_export(c_si, "StandIn_First", si_payload);

        let comp_payload = {
            let tags = vec![comp_b.float_tag("FOVAngle", 48.0)];
            component_payload(&mut comp_b, &tags)
        };
        let comp_ref = comp_b.add_export(c_comp, "CamComp_0", comp_payload);

        // Camera faces away (closest fallback still picks it) and gets FOV from CameraComponent.
        let cam_payload = {
            let tags = vec![
                comp_b.struct_tag("Location", "Vector", &vec3_bytes([100.0, 0.0, 0.0])),
                comp_b.struct_tag("Rotation", "Rotator", &rotator_bytes(Rotator::new(0, 0, 0))),
                comp_b.object_tag("CameraComponent", comp_ref),
            ];
            placed_actor_payload(&mut comp_b, &tags)
        };
        let cam_ref = comp_b.add_export(c_cam, "Camera_CompFov", cam_payload);
        comp_b.set_outer(comp_ref, cam_ref);

        let comp_pkg = build_test_pkg(&mut comp_b, "CompFovMap");
        let layout = extract_menu_stage_from_package(&comp_pkg).expect("must extract layout");
        assert_eq!(layout.primary_stand_in.name, "StandIn_First");
        assert_eq!(layout.camera.name, "Camera_CompFov");
        assert_eq!(layout.camera.fov_deg, 48.0);

        // 4. Stand-in only (no CameraActor) -> constructs framing camera 125 UU in front facing back.
        let mut si_only_b = PackageBuilder::new_empty();
        let pw2 = si_only_b.add_import("Core", "Package", 0, "WillowGame");
        let c_si2 = si_only_b.add_import("Core", "Class", pw2, "PlayerStandIn");
        let si_only_payload = {
            let tags = vec![
                si_only_b.bool_tag("bIsPrimary", true),
                si_only_b.struct_tag("Location", "Vector", &vec3_bytes([10.0, 20.0, 30.0])),
                si_only_b.struct_tag("Rotation", "Rotator", &rotator_bytes(Rotator::new(0, 0, 0))),
            ];
            placed_actor_payload(&mut si_only_b, &tags)
        };
        si_only_b.add_export_with(Export::new(c_si2, "StandIn_Solo", si_only_payload));
        let si_only_pkg = build_test_pkg(&mut si_only_b, "StandInOnlyMap");
        let solo = extract_menu_stage_from_package(&si_only_pkg).expect("must synthesize camera");
        assert_eq!(solo.primary_stand_in.name, "StandIn_Solo");
        assert_eq!(solo.camera.fov_deg, DEFAULT_MENU_CAMERA_FOV_DEG);
        let dx = solo.primary_stand_in.location[0] - solo.camera.location[0];
        let dy = solo.primary_stand_in.location[1] - solo.camera.location[1];
        let dz = solo.primary_stand_in.location[2] - solo.camera.location[2];
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        assert!(
            (dist - FALLBACK_MENU_CAMERA_DISTANCE_UU).abs() < 1e-6,
            "expected fallback camera distance 125 UU, got {dist}"
        );
        let fwd = rotator_axes(solo.camera.rotation)[0];
        let dot = (fwd[0] * dx + fwd[1] * dy + fwd[2] * dz) / dist;
        assert!(dot > 0.99, "fallback camera must face primary stand-in (dot={dot})");

        // 5. Camera-only package (no PlayerStandIn) -> keeps camera and constructs fallback stand-in
        //    125 UU in front of it, using child CameraComponent `FieldOfView` fallback.
        let mut cam_only_b = PackageBuilder::new_empty();
        let pe3 = cam_only_b.add_import("Core", "Package", 0, "Engine");
        let c_cam3 = cam_only_b.add_import("Core", "Class", pe3, "CameraActor");
        let c_comp3 = cam_only_b.add_import("Core", "Class", pe3, "CameraComponent");
        let cam3_payload = {
            let tags = vec![
                cam_only_b.struct_tag("Location", "Vector", &vec3_bytes([50.0, 0.0, 20.0])),
                cam_only_b.struct_tag("Rotation", "Rotator", &rotator_bytes(Rotator::new(0, 0, 0))),
            ];
            placed_actor_payload(&mut cam_only_b, &tags)
        };
        let cam3_ref = cam_only_b.add_export(c_cam3, "CameraActor_Solo", cam3_payload);
        let comp3_payload = {
            let tags = vec![cam_only_b.float_tag("FieldOfView", 64.0)];
            component_payload(&mut cam_only_b, &tags)
        };
        let mut comp3_exp = Export::new(c_comp3, "CameraComponent_0", comp3_payload);
        comp3_exp.outer = cam3_ref;
        cam_only_b.add_export_with(comp3_exp);
        let cam_only_pkg = build_test_pkg(&mut cam_only_b, "CameraOnlyMap");
        let cam_only = extract_menu_stage_from_package(&cam_only_pkg).expect("must extract camera-only stage");
        assert!(cam_only.stand_ins.is_empty());
        assert_eq!(cam_only.camera.name, "CameraActor_Solo");
        assert_eq!(cam_only.camera.fov_deg, 64.0);
        assert!((cam_only.primary_stand_in.location[0] - 175.0).abs() < 1e-6);
    }

    #[test]
    fn menu_stage_camera_for_front_end_is_finite_and_distinct_per_page_and_class() {
        let layout = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_Test".to_string(),
                location: [260.0, 0.0, 60.0],
                rotation: Rotator::new(0, -32768, 0), // facing -X toward origin
                fov_deg: 55.0,
            },
            primary_stand_in: MenuStandInSlot {
                name: "PlayerStandIn_Test".to_string(),
                is_primary: true,
                location: [0.0, 0.0, 60.0],
                rotation: Rotator::new(0, 0, 0),
            },
            stand_ins: Vec::new(),
        };

        assert_eq!(layout.primary_podium_feet_location(), [0.0, 0.0, 60.0]);

        let maya = VaultHunterClass::Siren.podium_preview();
        for page in [
            FrontEndPage::Main,
            FrontEndPage::SelectCharacter,
            FrontEndPage::Options,
        ] {
            let zero_pose = layout.camera_for_front_end(page, &maya, 0.0);
            for bad_t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let sanitized = layout.camera_for_front_end(page, &maya, bad_t);
                assert_eq!(
                    sanitized, zero_pose,
                    "non-finite time_s must sanitize cleanly to 0.0 on {page:?}"
                );
                assert!(sanitized.0.iter().all(|v| v.is_finite()));
                assert!(sanitized.2.is_finite());
            }
            for t in [0.0, 1.25, 3.75, 10.0] {
                let (loc, _rot, fov) = layout.camera_for_front_end(page, &maya, t);
                assert!(loc.iter().all(|v| v.is_finite()));
                assert!(fov.is_finite() && fov > 20.0 && fov < 130.0);
            }
        }

        // Main: gentle breathing sway around base camera, FOV preserved when >= 160 UU away.
        let (main_loc, _main_rot, main_fov) =
            layout.camera_for_front_end(FrontEndPage::Main, &maya, 2.0);
        assert_eq!(main_fov, 55.0);
        let main_drift = sqrt_f64(
            (main_loc[0] - 260.0) * (main_loc[0] - 260.0)
                + (main_loc[1] - 0.0) * (main_loc[1] - 0.0)
                + (main_loc[2] - 60.0) * (main_loc[2] - 60.0),
        );
        assert!(
            main_drift <= 2.0,
            "Main breathing sway must stay subtle, got {main_drift} UU"
        );

        // SelectCharacter: ~12% closer to primary stand-in and responds to each Vault Hunter's yaw offset.
        let (sel_maya_loc, sel_maya_rot, sel_fov) =
            layout.camera_for_front_end(FrontEndPage::SelectCharacter, &maya, 0.0);
        let base_dist = 260.0;
        let sel_dist = sqrt_f64(
            sel_maya_loc[0] * sel_maya_loc[0]
                + sel_maya_loc[1] * sel_maya_loc[1]
                + (sel_maya_loc[2] - 60.0) * (sel_maya_loc[2] - 60.0),
        );
        assert!(
            sel_dist < base_dist * 0.92 && sel_dist > base_dist * 0.84,
            "SelectCharacter must move ~12% closer (expected ~228.8 UU, got {sel_dist})"
        );
        assert!(sel_fov < main_fov);

        let krieg = VaultHunterClass::Psycho.podium_preview();
        let (sel_krieg_loc, sel_krieg_rot, _) =
            layout.camera_for_front_end(FrontEndPage::SelectCharacter, &krieg, 0.0);
        assert_ne!(
            sel_krieg_rot.yaw, sel_maya_rot.yaw,
            "cycling Vault Hunters must update hero-framing yaw"
        );
        assert_ne!(
            sel_krieg_loc, sel_maya_loc,
            "cycling Vault Hunters must update hero-framing camera offset"
        );

        // Options: widens FOV and pans slightly right along camera right axis (-Y when facing -X).
        let (opt_loc, opt_rot, opt_fov) =
            layout.camera_for_front_end(FrontEndPage::Options, &maya, 0.0);
        assert!(opt_fov > main_fov, "Options must subtly widen FOV");
        assert!(
            opt_loc[1] < -5.0,
            "Options must pan slightly right along cam_right (-Y), got y={}",
            opt_loc[1]
        );
        assert_ne!(opt_rot.yaw, layout.camera.rotation.yaw);
    }

    #[test]
    fn menu_stage_camera_for_front_end_matches_live_bl2_menumap_matinee_distance_and_fov() {
        // Synthetic pre-Matinee close camera (~114 UU away with +11.25 deg upward pitch) matching
        // `Menumap.upk` static `CameraActor_2`; live `Borderlands2.exe` places it at 184.4 UU,
        // `stand_in.z + 8.0`, preserving pitch (+11.25 deg) and 90.0 deg horizontal FOV.
        let layout = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_Close".to_string(),
                location: [114.0, 0.0, 522.0],
                rotation: Rotator::new(2048, -32768, 0), // facing -X, pitched +11.25 deg up
                fov_deg: 50.0,
            },
            primary_stand_in: MenuStandInSlot {
                name: "PlayerStandIn_Close".to_string(),
                is_primary: true,
                location: [0.0, 0.0, 500.0],
                rotation: Rotator::new(0, 0, 0),
            },
            stand_ins: Vec::new(),
        };

        let maya = VaultHunterClass::Siren.podium_preview();
        let (main_loc, main_rot, main_fov) =
            layout.camera_for_front_end(FrontEndPage::Main, &maya, 0.0);
        assert_eq!(main_fov, 90.0, "live BL2 Menumap CameraActor_2 uses 90.0 deg H-FOV");
        assert!(
            (main_loc[0] - 184.4).abs() < 2.0,
            "expected live Matinee distance near X=184.4, got {}",
            main_loc[0]
        );
        assert!(
            (main_loc[2] - 508.0).abs() < 2.0,
            "expected live Matinee Z near stand_in.z + 8.0 (508.0), got {}",
            main_loc[2]
        );
        assert!(
            (main_rot.pitch - 2048).abs() <= 40,
            "expected preserved +11.25 deg pitch (2048), got {}",
            main_rot.pitch
        );

        // SelectCharacter stays closer than Main and narrows FOV predictably.
        let (sel_loc, _sel_rot, sel_fov) =
            layout.camera_for_front_end(FrontEndPage::SelectCharacter, &maya, 0.0);
        assert_eq!(sel_fov, 88.0);
        let main_dist = sqrt_f64(main_loc[0] * main_loc[0] + main_loc[1] * main_loc[1]);
        let sel_dist = sqrt_f64(sel_loc[0] * sel_loc[0] + sel_loc[1] * sel_loc[1]);
        assert!(
            sel_dist < main_dist * 0.92 && sel_dist > main_dist * 0.84,
            "SelectCharacter must pull ~12% closer than Main ({sel_dist} vs {main_dist})"
        );

        // Options widens FOV and pans right relative to Main.
        let (opt_loc, _opt_rot, opt_fov) =
            layout.camera_for_front_end(FrontEndPage::Options, &maya, 0.0);
        assert_eq!(opt_fov, 94.0);
        assert!(
            opt_loc[1] < main_loc[1] - 5.0,
            "Options must pan right (-Y) relative to Main ({} vs {})",
            opt_loc[1],
            main_loc[1]
        );

        // Degenerate zero horizontal distance must stay finite without dividing by zero.
        let degenerate = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_Zero".to_string(),
                location: [0.0, 0.0, 500.0],
                rotation: Rotator::new(0, 0, 0),
                fov_deg: 55.0,
            },
            ..layout
        };
        let (deg_loc, _deg_rot, deg_fov) =
            degenerate.camera_for_front_end(FrontEndPage::Main, &maya, 0.0);
        assert!(deg_loc.iter().all(|v| v.is_finite()));
        assert_eq!(deg_fov, 55.0);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Menumap.upk"]
    fn real_install_menumap_stage_extracts_primary_stand_in_and_camera() {
        use std::path::PathBuf;

        let game_root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                let mut candidates = vec![
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ];
                if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                    candidates.push(home.join(".steam/steam/steamapps/common/Borderlands 2"));
                    candidates.push(home.join(".local/share/Steam/steamapps/common/Borderlands 2"));
                }
                candidates.into_iter().find(|p| p.is_dir())
            })
            .expect("Borderlands 2 install not found (set OPENWILLOW_BL2)");

        let cooked = ow_core::install::cooked_folder(&game_root)
            .expect("cooked_folder check")
            .expect("CookedPCConsole folder not found under BL2 install");
        let menumap_path = ow_core::install::resolve_or_join(&cooked, "Menumap.upk")
            .expect("resolve Menumap.upk");
        let pkg = Package::load(&menumap_path).expect("load Menumap.upk");
        let layout =
            extract_menu_stage_from_package(&pkg).expect("extract_menu_stage_from_package");

        assert!(
            layout.stand_ins.len() >= 4,
            "expected at least 4 PlayerStandIn slots in Menumap.upk, got {}",
            layout.stand_ins.len()
        );
        assert_eq!(layout.primary_stand_in.name, "PlayerStandIn_2");
        assert!(layout.primary_stand_in.is_primary);
        assert_eq!(layout.camera.name, "CameraActor_2");

        let dx = layout.primary_stand_in.location[0] - layout.camera.location[0];
        let dy = layout.primary_stand_in.location[1] - layout.camera.location[1];
        let dz = layout.primary_stand_in.location[2] - layout.camera.location[2];
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        assert!(
            (100.0..=140.0).contains(&dist),
            "expected CameraActor_2 within 100..=140 UU of PlayerStandIn_2, got {dist}"
        );
        let fwd = rotator_axes(layout.camera.rotation)[0];
        let dot = (fwd[0] * dx + fwd[1] * dy + fwd[2] * dz) / dist;
        assert!(
            dot > MENU_CAMERA_FACING_DOT_MIN,
            "expected CameraActor_2 facing PlayerStandIn_2 (dot={dot})"
        );
    }

    #[test]
    fn synthetic_title_menu_focus_clean_main_tooltips_and_player_list_rows() {
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic pause SWF");
        let mut driver = Bl2FrontEndMovieDriver::new(handle);

        // Front-End Main with a transient status_hint set must keep authentic 2-line Main tooltips
        // and activate CLIK list focus + 3 playerList rows.
        let mut fe = FrontEndMenuState::new(false);
        fe.status_hint = Some("Selected Zer0 (Assassin)".to_string());
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync FrontEnd Main");

        assert_eq!(
            player.get_variable(handle, "menu.inner.list.focused").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.inner.list.displayFocus")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_focus_first").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.inner.list.selectedIndex")
                .unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_sticky").unwrap(),
            AsValue::Number(5.0),
            "Front-End Main playerList must configure header + host + 3 invite rows (5 total)"
        );
        match player
            .get_variable(handle, "menu.inner.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("[Enter] Select    [Escape] Back"), "got {s}");
                assert!(
                    s.contains("[C] Select Character    [N] Network Mode"),
                    "Main page must keep authentic 2-line BL2 tooltips instead of status_hint, got {s}"
                );
                assert!(
                    !s.contains("Selected Zer0"),
                    "Main page tooltips must not be overwritten by transient status_hint, got {s}"
                );
            }
            other => panic!("expected Main tooltips htmlText, got {other:?}"),
        }

        // Sub-page (SelectCharacter) still displays status_hint cleanly when present.
        fe.page = FrontEndPage::SelectCharacter;
        fe.selected_index = 3;
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync FrontEnd SelectCharacter");
        match player
            .get_variable(handle, "menu.inner.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains("Selected Zer0"), "got {s}"),
            other => panic!("expected SelectCharacter tooltips htmlText, got {other:?}"),
        }

        // Pause mode focuses WillowScrollingList and configures all 5 rows (header + host + 3 invites).
        let mut pause = PauseMenuState::bl2_default()
            .with_active_mission("Synth Mission")
            .with_player("SynthHero", 8)
            .with_party(1, 4, true);
        pause.open = true;
        assert!(driver.sync_state(&mut player, &pause).unwrap());
        assert_eq!(
            player.get_variable(handle, "menu.inner.list.focused").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.inner.list.displayFocus")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_sticky").unwrap(),
            AsValue::Number(5.0),
            "Pause playerList must configure header + host + 3 invite rows (5 total)"
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 TitleMenusClik.swf and verifies wgpu focus highlight + split flat/tilted composition"]
    fn real_install_front_end_focus_highlight_moves_and_split_composition_keeps_tooltips_flat() {
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};

        let game_root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                let mut candidates = vec![
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ];
                if let Some(home) = std::env::var_os("HOME") {
                    let h = PathBuf::from(home);
                    candidates.push(h.join(".steam/debian-installation/steamapps/common/Borderlands 2"));
                    candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
                }
                candidates.into_iter().find(|p| p.is_dir())
            });
        let Some(game_root) = game_root else {
            eprintln!(
                "skipping real_install_front_end_focus_highlight_moves_and_split_composition_keeps_tooltips_flat: Borderlands 2 install not found (set OPENWILLOW_BL2)"
            );
            return;
        };
        let bundle = ow_assets::swf_movie::prepare_pause_menu_swf_bundle(&game_root)
            .expect("prepare_pause_menu_swf_bundle");
        let rewritten = crate::ui::rewrite_swf_stage_rect(
            &bundle.pause_swf,
            PAUSE_STAGE_WIDTH as u32,
            PAUSE_STAGE_HEIGHT as u32,
        )
        .unwrap_or(bundle.pause_swf);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                ..Default::default()
            },
        ))
        .or_else(|_| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
                ..Default::default()
            }))
        })
        .expect("wgpu adapter required");
        let (device, queue) = crate::executor::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("front_end focus highlight & split tilt verification"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            },
        ))
        .expect("wgpu device");
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("RuffleMoviePlayer::new_wgpu");
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new(
                    "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                    rewritten,
                ),
                bundle.virtual_assets,
            )
            .expect("load real TitleMenusClik.swf");
        let _ = player.set_scale_mode(handle, crate::ui::UiScaleMode::ExactFit);

        let readback_tex = |tex: &wgpu::Texture| -> Vec<u8> {
            let unpadded = w * 4;
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = unpadded.div_ceil(align) * align;
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("front_end polish readback"),
                size: u64::from(padded) * u64::from(h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(Some(enc.finish()));
            let slice = buf.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                let start = y * padded as usize;
                rgba.extend_from_slice(&mapped[start..start + unpadded as usize]);
            }
            drop(mapped);
            buf.unmap();
            rgba
        };

        let mut driver = Bl2FrontEndMovieDriver::new(handle);
        let mut fe = FrontEndMenuState::new(false); // row 0 disabled, selected_index = 1 ("NEW GAME")
        fe.status_hint = Some("Selected Zer0 (Assassin)".to_string());

        let sync_and_settle = |driver: &mut Bl2FrontEndMovieDriver,
                               player: &mut RuffleMoviePlayer,
                               fe: &FrontEndMenuState| {
            driver.sync_front_end(player, fe).expect("sync_front_end");
            for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
                let _ = player.advance(handle, 1.0 / 24.0).expect("advance");
                driver
                    .sync_front_end(player, fe)
                    .expect("settle sync_front_end");
            }
            assert!(!driver.needs_settle_frames());
        };

        // Helper measuring golden-yellow active highlight pixels (R > 180, G > 140, R > B + 40)
        // inside a row band in the rendered 1280x720 source movie texture.
        let count_gold_highlight_in_row = |rgba: &[u8], row: usize| -> usize {
            let y0 = 81 + row * 41;
            let y1 = (y0 + 42).min(h as usize);
            let mut gold = 0usize;
            for y in y0..y1 {
                for x in 20..440 {
                    let off = (y * (w as usize) + x) * 4;
                    let (r, g, b, a) = (rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]);
                    if a > 20 && r > 180 && g > 140 && r > b.saturating_add(40) {
                        gold += 1;
                    }
                }
            }
            gold
        };

        // 1. Verify selected_index = 1 -> 2 -> 3 moves BL2's bright gold highlight cleanly!
        for sel in [1usize, 2, 3] {
            fe.selected_index = sel;
            sync_and_settle(&mut driver, &mut player, &fe);

            assert_eq!(
                player.get_variable(handle, "menu.inner.list.focused").unwrap(),
                AsValue::Number(1.0)
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("menu.inner.list.renderers.{sel}.state"))
                    .unwrap(),
                AsValue::String("over".to_string()),
                "selected row {sel} must be in focused 'over' state"
            );
            assert_eq!(
                player
                    .get_variable(
                        handle,
                        &format!("menu.inner.list.renderers.{sel}.inner.textField.textColor")
                    )
                    .unwrap(),
                AsValue::Number(0xFFCC00 as f64),
                "selected row {sel} textColor must be BL2 bright gold (#FFCC00)"
            );

            let tex = player.render_to_texture(handle).expect("render_to_texture");
            let rgba = readback_tex(&tex);
            let sel_gold = count_gold_highlight_in_row(&rgba, sel);
            let other_row = if sel == 1 { 2 } else { 1 };
            let other_gold = count_gold_highlight_in_row(&rgba, other_row);
            println!("FOCUS CHECK sel={sel}: sel_gold={sel_gold} other_row({other_row})_gold={other_gold}");
            assert!(
                sel_gold >= 300,
                "selected row {sel} must have >= 300 bright gold highlight pixels, got {sel_gold}"
            );
            assert!(
                sel_gold > other_gold * 5,
                "selected row {sel} ({sel_gold}) must be much brighter than unfocused row {other_row} ({other_gold})"
            );
        }

        // 2. Verify all 3 playerList rows render cleanly & Main tooltips stay authentic 2-line BL2!
        fe.selected_index = 1;
        sync_and_settle(&mut driver, &mut player, &fe);
        match player
            .get_variable(handle, "menu.inner.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("[Enter] Select    [Escape] Back"), "got {s}");
                assert!(
                    s.contains("[C] Select Character    [N] Network Mode"),
                    "got {s}"
                );
                assert!(!s.contains("Selected Zer0"), "got {s}");
            }
            other => panic!("expected Main tooltips htmlText, got {other:?}"),
        }

        let src_tex = player.render_to_texture(handle).expect("render_to_texture");
        let src_rgba = readback_tex(&src_tex);
        let mut pl_nz = 0usize;
        let mut pl_max_y = 0usize;
        for y in 40..240 {
            for x in 860..1240 {
                if src_rgba[(y * (w as usize) + x) * 4 + 3] > 8 {
                    pl_nz += 1;
                    pl_max_y = pl_max_y.max(y);
                }
            }
        }
        println!("PLAYERLIST 3-ROW CHECK: nz={pl_nz} max_y={pl_max_y}");
        assert!(
            pl_nz > 10_000 && pl_max_y > 130,
            "expected all 3 playerList rows visible (nz>10000, max_y>130), got nz={pl_nz} max_y={pl_max_y}"
        );

        // 3. Composite through UiCompositor::encode_cached_layers_scissored with split left-tilted
        //    / right-flat scissor rects and verify:
        //    - 0 wgpu validation errors
        //    - left highlight chevron stays on-screen (x >= 10)
        //    - right-hand tooltips (x >= 896) remain 100% flat & horizontal (exact match with flat src!)
        let compositor_fmt = wgpu::TextureFormat::Rgba8Unorm;
        let mut compositor = crate::ui::UiCompositor::new(&device, compositor_fmt);
        let src_view = src_tex.create_view(&Default::default());
        let tilted_bg = compositor.create_tilted_bind_group(&device, &src_view);
        let flat_bg = compositor.create_bind_group(&device, &src_view);
        let dst_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("split front_end composite target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: compositor_fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dst_view = dst_tex.create_view(&Default::default());

        let _ = compositor.update_tilt_uniform(&queue, driver.menu_tilt(), false);
        let (left_scissor, right_scissor) =
            crate::play::ui_layer::title_menu_split_scissor_rects((w, h));
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear split target"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        compositor.encode_cached_layers_scissored(
            &mut enc,
            &dst_view,
            (w, h),
            &[
                crate::ui::CachedLayerRef::new(&tilted_bg, true)
                    .with_scissor_rect(Some(left_scissor)),
                crate::ui::CachedLayerRef::new(&flat_bg, false)
                    .with_scissor_rect(Some(right_scissor)),
            ],
        );
        queue.submit([enc.finish()]);
        let comp_rgba = readback_tex(&dst_tex);

        // Verify left chevron highlight pixels remain visible inside left tilted half (0..576).
        let mut left_gold = 0usize;
        let mut left_min_x = w as usize;
        for y in 80..220 {
            for x in 0..(left_scissor[2] as usize) {
                let off = (y * (w as usize) + x) * 4;
                let (r, g, b, a) = (
                    comp_rgba[off],
                    comp_rgba[off + 1],
                    comp_rgba[off + 2],
                    comp_rgba[off + 3],
                );
                if a > 20 && r > 180 && g > 140 && r > b.saturating_add(40) {
                    left_gold += 1;
                    left_min_x = left_min_x.min(x);
                }
            }
        }
        println!("SPLIT COMPOSITE LEFT: gold={left_gold} min_x={left_min_x}");
        assert!(left_gold >= 300, "tilted left pass must preserve active gold highlight, got {left_gold}");
        assert!(left_min_x >= 10, "left highlight chevron must not clip off x=0, got min_x={left_min_x}");

        // Verify right-hand bottom tooltips are 100% horizontal & match the flat source texture!
        // Line 2 ("[C] Select Character    [N] Network Mode") is wider than right-aligned Line 1,
        // so compare the bottom baseline (`max_y`) of Line 2 across left (`x < 1040`) and right
        // (`x >= 1040`) halves alongside exact pixel equality with the flat source texture.
        let mut tip_left_max_y = 0usize;
        let mut tip_left_cnt = 0usize;
        let mut tip_right_max_y = 0usize;
        let mut tip_right_cnt = 0usize;
        let mut right_max_diff = 0u8;
        for y in 620..700 {
            for x in (right_scissor[0] as usize)..(w as usize) {
                let off = (y * (w as usize) + x) * 4;
                for c in 0..4 {
                    right_max_diff =
                        right_max_diff.max(comp_rgba[off + c].abs_diff(src_rgba[off + c]));
                }
                if comp_rgba[off + 3] > 30 {
                    if x < 1040 {
                        tip_left_max_y = tip_left_max_y.max(y);
                        tip_left_cnt += 1;
                    } else {
                        tip_right_max_y = tip_right_max_y.max(y);
                        tip_right_cnt += 1;
                    }
                }
            }
        }
        assert!(tip_left_cnt > 100 && tip_right_cnt > 100, "expected visible tooltips across both halves");
        println!(
            "SPLIT COMPOSITE RIGHT TOOLTIPS: left_max_y={tip_left_max_y} right_max_y={tip_right_max_y} max_diff_vs_flat={right_max_diff}"
        );
        assert!(
            tip_left_max_y.abs_diff(tip_right_max_y) <= 2,
            "bottom-right tooltip baseline must stay level/horizontal (left_max_y={tip_left_max_y}, right_max_y={tip_right_max_y})"
        );
        assert!(
            right_max_diff <= 2,
            "right scissor pass must match un-tilted flat source texture (max_diff={right_max_diff})"
        );

        // 4. Verify hitboxes stay strictly inside left tilted region and map row centers cleanly.
        assert_eq!(driver.entry_hit_rects().len(), 5);
        for (idx, rect) in driver.entry_hit_rects().iter().enumerate() {
            assert!(
                rect[0] >= 0.0 && rect[2] < left_scissor[2] as f32,
                "row {idx} hitbox {rect:?} must lie inside left tilted column (0..{})",
                left_scissor[2]
            );
            let cx = 0.5 * (rect[0] + rect[2]) / (PAUSE_STAGE_WIDTH as f32);
            let cy = 0.5 * (rect[1] + rect[3]) / (PAUSE_STAGE_HEIGHT as f32);
            assert_eq!(
                driver.hit_test_list_row(true, 5, cx, cy),
                Some(idx),
                "projected center of row {idx} must hit-test back to row {idx}"
            );
        }

        // 5. Verify `$WillowBody` header typography (`DefineEditText` id 168: size 18, #A4E8F3),
        //    list/tooltip/headerInfo/playerInfo font crispness, glowing class icon next to level,
        //    3 `"Invite friend..."` rows on Front-End Main, and full-charset `$WillowBody` across
        //    all 6 Vault Hunter previews!
        let count_bright_text_pixels = |rgba: &[u8], x0: usize, x1: usize, y0: usize, y1: usize| -> usize {
            let mut n = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    let off = (y * (w as usize) + x) * 4;
                    let (r, g, b, a) = (rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]);
                    if a > 120 && r > 180 && g > 180 && b > 180 {
                        n += 1;
                    }
                }
            }
            n
        };
        let count_cyan_pixels = |rgba: &[u8], x0: usize, x1: usize, y0: usize, y1: usize| -> usize {
            let mut n = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    let off = (y * (w as usize) + x) * 4;
                    let (r, g, b, a) = (rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]);
                    if a > 80 && g > 130 && b > 150 && b >= r {
                        n += 1;
                    }
                }
            }
            n
        };
        let assert_tf_font_and_size =
            |player: &mut RuffleMoviePlayer,
             path: &str,
             expected_fonts: &[&str],
             expected_size: Option<f64>| {
                let fmt = player
                    .invoke(handle, &format!("{path}.getTextFormat"), &[])
                    .expect("getTextFormat");
                match fmt {
                    AsValue::Record(map) => {
                        let got_font = match map.get("font") {
                            Some(AsValue::String(s)) => s.as_str(),
                            other => panic!("expected font string for {path}, got {other:?}"),
                        };
                        assert!(
                            expected_fonts.iter().any(|&f| f == got_font),
                            "{path} must use one of {expected_fonts:?}, got {got_font:?}"
                        );
                        if let Some(sz) = expected_size {
                            assert_eq!(
                                map.get("size"),
                                Some(&AsValue::Number(sz)),
                                "{path} must use size {sz}, got {:?}",
                                map.get("size")
                            );
                        }
                    }
                    other => panic!("expected TextFormat record for {path}, got {other:?}"),
                }
            };

        // Front-End Main: verify EVERY TitleMenusClik text field uses its exact real-BL2 font & size
        // without hitting `DefineFont3` id 6 (11-glyph local `WillowBody` subset), plus 3 invite rows
        // and glowing Siren class icon next to level!
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.menuHeader.menuHeaderText",
            &["$WillowBody"],
            Some(18.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.list.renderers.1.inner.textField",
            &["$WillowCompact", "Compacta Bd BT"],
            Some(30.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.tooltips",
            &["$WillowBody"],
            Some(15.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.playerList.clipEntry0.headerInfo.missionName.long.textBox",
            &["$WillowCompact", "Compacta Bd BT"],
            Some(22.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.playerList.clipEntry0.headerInfo.slotInfo",
            &["$WillowCompact", "Compacta Bd BT"],
            Some(16.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.playerList.clipEntry1.playerInfo.gamertag",
            &["$WillowBody"],
            Some(15.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.playerList.clipEntry1.playerInfo.level",
            &["$WillowCompact", "Compacta Bd BT"],
            Some(20.0),
        );
        for row in 2..=4 {
            assert_tf_font_and_size(
                &mut player,
                &format!("menu.inner.playerList.clipEntry{row}.messagePrompt.inner.dispText"),
                &["$WillowBody"],
                Some(15.0),
            );
        }
        let fe_header_px = count_cyan_pixels(&src_rgba, 80, 260, 40, 82);
        let fe_icon_px = count_cyan_pixels(&src_rgba, 1085, 1165, 88, 134);
        let fe_r2_px = count_bright_text_pixels(&src_rgba, 900, 1180, 132, 168);
        let fe_r3_px = count_bright_text_pixels(&src_rgba, 900, 1180, 168, 204);
        let fe_r4_px = count_bright_text_pixels(&src_rgba, 900, 1180, 204, 240);
        println!(
            "FRONTEND MAIN PARITY CHECK: header_cyan={fe_header_px} class_icon_cyan={fe_icon_px} invites=({fe_r2_px}, {fe_r3_px}, {fe_r4_px})"
        );
        assert!(
            fe_header_px >= 120,
            "Front-End MAIN MENU header ($WillowBody 18px #A4E8F3) must render >= 120 cyan px, got {fe_header_px}"
        );
        assert!(
            fe_icon_px >= 80,
            "Front-End active player row must render glowing Siren class icon (>= 80 cyan px), got {fe_icon_px}"
        );
        for (row, px) in [(2, fe_r2_px), (3, fe_r3_px), (4, fe_r4_px)] {
            assert!(
                px >= 280,
                "Front-End Main invite row {row} ('Invite friend...') must render full glyphs (>= 280 bright px), got {px}"
            );
        }

        fe.page = FrontEndPage::SelectCharacter;
        for (class_idx, expected_name, min_gamertag_px, min_prompt_px) in [
            (0usize, "Maya (Siren)", 220usize, 500usize),
            (1usize, "Axton (Commando)", 220usize, 500usize),
            (2usize, "Salvador (Gunzerker)", 250usize, 500usize),
            (3usize, "Zer0 (Assassin)", 250usize, 500usize),
            (4usize, "Gaige (Mechromancer)", 220usize, 500usize),
            (5usize, "Krieg (Psycho)", 220usize, 600usize),
        ] {
            fe.selected_index = class_idx;
            sync_and_settle(&mut driver, &mut player, &fe);
            assert_tf_font_and_size(
                &mut player,
                "menu.inner.menuHeader.menuHeaderText",
                &["$WillowBody"],
                Some(18.0),
            );
            assert_tf_font_and_size(
                &mut player,
                "menu.inner.playerList.clipEntry1.playerInfo.gamertag",
                &["$WillowBody"],
                Some(15.0),
            );
            assert_tf_font_and_size(
                &mut player,
                "menu.inner.playerList.clipEntry2.messagePrompt.inner.dispText",
                &["$WillowBody"],
                Some(15.0),
            );
            let tex = player.render_to_texture(handle).expect("render_to_texture");
            let rgba = readback_tex(&tex);
            let gt_px = count_bright_text_pixels(&rgba, 900, 1120, 95, 128);
            let pr_px = count_bright_text_pixels(&rgba, 900, 1180, 132, 168);
            let icon_px = count_cyan_pixels(&rgba, 1085, 1165, 88, 134);
            println!(
                "PLAYERLIST FONT+ICON CHECK [{expected_name}]: gamertag_px={gt_px} prompt_px={pr_px} class_icon_cyan={icon_px}"
            );
            assert!(
                gt_px >= min_gamertag_px,
                "{expected_name} gamertag must render full glyphs (>= {min_gamertag_px} bright px), got {gt_px}"
            );
            assert!(
                pr_px >= min_prompt_px,
                "{expected_name} prompt row must render full glyphs (>= {min_prompt_px} bright px), got {pr_px}"
            );
            assert!(
                icon_px >= 60,
                "{expected_name} class icon must render glowing cyan pixels (>= 60), got {icon_px}"
            );
        }

        // 6. Switch to Pause mode and verify `$WillowBody` header, focus highlight, `"SAVE & QUIT"`,
        //    glowing Siren class icon next to level, and full-glyph `$WillowBody` across all 5 rows!
        let mut pause = PauseMenuState::bl2_default()
            .with_active_mission("Synth Objective")
            .with_player("SynthHero", 8)
            .with_party(1, 4, true);
        pause.open = true;
        pause.selected = 0; // RESUME
        assert!(driver.sync_state(&mut player, &pause).unwrap());
        for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver.sync_state(&mut player, &pause).unwrap();
        }
        assert_eq!(
            player.get_variable(handle, "menu.inner.list.focused").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.inner.list.renderers.0.state")
                .unwrap(),
            AsValue::String("over".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.inner.list.renderers.4.inner.textField.text")
                .unwrap(),
            AsValue::String("SAVE & QUIT".to_string()),
            "Pause menu quit entry must render as SAVE & QUIT"
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.menuHeader.menuHeaderText",
            &["$WillowBody"],
            Some(18.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.tooltips",
            &["$WillowBody"],
            Some(15.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.playerList.clipEntry1.playerInfo.gamertag",
            &["$WillowBody"],
            Some(15.0),
        );
        assert_tf_font_and_size(
            &mut player,
            "menu.inner.playerList.clipEntry1.playerInfo.level",
            &["$WillowCompact", "Compacta Bd BT"],
            Some(20.0),
        );
        for row in 2..=4 {
            assert_tf_font_and_size(
                &mut player,
                &format!("menu.inner.playerList.clipEntry{row}.messagePrompt.inner.dispText"),
                &["$WillowBody"],
                Some(15.0),
            );
        }
        let pause_tex = player.render_to_texture(handle).expect("render_to_texture");
        let pause_rgba = readback_tex(&pause_tex);
        let pause_hdr_px = count_cyan_pixels(&pause_rgba, 80, 260, 40, 82);
        let pause_icon_px = count_cyan_pixels(&pause_rgba, 1085, 1165, 88, 134);
        let pause_gt_px = count_bright_text_pixels(&pause_rgba, 900, 1120, 95, 128);
        let pause_r2_px = count_bright_text_pixels(&pause_rgba, 900, 1180, 132, 168);
        let pause_r3_px = count_bright_text_pixels(&pause_rgba, 900, 1180, 168, 204);
        let pause_r4_px = count_bright_text_pixels(&pause_rgba, 900, 1180, 204, 240);
        println!(
            "PAUSE PARITY CHECK: header_cyan={pause_hdr_px} class_icon_cyan={pause_icon_px} gamertag={pause_gt_px} r2={pause_r2_px} r3={pause_r3_px} r4={pause_r4_px}"
        );
        assert!(
            pause_hdr_px >= 90,
            "Pause header ('PAUSE' in $WillowBody 18px #A4E8F3) must render >= 90 cyan px, got {pause_hdr_px}"
        );
        assert!(
            pause_icon_px >= 80,
            "Pause active player row must render glowing Siren class icon (>= 80 cyan px), got {pause_icon_px}"
        );
        assert!(
            pause_gt_px >= 180,
            "Pause gamertag 'SynthHero' must render full glyphs (>= 180 bright px), got {pause_gt_px}"
        );
        for (row, px) in [(2, pause_r2_px), (3, pause_r3_px), (4, pause_r4_px)] {
            assert!(
                px >= 280,
                "Pause invite row {row} ('Invite friend...') must render full glyphs (>= 280 bright px), got {px}"
            );
        }

        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu validation errors: {:?}",
            errors.lock().unwrap()
        );
    }

    #[test]
    fn synthetic_class_icon_resolution_header_font_and_six_vh_party_card() {
        // 1. All 6 Vault Hunters map to deterministic lowercase relative CharacterIcons URLs.
        let expected_icons = [
            (VaultHunterClass::Siren, "../ui_charactericons/sirenicon.swf"),
            (VaultHunterClass::Commando, "../ui_charactericons/soldiericon.swf"),
            (VaultHunterClass::Gunzerker, "../ui_charactericons/gunzerkericon.swf"),
            (VaultHunterClass::Assassin, "../ui_charactericons/assassinicon.swf"),
            (
                VaultHunterClass::Mechromancer,
                "../ui_tulip_charactericons/mechromancericon.swf",
            ),
            (
                VaultHunterClass::Psycho,
                "../ui_lilac_charactericons/psychoicon.swf",
            ),
        ];
        for (cls, expected_url) in expected_icons {
            assert_eq!(cls.player_list_class_icon_url(), expected_url);
            assert_eq!(
                infer_class_icon_url_from_name(cls.display_name()),
                expected_url
            );
            assert_eq!(
                infer_class_icon_url_from_name(cls.class_title()),
                expected_url
            );
        }

        // 2. Normalization handles canonical paths, Scaleform `/ package/...` aliases, and relative URLs.
        assert_eq!(
            normalize_class_icon_url("UI_CharacterIcons/SirenIcon.swf"),
            "../ui_charactericons/sirenicon.swf"
        );
        assert_eq!(
            normalize_class_icon_url("/ package/UI_CharacterIcons/SoldierIcon"),
            "../ui_charactericons/soldiericon.swf"
        );
        assert_eq!(
            normalize_class_icon_url("/package/UI_CharacterIcons/SirenIcon"),
            "../ui_charactericons/sirenicon.swf"
        );
        assert_eq!(
            normalize_class_icon_url("../UI_CharacterIcons/SirenIcon"),
            "../ui_charactericons/sirenicon.swf"
        );
        assert_eq!(
            normalize_class_icon_url("../ui_lilac_charactericons/psychoicon.swf"),
            "../ui_lilac_charactericons/psychoicon.swf"
        );
        assert_eq!(normalize_class_icon_url("default"), "default");
        assert_eq!(normalize_class_icon_url("DEFAULT"), "default");
        assert_eq!(normalize_class_icon_url(""), "");
        // Traversal, URL scheme, drive prefix, and NUL inputs must be rejected cleanly.
        for bad in [
            "../../secret.swf",
            "../foo/../../secret.swf",
            "UI_CharacterIcons/../../secret.swf",
            "/ package/../../secret",
            "file:///C:/foo.swf",
            "file:///etc/passwd",
            "http://example.invalid/icon.swf",
            r"C:\foo\icon.swf",
            "UI_CharacterIcons/SirenIcon\0.swf",
        ] {
            assert_eq!(
                normalize_class_icon_url(bad),
                "",
                "malicious/invalid class icon URL {bad:?} must be rejected"
            );
        }

        // 3. PauseMenuState::bl2_default sets SirenIcon and synthetic driver passes classIcon on both
        //    Front-End Main (3 invites), SelectCharacter (all 6 classes), and Pause (3 invites).
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic pause SWF");
        let mut driver = Bl2PauseMovieDriver::new(handle);

        let mut fe = FrontEndMenuState::new(true);
        fe.page = FrontEndPage::SelectCharacter;
        for (idx, (cls, expected_url)) in expected_icons.iter().enumerate() {
            fe.selected_index = idx;
            driver
                .sync_front_end(&mut player, &fe)
                .expect("sync SelectCharacter class");
            assert_eq!(
                player.get_variable(handle, "rec_pl_class_icon").unwrap(),
                AsValue::String((*expected_url).to_string()),
                "class {cls:?} must pass {expected_url}"
            );
            assert_eq!(
                player.get_variable(handle, "rec_pl_sticky").unwrap(),
                AsValue::Number(3.0)
            );
        }

        // Return to Main with Krieg selected -> 3 invite rows + PsychoIcon + `$WillowBody` header.
        fe.selected_class = VaultHunterClass::Psycho;
        fe.page = FrontEndPage::Main;
        fe.selected_index = 0;
        driver
            .sync_front_end(&mut player, &fe)
            .expect("sync Main with Krieg");
        assert_eq!(
            player.get_variable(handle, "rec_pl_class_icon").unwrap(),
            AsValue::String("../ui_lilac_charactericons/psychoicon.swf".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_sticky").unwrap(),
            AsValue::Number(5.0)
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
            player
                .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.embedFonts")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Pause menu with custom class_icon normalized from canonical path.
        let mut pause = PauseMenuState::bl2_default()
            .with_player("SynthRunner", 12)
            .with_class_icon("/ package/UI_CharacterIcons/AssassinIcon");
        pause.open = true;
        assert!(driver.sync_state(&mut player, &pause).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_pl_class_icon").unwrap(),
            AsValue::String("../ui_charactericons/assassinicon.swf".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_sticky").unwrap(),
            AsValue::Number(5.0)
        );
    }

    #[test]
    fn save_quit_confirm_guard_snapshots_context_and_requires_explicit_confirm() {
        let mut pause = PauseMenuState::bl2_default()
            .with_player("Maya", 9)
            .with_active_mission("Plan B");
        pause.open = true;
        pause.map_label = "SANCTUARY".to_string();
        let before = pause.clone();

        // Opening the guard captures read-only context and defaults to Cancel without mutating pause.
        let mut guard = PauseSaveQuitConfirm::open_from_pause_state(
            &pause,
            PauseSaveStatus::UnsavedProgress,
        );
        assert_eq!(pause, before);
        assert!(guard.open);
        assert_eq!(guard.choice, PauseConfirmChoice::Cancel);
        assert_eq!(guard.map_label, "SANCTUARY");
        assert_eq!(guard.character_name, "Maya");
        assert_eq!(guard.character_level, 9);
        assert!(guard.summary_line().contains("SANCTUARY"));
        assert!(guard.summary_line().contains("Maya (Lv 9)"));
        assert!(guard.format_prompt_html().contains("[CANCEL]"));

        // Accidental immediate Confirm cancels safely instead of quitting.
        assert_eq!(
            guard.handle_nav_input(PauseNavInput::Confirm),
            PauseConfirmOutcome::Cancelled
        );
        assert!(!guard.open);
        assert_eq!(
            guard.handle_nav_input(PauseNavInput::Confirm),
            PauseConfirmOutcome::Pending
        );

        // Re-open, toggle to Confirm, and confirm cleanly.
        let mut guard2 = PauseSaveQuitConfirm::open_from_pause_state(
            &pause,
            PauseSaveStatus::SavedAtCheckpoint,
        );
        assert_eq!(
            guard2.handle_nav_input(PauseNavInput::Right),
            PauseConfirmOutcome::Pending
        );
        assert_eq!(guard2.choice, PauseConfirmChoice::Confirm);
        assert!(guard2.format_prompt_html().contains("[SAVE &amp; QUIT]"));
        assert_eq!(
            guard2.handle_nav_input(PauseNavInput::Confirm),
            PauseConfirmOutcome::ConfirmedQuit
        );
        assert!(!guard2.open);

        // Back always cancels even while Confirm is highlighted.
        let mut guard3 = PauseSaveQuitConfirm::open_from_pause_state(
            &pause,
            PauseSaveStatus::SavingDisabled,
        );
        guard3.move_choice(1);
        assert_eq!(guard3.choice, PauseConfirmChoice::Confirm);
        assert_eq!(
            guard3.handle_nav_input(PauseNavInput::Back),
            PauseConfirmOutcome::Cancelled
        );
        assert!(!guard3.open);
    }

    #[test]
    fn options_sliders_clamp_nan_inf_and_step_deterministically() {
        assert_eq!(clamp_option_fov_deg(f32::NAN), OPTION_FOV_DEFAULT_DEG);
        assert_eq!(clamp_option_fov_deg(f32::NEG_INFINITY), OPTION_FOV_MIN_DEG);
        assert_eq!(clamp_option_fov_deg(f32::INFINITY), OPTION_FOV_MAX_DEG);
        assert_eq!(clamp_option_fov_deg(12.0), OPTION_FOV_MIN_DEG);
        assert_eq!(clamp_option_fov_deg(180.0), OPTION_FOV_MAX_DEG);

        assert_eq!(
            clamp_option_sensitivity(f32::NAN),
            OPTION_SENSITIVITY_DEFAULT
        );
        assert_eq!(
            clamp_option_sensitivity(f32::NEG_INFINITY),
            OPTION_SENSITIVITY_MIN
        );
        assert_eq!(
            clamp_option_sensitivity(f32::INFINITY),
            OPTION_SENSITIVITY_MAX
        );

        assert_eq!(clamp_option_volume(f32::NAN), OPTION_VOLUME_DEFAULT);
        assert_eq!(clamp_option_volume(-0.5), OPTION_VOLUME_MIN);
        assert_eq!(clamp_option_volume(2.5), OPTION_VOLUME_MAX);

        assert_eq!(
            slider_normalized_ratio(90.0, OPTION_FOV_MIN_DEG, OPTION_FOV_MAX_DEG, 90.0),
            0.5
        );
        assert_eq!(
            slider_normalized_ratio(f32::NAN, OPTION_FOV_MIN_DEG, OPTION_FOV_MAX_DEG, 90.0),
            0.5
        );
        assert_eq!(slider_normalized_ratio(0.5, 1.0, 1.0, 1.0), 0.0);

        let mut opts = PauseOptionsSettings {
            fov_deg: f32::NAN,
            look_sensitivity: f32::INFINITY,
            master_volume: -1.0,
            sfx_volume: 5.0,
            music_volume: f32::NAN,
            voice_volume: 0.5,
        }
        .sanitized();
        assert_eq!(opts.fov_deg, OPTION_FOV_DEFAULT_DEG);
        assert_eq!(opts.look_sensitivity, OPTION_SENSITIVITY_MAX);
        assert_eq!(opts.master_volume, OPTION_VOLUME_MIN);
        assert_eq!(opts.sfx_volume, OPTION_VOLUME_MAX);
        assert_eq!(opts.music_volume, OPTION_VOLUME_DEFAULT);
        assert_eq!(opts.voice_volume, 0.5);

        assert_eq!(opts.adjust_fov(5), 95.0);
        assert_eq!(opts.adjust_fov(100), OPTION_FOV_MAX_DEG);
        assert_eq!(opts.adjust_sensitivity(-999), OPTION_SENSITIVITY_MIN);
        assert!((opts.adjust_master_volume(3) - 0.15).abs() < 1e-6);
        assert!((opts.adjust_sfx_volume(-2) - 0.90).abs() < 1e-6);
        assert!((opts.adjust_music_volume(1) - 0.85).abs() < 1e-6);
        assert!((opts.adjust_voice_volume(-10) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn pause_and_front_end_deterministic_wrap_navigation_and_network_modes() {
        assert_eq!(wrap_menu_index(0, 5, -1), 4);
        assert_eq!(wrap_menu_index(4, 5, 1), 0);
        assert_eq!(wrap_menu_index(99, 5, 0), 4);
        assert_eq!(wrap_menu_index(0, 0, 1), 0);

        // Disabled-row skipping wrap helper.
        assert_eq!(wrap_enabled_menu_index(0, 5, 0, |i| i == 0), Some(1));
        assert_eq!(wrap_enabled_menu_index(1, 5, -1, |i| i == 0), Some(4));
        assert_eq!(wrap_enabled_menu_index(4, 5, 1, |i| i == 0), Some(1));
        assert_eq!(wrap_enabled_menu_index(0, 3, 1, |_| true), None);

        // Pause menu unified navigation wraps cleanly across all 5 BL2 entries.
        let mut pause = PauseMenuState::bl2_default();
        assert_eq!(pause.apply_nav_input(PauseNavInput::Down), None); // closed -> no-op
        pause.open = true;
        assert_eq!(pause.selected_entry(), Some(PauseMenuEntry::Resume));
        assert_eq!(pause.apply_nav_input(PauseNavInput::Up), None);
        assert_eq!(pause.selected_entry(), Some(PauseMenuEntry::QuitToDesktop));
        assert_eq!(
            pause.apply_nav_input(PauseNavInput::Confirm),
            Some(PauseMenuAction::QuitToDesktop)
        );
        assert_eq!(pause.apply_nav_input(PauseNavInput::Down), None);
        assert_eq!(pause.selected_entry(), Some(PauseMenuEntry::Resume));
        assert!(pause.select_entry(PauseMenuEntry::Options));
        assert_eq!(
            pause.apply_nav_input(PauseNavInput::Confirm),
            Some(PauseMenuAction::ToggleOptionsHint)
        );
        assert_eq!(
            pause.apply_nav_input(PauseNavInput::Back),
            Some(PauseMenuAction::Resume)
        );

        // Front-end navigation skips disabled CONTINUE when no save exists.
        let mut fe = FrontEndMenuState::new(false);
        assert_eq!(fe.selected_index, 1);
        assert_eq!(navigate_front_end_state(&mut fe, PauseNavInput::Up), None);
        assert_eq!(fe.selected_index, 9);
        assert_eq!(navigate_front_end_state(&mut fe, PauseNavInput::Down), None);
        assert_eq!(fe.selected_index, 1);
        assert_eq!(
            navigate_front_end_state(&mut fe, PauseNavInput::PageUp),
            None
        );
        assert_eq!(fe.selected_index, 1);

        // Network mode deterministic wrap cycle matches TitleMenusClik HeaderInfo icon labels.
        let mode = PauseNetworkMode::Offline;
        assert_eq!(mode.icon_frame(), "offline");
        assert_eq!(mode.cycle(-1), PauseNetworkMode::Public);
        assert_eq!(mode.cycle(1), PauseNetworkMode::FriendsOnly);
        assert_eq!(PauseNetworkMode::FriendsOnly.icon_frame(), "friendsOnly");
        assert_eq!(PauseNetworkMode::Public.cycle(1), PauseNetworkMode::Offline);
    }

    // -------------------------------------------------------------------------------------------- WD-2 interactive options, quit confirm & persistence tests

    #[test]
    fn pause_movie_wd2_types_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<HostUserOptions>();
        assert_send_sync::<PauseMenuKey>();
        assert_send_sync::<OptionsCategory>();
        assert_send_sync::<KeybindEntry>();
        assert_send_sync::<OptionsRow>();
        assert_send_sync::<OptionsMenuAction>();
        assert_send_sync::<OptionsMenuState>();
        assert_send_sync::<PauseQuitTarget>();
        assert_send_sync::<PauseMoviePage>();
        assert_send_sync::<PauseMovieAction>();
        assert_send_sync::<PauseMovieState>();
    }

    #[test]
    fn pause_movie_options_navigation_sliders_toggles_clamping_and_back() {
        let mut pm = PauseMovieState::bl2_default();
        assert!(!pm.is_open());
        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);

        pm.open_pause();
        assert!(pm.is_open());
        assert_eq!(pm.page, PauseMoviePage::Root);
        assert_eq!(pm.header_title(), "PAUSE");

        // Navigate Pause Root -> Options (index 2 in BL2_PAUSE_ENTRIES: Resume, NetworkMode, Options).
        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.pause.selected_entry(), Some(PauseMenuEntry::Options));
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OpenedOptions)
        );
        assert_eq!(pm.page, PauseMoviePage::Options);
        assert_eq!(pm.options_category(), OptionsCategory::Gameplay);
        assert_eq!(pm.header_title(), "OPTIONS - GAMEPLAY");
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::CategoryTab));

        // Verify defaults before adjusting.
        let def = *pm.options();
        assert_eq!(def.fov_deg, 90.0);
        assert_eq!(def.mouse_sensitivity, 1.0);
        assert!(!def.invert_y);
        assert!(!def.toggle_crouch);
        assert!(!def.toggle_ads);
        assert!(def.vsync);
        assert!((def.master_volume - 0.85).abs() < 1e-6);
        assert!((def.sfx_volume - 0.85).abs() < 1e-6);
        assert!((def.music_volume - 0.70).abs() < 1e-6);
        assert!((def.voice_volume - 0.90).abs() < 1e-6);
        assert!(def.subtitles_enabled);
        assert!(!def.fast_warp_respawn);

        // Gameplay tab: Subtitles, Damage Numbers, Auto-Pickup, Toggle Crouch, Toggle ADS.
        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::SubtitlesEnabled));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OptionsChanged(o)) if !o.subtitles_enabled
        ));
        assert!(!pm.options().subtitles_enabled);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::DamageNumbersEnabled));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OptionsChanged(o)) if !o.damage_numbers_enabled
        ));
        assert!(!pm.options().damage_numbers_enabled);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::AutoPickupEnabled));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OptionsChanged(o)) if !o.auto_pickup_enabled
        ));
        assert!(!pm.options().auto_pickup_enabled);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::ToggleCrouch));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Right),
            Some(PauseMovieAction::OptionsChanged(o)) if o.toggle_crouch
        ));
        assert!(pm.options().toggle_crouch);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::ToggleAds));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Space),
            Some(PauseMovieAction::OptionsChanged(o)) if o.toggle_ads
        ));
        assert!(pm.options().toggle_ads);

        // Switch to Video tab via PageDown -> FOV (70..=120), Display Mode, and VSync.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::PageDown),
            Some(PauseMovieAction::SwitchedOptionsCategory(OptionsCategory::Video))
        );
        assert_eq!(pm.header_title(), "OPTIONS - VIDEO");

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::Fov));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Right),
            Some(PauseMovieAction::OptionsChanged(o)) if (o.fov_deg - 92.0).abs() < 1e-6
        ));
        for _ in 0..20 {
            let _ = pm.handle_key_input(PauseMenuKey::Right);
        }
        assert_eq!(pm.options().fov_deg, HOST_OPTION_FOV_MAX_DEG);
        // Pressing Right again at max bound must not emit a spurious change.
        assert_eq!(pm.handle_key_input(PauseMenuKey::Right), None);
        for _ in 0..30 {
            let _ = pm.handle_key_input(PauseMenuKey::Left);
        }
        assert_eq!(pm.options().fov_deg, HOST_OPTION_FOV_MIN_DEG);
        assert_eq!(pm.handle_key_input(PauseMenuKey::Left), None);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::BorderlessFullscreen));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OptionsChanged(o)) if o.borderless_fullscreen
        ));
        assert!(pm.options().borderless_fullscreen);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::Vsync));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OptionsChanged(o)) if !o.vsync
        ));
        assert!(!pm.options().vsync);

        // Switch to Audio tab via PageDown.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::PageDown),
            Some(PauseMovieAction::SwitchedOptionsCategory(OptionsCategory::Audio))
        );
        assert_eq!(pm.header_title(), "OPTIONS - AUDIO");

        // Master Volume (0.85 -> 0.90 -> 1.00 clamped -> 0.00 clamped).
        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::MasterVolume));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Right),
            Some(PauseMovieAction::OptionsChanged(o)) if (o.master_volume - 0.90).abs() < 1e-6
        ));
        for _ in 0..10 {
            let _ = pm.handle_key_input(PauseMenuKey::Right);
        }
        assert_eq!(pm.options().master_volume, 1.0);
        assert_eq!(pm.handle_key_input(PauseMenuKey::Right), None);
        for _ in 0..30 {
            let _ = pm.handle_key_input(PauseMenuKey::Left);
        }
        assert_eq!(pm.options().master_volume, 0.0);
        assert_eq!(pm.handle_key_input(PauseMenuKey::Left), None);

        // SFX, Music, Dialogue volumes + Subtitles toggle.
        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::SfxVolume));
        let _ = pm.handle_key_input(PauseMenuKey::Left);
        assert!((pm.options().sfx_volume - 0.80).abs() < 1e-6);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::MusicVolume));
        let _ = pm.handle_key_input(PauseMenuKey::Right);
        assert!((pm.options().music_volume - 0.75).abs() < 1e-6);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::VoiceVolume));
        assert!(pm.options_menu.format_row_label(OptionsRow::VoiceVolume).contains("DIALOGUE VOLUME"));
        let _ = pm.handle_key_input(PauseMenuKey::Right);
        assert!((pm.options().voice_volume - 0.95).abs() < 1e-6);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::SubtitlesEnabled));
        let _ = pm.handle_key_input(PauseMenuKey::Enter);
        assert!(pm.options().subtitles_enabled);

        // Switch to Keyboard / Mouse tab via Tab -> mouse sensitivity, invert Y, toggle crouch/ADS + 15 keybinds.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Tab),
            Some(PauseMovieAction::SwitchedOptionsCategory(
                OptionsCategory::KeyboardMouse
            ))
        );
        assert_eq!(pm.header_title(), "OPTIONS - KEYBOARD / MOUSE");

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::MouseSensitivity));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Right),
            Some(PauseMovieAction::OptionsChanged(o)) if (o.mouse_sensitivity - 1.1).abs() < 1e-6
        ));
        for _ in 0..30 {
            let _ = pm.handle_key_input(PauseMenuKey::Right);
        }
        assert!((pm.options().mouse_sensitivity - HOST_OPTION_SENSITIVITY_MAX).abs() < 1e-6);
        assert_eq!(pm.handle_key_input(PauseMenuKey::Right), None);
        for _ in 0..40 {
            let _ = pm.handle_key_input(PauseMenuKey::Left);
        }
        assert!((pm.options().mouse_sensitivity - HOST_OPTION_SENSITIVITY_MIN).abs() < 1e-6);
        assert_eq!(pm.handle_key_input(PauseMenuKey::Left), None);

        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::InvertY));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Space),
            Some(PauseMovieAction::OptionsChanged(o)) if o.invert_y
        ));
        assert!(pm.options().invert_y);

        let table = pm.keybind_table();
        assert_eq!(table.len(), 15);
        let joined_labels = pm.visible_row_labels().join(" | ");
        for expected in [
            "WASD",
            "SPACE",
            "CTRL / C",
            "SHIFT",
            "LMB / RMB",
            "RELOAD: R",
            "USE / VACUUM: E (HOLD: VACUUM)",
            "ACTION SKILL: F",
            "GRENADE: G",
            "MELEE: V",
            "1-4",
            "CYCLE WEAPON: Q / WHEEL",
            "WEAPON INSPECT: T",
            "TAB / I / K / M / L / J",
            "PAUSE / BACK: ESC",
        ] {
            assert!(
                joined_labels.contains(expected),
                "Keyboard / Mouse table must contain {expected:?}, got {joined_labels}"
            );
        }
        let _ = pm.take_options_changed();
        assert!(pm.select_options_row(OptionsRow::Keybind(0)));
        assert_eq!(pm.selected_options_row(), Some(OptionsRow::Keybind(0)));
        assert_eq!(pm.handle_key_input(PauseMenuKey::Left), None);
        assert_eq!(pm.handle_key_input(PauseMenuKey::Right), None);
        assert_eq!(pm.handle_key_input(PauseMenuKey::Enter), None);
        assert_eq!(pm.take_options_changed(), None);

        // Backspace returns to Pause Root with Options focused; pause menu stays open.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Backspace),
            Some(PauseMovieAction::ClosedOptions)
        );
        assert!(pm.is_open());
        assert_eq!(pm.page, PauseMoviePage::Root);
        assert_eq!(pm.pause.selected_entry(), Some(PauseMenuEntry::Options));

        // Re-enter Options, jump to ResetDefaults -> resets cleanly back to defaults, then Esc back.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OpenedOptions)
        );
        pm.set_options_category(OptionsCategory::Gameplay);
        assert!(pm.select_options_row(OptionsRow::ResetDefaults));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OptionsChanged(o)) if o == HostUserOptions::default()
        ));
        assert_eq!(*pm.options(), HostUserOptions::default());
        assert!(!pm.pause.fast_warp_respawn);
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Escape),
            Some(PauseMovieAction::ClosedOptions)
        );
        assert_eq!(pm.page, PauseMoviePage::Root);
        // Pressing Escape from Pause Root resumes gameplay cleanly.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Escape),
            Some(PauseMovieAction::Resume)
        );
        assert!(!pm.is_open());
    }

    #[test]
    fn pause_movie_quit_confirmation_modal_cancel_and_confirm() {
        let mut pm = PauseMovieState::bl2_default()
            .with_quit_target(PauseQuitTarget::SaveAndQuitToTitle)
            .with_save_status(PauseSaveStatus::UnsavedProgress);
        pm.open_pause();
        assert!(pm.pause.select_entry(PauseMenuEntry::QuitToDesktop));

        // Single Enter on SAVE & QUIT enters QuitConfirm with Cancel focused by default.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OpenedQuitConfirm)
        );
        assert!(pm.is_open());
        assert_eq!(pm.page, PauseMoviePage::QuitConfirm);
        assert!(pm.quit_confirm.open);
        assert_eq!(pm.quit_confirm.choice, PauseConfirmChoice::Cancel);
        assert_eq!(pm.selected_row_index(), 0);
        assert_eq!(pm.visible_row_labels(), vec!["CANCEL", "CONFIRM SAVE & QUIT"]);

        // Accidental second Enter cancels safely and returns to Pause Root.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::CancelledQuitConfirm)
        );
        assert!(pm.is_open());
        assert_eq!(pm.page, PauseMoviePage::Root);
        assert!(!pm.quit_confirm.open);
        assert_eq!(pm.pause.selected_entry(), Some(PauseMenuEntry::QuitToDesktop));

        // Re-open, move to Confirm, then press Backspace -> still cancels safely.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OpenedQuitConfirm)
        );
        assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None);
        assert_eq!(pm.quit_confirm.choice, PauseConfirmChoice::Confirm);
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Backspace),
            Some(PauseMovieAction::CancelledQuitConfirm)
        );
        assert!(pm.is_open());
        assert_eq!(pm.page, PauseMoviePage::Root);

        // Re-open, move to Confirm, press Space/Enter -> emits ConfirmQuit and closes Pause.
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OpenedQuitConfirm)
        );
        assert_eq!(pm.handle_key_input(PauseMenuKey::Right), None);
        assert_eq!(pm.selected_row_index(), 1);
        let action = pm.handle_key_input(PauseMenuKey::Space);
        assert_eq!(
            action,
            Some(PauseMovieAction::ConfirmQuit(
                PauseQuitTarget::SaveAndQuitToTitle
            ))
        );
        assert_eq!(
            action.and_then(PauseMovieAction::to_legacy_pause_action),
            Some(PauseMenuAction::QuitToDesktop)
        );
        assert!(!pm.is_open());
        assert!(!pm.quit_confirm.open);

        // Front-End quit confirmation helper defaults to Cancel and responds to hover/click rows.
        let fe = FrontEndMenuState::new(true);
        let mut fe_confirm = PauseSaveQuitConfirm::open_for_front_end(&fe);
        assert!(fe_confirm.open);
        assert_eq!(fe_confirm.choice, PauseConfirmChoice::Cancel);
        assert_eq!(
            fe_confirm.row_labels(PauseQuitTarget::QuitToTitle),
            ["CANCEL".to_string(), "CONFIRM QUIT TO TITLE".to_string()]
        );
        assert_eq!(
            fe_confirm.row_labels(PauseQuitTarget::QuitToDesktop),
            ["CANCEL".to_string(), "CONFIRM QUIT".to_string()]
        );
        assert_eq!(fe_confirm.hover_row(1), Some(PauseConfirmChoice::Confirm));
        assert_eq!(
            fe_confirm.click_row(0),
            Some(PauseConfirmOutcome::Cancelled)
        );
        assert!(!fe_confirm.open);
    }

    #[test]
    fn host_user_options_ini_roundtrip_sanitization_and_missing_file_fallback() {
        let def_path = HostUserOptions::default_config_path();
        assert_eq!(
            def_path,
            std::path::PathBuf::from("local")
                .join("config")
                .join("options.cfg")
        );

        let unique = format!(
            "ow_wd2_options_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let root_tmp = std::env::temp_dir().join(unique);
        let nested_ini = root_tmp.join("nested").join("config").join("options.cfg");

        // 1. Missing file falls back cleanly to defaults without panicking.
        assert_eq!(
            HostUserOptions::load_from_path(&nested_ini),
            HostUserOptions::default()
        );

        // 2. Save creates parent directories atomically and round-trips cleanly.
        let custom = HostUserOptions {
            fov_deg: 104.0,
            mouse_sensitivity: 1.7,
            invert_y: true,
            toggle_crouch: true,
            toggle_ads: true,
            vsync: false,
            fps_cap: FpsCapPreset::Fps144,
            master_volume: 0.65,
            sfx_volume: 0.55,
            music_volume: 0.35,
            voice_volume: 0.95,
            subtitles_enabled: false,
            fast_warp_respawn: true,
            ..HostUserOptions::default()
        };
        custom
            .save_to_path(&nested_ini)
            .expect("save_to_path must create parent dirs and write options.cfg");
        let raw_ini = std::fs::read_to_string(&nested_ini).expect("read saved options.cfg");
        assert!(raw_ini.contains("fov_deg=104.0"), "got {raw_ini}");
        assert!(raw_ini.contains("mouse_sensitivity=1.7"), "got {raw_ini}");
        assert!(raw_ini.contains("invert_y=true"), "got {raw_ini}");
        assert!(raw_ini.contains("toggle_crouch=true"), "got {raw_ini}");
        assert!(raw_ini.contains("toggle_ads=true"), "got {raw_ini}");
        assert!(raw_ini.contains("vsync=false"), "got {raw_ini}");
        assert!(raw_ini.contains("master_volume=0.65"), "got {raw_ini}");
        assert!(raw_ini.contains("subtitles_enabled=false"), "got {raw_ini}");
        assert_eq!(HostUserOptions::load_from_path(&nested_ini), custom);

        // Overwrite existing file atomically and confirm zero leftover temp files in directory.
        let updated = HostUserOptions {
            fov_deg: 82.0,
            ..custom
        };
        updated
            .save_to_path(&nested_ini)
            .expect("atomic overwrite must succeed");
        assert_eq!(HostUserOptions::load_from_path(&nested_ini), updated);
        let mut siblings: Vec<String> = std::fs::read_dir(nested_ini.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        siblings.sort();
        assert_eq!(
            siblings,
            vec!["options.cfg".to_string(), "options.cfg.bak".to_string()],
            "atomic save must leave zero stray temp files and rotate clean .bak: {siblings:?}"
        );
        assert_eq!(
            HostUserOptions::load_from_path(HostUserOptions::backup_config_path(&nested_ini)),
            custom
        );

        // 3. Malformed, NaN, ±Inf, and out-of-range values are strictly sanitized.
        let corrupt_ini = "\u{feff}# Synthetic corrupted options fixture\n\
            ; comment line\n\
            [Options]\n\
            fov_deg = NaN\n\
            mouse_sensitivity = inf\n\
            master_volume = -inf\n\
            sfx_volume = 4.25 # too high -> clamp to 1.0\n\
            music_volume = -0.75 ; too low -> clamp to 0.0\n\
            voice_volume = not_a_float\n\
            invert_y = maybe\n\
            toggle_crouch = 1\n\
            vsync = OFF\n\
            subtitles_enabled = false\n\
            unknown_future_key = 12345\n\
            line_without_equals\n";
        std::fs::write(&nested_ini, corrupt_ini).unwrap();
        let sanitized = HostUserOptions::load_from_path(&nested_ini);
        assert_eq!(sanitized.fov_deg, HOST_OPTION_FOV_DEFAULT_DEG);
        assert_eq!(sanitized.mouse_sensitivity, HOST_OPTION_SENSITIVITY_DEFAULT);
        assert_eq!(sanitized.master_volume, HOST_OPTION_MASTER_VOLUME_DEFAULT);
        assert_eq!(sanitized.sfx_volume, HOST_OPTION_VOLUME_MAX);
        assert_eq!(sanitized.music_volume, HOST_OPTION_VOLUME_MIN);
        assert_eq!(sanitized.voice_volume, HOST_OPTION_VOICE_VOLUME_DEFAULT);
        assert!(!sanitized.invert_y);
        assert!(sanitized.toggle_crouch);
        assert!(!sanitized.vsync);
        assert!(!sanitized.subtitles_enabled);

        // Finite out-of-range FOV & sensitivity clamp to endpoints; direct struct NaN/Inf reject to defaults.
        let clamped_ini = "fov_deg=999.0\nmouse_sensitivity=0.01\n";
        let clamped_lo = HostUserOptions::parse_ini_str(clamped_ini);
        assert_eq!(clamped_lo.fov_deg, HOST_OPTION_FOV_MAX_DEG);
        assert_eq!(clamped_lo.mouse_sensitivity, HOST_OPTION_SENSITIVITY_MIN);

        let clamped_hi = HostUserOptions::parse_ini_str("fov_deg=12.0\nmouse_sensitivity=99.0\n");
        assert_eq!(clamped_hi.fov_deg, HOST_OPTION_FOV_MIN_DEG);
        assert_eq!(clamped_hi.mouse_sensitivity, HOST_OPTION_SENSITIVITY_MAX);

        let direct_bad = HostUserOptions {
            fov_deg: f32::NAN,
            mouse_sensitivity: f32::INFINITY,
            master_volume: f32::NEG_INFINITY,
            sfx_volume: 2.0,
            music_volume: -1.0,
            voice_volume: f32::NAN,
            ..HostUserOptions::default()
        }
        .sanitized();
        assert_eq!(direct_bad.fov_deg, HOST_OPTION_FOV_DEFAULT_DEG);
        assert_eq!(direct_bad.mouse_sensitivity, HOST_OPTION_SENSITIVITY_DEFAULT);
        assert_eq!(direct_bad.master_volume, HOST_OPTION_MASTER_VOLUME_DEFAULT);
        assert_eq!(direct_bad.sfx_volume, HOST_OPTION_VOLUME_MAX);
        assert_eq!(direct_bad.music_volume, HOST_OPTION_VOLUME_MIN);
        assert_eq!(direct_bad.voice_volume, HOST_OPTION_VOICE_VOLUME_DEFAULT);

        // 4. Unwritable target (directory path) returns Err without panicking; load returns defaults.
        let dir_target = root_tmp.join("unwritable_dir");
        std::fs::create_dir_all(&dir_target).unwrap();
        assert!(custom.save_to_path(&dir_target).is_err());
        assert_eq!(
            HostUserOptions::load_from_path(&dir_target),
            HostUserOptions::default()
        );

        let _ = std::fs::remove_dir_all(&root_tmp);
    }

    #[test]
    fn pause_movie_take_options_changed_dirty_emission_and_autosave() {
        let unique = format!(
            "ow_wd2_dirty_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let root_tmp = std::env::temp_dir().join(unique);
        let cfg_path = root_tmp.join("options.cfg");

        let mut pm = PauseMovieState::load_from_config(&cfg_path);
        assert!(!pm.is_options_dirty());
        assert_eq!(pm.take_options_changed(), None);

        pm.open_options();
        pm.set_options_category(OptionsCategory::Video);
        assert!(pm.select_options_row(OptionsRow::Fov));
        assert!(matches!(
            pm.handle_nav_input(PauseNavInput::Right),
            Some(PauseMovieAction::OptionsChanged(_))
        ));
        assert!(pm.is_options_dirty());

        let emitted = pm
            .take_options_changed()
            .expect("slider edit must emit live dirty HostUserOptions");
        assert_eq!(emitted.fov_deg, 92.0);
        // Drained cleanly: second poll returns None until another mutation occurs.
        assert!(!pm.is_options_dirty());
        assert_eq!(pm.take_options_changed(), None);

        // Clamping at max bound must not re-dirty once already at 110.0.
        pm.set_options(HostUserOptions {
            fov_deg: HOST_OPTION_FOV_MAX_DEG,
            ..HostUserOptions::default()
        });
        assert_eq!(pm.take_options_changed(), None);
        assert_eq!(pm.handle_nav_input(PauseNavInput::Right), None);
        assert_eq!(pm.take_options_changed(), None);

        // Toggle VSync emits dirty and auto-persists to cfg_path.
        assert!(pm.select_options_row(OptionsRow::Vsync));
        assert!(matches!(
            pm.handle_key_input(PauseMenuKey::Enter),
            Some(PauseMovieAction::OptionsChanged(_))
        ));
        let emitted_vsync = pm
            .take_options_changed()
            .expect("VSync toggle must emit dirty HostUserOptions");
        assert!(!emitted_vsync.vsync);
        assert_eq!(emitted_vsync.fov_deg, HOST_OPTION_FOV_MAX_DEG);

        // Reloading from cfg_path confirms auto-persistence wrote the live values.
        let reloaded = PauseMovieState::load_from_config(&cfg_path);
        assert_eq!(*reloaded.options(), emitted_vsync);

        let _ = std::fs::remove_dir_all(&root_tmp);
    }

    #[test]
    fn options_menu_deferred_dirty_flush_skips_clean_writes_and_handles_unwritable() {
        let unique = format!(
            "ow_w9b_dirty_flush_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let root_tmp = std::env::temp_dir().join(unique);
        let cfg_path = root_tmp.join("options.cfg");

        let mut opts = OptionsMenuState::default();
        opts.set_options_persist_path(Some(cfg_path.clone()));
        assert!(!opts.is_persist_dirty());
        assert_eq!(opts.flush_options_if_dirty().unwrap(), false);
        assert!(!cfg_path.exists());

        // Pressing Back without editing writes nothing.
        assert_eq!(
            opts.handle_key_input(PauseMenuKey::Escape),
            Some(OptionsMenuAction::Back)
        );
        assert!(!cfg_path.exists());

        // Editing FOV marks dirty without immediate disk write; Back flushes once cleanly.
        opts.set_category(OptionsCategory::Video);
        assert!(opts.select_row(OptionsRow::Fov));
        assert!(opts.handle_key_input(PauseMenuKey::Right).is_some());
        assert!(opts.is_persist_dirty());
        assert!(!cfg_path.exists());

        assert_eq!(
            opts.handle_key_input(PauseMenuKey::Escape),
            Some(OptionsMenuAction::Back)
        );
        assert!(!opts.is_persist_dirty());
        assert!(cfg_path.is_file());
        assert_eq!(HostUserOptions::load_from_path(&cfg_path).fov_deg, 92.0);
        assert_eq!(opts.flush_options_if_dirty().unwrap(), false);

        // Unwritable directory path fails cleanly without panicking.
        let bad_dir = root_tmp.join("dir_target");
        std::fs::create_dir_all(&bad_dir).unwrap();
        opts.set_options_persist_path(Some(bad_dir));
        assert!(opts.handle_key_input(PauseMenuKey::Right).is_some());
        assert!(opts.flush_options_if_dirty().is_err());
        assert!(!opts.flush_options_best_effort());

        let _ = std::fs::remove_dir_all(&root_tmp);
    }

    #[test]
    fn synthetic_pause_movie_driver_sync_options_mouse_hover_click_and_quit_confirm() {
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic pause SWF");
        let mut driver = Bl2PauseMovieDriver::new(handle);

        let mut pm = PauseMovieState::bl2_default()
            .with_save_status(PauseSaveStatus::SavedAtCheckpoint);
        pm.open_pause();

        // 1. Sync Root Pause page, settle, and verify 0 AVM1 calls while idle.
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_last_item").unwrap(),
            AsValue::String("SAVE & QUIT".to_string())
        );
        for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_pause_movie(&mut player, &pm).unwrap());
        }
        let idle_calls = driver.avm_calls_total();
        assert!(!driver.sync_pause_movie(&mut player, &pm).unwrap());
        assert_eq!(driver.avm_calls_total(), idle_calls);

        // Helper mapping row index + horizontal ratio inside projected/fallback rect -> normalized viewport.
        let row_point = |driver: &Bl2PauseMovieDriver, row: usize, x_frac: f32| -> (f32, f32) {
            let r = driver.entry_hit_rects()[row];
            let sx = r[0] + (r[2] - r[0]) * x_frac;
            let sy = 0.5 * (r[1] + r[3]);
            (sx / (PAUSE_STAGE_WIDTH as f32), sy / (PAUSE_STAGE_HEIGHT as f32))
        };

        // 2. Mouse hover & click `OPTIONS` (row 2) -> enters Options submenu.
        let (ox, oy) = row_point(&driver, 2, 0.5);
        assert_eq!(driver.pause_movie_hover_at(ox, oy, &mut pm), Some(2));
        assert_eq!(
            driver.pause_movie_click_at(ox, oy, &mut pm),
            Some(PauseMovieAction::OpenedOptions)
        );
        assert_eq!(pm.page, PauseMoviePage::Options);
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains("OPTIONS - GAMEPLAY"), "got {s}"),
            other => panic!("expected Options header htmlText, got {other:?}"),
        }

        // Click right side of CategoryTab (row 0, x_frac=0.8) -> switches Gameplay -> Video.
        let (tx, ty) = row_point(&driver, 0, 0.8);
        assert_eq!(
            driver.pause_movie_click_at(tx, ty, &mut pm),
            Some(PauseMovieAction::SwitchedOptionsCategory(OptionsCategory::Video))
        );
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());

        // Click right side of FOV slider (row 1 in Video, x_frac=0.8) -> +2.0 (92.0); left side (0.15) -> -2.0 (90.0).
        let (fx_r, fy) = row_point(&driver, 1, 0.8);
        assert!(matches!(
            driver.pause_movie_click_at(fx_r, fy, &mut pm),
            Some(PauseMovieAction::OptionsChanged(o)) if (o.fov_deg - 92.0).abs() < 1e-6
        ));
        let (fx_l, _) = row_point(&driver, 1, 0.15);
        assert!(matches!(
            driver.pause_movie_click_at(fx_l, fy, &mut pm),
            Some(PauseMovieAction::OptionsChanged(o)) if (o.fov_deg - 90.0).abs() < 1e-6
        ));

        // Cycle Video -> Audio -> Keyboard / Mouse via CategoryTab click.
        let (tx2, ty2) = row_point(&driver, 0, 0.8);
        assert_eq!(
            driver.pause_movie_click_at(tx2, ty2, &mut pm),
            Some(PauseMovieAction::SwitchedOptionsCategory(OptionsCategory::Audio))
        );
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());
        let (tx3, ty3) = row_point(&driver, 0, 0.8);
        assert_eq!(
            driver.pause_movie_click_at(tx3, ty3, &mut pm),
            Some(PauseMovieAction::SwitchedOptionsCategory(
                OptionsCategory::KeyboardMouse
            ))
        );
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());
        // All 21 Keyboard / Mouse rows fit cleanly inside 1280x720 stage bounds and hit-test BACK accurately.
        assert_eq!(driver.entry_hit_rects().len(), DEFAULT_KEYBIND_TABLE.len() + 6);
        let back_idx = driver.entry_hit_rects().len() - 1;
        let (bx, by) = row_point(&driver, back_idx, 0.5);
        assert!(by > 0.0 && by < 1.0, "Keyboard / Mouse BACK row must stay on-screen, got y={by}");
        assert_eq!(
            driver.pause_movie_click_at(bx, by, &mut pm),
            Some(PauseMovieAction::ClosedOptions)
        );
        assert_eq!(pm.page, PauseMoviePage::Root);

        // Returning to Root rebuilds AVM1 list items cleanly back to Pause entries!
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_last_item").unwrap(),
            AsValue::String("SAVE & QUIT".to_string())
        );

        // 3. Click SAVE & QUIT (row 4) -> opens QuitConfirm modal -> Cancel via click -> re-open -> Confirm via click.
        let (qx, qy) = row_point(&driver, 4, 0.5);
        assert_eq!(
            driver.pause_movie_click_at(qx, qy, &mut pm),
            Some(PauseMovieAction::OpenedQuitConfirm)
        );
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());
        assert_eq!(driver.entry_hit_rects().len(), 2);
        let (cx, cy) = row_point(&driver, 0, 0.5);
        assert_eq!(
            driver.pause_movie_click_at(cx, cy, &mut pm),
            Some(PauseMovieAction::CancelledQuitConfirm)
        );
        assert!(pm.is_open());
        assert_eq!(pm.page, PauseMoviePage::Root);
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());

        assert_eq!(
            driver.pause_movie_click_at(qx, qy, &mut pm),
            Some(PauseMovieAction::OpenedQuitConfirm)
        );
        assert!(driver.sync_pause_movie(&mut player, &pm).unwrap());
        let (ok_x, ok_y) = row_point(&driver, 1, 0.5);
        assert_eq!(driver.pause_movie_hover_at(ok_x, ok_y, &mut pm), Some(1));
        assert_eq!(
            driver.pause_movie_click_at(ok_x, ok_y, &mut pm),
            Some(PauseMovieAction::ConfirmQuit(
                PauseQuitTarget::SaveAndQuitToTitle
            ))
        );
        assert!(!pm.is_open());

        // 4. Front-End with rich multi-category Options & Quit Confirm over transparent backdrop.
        let mut fe = FrontEndMenuState::new(true);
        fe.page = FrontEndPage::Options;
        let mut fe_opts = OptionsMenuState::default();
        fe_opts.set_category(OptionsCategory::Video);
        assert!(
            driver
                .sync_front_end_with_options(&mut player, &fe, &fe_opts, None)
                .unwrap()
        );
        assert_eq!(
            player.get_variable(handle, "menu.lobbyMenuDeco._visible").unwrap(),
            AsValue::Bool(false)
        );
        let (fx_r2, fy2) = row_point(&driver, 1, 0.8);
        assert_eq!(driver.front_end_options_hover_at(fx_r2, fy2, &mut fe_opts), Some(1));
        assert!(matches!(
            driver.front_end_options_click_at(fx_r2, fy2, &mut fe_opts),
            Some(OptionsMenuAction::OptionsChanged(o)) if (o.fov_deg - 92.0).abs() < 1e-6
        ));

        let mut fe_confirm = PauseSaveQuitConfirm::open_for_front_end(&fe);
        assert!(
            driver
                .sync_front_end_with_options(&mut player, &fe, &fe_opts, Some(&fe_confirm))
                .unwrap()
        );
        let (fc_x, fc_y) = row_point(&driver, 1, 0.5);
        assert_eq!(
            driver.quit_confirm_hover_at(fc_x, fc_y, &mut fe_confirm),
            Some(PauseConfirmChoice::Confirm)
        );
        assert_eq!(
            driver.quit_confirm_click_at(fc_x, fc_y, &mut fe_confirm),
            Some(PauseConfirmOutcome::ConfirmedQuit)
        );
    }

    #[test]
    fn p5_04_pause_real_game_parity_subtitles_network_shortcut_and_zero_avm_churn() {
        // 1. Stock BL2 labels vs host Pause labels & non-empty contextual subtitles.
        assert_eq!(PauseMenuEntry::QuitToDesktop.stock_bl2_label(), "QUIT");
        assert_eq!(PauseMenuEntry::QuitToDesktop.label(), "SAVE & QUIT");
        for entry in PauseMenuEntry::BL2_PAUSE_ENTRIES {
            assert!(!entry.subtitle().is_empty());
        }

        // 2. `[N]` NetworkMode shortcut cycles network mode directly on Pause Root, ignored in Options.
        let mut pm = PauseMovieState::bl2_default();
        pm.open_pause();
        assert_eq!(pm.network_mode, PauseNetworkMode::FriendsOnly);
        assert_eq!(
            pm.handle_key_input(PauseMenuKey::NetworkMode),
            Some(PauseMovieAction::NetworkModeChanged(
                PauseNetworkMode::InviteOnly
            ))
        );
        assert_eq!(pm.pause.network_icon.as_deref(), Some("inviteOnly"));
        assert!(!pm.selected_subtitle().is_empty());
        pm.open_options();
        assert_eq!(pm.handle_key_input(PauseMenuKey::NetworkMode), None);

        // 3. Config parser supports `toggle_zoom` and `dialogue_volume` aliases cleanly.
        let aliased = HostUserOptions::parse_ini_str("toggle_zoom=true\ndialogue_volume=0.45\n");
        assert!(aliased.toggle_ads);
        assert!((aliased.voice_volume - 0.45).abs() < 1e-6);

        // 4. Ruffle AVM state caching:
        //    - Selection-only move issues minimal AVM calls (does NOT rebuild playerList / header / tooltips).
        //    - Settled unchanged frames issue strictly 0 AVM calls.
        //    - Closed Pause menu (`open = false`) settles immediately (0 settle frames, 0 idle AVM calls).
        //    - `new_game_select` flip on FrontEnd invalidates diff hash and updates header cleanly.
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic pause SWF");
        let mut driver = Bl2PauseMovieDriver::new(handle);

        let mut pause = PauseMenuState::bl2_default();
        pause.open = true;
        assert!(driver.sync_state(&mut player, &pause).unwrap());
        for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &pause).unwrap());
        }
        assert!(!driver.needs_settle_frames());

        // Zero idle churn when selection hasn't changed.
        let settled_calls = driver.avm_calls_total();
        for _ in 0..8 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &pause).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "idle Pause frame must issue 0 AVM1 calls"
        );

        // Move selection from 0 -> 1: only selection focus calls should execute (<= 8 calls, NOT ~80!).
        let before_move = driver.avm_calls_total();
        pause.move_selection(1);
        assert!(driver.sync_state(&mut player, &pause).unwrap());
        let move_delta = driver.avm_calls_total() - before_move;
        assert!(
            move_delta <= 8,
            "selection-only sync must skip playerList/header/deco rebuilds, took {move_delta} AVM calls"
        );
        assert_eq!(
            player.get_variable(handle, "menu.inner.list.selectedIndex").unwrap(),
            AsValue::Number(1.0)
        );

        // Closing Pause menu clears settle frames immediately and hits 0 idle AVM churn on next frames.
        pause.open = false;
        assert!(driver.sync_state(&mut player, &pause).unwrap());
        assert!(!driver.needs_settle_frames(), "closed menu must need 0 settle frames");
        assert!(driver.entry_hit_rects().is_empty());
        let closed_calls = driver.avm_calls_total();
        for _ in 0..5 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &pause).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            closed_calls,
            "closed Pause menu must issue 0 idle AVM1 calls"
        );

        // Switching Front-End page from SELECT CHARACTER -> NETWORK OPTIONS updates header cleanly.
        let mut fe = FrontEndMenuState::new(true);
        fe.page = FrontEndPage::SelectCharacter;
        driver.sync_front_end(&mut player, &fe).unwrap();
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains(">SELECT CHARACTER<"), "got {s}"),
            other => panic!("expected SELECT CHARACTER header, got {other:?}"),
        }
        for _ in 0..usize::from(PAUSE_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            driver.sync_front_end(&mut player, &fe).unwrap();
        }
        let fe_idle = driver.avm_calls_total();
        driver.sync_front_end(&mut player, &fe).unwrap();
        assert_eq!(driver.avm_calls_total(), fe_idle);

        fe.page = FrontEndPage::NetworkOptions;
        driver.sync_front_end(&mut player, &fe).unwrap();
        match player
            .get_variable(handle, "menu.inner.menuHeader.menuHeaderText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains(">NETWORK OPTIONS<"), "got {s}"),
            other => panic!("expected NETWORK OPTIONS header, got {other:?}"),
        }
    }

    #[test]
    fn host_user_options_for_device_type_adapts_igpu_without_changing_default() {
        let def = HostUserOptions::default();
        assert!(def.ssao_enabled);
        assert!(def.bloom_enabled);
        assert!(def.ink_outlines_enabled);
        assert_eq!(def.shadow_quality, ShadowQualityPreset::High);

        assert_eq!(
            HostUserOptions::for_device_type(wgpu::DeviceType::DiscreteGpu),
            def
        );
        assert_eq!(
            HostUserOptions::for_device_type(wgpu::DeviceType::Other),
            def
        );

        for device_type in [
            wgpu::DeviceType::IntegratedGpu,
            wgpu::DeviceType::Cpu,
            wgpu::DeviceType::VirtualGpu,
        ] {
            let adapted = HostUserOptions::for_device_type(device_type);
            assert!(!adapted.ssao_enabled, "{device_type:?} must disable SSAO by default");
            assert!(!adapted.bloom_enabled, "{device_type:?} must disable Bloom by default");
            assert!(!adapted.dof_enabled, "{device_type:?} must disable DOF by default");
            assert!(!adapted.light_shafts_enabled, "{device_type:?} must disable light shafts by default");
            assert_eq!(adapted.render_scale_pct, HOST_OPTION_RENDER_SCALE_IGPU_PCT);
            assert_eq!(adapted.dynamic_lights_budget, DynamicLightsPreset::Low);
            assert!(adapted.ink_outlines_enabled, "{device_type:?} must keep comic ink enabled");
            assert_eq!(adapted.shadow_quality, ShadowQualityPreset::Medium);
            assert_eq!(adapted.fov_deg, def.fov_deg);
            assert_eq!(adapted.vsync, def.vsync);
        }
    }

    #[test]
    fn host_user_options_full_bl2_and_port_engine_ini_roundtrip_and_sanitization() {
        let mut opts = HostUserOptions::default();
        assert_eq!(opts.render_scale_pct, 100);
        assert!(!opts.borderless_fullscreen);
        assert!(opts.dof_enabled);
        assert!(opts.light_shafts_enabled);
        assert_eq!(opts.dynamic_lights_budget, DynamicLightsPreset::High);
        assert_eq!(opts.gpu_fast_mode, GpuFastModePreset::Auto);
        assert!(opts.hud_3d_wrap);
        assert_eq!(opts.fps_overlay, FpsOverlayPreset::Off);
        assert!(opts.damage_numbers_enabled);
        assert!(opts.auto_pickup_enabled);
        assert!(!opts.skip_intro_movies);

        opts.fov_deg = 120.0;
        assert!(opts.toggle_borderless_fullscreen());
        assert!(opts.cycle_render_scale(-2)); // 100 -> 75
        assert_eq!(opts.render_scale_pct, 75);
        assert!(opts.toggle_dof());
        assert!(opts.toggle_light_shafts());
        assert!(opts.cycle_dynamic_lights(1)); // High -> Ultra
        assert_eq!(opts.dynamic_lights_budget, DynamicLightsPreset::Ultra);
        assert_eq!(opts.dynamic_lights_budget.max_lights(), 64);
        assert!(opts.cycle_gpu_fast_mode(1)); // Auto -> Off
        assert_eq!(opts.gpu_fast_mode, GpuFastModePreset::Off);
        assert!(opts.toggle_hud_3d_wrap());
        assert!(opts.cycle_fps_overlay(2)); // Off -> Detailed
        assert_eq!(opts.fps_overlay, FpsOverlayPreset::Detailed);
        assert!(opts.toggle_damage_numbers());
        assert!(opts.toggle_auto_pickup());
        assert!(opts.toggle_skip_intro_movies());

        let ini = opts.to_ini_string();
        let parsed = HostUserOptions::parse_ini_str(&ini);
        assert_eq!(parsed, opts.sanitized());
        assert_eq!(parsed.fov_deg, 120.0);
        assert!(parsed.borderless_fullscreen);
        assert_eq!(parsed.render_scale_pct, 75);
        assert!(!parsed.dof_enabled);
        assert!(!parsed.light_shafts_enabled);
        assert_eq!(parsed.dynamic_lights_budget, DynamicLightsPreset::Ultra);
        assert_eq!(parsed.gpu_fast_mode, GpuFastModePreset::Off);
        assert!(!parsed.hud_3d_wrap);
        assert_eq!(parsed.fps_overlay, FpsOverlayPreset::Detailed);
        assert!(!parsed.damage_numbers_enabled);
        assert!(!parsed.auto_pickup_enabled);
        assert!(parsed.skip_intro_movies);

        // Out-of-range render_scale_pct sanitizes cleanly to [50, 100].
        let clamped = HostUserOptions::parse_ini_str("render_scale_pct=12\nfov_deg=180\n");
        assert_eq!(clamped.render_scale_pct, 50);
        assert_eq!(clamped.fov_deg, 120.0);

        // 5th tab OptionsCategory::PortEngine cycles cleanly and exposes all custom port rows.
        let mut menu = OptionsMenuState::default();
        assert_eq!(OptionsCategory::ALL.len(), 5);
        menu.set_category(OptionsCategory::PortEngine);
        assert_eq!(menu.header_title(), "OPTIONS - PORT / ENGINE");
        assert_eq!(menu.row_count(), 9);
        assert!(menu.select_row(OptionsRow::GpuFastMode));
        assert!(matches!(
            menu.handle_key_input(PauseMenuKey::Right),
            Some(OptionsMenuAction::OptionsChanged(o)) if o.gpu_fast_mode == GpuFastModePreset::Off
        ));
        assert!(menu.select_row(OptionsRow::FpsOverlay));
        assert!(matches!(
            menu.handle_key_input(PauseMenuKey::Right),
            Some(OptionsMenuAction::OptionsChanged(o)) if o.fps_overlay == FpsOverlayPreset::Fps
        ));
        assert!(menu.select_row(OptionsRow::Hud3dWrap));
        assert!(matches!(
            menu.handle_key_input(PauseMenuKey::Enter),
            Some(OptionsMenuAction::OptionsChanged(o)) if !o.hud_3d_wrap
        ));
        assert!(menu.select_row(OptionsRow::SkipIntroMovies));
        assert!(matches!(
            menu.handle_key_input(PauseMenuKey::Enter),
            Some(OptionsMenuAction::OptionsChanged(o)) if o.skip_intro_movies
        ));
        assert_eq!(
            menu.cycle_category(1),
            OptionsCategory::Gameplay,
            "PortEngine must wrap cleanly back to Gameplay"
        );
    }

    #[test]
    fn pause_driver_inverse_perspective_hit_testing_has_zero_aabb_overlap() {
        let swf = build_synthetic_pause_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                swf,
            ))
            .expect("load synthetic pause SWF");
        let mut driver = Bl2PauseMovieDriver::new(handle);
        // Two vertically adjacent flat movie-space rows near bottom-left where 15° Y-tilt
        // skews the screen-space AABBs so they would overlap under naive AABB testing.
        let row0 = ClipBounds {
            x_min: 100.0,
            y_min: 580.0,
            x_max: 520.0,
            y_max: 602.0,
        };
        let row1 = ClipBounds {
            x_min: 100.0,
            y_min: 606.0,
            x_max: 520.0,
            y_max: 628.0,
        };
        driver.raw_entry_hit_rects = vec![
            [row0.x_min as f32, row0.y_min as f32, row0.x_max as f32, row0.y_max as f32],
            [row1.x_min as f32, row1.y_min as f32, row1.x_max as f32, row1.y_max as f32],
        ];
        driver.entry_hit_rects = vec![
            driver.tilt.project_rect_f32(row0),
            driver.tilt.project_rect_f32(row1),
        ];

        // Project points near left and right edges of row 0 and row 1 through `tilt.to_screen`
        // and verify exact inverse `to_movie` maps EVERY corner back to the exact row!
        for &(row_idx, mx, my) in &[
            (0usize, 120.0, 591.0),
            (0, 500.0, 591.0),
            (1, 120.0, 617.0),
            (1, 500.0, 617.0),
        ] {
            let (sx, sy) = driver.tilt.to_screen(mx, my);
            let nx = (sx as f32) / (PAUSE_STAGE_WIDTH as f32);
            let ny = (sy as f32) / (PAUSE_STAGE_HEIGHT as f32);
            assert_eq!(
                driver.hit_test_list_row(true, 2, nx, ny),
                Some(row_idx),
                "tilted point ({sx:?}, {sy:?}) from movie ({mx:?}, {my:?}) must hit row {row_idx}"
            );
        }
    }
}
