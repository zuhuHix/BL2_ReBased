//! Owner: lane MENU-VP1 (`lane/menu-vp1-native-vendor-and-pause-movies`), lane
//! P3-PAUSE-AND-VENDOR-PARITY (`lane/p3-pause-and-vendor-parity`), lane
//! WB3-FRONTEND-MAIN-MENU-AND-CHARACTER-SELECT (`lane/wb3-frontend-main-menu-and-character-select`),
//! and lane WD4 (`lane/wd4-transparent-frontend-backdrop-and-podium`).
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
//!   `bl2logo` (Character ID 156, imported as `"bl2 logo"` from `SharedWillowFrontEnd.swf`). To keep
//!   the Front-End Main Menu backdrop transparent over the live 3D Sanctuary camera while preserving
//!   the crisp native Vault logo, Front-End mode switches `lobbyMenuDeco` to `"off"`, hides
//!   `lobbyMenuDeco.logo`, and attaches `"bl2 logo"` directly on `lobbyMenuDeco` (`owLogo`) with
//!   the observed Sprite 157 scale/offset (`UNVERIFIED` host composition).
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
//!   `"myParty"`, `"friendsOnly"`, `"offline"`, `"In"`, `"on"`, `"fade"`, `"off"`), `_yrotation`
//!   (`15.0`), `ImportAssets` `"bl2 logo"` (Character ID 156) and Sprite 157/159 `Shape 77` backing
//!   plates, and AS2 method signatures on `FrontEndMenu`, `WillowScrollingList`, and `PlayerListClip`.
//! - **UNVERIFIED** host stand-ins: `PauseMenuEntry::ALL` legacy 4-entry ordering for existing
//!   `play.rs` tests, `NetworkMode` / `Achievements` -> `PauseMenuAction::ToggleOptionsHint` action
//!   stand-in until Wave 2 wiring, `defaultClassIcon` empty-path class icon fallback, fallback
//!   click rects, 3D tilt focal length `1229.0`, and all Front-End Main Menu / Character Select
//!   state (`VaultHunterClass`, `FrontEndPodiumPreview`, `FrontEndPage`, `FrontEndMenuEntry`,
//!   `FrontEndMenuAction`, `FrontEndMenuState`, standalone `owLogo` transparent backdrop
//!   composition, and `sync_front_end` driver wiring).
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

/// Frame label on `menu.lobbyMenuDeco` (Sprite 159, frame 12) where its opaque black backing
/// shape (`Shape 77`) is replaced with transparent `Shape 158` (`alpha = 0.0`).
const FRONT_END_LOBBY_DECO_OFF_FRAME: &str = "off";

/// Imported library linkage name for the native Borderlands 2 Vault logo in `TitleMenusClik.swf`
/// (`ImportAssets` from `../SharedWillowFrontEnd/SharedWillowFrontEnd.swf`, Character ID 156).
const FRONT_END_VAULT_LOGO_LINKAGE: &str = "bl2 logo";

/// Dynamic MovieClip instance name attached on `menu.lobbyMenuDeco` so the native Vault logo
/// renders without Sprite 157's opaque black `Shape 77` backing plate (`UNVERIFIED` host wiring).
const FRONT_END_VAULT_LOGO_INSTANCE: &str = "owLogo";

/// Dynamic depth used when attaching [`FRONT_END_VAULT_LOGO_INSTANCE`] onto `menu.lobbyMenuDeco`.
const FRONT_END_VAULT_LOGO_DEPTH: f64 = 10.0;

/// Native `bl2logo` uniform scale percentage observed in `TitleMenusClik.swf` Sprite 157
/// (`Matrix { a: 0.8271484375, d: 0.8271484375 }`).
const FRONT_END_VAULT_LOGO_SCALE_PCT: f64 = 82.71484375;

/// Native `bl2logo` X/Y translation in pixels observed in `TitleMenusClik.swf` Sprite 157
/// (`tx = 350 twips = 17.5 px`, `ty = -230 twips = -11.5 px`).
const FRONT_END_VAULT_LOGO_X_PX: f64 = 17.5;
const FRONT_END_VAULT_LOGO_Y_PX: f64 = -11.5;

/// Opacity percentage applied to the standalone floating Vault logo over the live 3D backdrop
/// (`UNVERIFIED` host presentation choice; Sprite 157 uses `75.0` over opaque black).
const FRONT_END_VAULT_LOGO_ALPHA: f64 = 100.0;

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
}

impl FrontEndPage {
    /// Clean heading written into `menu.inner.menuHeader.menuHeaderText`
    /// (`UNVERIFIED` host stand-in).
    pub const fn header_title(self) -> &'static str {
        match self {
            Self::Main => "BORDERLANDS 2",
            Self::SelectCharacter => "SELECT CHARACTER",
            Self::Options => "OPTIONS",
        }
    }
}

/// Top-level entry on the Front-End Main Menu (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrontEndMenuEntry {
    Continue,
    NewGame,
    SelectCharacter,
    Options,
    Quit,
}

impl FrontEndMenuEntry {
    /// Ordered top-level entries on the Front-End Main Menu (`UNVERIFIED` host stand-in).
    pub const ALL: [Self; 5] = [
        Self::Continue,
        Self::NewGame,
        Self::SelectCharacter,
        Self::Options,
        Self::Quit,
    ];

    /// Display caption pushed to `WillowScrollingList.AddListItem` (`UNVERIFIED` host stand-in).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Continue => "CONTINUE",
            Self::NewGame => "NEW GAME",
            Self::SelectCharacter => "SELECT CHARACTER",
            Self::Options => "OPTIONS",
            Self::Quit => "QUIT",
        }
    }
}

/// Action emitted when the player interacts with the Front-End Title Menu
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontEndMenuAction {
    ContinueSession { save_slot: u32 },
    StartNewGame { class: VaultHunterClass },
    OpenSelectCharacter,
    SelectVaultHunter { class: VaultHunterClass },
    OpenOptions,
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
        }
    }

    /// Returns the ordered display captions for the current [`Self::page`]
    /// (`UNVERIFIED` host stand-in).
    pub fn entries(&self) -> Vec<String> {
        match self.page {
            FrontEndPage::Main => FrontEndMenuEntry::ALL
                .iter()
                .map(|entry| entry.label().to_string())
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
            FrontEndPage::Options => vec![
                if self.fast_warp_respawn {
                    "FAST WARP RESPAWN: ON".to_string()
                } else {
                    "FAST WARP RESPAWN: OFF".to_string()
                },
                "BACK".to_string(),
            ],
        }
    }

    /// Number of entries currently shown on [`Self::page`].
    pub const fn entry_count(&self) -> usize {
        match self.page {
            FrontEndPage::Main => FrontEndMenuEntry::ALL.len(),
            FrontEndPage::SelectCharacter => VaultHunterClass::ALL.len(),
            FrontEndPage::Options => 2,
        }
    }

    /// Whether row `index` on the current [`Self::page`] is disabled (`"CONTINUE"` when
    /// `!self.has_saved_session`; `UNVERIFIED` host stand-in).
    pub const fn is_entry_disabled(&self, index: usize) -> bool {
        matches!(self.page, FrontEndPage::Main) && index == 0 && !self.has_saved_session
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
                    FrontEndMenuEntry::NewGame => Some(FrontEndMenuAction::StartNewGame {
                        class: self.selected_class,
                    }),
                    FrontEndMenuEntry::SelectCharacter => {
                        self.page = FrontEndPage::SelectCharacter;
                        self.selected_index = VaultHunterClass::ALL
                            .iter()
                            .position(|c| *c == self.selected_class)
                            .unwrap_or(0);
                        Some(FrontEndMenuAction::OpenSelectCharacter)
                    }
                    FrontEndMenuEntry::Options => {
                        self.page = FrontEndPage::Options;
                        self.selected_index = 0;
                        Some(FrontEndMenuAction::OpenOptions)
                    }
                    FrontEndMenuEntry::Quit => Some(FrontEndMenuAction::Quit),
                }
            }
            FrontEndPage::SelectCharacter => {
                let idx = self.selected_index.min(VaultHunterClass::ALL.len() - 1);
                let class = VaultHunterClass::ALL[idx];
                self.selected_class = class;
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
            FrontEndPage::Options => match self.selected_index {
                0 => {
                    self.fast_warp_respawn = !self.fast_warp_respawn;
                    Some(FrontEndMenuAction::ToggleFastWarpRespawn)
                }
                _ => self.back(),
            },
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
            FrontEndPage::Main | FrontEndPage::Options => self.selected_class,
        }
    }

    /// Returns the [`FrontEndPodiumPreview`] for the currently displayed Vault Hunter on the
    /// Front-End character podium (`UNVERIFIED` host stand-in).
    pub const fn podium_preview(&self) -> FrontEndPodiumPreview {
        self.active_preview_class().podium_preview()
    }

    /// Navigates back from a sub-page (`SelectCharacter` or `Options`) to [`FrontEndPage::Main`],
    /// returning `Some(FrontEndMenuAction::BackToMain)`, or `None` when already on `Main`.
    pub fn back(&mut self) -> Option<FrontEndMenuAction> {
        match self.page {
            FrontEndPage::Main => None,
            FrontEndPage::SelectCharacter => {
                self.page = FrontEndPage::Main;
                self.selected_index = 2;
                Some(FrontEndMenuAction::BackToMain)
            }
            FrontEndPage::Options => {
                self.page = FrontEndPage::Main;
                self.selected_index = 3;
                Some(FrontEndMenuAction::BackToMain)
            }
        }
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
/// 2026-12-12 real-game Pause capture (`03_real_pause_menu.png`: `"PAUSE"` with cyan rule, without
/// appending map names).
pub fn format_pause_header_html(_map_label: &str) -> String {
    "<font face=\"$WillowCompact\" size=\"26\" color=\"#E6F2FA\">PAUSE</font>".to_string()
}

/// Formats the Front-End Title Menu heading (`"BORDERLANDS 2"`, `"SELECT CHARACTER"`, or
/// `"OPTIONS"`) for `menu.inner.menuHeader.menuHeaderText` (`UNVERIFIED` host stand-in).
pub fn format_front_end_header_html(page: FrontEndPage) -> String {
    format!(
        "<font face=\"$WillowCompact\" size=\"26\" color=\"#E6F2FA\">{}</font>",
        escape_flash_html(page.header_title()),
    )
}

/// Formats the right-aligned 2-line `#A4E8F3` `SIZE="15"` footer tooltip HTML for
/// `menu.inner.tooltips` in Front-End Title Menu mode (`UNVERIFIED` host stand-in).
pub fn format_front_end_tooltip_html(status_hint: Option<&str>) -> String {
    let line1 = "[Enter] Select   [Escape] Back";
    let line2 = status_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("[Up/Down] Navigate");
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

/// Formats the top-right lobby header line in `menu.inner.playerList` for Front-End mode
/// (`UNVERIFIED` host stand-in).
///
/// On [`FrontEndPage::SelectCharacter`], always emits `"<DisplayName> - <ClassTitle>"` (e.g.
/// `"Axton - Commando"`, `"Zer0 - Assassin"`, `"Salvador - Gunzerker"`, `"Gaige - Mechromancer"`,
/// `"Krieg - Psycho"`) so cycling all 6 Vault Hunters updates the lobby header immediately. On
/// `Main` / `Options`, preserves `saved_character_summary` when non-empty and compatible with
/// `selected_class`, and falls back to `"<DisplayName> - <ClassTitle>"` otherwise.
pub fn format_front_end_lobby_header(state: &FrontEndMenuState) -> String {
    let preview = state.podium_preview();
    let class_banner = format!("{} - {}", preview.display_name, preview.class_title);
    if matches!(state.page, FrontEndPage::SelectCharacter) {
        return class_banner;
    }
    let summary_trimmed = state.saved_character_summary.trim();
    if summary_trimmed.is_empty() {
        return class_banner;
    }
    let summary_lower = summary_trimmed.to_ascii_lowercase();
    if state.selected_class == VaultHunterClass::Siren
        || summary_lower.contains(&preview.display_name.to_ascii_lowercase())
        || summary_lower.contains(&preview.class_title.to_ascii_lowercase())
    {
        summary_trimmed.to_string()
    } else {
        class_banner
    }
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
    h
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleMenuMode {
    Pause,
    FrontEnd,
}

// ------------------------------------------------------------------------------------------------ Bl2PauseMovieDriver

/// Backwards-compatible alias for [`Bl2PauseMovieDriver`].
pub type Bl2PauseDriver = Bl2PauseMovieDriver;

/// Backwards-compatible Front-End Title Menu driver alias for [`Bl2PauseMovieDriver`].
pub type Bl2FrontEndMovieDriver = Bl2PauseMovieDriver;

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native
/// `UI_FrontEnd_TitleMenusClik.TitleMenusClik` Pause Menu and Front-End Title Menu running inside
/// [`RuffleMoviePlayer`].
pub struct Bl2PauseMovieDriver {
    movie: MovieHandle,
    booted: bool,
    boot_report: PauseBootReport,
    tilt: Menu3dTilt,
    active_mode: Option<TitleMenuMode>,
    last_entries: Vec<PauseMenuEntry>,
    last_front_end_items: Vec<(String, bool)>,
    entry_hit_rects: Vec<[f32; 4]>,
    last_state_hash: Option<u64>,
    last_front_end_hash: Option<u64>,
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
            active_mode: None,
            last_entries: Vec::new(),
            last_front_end_items: Vec::new(),
            entry_hit_rects: Vec::new(),
            last_state_hash: None,
            last_front_end_hash: None,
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

        let mode_switched = self.active_mode != Some(TitleMenuMode::Pause);
        if mode_switched {
            self.last_state_hash = None;
            self.last_front_end_hash = None;
            self.last_entries.clear();
            self.last_front_end_items.clear();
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
        self.active_mode = Some(TitleMenuMode::Pause);
        self.last_state_hash = Some(state_hash);
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        self.finish_intro_tweens(player);
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player, state)?;
        Ok(true)
    }

    /// Diff-pushes `state` into the booted `TitleMenusClik` movie in Lobby / Front-End Title Menu
    /// mode (`SetDecoVisible(true, false)`; `UNVERIFIED` host stand-in).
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
            self.last_state_hash = None;
            self.last_front_end_hash = None;
            self.last_entries.clear();
            self.last_front_end_items.clear();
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
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if self.settle_frames_remaining == 0 {
                    self.finish_intro_tweens(player);
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets_for_count(player, state.open, state.entry_count())?;
                }
            }
            return Ok(());
        }

        self.sync_front_end_inner(player, state)?;
        self.active_mode = Some(TitleMenuMode::FrontEnd);
        self.last_front_end_hash = Some(state_hash);
        self.settle_frames_remaining = PAUSE_SETTLE_FRAMES;
        self.finish_intro_tweens(player);
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets_for_count(player, state.open, state.entry_count())?;
        Ok(())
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
        let idx = self.hit_test_list_row(state.open, state.entry_count(), norm_x, norm_y)?;
        if state.is_entry_disabled(idx) {
            return None;
        }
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

        if self.entry_hit_rects.len() == count {
            for (idx, rect) in self.entry_hit_rects.iter().enumerate() {
                if point_in_rect(stage_x, stage_y, *rect) {
                    return Some(idx);
                }
            }
            return None;
        }

        // Fallback deterministic row boxes if hit-testing is queried before first sync.
        for idx in 0..count {
            let y0 = FALLBACK_LIST_Y0 + (idx as f32) * FALLBACK_LIST_ROW_PITCH;
            let rect = [
                FALLBACK_LIST_X0,
                y0,
                FALLBACK_LIST_X1,
                y0 + FALLBACK_LIST_ROW_HEIGHT,
            ];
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
            "menu.lobbyMenuDeco",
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

    fn sync_front_end_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FrontEndMenuState,
    ) -> Result<(), MovieError> {
        if self.boot_report.has_menu {
            let _ = self.set_bool(player, "menu._visible", state.open);
            if !state.open {
                return Ok(());
            }
            // Enable transparent Front-End lobby chrome (hide both opaque black `Shape 77` backing
            // plates on `lobbyMenuDeco` frame `"on"` and `lobbyMenuDeco.logo`, and attach the
            // native imported `"bl2 logo"` symbol cleanly over the live 3D backdrop).
            let _ = self.invoke_raw(
                player,
                "menu.SetDecoVisible",
                &[AsValue::Bool(true), AsValue::Bool(false)],
            );
            if self.clip_exists(player, "menu.lobbyMenuDeco")? {
                let _ = self.set_bool(player, "menu.lobbyMenuDeco._visible", true);
                self.configure_transparent_front_end_backdrop(player)?;
            }
            if self.clip_exists(player, "menu.pauseMenuDeco")? {
                let _ = self.set_bool(player, "menu.pauseMenuDeco._visible", false);
            }
        } else if !state.open {
            return Ok(());
        }

        // 1. Header (`menu.inner.menuHeader.menuHeaderText`): page heading.
        if self.boot_report.has_header {
            let header_html = format_front_end_header_html(state.page);
            let _ = self.set_html_text(player, "menu.inner.menuHeader.menuHeaderText", &header_html);
        }

        // 2. Scrolling list (`menu.inner.list` — `WillowScrollingList`).
        if self.boot_report.has_list {
            let items: Vec<(String, bool)> = state
                .entries()
                .into_iter()
                .enumerate()
                .map(|(idx, caption)| (caption, state.is_entry_disabled(idx)))
                .collect();
            if self.last_front_end_items != items {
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
            }
            if !self.last_front_end_items.is_empty() {
                let clamped = state
                    .selected_index
                    .min(self.last_front_end_items.len() - 1);
                let _ = self.set_number(
                    player,
                    "menu.inner.list.selectedIndex",
                    clamped as f64,
                );
            }
        }

        // 3. Message of the Day (`menu.inner.messageOfTheDay`): kept hidden in clean-room host.
        if self.boot_report.has_motd {
            let _ = self.set_bool(player, "menu.inner.messageOfTheDay._visible", false);
        }

        // 4. Top-right active character summary + Vault Hunter class & action skill (`playerList`).
        if self.boot_report.has_player_list {
            self.sync_front_end_player_list(player, state)?;
        }

        // 5. Right-aligned 2-line `#A4E8F3` `SIZE="15"` footer tooltips (`menu.inner.tooltips`).
        if self.boot_report.has_tooltips {
            let tip_html = format_front_end_tooltip_html(state.status_hint.as_deref());
            let _ = self.set_html_text(player, "menu.inner.tooltips", &tip_html);
        }

        Ok(())
    }

    /// Strips the opaque black `Shape 77` backing plates from `menu.lobbyMenuDeco` (Sprite 159)
    /// and `menu.lobbyMenuDeco.logo` (Sprite 157) while preserving the native Borderlands 2 Vault
    /// logo (`"bl2 logo"` imported from `SharedWillowFrontEnd.swf`) so the live 3D Sanctuary camera
    /// & character podium shine straight through transparent (`alpha == 0`) pixels (`UNVERIFIED`
    /// host composition).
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
        if self.clip_exists(player, "menu.lobbyMenuDeco.logo")? {
            let _ = self.set_bool(player, "menu.lobbyMenuDeco.logo._visible", false);
        }
        // 3. Attach the native imported `"bl2 logo"` directly on `menu.lobbyMenuDeco` without
        //    any black backing plate, applying the exact Sprite 157 `bl2logo` scale/offset.
        let logo_path = format!("menu.lobbyMenuDeco.{FRONT_END_VAULT_LOGO_INSTANCE}");
        if !self.clip_exists(player, &logo_path)? {
            let _ = self.invoke_raw(
                player,
                "menu.lobbyMenuDeco.attachMovie",
                &[
                    AsValue::String(FRONT_END_VAULT_LOGO_LINKAGE.to_string()),
                    AsValue::String(FRONT_END_VAULT_LOGO_INSTANCE.to_string()),
                    AsValue::Number(FRONT_END_VAULT_LOGO_DEPTH),
                ],
            );
        }
        if self.clip_exists(player, &logo_path)? {
            let _ = self.set_bool(player, &format!("{logo_path}._visible"), true);
            let _ = self.set_number(
                player,
                &format!("{logo_path}._xscale"),
                FRONT_END_VAULT_LOGO_SCALE_PCT,
            );
            let _ = self.set_number(
                player,
                &format!("{logo_path}._yscale"),
                FRONT_END_VAULT_LOGO_SCALE_PCT,
            );
            let _ = self.set_number(
                player,
                &format!("{logo_path}._x"),
                FRONT_END_VAULT_LOGO_X_PX,
            );
            let _ = self.set_number(
                player,
                &format!("{logo_path}._y"),
                FRONT_END_VAULT_LOGO_Y_PX,
            );
            let _ = self.set_number(
                player,
                &format!("{logo_path}._alpha"),
                FRONT_END_VAULT_LOGO_ALPHA,
            );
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
        let (_, parsed_level) = parse_pause_player_summary(&state.saved_character_summary);
        let level = if state.has_saved_session {
            parsed_level.unwrap_or(8)
        } else {
            parsed_level.unwrap_or(1)
        };
        let player_tag = format!("{} ({})", preview.display_name, preview.class_title);
        let skill_line = if display_class.playable_in_vertical_slice() {
            format!("Action Skill: {}", preview.action_skill_name)
        } else {
            format!("Action Skill: {} (Preview)", preview.action_skill_name)
        };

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
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configureHeaderInfoRow"),
            &[
                AsValue::Number(0.0),
                AsValue::Number(0.0),
                AsValue::String("myParty".to_string()),
                AsValue::String(DEFAULT_NETWORK_ICON_FRAME.to_string()),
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
                AsValue::String(player_tag),
                AsValue::Number(f64::from(level)),
                AsValue::String(String::new()),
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
        let _ = self.invoke_raw(
            player,
            &format!("{pl}.configureMessagePromptRow"),
            &[
                AsValue::Number(2.0),
                AsValue::Number(2.0),
                AsValue::String(skill_line),
            ],
        );
        let _ = self.invoke_raw(player, &format!("{pl}.endConfigureRows"), &[]);
        for arrow in ["moreUp", "moreDown"] {
            let arrow_path = format!("{pl}.{arrow}");
            if self.clip_exists(player, &arrow_path)? {
                let _ = self.set_bool(player, &format!("{arrow_path}._visible"), false);
            }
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
        self.refresh_hit_targets_for_count(player, state.open, state.entries.len())
    }

    fn refresh_hit_targets_for_count(
        &mut self,
        player: &mut RuffleMoviePlayer,
        open: bool,
        count: usize,
    ) -> Result<(), MovieError> {
        self.entry_hit_rects.clear();
        if !open || count == 0 {
            return Ok(());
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
                "SELECT CHARACTER",
                "OPTIONS",
                "QUIT",
            ]
        );
        assert_eq!(
            no_save.activate_selected(),
            Some(FrontEndMenuAction::StartNewGame {
                class: VaultHunterClass::Siren,
            })
        );

        // Wrapping up from NewGame (1) skips disabled Continue (0) and lands on Quit (4).
        no_save.move_selection(-1);
        assert_eq!(no_save.selected_index, 4);
        assert_eq!(no_save.activate_selected(), Some(FrontEndMenuAction::Quit));
        // Wrapping down from Quit (4) skips disabled Continue (0) and lands on NewGame (1).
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

        // Open Select Character and traverse all 6 VaultHunterClass variants.
        with_save.move_selection(2);
        assert_eq!(with_save.selected_index, 2);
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

        // Back from SelectCharacter returns to Main on index 2 (`SELECT CHARACTER`).
        assert_eq!(with_save.back(), Some(FrontEndMenuAction::BackToMain));
        assert_eq!(with_save.page, FrontEndPage::Main);
        assert_eq!(with_save.selected_index, 2);

        // Open Options and toggle FastWarp respawn on and off, then return via Back.
        with_save.move_selection(1);
        assert_eq!(
            with_save.activate_selected(),
            Some(FrontEndMenuAction::OpenOptions)
        );
        assert_eq!(with_save.page, FrontEndPage::Options);
        assert!(!with_save.fast_warp_respawn);
        assert_eq!(with_save.entries()[0], "FAST WARP RESPAWN: OFF");
        assert_eq!(
            with_save.activate_selected(),
            Some(FrontEndMenuAction::ToggleFastWarpRespawn)
        );
        assert!(with_save.fast_warp_respawn);
        assert_eq!(with_save.entries()[0], "FAST WARP RESPAWN: ON");
        assert_eq!(
            with_save.activate_selected(),
            Some(FrontEndMenuAction::ToggleFastWarpRespawn)
        );
        assert!(!with_save.fast_warp_respawn);
        // Selecting BACK row returns to Main on index 3 (`OPTIONS`).
        with_save.move_selection(1);
        assert_eq!(with_save.activate_selected(), Some(FrontEndMenuAction::BackToMain));
        assert_eq!(with_save.page, FrontEndPage::Main);
        assert_eq!(with_save.selected_index, 3);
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
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_deco_pause").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "menu.lobbyMenuDeco._visible").unwrap(),
            AsValue::Bool(true)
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
            AsValue::String(s) => assert!(s.contains(">BORDERLANDS 2<"), "got {s}"),
            other => panic!("expected Main header htmlText, got {other:?}"),
        }
        assert_eq!(
            player.get_variable(handle, "rec_pl_mission").unwrap(),
            AsValue::String("LV 1 Synth Runner".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_name").unwrap(),
            AsValue::String("Maya (Siren)".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_invite_txt").unwrap(),
            AsValue::String("Action Skill: Phaselock".to_string())
        );
        match player
            .get_variable(handle, "menu.inner.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains("[Enter] Select   [Escape] Back"), "got {s}"),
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
        let row_center = |idx: usize| -> (f32, f32) {
            let cx = (0.5 * (FALLBACK_LIST_X0 + FALLBACK_LIST_X1)) / (PAUSE_STAGE_WIDTH as f32);
            let cy = (FALLBACK_LIST_Y0
                + (idx as f32) * FALLBACK_LIST_ROW_PITCH
                + 0.5 * FALLBACK_LIST_ROW_HEIGHT)
                / (PAUSE_STAGE_HEIGHT as f32);
            (cx, cy)
        };
        // Row 0 (`CONTINUE`) is disabled when !has_saved_session.
        let (x0, y0) = row_center(0);
        assert_eq!(driver.front_end_hover_at(x0, y0, &mut fe), None);
        assert_eq!(driver.front_end_click_at(x0, y0, &mut fe), None);
        // Hover & click Row 2 (`SELECT CHARACTER`) -> transitions to SelectCharacter page.
        let (x2, y2) = row_center(2);
        assert_eq!(driver.front_end_hover_at(x2, y2, &mut fe), Some(2));
        assert_eq!(fe.selected_index, 2);
        assert_eq!(
            driver.front_end_click_at(x2, y2, &mut fe),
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
            AsValue::Bool(true)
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
            AsValue::String(s) => assert!(s.contains(">BORDERLANDS 2<"), "got {s}"),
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
        assert_eq!(driver.front_end_click_at(x2, y2, &mut fe), None);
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

        // Enter Select Character and cycle through all 6 classes.
        fe.move_selection(2);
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
                .get_variable(handle, "menu.lobbyMenuDeco.logo._visible")
                .unwrap(),
            AsValue::Bool(false),
            "Front-End mode must hide lobbyMenuDeco.logo containing opaque black Shape 77"
        );
        assert_eq!(
            player.get_variable(handle, "rec_attach_linkage").unwrap(),
            AsValue::String(FRONT_END_VAULT_LOGO_LINKAGE.to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_attach_name").unwrap(),
            AsValue::String(FRONT_END_VAULT_LOGO_INSTANCE.to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_attach_depth").unwrap(),
            AsValue::Number(FRONT_END_VAULT_LOGO_DEPTH)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco.owLogo._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco.owLogo._alpha")
                .unwrap(),
            AsValue::Number(FRONT_END_VAULT_LOGO_ALPHA)
        );

        // Open Select Character and verify all 6 classes update the top-right lobby header & player row.
        fe.move_selection(2);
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
                "top-right lobby header must update to {hdr}"
            );
            assert_eq!(
                player.get_variable(handle, "rec_pl_name").unwrap(),
                AsValue::String(tag.to_string())
            );
            fe.move_selection(1);
        }

        // Confirm Zer0 (index 3) and return to Main: lobby header retains "Zer0 - Assassin".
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
            AsValue::String("Zer0 - Assassin".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pl_name").unwrap(),
            AsValue::String("Zer0 (Assassin)".to_string())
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

        // Verify transparent backdrop clip state on the real SWF.
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco._currentframe")
                .unwrap(),
            AsValue::Number(12.0),
            "lobbyMenuDeco must rest on frame 12 ('off') without Shape 77"
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco.logo._visible")
                .unwrap(),
            AsValue::Bool(false),
            "lobbyMenuDeco.logo (with opaque Shape 77) must stay hidden"
        );
        assert_eq!(
            player
                .get_variable(handle, "menu.lobbyMenuDeco.owLogo._visible")
                .unwrap(),
            AsValue::Bool(true),
            "standalone native 'bl2 logo' instance must be visible"
        );
        let logo_bounds = player
            .get_bounds_in(handle, "menu.lobbyMenuDeco.owLogo", "_root")
            .unwrap()
            .expect("owLogo must report valid stage bounds");
        assert!(
            logo_bounds.width() > 200.0 && logo_bounds.height() > 150.0,
            "expected full Vault logo bounds, got {logo_bounds:?}"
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
            stats.visible_color_pixels > 20_000,
            "expected non-zero visible Vault logo & menu pixels, got {}",
            stats.visible_color_pixels
        );
        assert!(
            stats.transparent_ratio() >= 0.45,
            "expected >= 45% fully transparent (alpha == 0) pixels, got {}.{:02}%",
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
}
