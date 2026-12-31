//! Owner: lane P1-FAST-TRAVEL-STATION-AND-MENU (extended by WG1-MULTIMAP-FAST-TRAVEL-STREAMING).
//! Native Borderlands 2 Scaleform `UI_FastTravelStation.FastTravelStation` movie driver for
//! `ow-host` over embedded Ruffle 0.7.1 (`crate::ui::RuffleMoviePlayer`) using
//! `ow_assets::swf_movie::FastTravelSwfBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built cleanly from direct local observation of
//! `UI_FastTravelStation.FastTravelStation` extracted from `Sanctuary_P.upk`:
//! - Stage: `950x665`, 24 fps, 11 frames. Root frame labels: `"intro"` (2), `"teleport"` (3),
//!   `"registration"` (4), `"outro"` (6).
//! - Root frame 3 (`"teleport"`): places `teleport` (`FastTravelClip`, `_yrotation = 6.0`) and
//!   `sway` (`sway - missions`), plus `ring` (`ring of unification`), and triggers CLIK `tweenFrom`
//!   intro tweens on `teleport.listPanel`, `teleport.locationMissions`, and `teleport.maps`
//!   (`_z = -20000`, `_alpha = 0`). Calling `tweenEnd(true)` on those clips during boot/sync
//!   prevents release builds from freezing mid-tween.
//! - `teleport` (`FastTravelClip`):
//!   - `fastTravelTab` (`EditText`): header (`FAST TRAVEL`).
//!   - `listPanel` (`LocationListPanel` / `ScrollingList`): `header` (`EditText`), 13 visible
//!     rows `sel1..sel13` (`LocationListItemRenderer` with `textField`, `focusIndicator`,
//!     `currentLocationAndWaypoint`), `selectedIndex`, `scrollPosition`, `moreUp`, `moreDown`,
//!     `pcSortButton`, `training`.
//!   - `locationMissions` (`LocationMissions`): `headerText` (`EditText`), `line1..line4`
//!     (`EllipsisTextBox`), `missionIcon1..missionIcon4` (frames `"turnIn"`, `"new"`,
//!     `"inProgress"`, `"inprogressMission"`, `"more"`, `"none"`), `bkgd` (`tweenTo` on resize).
//!   - `maps` (`MapLocations`): `bkgd2` and Pandora map location blob clips (`MapLocationBlob`:
//!     `markAsCurrentLocation`, `markAsCurrentWaypoint`, `selected`, `disabled`) plus
//!     `setSelectedMapLocation(name)` and `setCurrentWaypointLocation(name)`.
//!   - `tooltips.tooltips` (`EditText`): footer tooltip bar (`#A4E8F3`, `SIZE="15"`).
//!   - `pcCloseButton` (`closeButton`): close button.
//!   - AS2 methods: `setLocationData(displayNames, outpostNames, currentIdx, waypointIdx)`,
//!     `cacheLocationMissionData(locationIdx, missionNames, missionTypes)`,
//!     `setSortMode(sortMode, header)`.
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Clip hierarchy, frame labels, `_yrotation = 6.0`, `missionIconNames` indices `0..=5`, and
//!   AS2 method names were observed directly on the installed `UI_FastTravelStation.FastTravelStation`
//!   SWF.
//! - All host presentation/layout calibrations (ring opacity `32`, fallback stage hit rects,
//!   tooltip HTML formatting, alphabetical display ordering, pointer hover/click mapping, and
//!   `tweenEnd(true)` forcing) are **UNVERIFIED** in the running game.
//! - Per `AGENTS.md` rule 1, no game-derived location names, mission prose, or SWF bytes are
//!   embedded in this module; all locations and missions are supplied at runtime via
//!   [`FastTravelMenuState`], and unit tests use clean-room synthetic SWFs only (rule 9).

use std::collections::{BTreeMap, BTreeSet};

use ow_core::DetMap;
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::fast_travel_station::{
    InstalledTravelDestination, MapBiomeKind, MapZoneProfile, is_known_map_zone,
    map_story_order_rank, map_zone_profile_for,
};
use crate::inventory_movie::escape_flash_html;
use crate::inventory_movie::status_tabs::point_in_rect;
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};

/// Clean-room verification record note for this module.
pub const FAST_TRAVEL_MOVIE_RECORD: &str =
    "observed UI_FastTravelStation.FastTravelStation clip hierarchy & FastTravelClip AS2 API; UNVERIFIED in running game";

/// Reference stage width in pixels matching `FastTravelStation.swf` (`950x665`).
pub const FAST_TRAVEL_STAGE_WIDTH: f64 = 950.0;

/// Reference stage height in pixels matching `FastTravelStation.swf` (`950x665`).
pub const FAST_TRAVEL_STAGE_HEIGHT: f64 = 665.0;

/// Maximum pre-warm frames stepped at 24 fps while booting `FastTravelStation.swf`
/// (`UNVERIFIED` host bound).
pub const FAST_TRAVEL_PREWARM_FRAMES: u32 = 32;

/// Default settle frames stepped after boot or state changes before returning to 0-render idle
/// caching (`UNVERIFIED` host choice).
pub const FAST_TRAVEL_SETTLE_FRAMES: u8 = 4;

/// Default Y-axis 3D tilt in degrees (`teleport._yrotation = 6` observed in root frame 3 DoAction;
/// `UNVERIFIED` in the running game).
pub const DEFAULT_FAST_TRAVEL_Y_ROTATION_DEG: f64 = 6.0;

/// Number of visible location rows (`sel1..sel13`) in `LocationListPanel`.
pub const FAST_TRAVEL_VISIBLE_ROWS: usize = 13;

/// Maximum mission lines (`line1..line4`) in `LocationMissions`.
pub const FAST_TRAVEL_MAX_MISSION_LINES: usize = 4;

/// Exact Borderlands 2 `Default__FastTravelStationGFxMovie.LocationsHeader` HTML (`GameOrder`;
/// confirmed from `WillowGame.upk` / `WillowGame.int` and `02_real_fast_travel_menu.png`).
pub const FAST_TRAVEL_LIST_HEADER_GAME_HTML: &str = "<font size=\"26\">LOCATIONS</font>";

/// Exact Borderlands 2 `Default__FastTravelStationGFxMovie.LocationsHeaderAlphabetical` HTML
/// (`Alphabetical`; confirmed from `WillowGame.upk` / `WillowGame.int`).
pub const FAST_TRAVEL_LIST_HEADER_ALPHA_HTML: &str =
    "<font size=\"26\">LOCATIONS</font> <font size=\"16\">(Alphabetical)</font>";

/// Exact Borderlands 2 section-header text color (`5352150 = 0x51AAD6`, light cyan `"Borderlands 2"`
/// / DLC headers; confirmed from `FastTravelStationGFxMovie.UpdateListPanelItemRenderers` and
/// `02_real_fast_travel_menu.png`).
pub const FAST_TRAVEL_SECTION_HEADER_COLOR: u32 = 0x51AAD6;

/// Exact Borderlands 2 destination row text color (`14679039 = 0xDFFBFF`, pale ice-white rows;
/// confirmed from `FastTravelStationGFxMovie.UpdateListPanelItemRenderers` and
/// `02_real_fast_travel_menu.png`).
pub const FAST_TRAVEL_LOCATION_ROW_COLOR: u32 = 0xDFFBFF;

/// Exact Borderlands 2 4th-slot overflow mission teaser (`Default__FastTravelStationGFxMovie.LocationMissionTeaser`).
pub const FAST_TRAVEL_MISSION_TEASER_MORE: &str = "And Much More!";

/// Base campaign section header label observed in `02_real_fast_travel_menu.png`.
pub const FAST_TRAVEL_BASE_GAME_SECTION: &str = "Borderlands 2";

/// Two-space visual indent applied to destination rows beneath campaign/DLC section headers
/// (matching `02_real_fast_travel_menu.png`).
pub const FAST_TRAVEL_LOCATION_INDENT: &str = "  ";

/// All 29 base Pandora `MapLocationBlob` child clip names observed on `teleport.maps` (`Sprite 82`)
/// inside `UI_FastTravelStation.FastTravelStation` (`AGENTS.md` rule 1: game object names allowed).
pub const BASE_PANDORA_MAP_BLOBS: &[&str] = &[
    "Volcano_Boss_A",
    "FinalBossAscent",
    "Interlude",
    "Ash",
    "Caverns",
    "Sanctuary",
    "TundraTrain",
    "TundraExpressSecret",
    "Lynchwood",
    "TundraExpress",
    "CraterLake",
    "IceEast",
    "IceWest",
    "GoshDam",
    "Cliffs",
    "IceCanyon",
    "Cliffs_Boss",
    "SouthpawFactory",
    "HyperionCity",
    "SouthernShelfTown",
    "GlacialIgloo",
    "FyrestoneOneWay",
    "OnFireStone",
    "Grass_A",
    "TheFridge",
    "Outwash",
    "PandoraPark",
    "Grass_B",
    "Grass_C",
];

/// Opacity (`_alpha`) applied to the decorative background `ring` (`UNVERIFIED` host calibration).
const FAST_TRAVEL_RING_ALPHA: f64 = 32.0;

/// Stage-space scale (%) and `(dx, dy)` offset applied to `teleport` on boot so the Pandora map
/// panel clears the 3rd-person profile Vault Hunter on the right (`x ~ 0.895`) matching
/// `02_real_fast_travel_menu.png` (`UNVERIFIED` host layout calibration).
const FAST_TRAVEL_TELEPORT_SCALE_PCT: f64 = 86.0;
const FAST_TRAVEL_TELEPORT_SHIFT_X: f64 = -46.0;
const FAST_TRAVEL_TELEPORT_SHIFT_Y: f64 = 36.0;

/// Universal footer tooltip colour and size (`#A4E8F3` at `SIZE="15"`, matching StatusMenu /
/// Vendor / Pause menus; layout inside `FastTravelStation` remains `UNVERIFIED`).
const TOOLTIP_COLOR: &str = "#A4E8F3";
const TOOLTIP_SIZE: u32 = 15;

/// Fallback `950x665` stage-space hitboxes used only when a synthetic mock SWF has no vector
/// geometry for `getBounds(_root)` (`UNVERIFIED` host layout calibration).
const FALLBACK_LIST_X0: f32 = 60.0;
const FALLBACK_LIST_X1: f32 = 360.0;
const FALLBACK_LIST_Y0: f32 = 135.0;
const FALLBACK_LIST_ROW_PITCH: f32 = 24.0;
const FALLBACK_LIST_ROW_HEIGHT: f32 = 21.0;
const FALLBACK_SORT_RECT: [f32; 4] = [318.0, 96.0, 360.0, 124.0];
const FALLBACK_CLOSE_RECT: [f32; 4] = [855.0, 42.0, 905.0, 82.0];

// ------------------------------------------------------------------------------------------------ state & action types

/// Sorting mode for the Fast Travel location list (`FastTravelClip.SORT_GAME = 0`,
/// `FastTravelClip.SORT_ALPHABETICAL = 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelSortMode {
    GameOrder,
    Alphabetical,
}

impl FastTravelSortMode {
    /// Observed Scaleform constant (`SORT_GAME = 0`, `SORT_ALPHABETICAL = 1`).
    pub const fn swf_code(self) -> f64 {
        match self {
            FastTravelSortMode::GameOrder => 0.0,
            FastTravelSortMode::Alphabetical => 1.0,
        }
    }

    /// Toggles between [`Self::GameOrder`] and [`Self::Alphabetical`].
    pub const fn toggled(self) -> Self {
        match self {
            FastTravelSortMode::GameOrder => FastTravelSortMode::Alphabetical,
            FastTravelSortMode::Alphabetical => FastTravelSortMode::GameOrder,
        }
    }

    /// Concise list-panel sort indicator appended to the list header (`UNVERIFIED` wording).
    pub const fn header_suffix(self) -> &'static str {
        match self {
            FastTravelSortMode::GameOrder => "LOCATIONS",
            FastTravelSortMode::Alphabetical => "LOCATIONS (A-Z)",
        }
    }
}

/// Extended host-side Fast Travel browse/sort ordering covering Story Order, Alphabetical, and
/// Active Missions (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Kept as a companion enum to [`FastTravelSortMode`] so existing callers that match exhaustively
/// on Scaleform's 2-state `SORT_GAME` / `SORT_ALPHABETICAL` enum remain 100% source-compatible.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelBrowseSort {
    /// Campaign progression order (known BL2 maps ordered by progression; synthetic entries keep index order).
    StoryOrder,
    /// Case-insensitive alphabetical order by destination display name.
    Alphabetical,
    /// Destinations with active / turn-in missions first, then story order.
    ActiveMissions,
}

impl FastTravelBrowseSort {
    /// Cycles through `StoryOrder -> Alphabetical -> ActiveMissions -> StoryOrder`.
    pub const fn next(self) -> Self {
        match self {
            FastTravelBrowseSort::StoryOrder => FastTravelBrowseSort::Alphabetical,
            FastTravelBrowseSort::Alphabetical => FastTravelBrowseSort::ActiveMissions,
            FastTravelBrowseSort::ActiveMissions => FastTravelBrowseSort::StoryOrder,
        }
    }

    /// Concise display label for host UI tooltips (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            FastTravelBrowseSort::StoryOrder => "Story Order",
            FastTravelBrowseSort::Alphabetical => "Alphabetical",
            FastTravelBrowseSort::ActiveMissions => "Active Missions",
        }
    }

    /// Concise list-panel header suffix (`UNVERIFIED` host wording).
    pub const fn header_suffix(self) -> &'static str {
        match self {
            FastTravelBrowseSort::StoryOrder => "LOCATIONS (STORY)",
            FastTravelBrowseSort::Alphabetical => "LOCATIONS (A-Z)",
            FastTravelBrowseSort::ActiveMissions => "LOCATIONS (MISSIONS)",
        }
    }

    /// Maps this browse sort mode to the closest Scaleform [`FastTravelSortMode`].
    pub const fn to_swf_sort_mode(self) -> FastTravelSortMode {
        match self {
            FastTravelBrowseSort::StoryOrder | FastTravelBrowseSort::ActiveMissions => {
                FastTravelSortMode::GameOrder
            }
            FastTravelBrowseSort::Alphabetical => FastTravelSortMode::Alphabetical,
        }
    }

    /// Converts a Scaleform [`FastTravelSortMode`] into the corresponding browse sort mode.
    pub const fn from_swf_sort_mode(mode: FastTravelSortMode) -> Self {
        match mode {
            FastTravelSortMode::GameOrder => FastTravelBrowseSort::StoryOrder,
            FastTravelSortMode::Alphabetical => FastTravelBrowseSort::Alphabetical,
        }
    }
}

/// Vertical-slice 4-mode Fast Travel sort order (`StoryOrder`, `SanctuaryFirst`, `Alphabetical`,
/// `DiscoveredFirst`; **UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FastTravelSliceSortMode {
    #[default]
    StoryOrder,
    SanctuaryFirst,
    Alphabetical,
    DiscoveredFirst,
}

impl FastTravelSliceSortMode {
    /// Deterministic 4-state cycle: `StoryOrder -> SanctuaryFirst -> Alphabetical -> DiscoveredFirst -> StoryOrder`.
    pub const fn next(self) -> Self {
        match self {
            FastTravelSliceSortMode::StoryOrder => FastTravelSliceSortMode::SanctuaryFirst,
            FastTravelSliceSortMode::SanctuaryFirst => FastTravelSliceSortMode::Alphabetical,
            FastTravelSliceSortMode::Alphabetical => FastTravelSliceSortMode::DiscoveredFirst,
            FastTravelSliceSortMode::DiscoveredFirst => FastTravelSliceSortMode::StoryOrder,
        }
    }

    /// Concise display label (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            FastTravelSliceSortMode::StoryOrder => "Story Order",
            FastTravelSliceSortMode::SanctuaryFirst => "Sanctuary First",
            FastTravelSliceSortMode::Alphabetical => "Alphabetical",
            FastTravelSliceSortMode::DiscoveredFirst => "Discovered First",
        }
    }

    /// Concise list-panel header suffix (`UNVERIFIED` host wording).
    pub const fn header_suffix(self) -> &'static str {
        match self {
            FastTravelSliceSortMode::StoryOrder => "LOCATIONS (STORY)",
            FastTravelSliceSortMode::SanctuaryFirst => "LOCATIONS (SANCTUARY)",
            FastTravelSliceSortMode::Alphabetical => "LOCATIONS (A-Z)",
            FastTravelSliceSortMode::DiscoveredFirst => "LOCATIONS (DISCOVERED)",
        }
    }

    /// Maps to Scaleform's 2-state [`FastTravelSortMode`].
    pub const fn to_swf_sort_mode(self) -> FastTravelSortMode {
        match self {
            FastTravelSliceSortMode::Alphabetical => FastTravelSortMode::Alphabetical,
            FastTravelSliceSortMode::StoryOrder
            | FastTravelSliceSortMode::SanctuaryFirst
            | FastTravelSliceSortMode::DiscoveredFirst => FastTravelSortMode::GameOrder,
        }
    }
}

/// First-Hour campaign region grouping order `(map_stem, region_label)` (`UNVERIFIED` host list).
pub const FIRST_HOUR_REGION_ORDER: [(&str, &str); 4] = [
    ("Glacial_P", "Windshear Waste"),
    ("SouthernShelf_P", "Southern Shelf"),
    ("Ice_P", "Three Horns - Divide"),
    ("Sanctuary_P", "Sanctuary"),
];

/// Grouped First-Hour Fast Travel region entry carrying discovery state and an optional locked
/// destination hint (`UNVERIFIED` host projection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstHourRegionGroup {
    pub map_stem: String,
    pub region_name: String,
    pub discovered: bool,
    pub is_current: bool,
    pub locked_hint: Option<String>,
    pub station_indices: Vec<usize>,
}

/// Priority indicator for a Fast Travel zone badge (`TurnIn > Available > InProgress > None`;
/// **UNVERIFIED** host projection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FastTravelPriorityBadge {
    /// No active, available, or turn-in missions.
    None,
    /// One or more missions currently in progress.
    InProgress,
    /// One or more newly available (`new`) missions.
    Available,
    /// One or more missions ready to turn in (`turnIn`).
    TurnIn,
}

impl FastTravelPriorityBadge {
    /// Numeric priority rank (`TurnIn = 3 > Available = 2 > InProgress = 1 > None = 0`).
    pub const fn rank(self) -> u8 {
        match self {
            FastTravelPriorityBadge::None => 0,
            FastTravelPriorityBadge::InProgress => 1,
            FastTravelPriorityBadge::Available => 2,
            FastTravelPriorityBadge::TurnIn => 3,
        }
    }

    /// Corresponding `FastTravelClip` icon frame label.
    pub const fn swf_frame_label(self) -> &'static str {
        match self {
            FastTravelPriorityBadge::TurnIn => "turnIn",
            FastTravelPriorityBadge::Available => "new",
            FastTravelPriorityBadge::InProgress => "inProgress",
            FastTravelPriorityBadge::None => "none",
        }
    }

    /// Short uppercase badge tag for plain/HTML formatting (`UNVERIFIED` host wording).
    pub const fn short_tag(self) -> &'static str {
        match self {
            FastTravelPriorityBadge::TurnIn => "TURN IN",
            FastTravelPriorityBadge::Available => "NEW",
            FastTravelPriorityBadge::InProgress => "IN PROGRESS",
            FastTravelPriorityBadge::None => "",
        }
    }

    /// Observed mission-priority tint (`0xRRGGBB`, matching `FastTravelMissionIcon::text_color`).
    pub const fn color_hex(self) -> u32 {
        match self {
            FastTravelPriorityBadge::TurnIn => 0x66FF00,
            FastTravelPriorityBadge::Available => 0x97B8BD,
            FastTravelPriorityBadge::InProgress => 0xD27E02,
            FastTravelPriorityBadge::None => 0xDFFBFF,
        }
    }
}

/// First-Hour zone level range and biome tag metadata (`(map_stem, display_name, min_lv, max_lv, biome_tag)`;
/// **UNVERIFIED** host calibration).
pub const FIRST_HOUR_ZONE_BADGE_SPECS: [(&str, &str, u8, u8, &str); 4] = [
    ("Glacial_P", "Windshear Waste", 1, 3, "Glacier"),
    ("SouthernShelf_P", "Southern Shelf", 3, 7, "Arctic Shelf"),
    ("Ice_P", "Three Horns - Divide", 7, 10, "Tundra"),
    ("Sanctuary_P", "Sanctuary", 8, 12, "Hub City"),
];

/// Zone level-range, biome tag, and mission-count badge for Fast Travel rows (**UNVERIFIED** host
/// projection).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastTravelZoneBadge {
    pub min_level: u8,
    pub max_level: u8,
    pub biome_tag: &'static str,
    pub turn_in_count: usize,
    pub new_mission_count: usize,
    pub in_progress_count: usize,
}

impl FastTravelZoneBadge {
    /// Highest-priority mission badge (`TurnIn > Available > InProgress > None`).
    pub const fn priority(&self) -> FastTravelPriorityBadge {
        if self.turn_in_count > 0 {
            FastTravelPriorityBadge::TurnIn
        } else if self.new_mission_count > 0 {
            FastTravelPriorityBadge::Available
        } else if self.in_progress_count > 0 {
            FastTravelPriorityBadge::InProgress
        } else {
            FastTravelPriorityBadge::None
        }
    }

    /// Total counted missions across turn-in, new, and in-progress buckets.
    pub const fn total_missions(&self) -> usize {
        self.turn_in_count
            .saturating_add(self.new_mission_count)
            .saturating_add(self.in_progress_count)
    }

    /// Compact level-range label (`"Lv 1-3"`, or `"Lv 8"` when `min == max`).
    pub fn level_range_label(&self) -> String {
        if self.min_level == self.max_level {
            format!("Lv {}", self.min_level)
        } else {
            format!("Lv {}-{}", self.min_level, self.max_level)
        }
    }

    /// Plain-text zone badge summary (`UNVERIFIED` host wording).
    pub fn format_plain(&self, zone_name: &str) -> String {
        let mut out = format!("{} {} [{}]", zone_name, self.level_range_label(), self.biome_tag);
        let mut parts: Vec<String> = Vec::new();
        if self.turn_in_count > 0 {
            parts.push(format!("{} turn-in", self.turn_in_count));
        }
        if self.new_mission_count > 0 {
            parts.push(format!("{} new", self.new_mission_count));
        }
        if self.in_progress_count > 0 {
            parts.push(format!("{} in progress", self.in_progress_count));
        }
        if !parts.is_empty() {
            out.push_str(" (");
            out.push_str(&parts.join(", "));
            out.push(')');
        }
        out
    }

    /// Scaleform-safe HTML zone badge summary (`UNVERIFIED` host formatting).
    pub fn format_html(&self, zone_name: &str) -> String {
        let safe_name = escape_flash_html(zone_name);
        let safe_biome = escape_flash_html(self.biome_tag);
        let level = self.level_range_label();
        let priority = self.priority();
        let priority_html = match priority {
            FastTravelPriorityBadge::None => String::new(),
            _ => format!(
                " <font color=\"#{:06X}\">[{}]</font>",
                priority.color_hex(),
                priority.short_tag()
            ),
        };
        format!(
            "<font color=\"#DFFBFF\">{safe_name}</font> <font color=\"#A4E8F3\">{level}</font> <font color=\"#51AAD6\">[{safe_biome}]</font>{priority_html}"
        )
    }
}

fn first_hour_zone_badge_spec(zone_key: &str) -> Option<(u8, u8, &'static str, &'static str)> {
    let norm = normalize_map_key(zone_key);
    let (min_lv, max_lv, biome_tag, display_name) = match norm.as_str() {
        "glacial" | "glacial_p" | "windshearwaste" => (1, 3, "Glacier", "Windshear Waste"),
        "southernshelf" | "southernshelf_p" | "liarsberg" => {
            (3, 7, "Arctic Shelf", "Southern Shelf")
        }
        "ice" | "ice_p" | "threehornsdivide" => (7, 10, "Tundra", "Three Horns - Divide"),
        "sanctuary" | "sanctuary_p" => (8, 12, "Hub City", "Sanctuary"),
        _ => return None,
    };
    Some((min_lv, max_lv, biome_tag, display_name))
}

fn count_mission_priorities<'a, I>(missions: I) -> (usize, usize, usize)
where
    I: IntoIterator<Item = &'a FastTravelMissionEntry>,
{
    let mut turn_in = 0usize;
    let mut new_count = 0usize;
    let mut in_progress = 0usize;
    for m in missions {
        match m.icon {
            FastTravelMissionIcon::TurnIn => turn_in = turn_in.saturating_add(1),
            FastTravelMissionIcon::New => new_count = new_count.saturating_add(1),
            FastTravelMissionIcon::InProgress | FastTravelMissionIcon::InProgressPlot => {
                in_progress = in_progress.saturating_add(1);
            }
            FastTravelMissionIcon::More | FastTravelMissionIcon::None => {}
        }
    }
    (turn_in, new_count, in_progress)
}

/// Relative difficulty tier & badge color comparing a Fast Travel destination's recommended level
/// range against Maya's current level (`UNVERIFIED` host thresholds and palette).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FastTravelDifficultyTier {
    /// Player is well above the zone's max recommended level (`player >= max + 3`).
    Trivial,
    /// Destination sits comfortably around the player's level.
    Normal,
    /// Destination's min recommended level is `2..=3` levels above the player.
    Tough,
    /// Destination's min recommended level is `4+` levels above the player.
    Skull,
}

impl FastTravelDifficultyTier {
    /// Human-readable difficulty label (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            FastTravelDifficultyTier::Trivial => "Trivial",
            FastTravelDifficultyTier::Normal => "Normal",
            FastTravelDifficultyTier::Tough => "Tough",
            FastTravelDifficultyTier::Skull => "Skull",
        }
    }

    /// Uppercase compact badge tag (`UNVERIFIED` host wording).
    pub const fn short_tag(self) -> &'static str {
        match self {
            FastTravelDifficultyTier::Trivial => "TRIVIAL",
            FastTravelDifficultyTier::Normal => "NORMAL",
            FastTravelDifficultyTier::Tough => "TOUGH",
            FastTravelDifficultyTier::Skull => "SKULL",
        }
    }

    /// Distinct presentation tint (`0xRRGGBB`; `UNVERIFIED` host palette).
    pub const fn color_hex(self) -> u32 {
        match self {
            FastTravelDifficultyTier::Trivial => 0x8FA3B0,
            FastTravelDifficultyTier::Normal => 0xE6F2FA,
            FastTravelDifficultyTier::Tough => 0xFF9F1C,
            FastTravelDifficultyTier::Skull => 0xFF3333,
        }
    }

    /// Normalized linear-range RGBA color (`[0.0, 1.0]`; `UNVERIFIED` host palette).
    pub const fn color_rgba_f32(self) -> [f32; 4] {
        let hex = self.color_hex();
        [
            ((hex >> 16) & 0xFF) as f32 / 255.0,
            ((hex >> 8) & 0xFF) as f32 / 255.0,
            (hex & 0xFF) as f32 / 255.0,
            1.0,
        ]
    }

    /// Classifies a destination level range (`min_level..=max_level`) relative to `player_level`
    /// using saturating arithmetic (`UNVERIFIED` host thresholds).
    pub const fn from_level_range(player_level: u8, min_level: u8, max_level: u8) -> Self {
        let p = if player_level == 0 { 1 } else { player_level };
        let lo = if min_level <= max_level {
            min_level
        } else {
            max_level
        };
        let hi = if min_level <= max_level {
            max_level
        } else {
            min_level
        };
        let lo = if lo == 0 { 1 } else { lo };
        let hi = if hi == 0 { 1 } else { hi };

        if lo.saturating_sub(p) >= 4 {
            FastTravelDifficultyTier::Skull
        } else if lo.saturating_sub(p) >= 2 {
            FastTravelDifficultyTier::Tough
        } else if p.saturating_sub(hi) >= 3 {
            FastTravelDifficultyTier::Trivial
        } else {
            FastTravelDifficultyTier::Normal
        }
    }

    /// Evaluates the difficulty tier for a zone key relative to Maya's level (`UNVERIFIED`).
    pub fn for_zone_key(zone_key: &str, player_level: u8) -> Self {
        let badge = fast_travel_zone_badge_for_key(zone_key, &[]);
        Self::from_level_range(player_level, badge.min_level, badge.max_level)
    }

    /// Evaluates the difficulty tier for a [`FastTravelLocationEntry`] relative to Maya's level
    /// (`UNVERIFIED`).
    pub fn for_location(loc: &FastTravelLocationEntry, player_level: u8) -> Self {
        let badge = fast_travel_zone_badge_for_location(loc);
        Self::from_level_range(player_level, badge.min_level, badge.max_level)
    }

    /// Evaluates the difficulty tier for a [`FastTravelStationMeta`] relative to Maya's level
    /// (`UNVERIFIED`).
    pub fn for_station(station: &FastTravelStationMeta, player_level: u8) -> Self {
        Self::for_location(&station.entry, player_level)
    }
}

/// Level-recommendation badge computed relative to Maya's current level (`UNVERIFIED` host
/// projection).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastTravelLevelBadge {
    pub tier: FastTravelDifficultyTier,
    pub min_level: u8,
    pub max_level: u8,
    pub player_level: u8,
    pub color_hex: u32,
    pub tag: &'static str,
}

impl FastTravelLevelBadge {
    /// Compact plain-text badge (`"Lv 7-10 [TOUGH]"`).
    pub fn format_plain(&self) -> String {
        if self.min_level == self.max_level {
            format!("Lv {} [{}]", self.min_level, self.tag)
        } else {
            format!("Lv {}-{} [{}]", self.min_level, self.max_level, self.tag)
        }
    }

    /// Scaleform-safe HTML badge carrying the difficulty tier color (`UNVERIFIED`).
    pub fn format_html(&self) -> String {
        format!(
            "<font color=\"#{:06X}\">{}</font>",
            self.color_hex,
            escape_flash_html(&self.format_plain())
        )
    }
}

/// Computes a [`FastTravelLevelBadge`] for `loc` relative to `player_level` (`UNVERIFIED`).
pub fn fast_travel_level_badge_for_location(
    loc: &FastTravelLocationEntry,
    player_level: u8,
) -> FastTravelLevelBadge {
    let zone = fast_travel_zone_badge_for_location(loc);
    let safe_player = player_level.max(1);
    let tier = FastTravelDifficultyTier::from_level_range(
        safe_player,
        zone.min_level,
        zone.max_level,
    );
    FastTravelLevelBadge {
        tier,
        min_level: zone.min_level,
        max_level: zone.max_level,
        player_level: safe_player,
        color_hex: tier.color_hex(),
        tag: tier.short_tag(),
    }
}

/// Returns `true` if `station` belongs to the First-Hour vertical-slice region set
/// (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`; `UNVERIFIED`).
pub fn is_first_hour_station(station: &FastTravelStationMeta) -> bool {
    first_hour_zone_badge_spec(&station.entry.outpost_name).is_some()
        || first_hour_zone_badge_spec(&station.entry.id).is_some()
        || first_hour_zone_badge_spec(&station.entry.display_name).is_some()
}

/// Filters and searches First-Hour stations (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
/// `Sanctuary_P`) by case-insensitive substring across display name, outpost stem, station id,
/// category, region name, and biome tag, returning indices in deterministic story order
/// (`UNVERIFIED`).
pub fn filter_first_hour_stations(
    stations: &[FastTravelStationMeta],
    query: &str,
    include_locked: bool,
) -> Vec<usize> {
    let needle = query.trim().to_ascii_lowercase();
    let mut matched: Vec<usize> = stations
        .iter()
        .enumerate()
        .filter_map(|(idx, st)| {
            if !is_first_hour_station(st) {
                return None;
            }
            if !include_locked && st.destination_status() == FastTravelDestinationStatus::Locked {
                return None;
            }
            if needle.is_empty() {
                return Some(idx);
            }
            let spec_info = first_hour_zone_badge_spec(&st.entry.outpost_name)
                .or_else(|| first_hour_zone_badge_spec(&st.entry.id))
                .or_else(|| first_hour_zone_badge_spec(&st.entry.display_name));
            let matches_spec = spec_info.is_some_and(|(_, _, biome, region_name)| {
                biome.to_ascii_lowercase().contains(&needle)
                    || region_name.to_ascii_lowercase().contains(&needle)
            });
            let matches_entry = st.entry.display_name.to_ascii_lowercase().contains(&needle)
                || st.entry.outpost_name.to_ascii_lowercase().contains(&needle)
                || st.entry.id.to_ascii_lowercase().contains(&needle)
                || st.entry.category.to_ascii_lowercase().contains(&needle)
                || st.entry.biome().label().to_ascii_lowercase().contains(&needle);
            (matches_spec || matches_entry).then_some(idx)
        })
        .collect();

    matched.sort_by(|&a, &b| {
        let (Some(sa), Some(sb)) = (stations.get(a), stations.get(b)) else {
            return a.cmp(&b);
        };
        let la = &sa.entry;
        let lb = &sb.entry;
        la.story_order_rank()
            .cmp(&lb.story_order_rank())
            .then_with(|| {
                la.display_name
                    .to_ascii_lowercase()
                    .cmp(&lb.display_name.to_ascii_lowercase())
            })
            .then_with(|| a.cmp(&b))
    });
    matched
}

/// Guard evaluation result returned by [`guard_station_travel`] preventing redundant self-travel
/// and surfacing a clean status tag (`UNVERIFIED` host wording).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelGuardDecision {
    pub allowed: bool,
    pub status: FastTravelDestinationStatus,
    pub refusal: Option<FastTravelTravelRefusal>,
    pub status_tag: &'static str,
    pub status_message: String,
}

fn station_matches_map_hint(station: &FastTravelStationMeta, map_hint: &str) -> bool {
    let hint_key = normalize_map_key(map_hint);
    if hint_key.is_empty() {
        return false;
    }
    normalize_map_key(&station.entry.outpost_name) == hint_key
        || normalize_map_key(&station.entry.id) == hint_key
        || normalize_map_key(&station.entry.display_name) == hint_key
}

/// Evaluates whether traveling to `station` should proceed, blocking redundant self-travel
/// (matching either `station.entry.is_current` or `current_map_hint`), one-way outbound stations,
/// and undiscovered stations with clean status tags (`UNVERIFIED`).
pub fn guard_station_travel(
    station: &FastTravelStationMeta,
    current_map_hint: Option<&str>,
) -> FastTravelGuardDecision {
    let is_same_map = station.entry.is_current
        || current_map_hint.is_some_and(|hint| station_matches_map_hint(station, hint));
    if is_same_map {
        return FastTravelGuardDecision {
            allowed: false,
            status: FastTravelDestinationStatus::CurrentLocation,
            refusal: Some(FastTravelTravelRefusal::CurrentLocation),
            status_tag: FastTravelDestinationStatus::CurrentLocation.badge_tag(),
            status_message: format!(
                "Already at {} — self-travel disabled.",
                station.entry.display_name
            ),
        };
    }
    if station.send_only {
        return FastTravelGuardDecision {
            allowed: false,
            status: FastTravelDestinationStatus::Locked,
            refusal: Some(FastTravelTravelRefusal::SendOnly),
            status_tag: "ONE-WAY ONLY",
            status_message: format_locked_destination_hint(station),
        };
    }
    if !station.discovered {
        return FastTravelGuardDecision {
            allowed: false,
            status: FastTravelDestinationStatus::Locked,
            refusal: Some(FastTravelTravelRefusal::Locked),
            status_tag: FastTravelDestinationStatus::Locked.badge_tag(),
            status_message: format_locked_destination_hint(station),
        };
    }
    FastTravelGuardDecision {
        allowed: true,
        status: FastTravelDestinationStatus::Discovered,
        refusal: None,
        status_tag: "READY TO TRAVEL",
        status_message: format!("Ready to travel to {}.", station.entry.display_name),
    }
}

/// Bounds-safe indexed variant of [`guard_station_travel`] returning a clean `"LOCKED"` refusal
/// if `index` is out of range (`UNVERIFIED`).
pub fn guard_station_travel_by_index(
    stations: &[FastTravelStationMeta],
    index: usize,
    current_map_hint: Option<&str>,
) -> FastTravelGuardDecision {
    let Some(station) = stations.get(index) else {
        return FastTravelGuardDecision {
            allowed: false,
            status: FastTravelDestinationStatus::Locked,
            refusal: Some(FastTravelTravelRefusal::Locked),
            status_tag: FastTravelDestinationStatus::Locked.badge_tag(),
            status_message: "Destination unavailable.".to_string(),
        };
    };
    guard_station_travel(station, current_map_hint)
}

/// Builds a [`FastTravelZoneBadge`] for `zone_key` and `missions`, using the First-Hour badge
/// table when matched and falling back to [`map_zone_profile_for`] otherwise (`UNVERIFIED`).
pub fn fast_travel_zone_badge_for_key(
    zone_key: &str,
    missions: &[FastTravelMissionEntry],
) -> FastTravelZoneBadge {
    let (min_level, max_level, biome_tag) = match first_hour_zone_badge_spec(zone_key) {
        Some((min_lv, max_lv, biome, _)) => (min_lv, max_lv, biome),
        None => {
            let profile = map_zone_profile_for(zone_key);
            let lv = u8::try_from(profile.recommended_level).unwrap_or(u8::MAX);
            (lv, lv, profile.biome.label())
        }
    };
    let (turn_in_count, new_mission_count, in_progress_count) =
        count_mission_priorities(missions.iter());
    FastTravelZoneBadge {
        min_level,
        max_level,
        biome_tag,
        turn_in_count,
        new_mission_count,
        in_progress_count,
    }
}

/// Builds a [`FastTravelZoneBadge`] for a [`FastTravelLocationEntry`] (`UNVERIFIED`).
pub fn fast_travel_zone_badge_for_location(loc: &FastTravelLocationEntry) -> FastTravelZoneBadge {
    let key = if first_hour_zone_badge_spec(&loc.outpost_name).is_some() {
        loc.outpost_name.as_str()
    } else if first_hour_zone_badge_spec(&loc.id).is_some() {
        loc.id.as_str()
    } else if first_hour_zone_badge_spec(&loc.display_name).is_some() {
        loc.display_name.as_str()
    } else if !loc.outpost_name.trim().is_empty() {
        loc.outpost_name.as_str()
    } else {
        loc.id.as_str()
    };
    fast_travel_zone_badge_for_key(key, &loc.missions)
}

/// Builds an aggregated [`FastTravelZoneBadge`] across all stations in a
/// [`FirstHourRegionGroup`] (`UNVERIFIED`).
pub fn fast_travel_zone_badge_for_region(
    region: &FirstHourRegionGroup,
    stations: &[FastTravelStationMeta],
) -> FastTravelZoneBadge {
    let (min_level, max_level, biome_tag) = match first_hour_zone_badge_spec(&region.map_stem) {
        Some((min_lv, max_lv, biome, _)) => (min_lv, max_lv, biome),
        None => {
            let profile = map_zone_profile_for(&region.map_stem);
            let lv = u8::try_from(profile.recommended_level).unwrap_or(u8::MAX);
            (lv, lv, profile.biome.label())
        }
    };
    let mut turn_in_count = 0usize;
    let mut new_mission_count = 0usize;
    let mut in_progress_count = 0usize;
    for &idx in &region.station_indices {
        if let Some(st) = stations.get(idx) {
            let (t, n, p) = count_mission_priorities(st.entry.missions.iter());
            turn_in_count = turn_in_count.saturating_add(t);
            new_mission_count = new_mission_count.saturating_add(n);
            in_progress_count = in_progress_count.saturating_add(p);
        }
    }
    FastTravelZoneBadge {
        min_level,
        max_level,
        biome_tag,
        turn_in_count,
        new_mission_count,
        in_progress_count,
    }
}

/// Formats a concise deterministic hint explaining why a Fast Travel station is locked or
/// unavailable (`UNVERIFIED` host wording).
pub fn format_locked_destination_hint(station: &FastTravelStationMeta) -> String {
    if station.send_only {
        format!(
            "{} is a one-way outbound station and cannot receive Fast Travel.",
            station.entry.display_name
        )
    } else if !station.discovered {
        format!(
            "Undiscovered — activate the Fast Travel station in {} to unlock.",
            station.entry.display_name
        )
    } else if station.entry.is_current {
        format!("Current location: {}.", station.entry.display_name)
    } else {
        format!("Ready to travel to {}.", station.entry.display_name)
    }
}

/// Groups `stations` into the four First-Hour regions (`Windshear Waste`, `Southern Shelf`,
/// `Three Horns - Divide`, `Sanctuary`), preserving the `Glacial_P` wake-up discovery guard
/// (`discovered == false` and populated `locked_hint` until explicitly discovered; `UNVERIFIED`).
pub fn group_first_hour_regions(stations: &[FastTravelStationMeta]) -> Vec<FirstHourRegionGroup> {
    let mut groups = Vec::with_capacity(FIRST_HOUR_REGION_ORDER.len());
    for (map_stem, region_name) in FIRST_HOUR_REGION_ORDER {
        let stem_key = normalize_map_key(map_stem);
        let mut station_indices = Vec::new();
        let mut discovered = false;
        let mut is_current = false;
        let mut locked_hint = None;

        for (idx, st) in stations.iter().enumerate() {
            let outpost_key = normalize_map_key(&st.entry.outpost_name);
            let id_key = normalize_map_key(&st.entry.id);
            let matches_region = outpost_key == stem_key
                || (map_stem == "Glacial_P" && id_key == "windshearwaste")
                || (map_stem == "SouthernShelf_P" && id_key == "southernshelf")
                || (map_stem == "Ice_P" && id_key == "threehornsdivide")
                || (map_stem == "Sanctuary_P" && id_key == "sanctuary");
            if matches_region {
                station_indices.push(idx);
                if st.discovered && !st.send_only {
                    discovered = true;
                }
                if st.entry.is_current {
                    is_current = true;
                }
                if locked_hint.is_none() && (!st.discovered || st.send_only) {
                    locked_hint = Some(format_locked_destination_hint(st));
                }
            }
        }

        if !discovered && locked_hint.is_none() {
            locked_hint = Some(format!(
                "Undiscovered — activate the Fast Travel station in {region_name} to unlock."
            ));
        }
        if discovered {
            locked_hint = None;
        }

        groups.push(FirstHourRegionGroup {
            map_stem: map_stem.to_string(),
            region_name: region_name.to_string(),
            discovered,
            is_current,
            locked_hint,
            station_indices,
        });
    }
    groups
}

/// Summary of the 4-map First-Hour Fast Travel network (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
/// `Sanctuary_P`), exposing unlocked station counts and the active-mission destination highlight
/// (`UNVERIFIED` host summary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstHourFastTravelNetworkSummary {
    pub unlocked_count: usize,
    pub total_count: usize,
    pub current_region: Option<String>,
    pub active_mission_destination: Option<String>,
    pub active_mission_is_turn_in: bool,
}

impl FirstHourFastTravelNetworkSummary {
    /// Finite clamped unlock fraction in `0.0..=1.0` (returns `0.0` when `total_count == 0`).
    pub fn ratio_01(&self) -> f64 {
        if self.total_count == 0 {
            return 0.0;
        }
        let raw = (self.unlocked_count.min(self.total_count) as f64) / (self.total_count as f64);
        if raw.is_finite() {
            raw.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Concise plain-text header badge (`"STATIONS 2/4 | TRACKED: Sanctuary"`; `UNVERIFIED`).
    pub fn format_header_badge(&self) -> String {
        let mut out = format!("STATIONS {}/{}", self.unlocked_count, self.total_count);
        if let Some(dest) = self.active_mission_destination.as_deref() {
            let tag = if self.active_mission_is_turn_in {
                "TURN IN"
            } else {
                "TRACKED"
            };
            out.push_str(&format!(" | {tag}: {dest}"));
        }
        out
    }

    /// Escaped Flash `$WillowBody` HTML header badge (`UNVERIFIED`).
    pub fn format_header_badge_html(&self) -> String {
        let count_html = format!(
            "<font color=\"#51AAD6\">{}</font>",
            escape_flash_html(&format!("STATIONS {}/{}", self.unlocked_count, self.total_count))
        );
        let dest_html = match self.active_mission_destination.as_deref() {
            Some(dest) => {
                let (tag, color) = if self.active_mission_is_turn_in {
                    ("TURN IN", "#66FF00")
                } else {
                    ("TRACKED", "#FFD100")
                };
                format!(
                    "  <font color=\"{color}\">{}</font>",
                    escape_flash_html(&format!("[{tag}: {dest}]"))
                )
            }
            None => String::new(),
        };
        format!("<font face=\"$WillowBody\" size=\"14\">{count_html}{dest_html}</font>")
    }
}

/// Computes a [`FirstHourFastTravelNetworkSummary`] across `Glacial_P`, `SouthernShelf_P`,
/// `Ice_P`, and `Sanctuary_P` (`UNVERIFIED`).
pub fn summarize_first_hour_fast_travel(
    stations: &[FastTravelStationMeta],
) -> FirstHourFastTravelNetworkSummary {
    let groups = group_first_hour_regions(stations);
    let total_count = groups.len();
    let unlocked_count = groups.iter().filter(|g| g.discovered).count();
    let current_region = groups
        .iter()
        .find(|g| g.is_current)
        .map(|g| g.region_name.clone());

    let mut active_mission_destination: Option<String> = None;
    let mut active_mission_is_turn_in = false;
    let mut fallback_mission_dest: Option<(String, bool)> = None;

    for st in stations {
        if !is_first_hour_station(st) || st.send_only || !st.discovered {
            continue;
        }
        if let Some(badge) = resolve_destination_mission_badge(&st.entry) {
            let is_turn_in = badge.icon == FastTravelMissionIcon::TurnIn;
            if badge.is_tracked_waypoint {
                if active_mission_destination.is_none() || (is_turn_in && !active_mission_is_turn_in) {
                    active_mission_destination = Some(st.entry.display_name.clone());
                    active_mission_is_turn_in = is_turn_in;
                }
            } else if fallback_mission_dest.is_none()
                || (is_turn_in && !fallback_mission_dest.as_ref().is_some_and(|(_, t)| *t))
            {
                fallback_mission_dest = Some((st.entry.display_name.clone(), is_turn_in));
            }
        }
    }

    if active_mission_destination.is_none()
        && let Some((dest, is_turn_in)) = fallback_mission_dest
    {
        active_mission_destination = Some(dest);
        active_mission_is_turn_in = is_turn_in;
    }

    FirstHourFastTravelNetworkSummary {
        unlocked_count,
        total_count,
        current_region,
        active_mission_destination,
        active_mission_is_turn_in,
    }
}

/// Additive Fast Travel row label clearly distinguishing Main Story destination highlights,
/// Turn-In Ready badges, Optional mission badges, and Locked/Current status (`UNVERIFIED`).
pub fn format_first_hour_station_row_badge(
    loc: &FastTravelLocationEntry,
    status: FastTravelDestinationStatus,
    is_story_destination: bool,
) -> String {
    let mut out = format_fast_travel_location_badge_label(loc, status);
    if status != FastTravelDestinationStatus::Locked && is_story_destination {
        out.push_str(" [STORY]");
    }
    out
}

/// Core vertical-slice maps `(map_stem, station_id, display_name)` covered seamlessly by the
/// Fast Travel UI (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`; **UNVERIFIED** host list).
pub const VERTICAL_SLICE_MAPS: [(&str, &str, &str); 4] = [
    ("Glacial_P", "WindshearWaste", "Windshear Waste"),
    ("SouthernShelf_P", "SouthernShelf", "Liar's Berg"),
    ("Ice_P", "ThreeHornsDivide", "Three Horns - Divide"),
    ("Sanctuary_P", "Sanctuary", "Sanctuary"),
];

/// Default Fast Travel warp countdown duration in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_WARP_COUNTDOWN_SECONDS: f32 = 3.0;

/// Maximum clamped Fast Travel warp countdown duration in seconds (`UNVERIFIED` host bound).
pub const MAX_WARP_COUNTDOWN_SECONDS: f32 = 30.0;

/// Opacity (`_alpha`) applied to locked / undiscovered Fast Travel rows (`UNVERIFIED` host polish).
const FAST_TRAVEL_LOCKED_ROW_ALPHA: f64 = 48.0;

/// Visual & selection status badge for a Fast Travel destination (`UNVERIFIED` host projection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FastTravelDestinationStatus {
    /// Player is already standing at this map (disabled from self-travel; `"CURRENT LOCATION"` tag).
    CurrentLocation,
    /// Station is discovered and travelable (selectable for warp).
    Discovered,
    /// Station is undiscovered or outbound-only (badged `"LOCKED"` & non-selectable).
    Locked,
}

impl FastTravelDestinationStatus {
    /// True only when this destination can be departed to ([`Self::Discovered`]).
    pub const fn is_travel_selectable(self) -> bool {
        matches!(self, FastTravelDestinationStatus::Discovered)
    }

    /// True when departing to this destination is blocked (`CurrentLocation` or `Locked`).
    pub const fn is_disabled(self) -> bool {
        !self.is_travel_selectable()
    }

    /// Uppercase badge text for tooltips and overlays (`UNVERIFIED` host wording).
    pub const fn badge_tag(self) -> &'static str {
        match self {
            FastTravelDestinationStatus::CurrentLocation => "CURRENT LOCATION",
            FastTravelDestinationStatus::Discovered => "DISCOVERED",
            FastTravelDestinationStatus::Locked => "LOCKED",
        }
    }

    /// Compact suffix appended to formatted location row labels (`UNVERIFIED` host wording).
    pub const fn row_suffix(self) -> &'static str {
        match self {
            FastTravelDestinationStatus::CurrentLocation => " [CURRENT LOCATION]",
            FastTravelDestinationStatus::Discovered => "",
            FastTravelDestinationStatus::Locked => " [LOCKED]",
        }
    }

    /// Presentation tint (`0xRRGGBB`; `UNVERIFIED` host palette).
    pub const fn color_hex(self) -> u32 {
        match self {
            FastTravelDestinationStatus::CurrentLocation => 0xFFD100,
            FastTravelDestinationStatus::Discovered => 0xE6F2FA,
            FastTravelDestinationStatus::Locked => 0x788896,
        }
    }

    /// Scaleform row `_alpha` percent (`48.0` dimmed for locked entries, `100.0` otherwise; `UNVERIFIED`).
    pub const fn row_alpha(self) -> f64 {
        match self {
            FastTravelDestinationStatus::Locked => FAST_TRAVEL_LOCKED_ROW_ALPHA,
            FastTravelDestinationStatus::CurrentLocation
            | FastTravelDestinationStatus::Discovered => 100.0,
        }
    }
}

/// Refusal reason returned when attempting to Fast Travel to a non-selectable destination
/// (`UNVERIFIED` host guard).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FastTravelTravelRefusal {
    /// Player is already standing at this destination (`"CURRENT LOCATION"`).
    CurrentLocation,
    /// Destination has not been discovered yet.
    Locked,
    /// Station is one-way outbound-only and cannot receive warps.
    SendOnly,
}

/// Priority mission-objective badge rendered beside a Fast Travel destination row (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastTravelMissionBadge {
    /// Highest-priority Scaleform mission icon (`TurnIn` > `InProgressPlot` > `InProgress` > `New` > `More`).
    pub icon: FastTravelMissionIcon,
    /// True when this destination holds the player's currently tracked mission waypoint.
    pub is_tracked_waypoint: bool,
    /// Number of missions listed at this destination.
    pub mission_count: usize,
    /// Compact indicator tag (`"[TRACKED]"`, `"[TRACKED - TURN IN]"`, `"[TURN IN]"`, `"[MISSION]"`, etc.).
    pub indicator_tag: &'static str,
    /// RGB highlight color (`0xRRGGBB`).
    pub color_hex: u32,
}

/// Campaign progression chapter grouping bucket for Fast Travel stations (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FastTravelChapter {
    /// Opening glacier & Southern Shelf arc (`Glacial_P`, `SouthernShelf_P`, `Cove_P`).
    PrologueFrozenFrontier,
    /// Three Horns & Sanctuary hub arc (`Ice_P`, `Sanctuary_P`, `IceCanyon_P`, `Frost_P`).
    SanctuaryAndThreeHorns,
    /// Mid-game Pandora campaign zones (`Dam_P`, `TundraExpress_P`, `Interlude_P`, `Fridge_P`, etc.).
    MidPandoraCampaign,
    /// Late-game Hyperion push zones (`Grass_P`, `HyperionCity_P`, `Fyrestone_P`, etc.).
    LateHyperionPush,
    /// DLC, arena, or unrecognized synthetic zones.
    OtherAndDlc,
}

impl FastTravelChapter {
    /// Uppercase chapter header label (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            FastTravelChapter::PrologueFrozenFrontier => "CHAPTER I: FROZEN FRONTIER",
            FastTravelChapter::SanctuaryAndThreeHorns => "CHAPTER II: SANCTUARY & THREE HORNS",
            FastTravelChapter::MidPandoraCampaign => "CHAPTER III: PANDORA FRONTIER",
            FastTravelChapter::LateHyperionPush => "CHAPTER IV: HYPERION PUSH",
            FastTravelChapter::OtherAndDlc => "OTHER / EXPANSIONS",
        }
    }

    /// Maps a [`map_story_order_rank`] value into a deterministic campaign chapter bucket (`UNVERIFIED`).
    pub const fn from_story_rank(rank: u16) -> Self {
        match rank {
            1..=35 => FastTravelChapter::PrologueFrozenFrontier,
            36..=75 => FastTravelChapter::SanctuaryAndThreeHorns,
            76..=145 => FastTravelChapter::MidPandoraCampaign,
            146..=65534 => FastTravelChapter::LateHyperionPush,
            _ => FastTravelChapter::OtherAndDlc,
        }
    }
}

/// One deterministic chapter group of Fast Travel location indices (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelChapterGroup {
    pub chapter: FastTravelChapter,
    pub label: &'static str,
    pub location_indices: Vec<usize>,
}

/// Station discovery and send-only metadata wrapping [`FastTravelLocationEntry`] without changing
/// its public fields (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelStationMeta {
    pub entry: FastTravelLocationEntry,
    pub discovered: bool,
    /// True for one-way outbound-only stations (cannot be selected as a warp destination).
    pub send_only: bool,
    /// Monotonic discovery sequence for deterministic [`FastTravelSliceSortMode::DiscoveredFirst`] ordering.
    pub discovery_order: u32,
}

impl FastTravelStationMeta {
    pub fn new(entry: FastTravelLocationEntry) -> Self {
        Self {
            entry,
            discovered: true,
            send_only: false,
            discovery_order: 0,
        }
    }

    pub fn with_discovered(mut self, discovered: bool) -> Self {
        self.discovered = discovered;
        self
    }

    pub fn with_send_only(mut self, send_only: bool) -> Self {
        self.send_only = send_only;
        self
    }

    pub fn with_discovery_order(mut self, order: u32) -> Self {
        self.discovery_order = order;
        self
    }

    /// True when this station should appear in the destination list (`discovered && !send_only`).
    pub const fn is_travelable_destination(&self) -> bool {
        self.discovered && !self.send_only
    }

    /// Resolves this station's [`FastTravelDestinationStatus`] badge (`CurrentLocation`,
    /// `Discovered`, or `Locked`; `UNVERIFIED`).
    pub const fn destination_status(&self) -> FastTravelDestinationStatus {
        self.entry.destination_status(self.discovered, self.send_only)
    }

    /// Validates whether the player can depart to this station, refusing `CurrentLocation`,
    /// `SendOnly`, and undiscovered `Locked` stations (`UNVERIFIED`).
    pub const fn can_travel_to(&self) -> Result<(), FastTravelTravelRefusal> {
        if self.entry.is_current {
            Err(FastTravelTravelRefusal::CurrentLocation)
        } else if self.send_only {
            Err(FastTravelTravelRefusal::SendOnly)
        } else if !self.discovered {
            Err(FastTravelTravelRefusal::Locked)
        } else {
            Ok(())
        }
    }

    /// True when this station represents Sanctuary (`Sanctuary_P` / `"Sanctuary"`).
    pub fn is_sanctuary(&self) -> bool {
        is_sanctuary_destination(&self.entry)
    }

    /// Builds a [`FastTravelStationMeta`] from a runtime cooked [`InstalledTravelDestination`].
    pub fn from_installed_destination(
        dest: &InstalledTravelDestination,
        discovered: bool,
        send_only: bool,
        discovery_order: u32,
    ) -> Self {
        Self {
            entry: FastTravelLocationEntry::from_installed_destination(dest),
            discovered,
            send_only,
            discovery_order,
        }
    }
}

/// Phase of the Fast Travel warp-countdown / cancel UI banner (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub enum FastTravelWarpBannerPhase {
    Idle,
    CountingDown {
        target_id: String,
        target_display_name: String,
        target_outpost: String,
        remaining_seconds: f32,
        total_seconds: f32,
    },
    ReadyToWarp {
        target_id: String,
        target_display_name: String,
        target_outpost: String,
    },
    Cancelled {
        target_display_name: String,
    },
}

/// Explicit Fast Travel warp-countdown & cancel UI banner state machine, strictly safe against
/// `NaN`, `±Inf`, and negative `dt` inputs (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct FastTravelWarpBannerState {
    pub phase: FastTravelWarpBannerPhase,
}

impl Default for FastTravelWarpBannerState {
    fn default() -> Self {
        Self::idle()
    }
}

impl FastTravelWarpBannerState {
    pub const fn idle() -> Self {
        Self {
            phase: FastTravelWarpBannerPhase::Idle,
        }
    }

    /// Begins a warp countdown to the given destination, sanitizing non-finite or `<= 0` durations.
    pub fn begin(
        target_id: impl Into<String>,
        target_display_name: impl Into<String>,
        target_outpost: impl Into<String>,
        duration_seconds: f32,
    ) -> Self {
        let total = if duration_seconds.is_finite() && duration_seconds > 0.0 {
            duration_seconds.clamp(0.1, MAX_WARP_COUNTDOWN_SECONDS)
        } else {
            DEFAULT_WARP_COUNTDOWN_SECONDS
        };
        Self {
            phase: FastTravelWarpBannerPhase::CountingDown {
                target_id: target_id.into(),
                target_display_name: target_display_name.into(),
                target_outpost: target_outpost.into(),
                remaining_seconds: total,
                total_seconds: total,
            },
        }
    }

    /// Begins a warp countdown from a [`FastTravelLocationEntry`], returning `None` if the player
    /// is already standing in that map.
    pub fn begin_from_location(loc: &FastTravelLocationEntry, duration_seconds: f32) -> Option<Self> {
        if loc.is_current {
            return None;
        }
        Some(Self::begin(
            loc.id.clone(),
            loc.display_name.clone(),
            loc.outpost_name.clone(),
            duration_seconds,
        ))
    }

    /// Advances the warp countdown by `dt_seconds`. Ignores `NaN`, `±Inf`, and `dt <= 0.0`.
    /// Returns `true` on the tick that transitions from `CountingDown` into `ReadyToWarp`.
    pub fn tick(&mut self, dt_seconds: f32) -> bool {
        if !dt_seconds.is_finite() || dt_seconds <= 0.0 {
            return false;
        }
        let next_ready = match &mut self.phase {
            FastTravelWarpBannerPhase::CountingDown {
                target_id,
                target_display_name,
                target_outpost,
                remaining_seconds,
                ..
            } => {
                let next = (*remaining_seconds - dt_seconds).max(0.0);
                *remaining_seconds = next;
                if next <= 0.0 {
                    Some((
                        target_id.clone(),
                        target_display_name.clone(),
                        target_outpost.clone(),
                    ))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((target_id, target_display_name, target_outpost)) = next_ready {
            self.phase = FastTravelWarpBannerPhase::ReadyToWarp {
                target_id,
                target_display_name,
                target_outpost,
            };
            true
        } else {
            false
        }
    }

    /// Cancels an active or ready warp, transitioning into [`FastTravelWarpBannerPhase::Cancelled`].
    pub fn cancel(&mut self) -> bool {
        let cancelled_name = match &self.phase {
            FastTravelWarpBannerPhase::CountingDown {
                target_display_name,
                ..
            }
            | FastTravelWarpBannerPhase::ReadyToWarp {
                target_display_name,
                ..
            } => Some(target_display_name.clone()),
            _ => None,
        };
        if let Some(target_display_name) = cancelled_name {
            self.phase = FastTravelWarpBannerPhase::Cancelled {
                target_display_name,
            };
            true
        } else {
            false
        }
    }

    /// Resets the banner back to [`FastTravelWarpBannerPhase::Idle`].
    pub fn reset(&mut self) {
        self.phase = FastTravelWarpBannerPhase::Idle;
    }

    /// True while a countdown is running or warp is ready to execute.
    pub const fn is_active(&self) -> bool {
        matches!(
            self.phase,
            FastTravelWarpBannerPhase::CountingDown { .. }
                | FastTravelWarpBannerPhase::ReadyToWarp { .. }
        )
    }

    /// True once the countdown reached zero and warp is ready.
    pub const fn is_ready(&self) -> bool {
        matches!(self.phase, FastTravelWarpBannerPhase::ReadyToWarp { .. })
    }

    /// Normalized completion progress in `[0.0, 1.0]` (strictly finite).
    pub fn progress_fraction(&self) -> f32 {
        match &self.phase {
            FastTravelWarpBannerPhase::Idle | FastTravelWarpBannerPhase::Cancelled { .. } => 0.0,
            FastTravelWarpBannerPhase::ReadyToWarp { .. } => 1.0,
            FastTravelWarpBannerPhase::CountingDown {
                remaining_seconds,
                total_seconds,
                ..
            } => {
                if !total_seconds.is_finite() || *total_seconds <= 0.0 || !remaining_seconds.is_finite() {
                    return 0.0;
                }
                (1.0 - (*remaining_seconds / *total_seconds)).clamp(0.0, 1.0)
            }
        }
    }

    /// Plain-text warp banner suitable for the Fast Travel footer or status banner (`UNVERIFIED`).
    pub fn banner_text(&self) -> Option<String> {
        match &self.phase {
            FastTravelWarpBannerPhase::Idle => None,
            FastTravelWarpBannerPhase::CountingDown {
                target_display_name,
                remaining_seconds,
                ..
            } => {
                let secs = if remaining_seconds.is_finite() && *remaining_seconds > 0.0 {
                    remaining_seconds.ceil().clamp(1.0, 99.0) as u32
                } else {
                    0
                };
                Some(format!(
                    "TRAVELING TO {target_display_name} IN {secs}s ([Escape] Cancel)"
                ))
            }
            FastTravelWarpBannerPhase::ReadyToWarp {
                target_display_name,
                ..
            } => Some(format!("ENGAGING FAST TRAVEL: {target_display_name}")),
            FastTravelWarpBannerPhase::Cancelled {
                target_display_name,
            } => Some(format!("FAST TRAVEL CANCELLED ({target_display_name})")),
        }
    }

    /// Flash-escaped `$WillowBody` HTML banner for the active warp phase (`UNVERIFIED`).
    pub fn banner_html(&self) -> Option<String> {
        let text = self.banner_text()?;
        let color = match self.phase {
            FastTravelWarpBannerPhase::CountingDown { .. } => "#FFD100",
            FastTravelWarpBannerPhase::ReadyToWarp { .. } => "#66FF00",
            FastTravelWarpBannerPhase::Cancelled { .. } => "#FF6666",
            FastTravelWarpBannerPhase::Idle => TOOLTIP_COLOR,
        };
        Some(format!(
            "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{color}\">{}</font></p>",
            escape_flash_html(&text)
        ))
    }
}

fn normalize_map_key(raw: &str) -> String {
    let trimmed = raw.trim();
    let stem = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    let no_ext = stem
        .strip_suffix(".upk")
        .or_else(|| stem.strip_suffix(".UPK"))
        .unwrap_or(stem);
    let no_p = no_ext
        .strip_suffix("_P")
        .or_else(|| no_ext.strip_suffix("_p"))
        .unwrap_or(no_ext);
    no_p.to_ascii_lowercase()
}

fn is_sanctuary_destination(loc: &FastTravelLocationEntry) -> bool {
    normalize_map_key(&loc.outpost_name) == "sanctuary"
        || normalize_map_key(&loc.id) == "sanctuary"
        || loc.display_name.trim().eq_ignore_ascii_case("sanctuary")
}

/// Returns `true` when `station_id` or `display_name` identifies a hidden arrival/respawn anchor
/// or send-only station (e.g. `Glacial_P`'s `FastTravelStation_2`, `FastTravelMachine_Hidden`, or
/// `bSendOnly` markers) that must never be exposed as a selectable Fast Travel destination
/// (`UNVERIFIED` host heuristic).
pub fn is_hidden_or_send_only_station_hint(station_id: &str, display_name: &str) -> bool {
    let matches_token = |raw: &str| -> bool {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return false;
        }
        lower.contains("fasttravelmachine_hidden")
            || lower.contains("bsendonly")
            || lower.contains("send_only")
            || lower.contains("sendonly")
            || lower == "fasttravelstation_2"
            || lower.ends_with(".fasttravelstation_2")
            || lower.ends_with("_fasttravelstation_2")
    };
    matches_token(station_id) || matches_token(display_name)
}

/// Builds the vertical-slice destination catalog (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
/// `Sanctuary_P`) merged with any additional runtime-supplied cooked station rows (`UNVERIFIED`).
pub fn build_vertical_slice_stations(
    current_map: &str,
    discovered_maps: &[&str],
    cooked_rows: &[InstalledTravelDestination],
) -> Vec<FastTravelStationMeta> {
    let current_key = normalize_map_key(current_map);
    let discovered_keys: Vec<String> = discovered_maps
        .iter()
        .map(|m| normalize_map_key(m))
        .collect();
    let is_explicitly_discovered = |key: &str| -> bool {
        discovered_keys.iter().any(|d| d == key)
    };
    let is_discovered_key = |key: &str| -> bool {
        (!current_key.is_empty() && key == current_key)
            || is_explicitly_discovered(key)
    };

    let mut stations = Vec::new();
    let mut seen_keys: Vec<String> = Vec::new();
    let mut order_counter: u32 = 0;

    for (map_stem, station_id, display_name) in VERTICAL_SLICE_MAPS {
        let key = normalize_map_key(map_stem);
        let cooked_match = cooked_rows.iter().find(|c| {
            normalize_map_key(&c.map_package_name) == key
                && !is_hidden_or_send_only_station_hint(&c.station_id, &c.display_name)
        });
        let profile = map_zone_profile_for(map_stem);
        let is_current = !current_key.is_empty() && key == current_key;
        // Never expose `Glacial_P` ("Windshear Waste") as an available Fast Travel destination
        // before explicit discovery (e.g. on initial wake-up with empty `discovered_maps`).
        let discovered = if key == "glacial" || key == "glacial_p" {
            is_explicitly_discovered(&key)
        } else {
            is_discovered_key(&key)
        };
        let entry = if let Some(c) = cooked_match {
            FastTravelLocationEntry::from_installed_destination(c).with_current(is_current)
        } else {
            FastTravelLocationEntry {
                id: station_id.to_string(),
                display_name: display_name.to_string(),
                outpost_name: map_stem.to_string(),
                category: profile.biome.label().to_string(),
                is_current,
                is_waypoint: false,
                missions: Vec::new(),
            }
        };
        stations.push(
            FastTravelStationMeta::new(entry)
                .with_discovered(discovered)
                .with_discovery_order(order_counter),
        );
        seen_keys.push(key);
        order_counter = order_counter.saturating_add(1);
    }

    // Merge any additional runtime-supplied cooked stations without duplicating map stems.
    for cooked in cooked_rows {
        let key = normalize_map_key(&cooked.map_package_name);
        if key.is_empty() || seen_keys.iter().any(|s| s == &key) {
            continue;
        }
        let send_only =
            is_hidden_or_send_only_station_hint(&cooked.station_id, &cooked.display_name);
        let is_current = cooked.is_current_map || (!current_key.is_empty() && key == current_key);
        let discovered = cooked.installed && (is_discovered_key(&key) || discovered_maps.is_empty());
        let entry =
            FastTravelLocationEntry::from_installed_destination(cooked).with_current(is_current);
        stations.push(
            FastTravelStationMeta::new(entry)
                .with_discovered(discovered)
                .with_send_only(send_only)
                .with_discovery_order(order_counter),
        );
        seen_keys.push(key);
        order_counter = order_counter.saturating_add(1);
    }

    stations
}

/// Returns indices of stations that are both discovered and not send-only (`UNVERIFIED`).
pub fn filter_travelable_stations(stations: &[FastTravelStationMeta]) -> Vec<usize> {
    stations
        .iter()
        .enumerate()
        .filter_map(|(idx, st)| st.is_travelable_destination().then_some(idx))
        .collect()
}

/// Deterministically filters and sorts [`FastTravelStationMeta`] indices by [`FastTravelSliceSortMode`]
/// (`UNVERIFIED` host stand-in).
pub fn sort_station_indices(
    stations: &[FastTravelStationMeta],
    mode: FastTravelSliceSortMode,
    include_undiscovered: bool,
    include_send_only: bool,
) -> Vec<usize> {
    let mut indices: Vec<usize> = stations
        .iter()
        .enumerate()
        .filter_map(|(idx, st)| {
            if !include_undiscovered && !st.discovered {
                return None;
            }
            if !include_send_only && st.send_only {
                return None;
            }
            Some(idx)
        })
        .collect();

    match mode {
        FastTravelSliceSortMode::StoryOrder => {
            indices.sort_by(|&a, &b| {
                let (Some(sa), Some(sb)) = (stations.get(a), stations.get(b)) else {
                    return a.cmp(&b);
                };
                let la = &sa.entry;
                let lb = &sb.entry;
                la.story_order_rank()
                    .cmp(&lb.story_order_rank())
                    .then_with(|| {
                        la.display_name
                            .to_ascii_lowercase()
                            .cmp(&lb.display_name.to_ascii_lowercase())
                    })
                    .then_with(|| a.cmp(&b))
            });
        }
        FastTravelSliceSortMode::SanctuaryFirst => {
            indices.sort_by(|&a, &b| {
                let (Some(sa), Some(sb)) = (stations.get(a), stations.get(b)) else {
                    return a.cmp(&b);
                };
                sb.is_sanctuary()
                    .cmp(&sa.is_sanctuary())
                    .then_with(|| sb.entry.is_current.cmp(&sa.entry.is_current))
                    .then_with(|| sa.entry.story_order_rank().cmp(&sb.entry.story_order_rank()))
                    .then_with(|| {
                        sa.entry
                            .display_name
                            .to_ascii_lowercase()
                            .cmp(&sb.entry.display_name.to_ascii_lowercase())
                    })
                    .then_with(|| a.cmp(&b))
            });
        }
        FastTravelSliceSortMode::Alphabetical => {
            indices.sort_by(|&a, &b| {
                let (Some(sa), Some(sb)) = (stations.get(a), stations.get(b)) else {
                    return a.cmp(&b);
                };
                let da = sa.entry.display_name.to_ascii_lowercase();
                let db = sb.entry.display_name.to_ascii_lowercase();
                da.cmp(&db).then_with(|| a.cmp(&b))
            });
        }
        FastTravelSliceSortMode::DiscoveredFirst => {
            indices.sort_by(|&a, &b| {
                let (Some(sa), Some(sb)) = (stations.get(a), stations.get(b)) else {
                    return a.cmp(&b);
                };
                sb.discovered
                    .cmp(&sa.discovered)
                    .then_with(|| sa.discovery_order.cmp(&sb.discovery_order))
                    .then_with(|| sa.entry.story_order_rank().cmp(&sb.entry.story_order_rank()))
                    .then_with(|| {
                        sa.entry
                            .display_name
                            .to_ascii_lowercase()
                            .cmp(&sb.entry.display_name.to_ascii_lowercase())
                    })
                    .then_with(|| a.cmp(&b))
            });
        }
    }
    indices
}

/// Builds a [`FastTravelMenuState`] from `stations`, filtering out undiscovered & send-only rows
/// and applying `sort_mode` deterministically (`UNVERIFIED` host helper).
pub fn fast_travel_menu_state_from_stations(
    stations: &[FastTravelStationMeta],
    sort_mode: FastTravelSliceSortMode,
    open: bool,
    status_note: Option<String>,
) -> FastTravelMenuState {
    let ordered = sort_station_indices(stations, sort_mode, false, false);
    let locations: Vec<FastTravelLocationEntry> = ordered
        .into_iter()
        .filter_map(|idx| stations.get(idx).map(|st| st.entry.clone()))
        .collect();
    let selected = locations
        .iter()
        .position(|l| l.is_current)
        .unwrap_or(0);
    FastTravelMenuState {
        open,
        selected,
        sort_mode: sort_mode.to_swf_sort_mode(),
        category_header: sort_mode.header_suffix().to_string(),
        locations,
        status_note,
    }
}

/// Builds a [`FastTravelMenuState`] that retains locked/undiscovered stations for visual preview
/// alongside the set of locked station IDs (ready to pass to
/// [`Bl2FastTravelMovieDriver::set_locked_location_ids`]; `UNVERIFIED`).
pub fn fast_travel_menu_state_from_stations_with_locked(
    stations: &[FastTravelStationMeta],
    sort_mode: FastTravelSliceSortMode,
    open: bool,
    status_note: Option<String>,
) -> (FastTravelMenuState, BTreeSet<String>) {
    let ordered = sort_station_indices(stations, sort_mode, true, true);
    let mut locations = Vec::with_capacity(ordered.len());
    let mut locked_ids = BTreeSet::new();
    for idx in ordered {
        let Some(st) = stations.get(idx) else {
            continue;
        };
        if st.destination_status() == FastTravelDestinationStatus::Locked {
            locked_ids.insert(st.entry.id.clone());
        }
        locations.push(st.entry.clone());
    }
    let selected = locations
        .iter()
        .position(|l| l.is_current)
        .or_else(|| locations.iter().position(|l| !locked_ids.contains(&l.id)))
        .unwrap_or(0);
    let state = FastTravelMenuState {
        open,
        selected,
        sort_mode: sort_mode.to_swf_sort_mode(),
        category_header: sort_mode.header_suffix().to_string(),
        locations,
        status_note,
    };
    (state, locked_ids)
}

/// Evaluates a guarded travel confirmation on `stations[index]`, refusing `CurrentLocation`,
/// `Locked`, and `SendOnly` entries (`UNVERIFIED`).
pub fn activate_station_guarded(
    stations: &[FastTravelStationMeta],
    index: usize,
) -> Result<FastTravelAction, FastTravelTravelRefusal> {
    let Some(st) = stations.get(index) else {
        return Err(FastTravelTravelRefusal::Locked);
    };
    st.can_travel_to()?;
    Ok(FastTravelAction::Travel {
        location_index: index,
        location_id: st.entry.id.clone(),
        outpost_name: st.entry.outpost_name.clone(),
        display_name: st.entry.display_name.clone(),
    })
}

/// Advances selection across `stations` by `delta` (`+1` down, `-1` up), skipping `Locked`
/// entries so keyboard focus only lands on unlocked (`CurrentLocation` or `Discovered`) stations.
/// Returns `None` if every entry is locked or `stations` is empty (`UNVERIFIED`).
pub fn move_selection_skipping_locked(
    stations: &[FastTravelStationMeta],
    current: usize,
    delta: i32,
) -> Option<usize> {
    let len = stations.len();
    if len == 0 {
        return None;
    }
    let selectable: Vec<usize> = stations
        .iter()
        .enumerate()
        .filter_map(|(i, st)| {
            (st.destination_status() != FastTravelDestinationStatus::Locked).then_some(i)
        })
        .collect();
    if selectable.is_empty() {
        return None;
    }
    if delta == 0 {
        return if selectable.contains(&current) {
            Some(current)
        } else {
            selectable.first().copied()
        };
    }
    let pos = selectable
        .iter()
        .position(|&i| i == current)
        .unwrap_or(0) as i64;
    let next_pos = (pos + i64::from(delta)).rem_euclid(selectable.len() as i64) as usize;
    selectable.get(next_pos).copied()
}

/// Classifies `loc` into a deterministic [`FastTravelChapter`] progression bucket (`UNVERIFIED`).
pub fn classify_destination_chapter(loc: &FastTravelLocationEntry) -> FastTravelChapter {
    FastTravelChapter::from_story_rank(loc.story_order_rank())
}

/// Groups `stations` into deterministic [`FastTravelChapterGroup`] buckets in campaign progression
/// order, optionally excluding `Locked` stations (`UNVERIFIED`).
pub fn group_stations_by_chapter(
    stations: &[FastTravelStationMeta],
    include_locked: bool,
) -> Vec<FastTravelChapterGroup> {
    let mut grouped: BTreeMap<FastTravelChapter, Vec<usize>> = BTreeMap::new();
    for (idx, st) in stations.iter().enumerate() {
        if !include_locked && st.destination_status() == FastTravelDestinationStatus::Locked {
            continue;
        }
        let chapter = classify_destination_chapter(&st.entry);
        grouped.entry(chapter).or_default().push(idx);
    }
    grouped
        .into_iter()
        .map(|(chapter, location_indices)| FastTravelChapterGroup {
            chapter,
            label: chapter.label(),
            location_indices,
        })
        .collect()
}

/// Mission icon type index inside `FastTravelClip.missionIconNames` (`0..=5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelMissionIcon {
    /// `0` -> `"turnIn"` (`#66FF00`)
    TurnIn,
    /// `1` -> `"new"` (`#97B8BD`)
    New,
    /// `2` -> `"inProgress"` (`#D27E02`)
    InProgress,
    /// `3` -> `"inprogressMission"` (`#D27E02`)
    InProgressPlot,
    /// `4` -> `"more"` (`#6699CC`)
    More,
    /// `5` -> `"none"` (`#FFFFFF`)
    None,
}

impl FastTravelMissionIcon {
    /// Observed index into `FastTravelClip.missionIconNames` / `missionTextColors`.
    pub const fn swf_index(self) -> f64 {
        match self {
            FastTravelMissionIcon::TurnIn => 0.0,
            FastTravelMissionIcon::New => 1.0,
            FastTravelMissionIcon::InProgress => 2.0,
            FastTravelMissionIcon::InProgressPlot => 3.0,
            FastTravelMissionIcon::More => 4.0,
            FastTravelMissionIcon::None => 5.0,
        }
    }

    /// Observed `missionIcon1..4` frame label inside `LocationMissions`.
    pub const fn frame_label(self) -> &'static str {
        match self {
            FastTravelMissionIcon::TurnIn => "turnIn",
            FastTravelMissionIcon::New => "new",
            FastTravelMissionIcon::InProgress => "inProgress",
            FastTravelMissionIcon::InProgressPlot => "inprogressMission",
            FastTravelMissionIcon::More => "more",
            FastTravelMissionIcon::None => "none",
        }
    }

    /// Observed `FastTravelClip.missionTextColors` RGB integer (`0xRRGGBB`).
    pub const fn text_color(self) -> u32 {
        match self {
            FastTravelMissionIcon::TurnIn => 0x66FF00,
            FastTravelMissionIcon::New => 0x97B8BD,
            FastTravelMissionIcon::InProgress => 0xD27E02,
            FastTravelMissionIcon::InProgressPlot => 0xD27E02,
            FastTravelMissionIcon::More => 0x6699CC,
            FastTravelMissionIcon::None => 0xFFFFFF,
        }
    }
}

/// One mission shown in the bottom-left `WHILE YOU'RE THERE...` panel for a location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelMissionEntry {
    pub title: String,
    pub icon: FastTravelMissionIcon,
}

/// One discovered Fast Travel destination supplied at runtime to [`FastTravelMenuState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelLocationEntry {
    /// Logical destination identifier (e.g. station def path or map identifier).
    pub id: String,
    /// Localized display name shown in the `LOCATIONS` list.
    pub display_name: String,
    /// Map location clip name inside `teleport.maps` (e.g. `"Sanctuary"`).
    pub outpost_name: String,
    /// Optional campaign / DLC grouping header.
    pub category: String,
    /// True when the player is currently standing at this location (shows current-location diamond).
    pub is_current: bool,
    /// True when the player's currently tracked mission points to this location.
    pub is_waypoint: bool,
    /// Active or undiscovered missions at this location (shown in `locationMissions`).
    pub missions: Vec<FastTravelMissionEntry>,
}

impl FastTravelLocationEntry {
    /// Builds a [`FastTravelLocationEntry`] from a discovered [`InstalledTravelDestination`],
    /// populating `category` from the map's [`MapBiomeKind`] label (`UNVERIFIED` host helper;
    /// lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn from_installed_destination(dest: &InstalledTravelDestination) -> Self {
        let profile = map_zone_profile_for(&dest.map_package_name);
        Self {
            id: dest.station_id.clone(),
            display_name: dest.display_name.clone(),
            outpost_name: dest.map_package_name.clone(),
            category: profile.biome.label().to_string(),
            is_current: dest.is_current_map,
            is_waypoint: false,
            missions: Vec::new(),
        }
    }

    /// Builder helper setting whether the player is currently standing in this map.
    pub fn with_current(mut self, is_current: bool) -> Self {
        self.is_current = is_current;
        self
    }

    /// Builder helper setting whether the tracked mission points to this destination.
    pub fn with_waypoint(mut self, is_waypoint: bool) -> Self {
        self.is_waypoint = is_waypoint;
        self
    }

    /// Builder helper overriding the destination's grouping category label.
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = category.into();
        self
    }

    /// Builder helper attaching active / turn-in missions at this destination.
    pub fn with_missions(mut self, missions: Vec<FastTravelMissionEntry>) -> Self {
        self.missions = missions;
        self
    }

    /// Active-location badge accessor (`true` when this entry matches the player's current map).
    pub const fn is_current_map(&self) -> bool {
        self.is_current
    }

    /// Active-location badge text when [`Self::is_current_map`] is true (`UNVERIFIED` host wording).
    pub const fn active_location_badge(&self) -> Option<&'static str> {
        if self.is_current {
            Some("CURRENT LOCATION")
        } else {
            None
        }
    }

    /// Resolves this entry's [`FastTravelDestinationStatus`] given discovery and send-only flags
    /// (`UNVERIFIED`).
    pub const fn destination_status(
        &self,
        discovered: bool,
        send_only: bool,
    ) -> FastTravelDestinationStatus {
        if self.is_current {
            FastTravelDestinationStatus::CurrentLocation
        } else if !discovered || send_only {
            FastTravelDestinationStatus::Locked
        } else {
            FastTravelDestinationStatus::Discovered
        }
    }

    /// Resolves the highest-priority active-mission / tracked-waypoint indicator badge for this
    /// destination, or `None` when it has neither the tracked waypoint nor listed missions
    /// (`UNVERIFIED`).
    pub fn mission_badge(&self) -> Option<FastTravelMissionBadge> {
        resolve_destination_mission_badge(self)
    }

    /// Resolves the [`MapZoneProfile`] for this destination from `outpost_name`, falling back to
    /// `id` and `display_name` (`UNVERIFIED` host stand-in).
    pub fn zone_profile(&self) -> MapZoneProfile {
        if !self.outpost_name.trim().is_empty() && is_known_map_zone(&self.outpost_name) {
            return map_zone_profile_for(&self.outpost_name);
        }
        if !self.id.trim().is_empty() && is_known_map_zone(&self.id) {
            return map_zone_profile_for(&self.id);
        }
        if !self.display_name.trim().is_empty() && is_known_map_zone(&self.display_name) {
            return map_zone_profile_for(&self.display_name);
        }
        let fallback_key = if !self.outpost_name.trim().is_empty() {
            self.outpost_name.as_str()
        } else if !self.id.trim().is_empty() {
            self.id.as_str()
        } else {
            self.display_name.as_str()
        };
        map_zone_profile_for(fallback_key)
    }

    /// High-level biome classification for this destination (`UNVERIFIED`).
    pub fn biome(&self) -> MapBiomeKind {
        self.zone_profile().biome
    }

    /// Formatted biome/zone subtitle metadata, including the active-location badge when the player
    /// is currently in this map (`UNVERIFIED` host wording).
    pub fn zone_subtitle(&self) -> String {
        let base = self.zone_profile().subtitle();
        match self.active_location_badge() {
            Some(badge) => format!("{base} • {badge}"),
            None => base,
        }
    }

    /// True when this destination has one or more active or turn-in missions listed.
    pub fn has_active_missions(&self) -> bool {
        !self.missions.is_empty()
    }

    /// Number of listed missions at this destination.
    pub fn active_mission_count(&self) -> usize {
        self.missions.len()
    }

    /// True when any mission at this destination is ready to turn in.
    pub fn has_turn_in_mission(&self) -> bool {
        self.missions
            .iter()
            .any(|m| m.icon == FastTravelMissionIcon::TurnIn)
    }

    fn story_order_rank(&self) -> u16 {
        let r_outpost = map_story_order_rank(&self.outpost_name);
        if r_outpost != u16::MAX {
            return r_outpost;
        }
        let r_id = map_story_order_rank(&self.id);
        if r_id != u16::MAX {
            return r_id;
        }
        map_story_order_rank(&self.display_name)
    }
}

/// Action emitted when the player confirms a Fast Travel destination or clicks a control.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastTravelAction {
    /// Travel to the selected destination.
    Travel {
        location_index: usize,
        location_id: String,
        outpost_name: String,
        display_name: String,
    },
    /// Player confirmed the location they are already standing in.
    AlreadyHere {
        location_index: usize,
        location_id: String,
    },
    /// Sort mode toggled via `[Q]` or `pcSortButton`.
    ToggleSort(FastTravelSortMode),
    /// Close the Fast Travel menu (`[Escape]` or `pcCloseButton`).
    Close,
}

/// Plain-data Fast Travel Menu state synchronized into [`Bl2FastTravelMovieDriver`].
///
/// Contains zero hardcoded game prose; callers supply discovered locations and missions at runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelMenuState {
    pub open: bool,
    pub selected: usize,
    pub sort_mode: FastTravelSortMode,
    pub category_header: String,
    pub locations: Vec<FastTravelLocationEntry>,
    pub status_note: Option<String>,
}

impl Default for FastTravelMenuState {
    fn default() -> Self {
        Self {
            open: false,
            selected: 0,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: String::new(),
            locations: Vec::new(),
            status_note: None,
        }
    }
}

impl FastTravelMenuState {
    /// Moves [`Self::selected`] by `delta` (`-1` up, `+1` down) in visible display order
    /// ([`Self::display_order_indices`]) with wrap-around via `rem_euclid`.
    pub fn move_selection(&mut self, delta: i32) {
        let order = self.display_order_indices();
        if order.is_empty() {
            self.selected = 0;
            return;
        }
        let len = order.len() as i64;
        let cur_idx = self.selected.min(self.locations.len().saturating_sub(1));
        let pos = order.iter().position(|&idx| idx == cur_idx).unwrap_or(0) as i64;
        let next_pos = (pos + i64::from(delta)).rem_euclid(len) as usize;
        if let Some(&next_idx) = order.get(next_pos) {
            self.selected = next_idx;
        }
    }

    /// Toggles [`Self::sort_mode`] between game order and alphabetical order.
    pub fn toggle_sort(&mut self) -> FastTravelSortMode {
        self.sort_mode = self.sort_mode.toggled();
        self.sort_mode
    }

    /// Cycles [`Self::sort_mode`] and clamps [`Self::selected`] safely against [`Self::locations`]
    /// (`UNVERIFIED` host helper; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn cycle_sort_mode(&mut self) -> FastTravelSortMode {
        self.sort_mode = self.sort_mode.toggled();
        if self.locations.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.locations.len() {
            self.selected = self.locations.len() - 1;
        }
        self.sort_mode
    }

    /// Returns the currently selected [`FastTravelLocationEntry`], clamping safely if `locations`
    /// shrank.
    pub fn selected_location(&self) -> Option<&FastTravelLocationEntry> {
        if self.locations.is_empty() {
            return None;
        }
        let idx = self.selected.min(self.locations.len() - 1);
        self.locations.get(idx)
    }

    /// Returns the [`MapZoneProfile`] of the currently selected destination, or `None` when the
    /// location list is empty (`UNVERIFIED` host helper; lane WG1).
    pub fn selected_destination_profile(&self) -> Option<MapZoneProfile> {
        self.selected_location()
            .map(FastTravelLocationEntry::zone_profile)
    }

    /// Returns the formatted biome/zone subtitle (with active-location badge when current) for
    /// the currently selected destination (`UNVERIFIED` host helper).
    pub fn selected_zone_subtitle(&self) -> Option<String> {
        self.selected_location()
            .map(FastTravelLocationEntry::zone_subtitle)
    }

    /// Returns the destination marked as the player's current map, if any.
    pub fn current_location(&self) -> Option<&FastTravelLocationEntry> {
        self.locations.iter().find(|loc| loc.is_current_map())
    }

    /// True when the currently selected destination is the map the player is already standing in.
    pub fn is_selected_current_map(&self) -> bool {
        self.selected_location()
            .is_some_and(FastTravelLocationEntry::is_current_map)
    }

    /// Activates the currently selected destination, returning [`FastTravelAction::AlreadyHere`]
    /// if the player is already there or [`FastTravelAction::Travel`] otherwise.
    pub fn activate_selected(&self) -> Option<FastTravelAction> {
        if self.locations.is_empty() {
            return None;
        }
        let idx = self.selected.min(self.locations.len() - 1);
        let loc = self.locations.get(idx)?;
        if loc.is_current {
            Some(FastTravelAction::AlreadyHere {
                location_index: idx,
                location_id: loc.id.clone(),
            })
        } else {
            Some(FastTravelAction::Travel {
                location_index: idx,
                location_id: loc.id.clone(),
                outpost_name: loc.outpost_name.clone(),
                display_name: loc.display_name.clone(),
            })
        }
    }

    /// Returns the indices into [`Self::locations`] in the display order dictated by
    /// [`Self::sort_mode`].
    pub fn display_order_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.locations.len()).collect();
        if self.sort_mode == FastTravelSortMode::Alphabetical {
            indices.sort_by(|&a, &b| {
                let (Some(la), Some(lb)) = (self.locations.get(a), self.locations.get(b)) else {
                    return a.cmp(&b);
                };
                let da = la.display_name.to_ascii_lowercase();
                let db = lb.display_name.to_ascii_lowercase();
                da.cmp(&db).then_with(|| a.cmp(&b))
            });
        }
        indices
    }

    /// Returns deterministic indices into [`Self::locations`] sorted by an extended
    /// [`FastTravelBrowseSort`] mode (`StoryOrder`, `Alphabetical`, or `ActiveMissions`;
    /// **UNVERIFIED** host helper, lane WG1).
    pub fn display_order_indices_for(&self, sort: FastTravelBrowseSort) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.locations.len()).collect();
        match sort {
            FastTravelBrowseSort::StoryOrder => {
                indices.sort_by(|&a, &b| {
                    let (Some(la), Some(lb)) = (self.locations.get(a), self.locations.get(b)) else {
                        return a.cmp(&b);
                    };
                    let ra = la.story_order_rank();
                    let rb = lb.story_order_rank();
                    ra.cmp(&rb).then_with(|| a.cmp(&b))
                });
            }
            FastTravelBrowseSort::Alphabetical => {
                indices.sort_by(|&a, &b| {
                    let (Some(la), Some(lb)) = (self.locations.get(a), self.locations.get(b)) else {
                        return a.cmp(&b);
                    };
                    let da = la.display_name.to_ascii_lowercase();
                    let db = lb.display_name.to_ascii_lowercase();
                    da.cmp(&db).then_with(|| a.cmp(&b))
                });
            }
            FastTravelBrowseSort::ActiveMissions => {
                indices.sort_by(|&a, &b| {
                    let (Some(la), Some(lb)) = (self.locations.get(a), self.locations.get(b)) else {
                        return a.cmp(&b);
                    };
                    lb.has_active_missions()
                        .cmp(&la.has_active_missions())
                        .then_with(|| lb.has_turn_in_mission().cmp(&la.has_turn_in_mission()))
                        .then_with(|| lb.active_mission_count().cmp(&la.active_mission_count()))
                        .then_with(|| lb.is_waypoint.cmp(&la.is_waypoint))
                        .then_with(|| la.story_order_rank().cmp(&lb.story_order_rank()))
                        .then_with(|| {
                            la.display_name
                                .to_ascii_lowercase()
                                .cmp(&lb.display_name.to_ascii_lowercase())
                        })
                        .then_with(|| a.cmp(&b))
                });
            }
        }
        indices
    }

    /// Reorders [`Self::locations`] in-place according to `sort`, keeping [`Self::selected`]
    /// anchored to the same destination and syncing [`Self::sort_mode`] for Scaleform
    /// (`UNVERIFIED` host helper; lane WG1).
    pub fn apply_browse_sort(&mut self, sort: FastTravelBrowseSort) {
        if self.locations.is_empty() {
            self.selected = 0;
            self.sort_mode = sort.to_swf_sort_mode();
            return;
        }
        let prev_selected = self.selected.min(self.locations.len() - 1);
        let order = self.display_order_indices_for(sort);
        let new_selected = order
            .iter()
            .position(|&idx| idx == prev_selected)
            .unwrap_or(0);
        let old = std::mem::take(&mut self.locations);
        let mut slots: Vec<Option<FastTravelLocationEntry>> = old.into_iter().map(Some).collect();
        self.locations = order
            .into_iter()
            .filter_map(|idx| slots.get_mut(idx).and_then(Option::take))
            .collect();
        self.selected = new_selected.min(self.locations.len().saturating_sub(1));
        self.sort_mode = sort.to_swf_sort_mode();
    }

    /// Filters [`Self::display_order_indices`] case-insensitively against `query` matching
    /// destination `display_name`, `outpost_name`, `category`, or biome label (`UNVERIFIED`).
    pub fn search_indices(&self, query: &str) -> Vec<usize> {
        let needle = query.trim().to_ascii_lowercase();
        let order = self.display_order_indices();
        if needle.is_empty() {
            return order;
        }
        order
            .into_iter()
            .filter_map(|idx| {
                let loc = self.locations.get(idx)?;
                (loc.display_name.to_ascii_lowercase().contains(&needle)
                    || loc.outpost_name.to_ascii_lowercase().contains(&needle)
                    || loc.category.to_ascii_lowercase().contains(&needle)
                    || loc.biome().label().to_ascii_lowercase().contains(&needle))
                .then_some(idx)
            })
            .collect()
    }

    /// Deterministically groups [`Self::display_order_indices`] by [`MapBiomeKind`] (`UNVERIFIED`).
    pub fn group_indices_by_biome(&self) -> Vec<(MapBiomeKind, Vec<usize>)> {
        let mut groups: DetMap<MapBiomeKind, Vec<usize>> = DetMap::new();
        for idx in self.display_order_indices() {
            if let Some(loc) = self.locations.get(idx) {
                groups.entry(loc.biome()).or_default().push(idx);
            }
        }
        groups.into_iter().collect()
    }

    /// Deterministically groups [`Self::display_order_indices`] into ordered
    /// [`FastTravelChapterGroup`] campaign chapter buckets (`UNVERIFIED` host grouping).
    pub fn group_indices_by_chapter(&self) -> Vec<FastTravelChapterGroup> {
        let mut groups: BTreeMap<FastTravelChapter, Vec<usize>> = BTreeMap::new();
        for idx in self.display_order_indices() {
            if let Some(loc) = self.locations.get(idx) {
                let chapter = classify_destination_chapter(loc);
                groups.entry(chapter).or_default().push(idx);
            }
        }
        groups
            .into_iter()
            .map(|(chapter, location_indices)| FastTravelChapterGroup {
                chapter,
                label: chapter.label(),
                location_indices,
            })
            .collect()
    }

    /// Returns deterministic indices into [`Self::locations`] ordered by [`FastTravelSliceSortMode`]
    /// (`StoryOrder`, `SanctuaryFirst`, `Alphabetical`, `DiscoveredFirst`; `UNVERIFIED`).
    pub fn display_order_indices_for_slice(&self, sort: FastTravelSliceSortMode) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.locations.len()).collect();
        match sort {
            FastTravelSliceSortMode::StoryOrder => {
                indices.sort_by(|&a, &b| {
                    let (Some(la), Some(lb)) = (self.locations.get(a), self.locations.get(b)) else {
                        return a.cmp(&b);
                    };
                    la.story_order_rank()
                        .cmp(&lb.story_order_rank())
                        .then_with(|| {
                            la.display_name
                                .to_ascii_lowercase()
                                .cmp(&lb.display_name.to_ascii_lowercase())
                        })
                        .then_with(|| a.cmp(&b))
                });
            }
            FastTravelSliceSortMode::SanctuaryFirst => {
                indices.sort_by(|&a, &b| {
                    let (Some(la), Some(lb)) = (self.locations.get(a), self.locations.get(b)) else {
                        return a.cmp(&b);
                    };
                    is_sanctuary_destination(lb)
                        .cmp(&is_sanctuary_destination(la))
                        .then_with(|| lb.is_current.cmp(&la.is_current))
                        .then_with(|| la.story_order_rank().cmp(&lb.story_order_rank()))
                        .then_with(|| {
                            la.display_name
                                .to_ascii_lowercase()
                                .cmp(&lb.display_name.to_ascii_lowercase())
                        })
                        .then_with(|| a.cmp(&b))
                });
            }
            FastTravelSliceSortMode::Alphabetical => {
                indices.sort_by(|&a, &b| {
                    let (Some(la), Some(lb)) = (self.locations.get(a), self.locations.get(b)) else {
                        return a.cmp(&b);
                    };
                    let da = la.display_name.to_ascii_lowercase();
                    let db = lb.display_name.to_ascii_lowercase();
                    da.cmp(&db).then_with(|| a.cmp(&b))
                });
            }
            FastTravelSliceSortMode::DiscoveredFirst => {
                // Entries in `FastTravelMenuState::locations` are discovered; preserve discovery
                // arrival order deterministically.
            }
        }
        indices
    }

    /// Reorders [`Self::locations`] in-place according to `sort`, keeping [`Self::selected`]
    /// anchored to the same destination and updating [`Self::sort_mode`] and [`Self::category_header`]
    /// (`UNVERIFIED` host helper).
    pub fn apply_slice_sort(&mut self, sort: FastTravelSliceSortMode) {
        if self.locations.is_empty() {
            self.selected = 0;
            self.sort_mode = sort.to_swf_sort_mode();
            self.category_header = sort.header_suffix().to_string();
            return;
        }
        let prev_selected = self.selected.min(self.locations.len() - 1);
        let order = self.display_order_indices_for_slice(sort);
        let new_selected = order
            .iter()
            .position(|&idx| idx == prev_selected)
            .unwrap_or(0);
        let old = std::mem::take(&mut self.locations);
        let mut slots: Vec<Option<FastTravelLocationEntry>> = old.into_iter().map(Some).collect();
        self.locations = order
            .into_iter()
            .filter_map(|idx| slots.get_mut(idx).and_then(Option::take))
            .collect();
        self.selected = new_selected.min(self.locations.len().saturating_sub(1));
        self.sort_mode = sort.to_swf_sort_mode();
        self.category_header = sort.header_suffix().to_string();
    }
}

/// Interactive click / hover target inside `UI_FastTravelStation.FastTravelStation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelClickTarget {
    /// A row in `teleport.listPanel` (`location_index` into `state.locations`).
    LocationRow(usize),
    /// A Pandora world-map pin in `teleport.maps` (`location_index` into `state.locations`).
    MapPin(usize),
    /// The sort toggle button (`teleport.listPanel.pcSortButton`).
    SortButton,
    /// The close button (`teleport.pcCloseButton`).
    CloseButton,
}

/// One projected `950x665` stage-space hitbox tracked by [`Bl2FastTravelMovieDriver`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FastTravelHitRect {
    pub target: FastTravelClickTarget,
    pub screen_rect: [f32; 4],
}

/// Diagnostic summary of clips discovered during [`Bl2FastTravelMovieDriver::boot`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FastTravelBootReport {
    pub has_teleport: bool,
    pub has_list_panel: bool,
    pub has_location_missions: bool,
    pub has_maps: bool,
    pub has_tooltips: bool,
    pub has_close_button: bool,
    pub has_sort_button: bool,
}

/// Scaleform boot lifecycle state for [`Bl2FastTravelMovieDriver`] (`UNVERIFIED` host diagnostic
/// state).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FastTravelBootState {
    /// Waiting within [`FAST_TRAVEL_PREWARM_FRAMES`] for the SWF frames to finish loading.
    #[default]
    Pending,
    /// `FastTravelStation.swf` finished booting with the root `teleport` clip present.
    SwfReady,
    /// Frame loading exceeded [`FAST_TRAVEL_PREWARM_FRAMES`] (`UNVERIFIED` host-side boot budget
    /// threshold); fallback UI renderer should take over.
    FallbackTimeout,
    /// The SWF finished loading frames without the required root `teleport` clip; fallback UI
    /// renderer took over cleanly.
    FallbackMissingClip,
}

impl FastTravelBootState {
    /// Stable diagnostic label for logs, telemetry, and fallback overlays.
    pub const fn as_str(self) -> &'static str {
        match self {
            FastTravelBootState::Pending => "pending",
            FastTravelBootState::SwfReady => "swf_ready",
            FastTravelBootState::FallbackTimeout => "fallback_timeout",
            FastTravelBootState::FallbackMissingClip => "fallback_missing_clip",
        }
    }

    /// True when the driver has entered a non-blank fallback state.
    pub const fn is_fallback(self) -> bool {
        matches!(
            self,
            FastTravelBootState::FallbackTimeout | FastTravelBootState::FallbackMissingClip
        )
    }
}

/// Structured boot diagnostics and fallback telemetry for [`Bl2FastTravelMovieDriver`].
///
/// The boot budget threshold (`budget_frames`, defaulting to [`FAST_TRAVEL_PREWARM_FRAMES`]) is
/// an `UNVERIFIED` host-side threshold so a stalled or stripped SWF can never silently leave a
/// blank screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelBootDiagnostics {
    pub state: FastTravelBootState,
    pub ticks_elapsed: u32,
    /// `UNVERIFIED` host-side boot frame budget (`FAST_TRAVEL_PREWARM_FRAMES`).
    pub budget_frames: u32,
    pub frames_loaded_ok: bool,
    pub placeholder_fallback_fields: Vec<String>,
    pub placeholder_fallback_count: u32,
    pub missing_clips: Vec<String>,
    pub fallback_active: bool,
    pub fallback_reason: Option<String>,
}

impl Default for FastTravelBootDiagnostics {
    fn default() -> Self {
        Self {
            state: FastTravelBootState::Pending,
            ticks_elapsed: 0,
            budget_frames: FAST_TRAVEL_PREWARM_FRAMES,
            frames_loaded_ok: false,
            placeholder_fallback_fields: Vec::new(),
            placeholder_fallback_count: 0,
            missing_clips: Vec::new(),
            fallback_active: false,
            fallback_reason: None,
        }
    }
}

impl FastTravelBootDiagnostics {
    /// True once `FastTravelStation.swf` booted cleanly with root `teleport` present.
    pub const fn is_ready(&self) -> bool {
        matches!(self.state, FastTravelBootState::SwfReady) && !self.fallback_active
    }

    /// True while still waiting within `budget_frames`.
    pub const fn is_pending(&self) -> bool {
        matches!(self.state, FastTravelBootState::Pending) && !self.fallback_active
    }

    /// True when timeout or missing-clip fallback is active.
    pub const fn is_fallback(&self) -> bool {
        self.fallback_active || self.state.is_fallback()
    }

    /// Records that `field_path` triggered `needs_placeholder_fallback` (`""` or `"$<..."`).
    pub fn record_placeholder_fallback(&mut self, field_path: &str) {
        self.placeholder_fallback_count = self.placeholder_fallback_count.saturating_add(1);
        let trimmed = field_path.trim();
        if !trimmed.is_empty() && !self.placeholder_fallback_fields.iter().any(|f| f == trimmed) {
            self.placeholder_fallback_fields.push(trimmed.to_string());
        }
    }

    /// Records a missing Scaleform clip detected during boot.
    pub fn record_missing_clip(&mut self, clip_path: &str) {
        let trimmed = clip_path.trim();
        if !trimmed.is_empty() && !self.missing_clips.iter().any(|c| c == trimmed) {
            self.missing_clips.push(trimmed.to_string());
        }
    }

    /// Single-line diagnostic summary suitable for logs and fallback HUD banners.
    pub fn summary(&self) -> String {
        let reason = self.fallback_reason.as_deref().unwrap_or("none");
        format!(
            "state={} ticks={}/{} fallback={} placeholders={} missing={} reason={}",
            self.state.as_str(),
            self.ticks_elapsed,
            self.budget_frames,
            self.fallback_active,
            self.placeholder_fallback_count,
            self.missing_clips.len(),
            reason
        )
    }
}

/// One rendered row in `teleport.listPanel` (`sel1..sel13`), matching real BL2's interleaved
/// non-selectable cyan campaign/DLC section headers (`"Borderlands 2"`, DLC packs) and indented
/// selectable destination rows (`02_real_fast_travel_menu.png`,
/// `FastTravelStationGFxMovie.UpdateListPanelItemRenderers`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastTravelDisplayRow {
    /// Non-selectable cyan (`0x51AAD6`, `disabled = true`) campaign/DLC section header.
    SectionHeader { label: String },
    /// Selectable destination row referencing `state.locations[location_index]`.
    Location {
        location_index: usize,
        formatted_label: String,
        outpost_blob: String,
        is_current: bool,
        is_waypoint: bool,
    },
}

impl FastTravelDisplayRow {
    /// Returns the index into `FastTravelMenuState::locations` for a destination row, or `None`
    /// for a non-selectable section header.
    pub const fn location_index(&self) -> Option<usize> {
        match self {
            FastTravelDisplayRow::SectionHeader { .. } => None,
            FastTravelDisplayRow::Location { location_index, .. } => Some(*location_index),
        }
    }

    /// True when this display row is a non-selectable campaign/DLC section header.
    pub const fn is_section_header(&self) -> bool {
        matches!(self, FastTravelDisplayRow::SectionHeader { .. })
    }

    /// Displayed row text pushed to Scaleform (`label` or indented `formatted_label`).
    pub fn text(&self) -> &str {
        match self {
            FastTravelDisplayRow::SectionHeader { label } => label.as_str(),
            FastTravelDisplayRow::Location {
                formatted_label, ..
            } => formatted_label.as_str(),
        }
    }

    /// Observed BL2 `textField.textColor` (`0x51AAD6` for section headers, `0xDFFBFF` for rows).
    pub const fn text_color(&self) -> u32 {
        match self {
            FastTravelDisplayRow::SectionHeader { .. } => FAST_TRAVEL_SECTION_HEADER_COLOR,
            FastTravelDisplayRow::Location { .. } => FAST_TRAVEL_LOCATION_ROW_COLOR,
        }
    }

    /// Resolved `teleport.maps` `MapLocationBlob` clip name (`""` for section headers).
    pub fn outpost_blob(&self) -> &str {
        match self {
            FastTravelDisplayRow::SectionHeader { .. } => "",
            FastTravelDisplayRow::Location { outpost_blob, .. } => outpost_blob.as_str(),
        }
    }
}

/// Deterministic viewport slicing and scrollbar thumb metrics for `teleport.listPanel`
/// (`sel1..sel13`, `moreUp`, `moreDown`; `UNVERIFIED` scrollbar thumb math).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FastTravelViewportSlice {
    pub scroll_top: usize,
    pub total_rows: usize,
    pub visible_rows: usize,
    pub has_more_up: bool,
    pub has_more_down: bool,
    pub selected_display_row: Option<usize>,
    /// Normalized scrollbar thumb top offset in `[0.0, 1.0]` (strictly finite).
    pub thumb_start_frac: f32,
    /// Normalized scrollbar thumb height fraction in `(0.0, 1.0]` (strictly finite).
    pub thumb_size_frac: f32,
}

/// Active travel confirmation prompt awaiting `[Enter]` confirm or `[Escape]` cancel
/// (`UNVERIFIED` host confirm prompt state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelConfirmPrompt {
    pub location_index: usize,
    pub location_id: String,
    pub display_name: String,
    pub outpost_name: String,
}

// ------------------------------------------------------------------------------------------------ pure formatting helpers

/// Returns the authentic Borderlands 2 `teleport.listPanel.header.htmlText` for `sort_mode`
/// (`<font size="26">LOCATIONS</font>` in game order,
/// `<font size="26">LOCATIONS</font> <font size="16">(Alphabetical)</font>` in A-Z order;
/// confirmed from `Default__FastTravelStationGFxMovie` and `02_real_fast_travel_menu.png`).
pub const fn format_fast_travel_list_header_html(sort_mode: FastTravelSortMode) -> &'static str {
    match sort_mode {
        FastTravelSortMode::GameOrder => FAST_TRAVEL_LIST_HEADER_GAME_HTML,
        FastTravelSortMode::Alphabetical => FAST_TRAVEL_LIST_HEADER_ALPHA_HTML,
    }
}

/// Resolves a destination's `(outpost_name, location_id)` to the exact `MapLocationBlob` child
/// clip name inside `teleport.maps` (`Sprite 82` of `UI_FastTravelStation.FastTravelStation`).
///
/// Maps cooked `.upk` map stems and station aliases (`"Glacial_P"`/`"GlacialIntro"` ->
/// `"GlacialIgloo"`, `"SouthernShelf_P"`/`"SouthernShelf"` -> `"SouthernShelfTown"`,
/// `"Ice_P"`/`"ThreeHornsDivide"` -> `"IceEast"`, `"Sanctuary_P"` -> `"Sanctuary"`, etc.) while
/// preserving synthetic mock pin names (e.g. `"SynthAlpha"`) verbatim.
pub fn resolve_map_blob_name(outpost_name: &str, location_id: &str) -> String {
    let candidates = [outpost_name.trim(), location_id.trim()];
    for raw in candidates {
        if raw.is_empty() {
            continue;
        }
        let leaf = raw.rsplit('.').next().unwrap_or(raw).trim();
        let no_upk = leaf
            .strip_suffix(".upk")
            .or_else(|| leaf.strip_suffix(".UPK"))
            .unwrap_or(leaf);
        // 1. Exact case-insensitive match against the 29 real `teleport.maps` blob clips.
        if let Some(&exact) = BASE_PANDORA_MAP_BLOBS
            .iter()
            .find(|&&b| b.eq_ignore_ascii_case(no_upk))
        {
            return exact.to_string();
        }
        let key = normalize_map_key(no_upk);
        let mapped = match key.as_str() {
            "sanctuary" | "sanctuaryair" => Some("Sanctuary"),
            "glacial" | "glacialintro" | "glacialigloo" | "windshearwaste" | "claptrapsplace" => {
                Some("GlacialIgloo")
            }
            "southernshelf" | "southernshelftown" | "liarsberg" => Some("SouthernShelfTown"),
            "ice" | "iceeast" | "threehornsdivide" => Some("IceEast"),
            "frost" | "icewest" | "threehornsvalley" => Some("IceWest"),
            "icecanyon" | "frostburncanyon" => Some("IceCanyon"),
            "dam" | "goshdam" | "bloodshotstronghold" => Some("GoshDam"),
            "interlude" | "thedust" => Some("Interlude"),
            "tundraexpress" => Some("TundraExpress"),
            "tundraexpresssecret" => Some("TundraExpressSecret"),
            "tundratrain" | "wilhelm" => Some("TundraTrain"),
            "fridge" | "thefridge" => Some("TheFridge"),
            "outwash" => Some("Outwash"),
            "caverns" | "causticcaverns" => Some("Caverns"),
            "pandorapark" | "wildlifepreserve" => Some("PandoraPark"),
            "grass" | "grass_a" | "highlands" => Some("Grass_A"),
            "grass_b" => Some("Grass_B"),
            "grass_c" => Some("Grass_C"),
            "grass_cliffs" | "cliffs" | "thousandcuts" => Some("Cliffs"),
            "boss_cliffs" | "cliffs_boss" => Some("Cliffs_Boss"),
            "grass_lynchwood" | "lynchwood" => Some("Lynchwood"),
            "hyperioncity" | "opportunity" => Some("HyperionCity"),
            "ash" | "eridiumblight" => Some("Ash"),
            "craterlake" | "sawtoothcauldron" => Some("CraterLake"),
            "fyrestone" | "onfirestone" => Some("OnFireStone"),
            "stockade" | "fyrestoneoneway" => Some("FyrestoneOneWay"),
            "finalbossascent" | "herospass" => Some("FinalBossAscent"),
            "southpawfactory" => Some("SouthpawFactory"),
            "boss_volcano" | "volcano_boss_a" => Some("Volcano_Boss_A"),
            _ => None,
        };
        if let Some(blob) = mapped {
            return blob.to_string();
        }
    }
    let fallback = outpost_name.trim();
    if !fallback.is_empty() {
        fallback.to_string()
    } else {
        location_id.trim().to_string()
    }
}

/// Classifies a destination's campaign / DLC section header label (`"Borderlands 2"` for base
/// campaign maps, canonical DLC titles for known BL2 DLC map prefixes, or caller-supplied category
/// labels verbatim for synthetic/custom sections; `UNVERIFIED` DLC prefix mapping).
pub fn canonical_dlc_section_label(raw_category: &str, outpost_name: &str) -> String {
    let cat = raw_category.trim();
    let lower_outpost = outpost_name.trim().to_ascii_lowercase();
    let dlc_from_prefix = if lower_outpost.starts_with("orchid_") {
        Some("Captain Scarlett and her Pirate's Booty")
    } else if lower_outpost.starts_with("iris_") {
        Some("Mr. Torgue's Campaign of Carnage")
    } else if lower_outpost.starts_with("sage_") {
        Some("Sir Hammerlock's Big Game Hunt")
    } else if lower_outpost.starts_with("aster_") {
        Some("Tiny Tina's Assault on Dragon Keep")
    } else if lower_outpost.starts_with("anemone_") {
        Some("Commander Lilith & the Fight for Sanctuary")
    } else if lower_outpost.starts_with("testingzone_") {
        Some("The Raid on Digistruct Peak")
    } else if lower_outpost.starts_with("hunger_")
        || lower_outpost.starts_with("allium_")
        || lower_outpost.starts_with("nast_")
        || lower_outpost.starts_with("easter_")
        || lower_outpost.starts_with("xmas_")
        || lower_outpost.starts_with("vday_")
    {
        Some("Headhunter")
    } else {
        None
    };

    let is_generic_biome = matches!(
        cat,
        "" | "Sanctuary Hub"
            | "Glacial Snow"
            | "Tundra"
            | "Arid Badlands"
            | "Industrial"
            | "Cave Facility"
            | "Front End"
    );

    if let Some(dlc) = dlc_from_prefix {
        if is_generic_biome || cat.eq_ignore_ascii_case(FAST_TRAVEL_BASE_GAME_SECTION) {
            return dlc.to_string();
        }
    }
    if is_generic_biome {
        FAST_TRAVEL_BASE_GAME_SECTION.to_string()
    } else if cat.eq_ignore_ascii_case(FAST_TRAVEL_BASE_GAME_SECTION) {
        FAST_TRAVEL_BASE_GAME_SECTION.to_string()
    } else {
        cat.to_string()
    }
}

fn is_recognized_bl2_section_label(label: &str) -> bool {
    label.eq_ignore_ascii_case(FAST_TRAVEL_BASE_GAME_SECTION)
        || label.eq_ignore_ascii_case("Captain Scarlett and her Pirate's Booty")
        || label.eq_ignore_ascii_case("Mr. Torgue's Campaign of Carnage")
        || label.eq_ignore_ascii_case("Sir Hammerlock's Big Game Hunt")
        || label.eq_ignore_ascii_case("Tiny Tina's Assault on Dragon Keep")
        || label.eq_ignore_ascii_case("Commander Lilith & the Fight for Sanctuary")
        || label.eq_ignore_ascii_case("The Raid on Digistruct Peak")
        || label.eq_ignore_ascii_case("Headhunter")
}

/// Decides whether `GameOrder` list rendering should insert non-selectable cyan campaign/DLC
/// section header rows (`"Borderlands 2"`, DLC packs), preserving 100% backwards compatibility
/// with single-synthetic-category legacy fixtures while matching `02_real_fast_travel_menu.png`
/// automatically whenever `"Borderlands 2"`, BL2 DLCs, or 2+ distinct categories are present.
pub fn should_emit_dlc_section_headers(
    state: &FastTravelMenuState,
    override_mode: Option<bool>,
) -> bool {
    if state.sort_mode != FastTravelSortMode::GameOrder || state.locations.is_empty() {
        return false;
    }
    if let Some(explicit) = override_mode {
        return explicit;
    }
    if state
        .category_header
        .trim()
        .eq_ignore_ascii_case(FAST_TRAVEL_BASE_GAME_SECTION)
    {
        return true;
    }
    let mut distinct_sections: Vec<String> = Vec::new();
    for loc in &state.locations {
        let sec = canonical_dlc_section_label(&loc.category, &loc.outpost_name);
        if is_recognized_bl2_section_label(&sec) {
            return true;
        }
        if !distinct_sections
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&sec))
        {
            distinct_sections.push(sec);
        }
    }
    distinct_sections.len() >= 2
}

/// Builds the exact ordered [`FastTravelDisplayRow`] sequence pushed to `teleport.listPanel`.
///
/// - In `GameOrder` with `include_section_headers == true`: groups locations by campaign/DLC
///   section (`"Borderlands 2"` first, then DLC/expansion sections in deterministic order of first
///   appearance), placing a cyan (`0x51AAD6`, `disabled = true`) `SectionHeader` before each
///   group and indenting location labels with [`FAST_TRAVEL_LOCATION_INDENT`] (`"  "`), matching
///   `02_real_fast_travel_menu.png`.
/// - In `GameOrder` with `include_section_headers == false`: emits unindented `Location` rows in
///   `state.locations` order.
/// - In `Alphabetical`: omits all section headers and sorts destination rows case-insensitively
///   by `display_name` (matching `FastTravelStationGFxMovie.UpdateLocationDisplayNamesAlphabetical`).
pub fn build_fast_travel_display_rows(
    state: &FastTravelMenuState,
    include_section_headers: bool,
) -> Vec<FastTravelDisplayRow> {
    if state.locations.is_empty() {
        return Vec::new();
    }
    if state.sort_mode == FastTravelSortMode::Alphabetical {
        let indent = if include_section_headers {
            FAST_TRAVEL_LOCATION_INDENT
        } else {
            ""
        };
        return state
            .display_order_indices()
            .into_iter()
            .filter_map(|loc_idx| {
                let loc = state.locations.get(loc_idx)?;
                Some(FastTravelDisplayRow::Location {
                    location_index: loc_idx,
                    formatted_label: format!("{indent}{}", loc.display_name),
                    outpost_blob: resolve_map_blob_name(&loc.outpost_name, &loc.id),
                    is_current: loc.is_current,
                    is_waypoint: loc.is_waypoint,
                })
            })
            .collect();
    }

    if !include_section_headers {
        return state
            .locations
            .iter()
            .enumerate()
            .map(|(loc_idx, loc)| FastTravelDisplayRow::Location {
                location_index: loc_idx,
                formatted_label: loc.display_name.clone(),
                outpost_blob: resolve_map_blob_name(&loc.outpost_name, &loc.id),
                is_current: loc.is_current,
                is_waypoint: loc.is_waypoint,
            })
            .collect();
    }

    // Group locations by canonical section while keeping `"Borderlands 2"` first and preserving
    // deterministic order of first appearance for all subsequent DLC / expansion sections.
    let mut section_order: Vec<String> = Vec::new();
    let mut section_buckets: Vec<Vec<usize>> = Vec::new();
    for (loc_idx, loc) in state.locations.iter().enumerate() {
        let sec = canonical_dlc_section_label(&loc.category, &loc.outpost_name);
        if let Some(pos) = section_order
            .iter()
            .position(|existing| existing.eq_ignore_ascii_case(&sec))
        {
            if let Some(bucket) = section_buckets.get_mut(pos) {
                bucket.push(loc_idx);
            }
        } else {
            section_order.push(sec);
            section_buckets.push(vec![loc_idx]);
        }
    }

    // Move `"Borderlands 2"` to the front if present after a DLC entry.
    if let Some(base_pos) = section_order
        .iter()
        .position(|s| s.eq_ignore_ascii_case(FAST_TRAVEL_BASE_GAME_SECTION))
        && base_pos > 0
    {
        let label = section_order.remove(base_pos);
        let bucket = section_buckets.remove(base_pos);
        section_order.insert(0, label);
        section_buckets.insert(0, bucket);
    }

    let mut rows = Vec::with_capacity(state.locations.len() + section_order.len());
    for (label, indices) in section_order.into_iter().zip(section_buckets) {
        rows.push(FastTravelDisplayRow::SectionHeader { label });
        for loc_idx in indices {
            let Some(loc) = state.locations.get(loc_idx) else {
                continue;
            };
            rows.push(FastTravelDisplayRow::Location {
                location_index: loc_idx,
                formatted_label: format!("{FAST_TRAVEL_LOCATION_INDENT}{}", loc.display_name),
                outpost_blob: resolve_map_blob_name(&loc.outpost_name, &loc.id),
                is_current: loc.is_current,
                is_waypoint: loc.is_waypoint,
            });
        }
    }
    rows
}

/// Formats a location's missions for the 4-line `WHILE YOU'RE THERE...` panel
/// (`teleport.locationMissions`), ordering turn-in and active plot missions ahead of undiscovered
/// (`New`) missions (`02_real_fast_travel_menu.png`) and appending `"And Much More!"` with
/// [`FastTravelMissionIcon::More`] in slot 4 whenever more than 4 missions exist
/// (`Default__FastTravelStationGFxMovie.LocationMissionTeaser`).
pub fn format_location_missions_for_panel(
    missions: &[FastTravelMissionEntry],
) -> Vec<FastTravelMissionEntry> {
    if missions.is_empty() {
        return Vec::new();
    }
    let priority = |icon: FastTravelMissionIcon| -> u8 {
        match icon {
            FastTravelMissionIcon::TurnIn => 0,
            FastTravelMissionIcon::InProgressPlot => 1,
            FastTravelMissionIcon::InProgress => 2,
            FastTravelMissionIcon::New => 3,
            FastTravelMissionIcon::More => 4,
            FastTravelMissionIcon::None => 5,
        }
    };
    let mut ordered: Vec<(usize, &FastTravelMissionEntry)> =
        missions.iter().enumerate().collect();
    ordered.sort_by_key(|&(orig_idx, m)| (priority(m.icon), orig_idx));

    if ordered.len() <= FAST_TRAVEL_MAX_MISSION_LINES {
        return ordered.into_iter().map(|(_, m)| m.clone()).collect();
    }

    let mut out: Vec<FastTravelMissionEntry> = ordered
        .into_iter()
        .take(FAST_TRAVEL_MAX_MISSION_LINES - 1)
        .map(|(_, m)| m.clone())
        .collect();
    out.push(FastTravelMissionEntry {
        title: FAST_TRAVEL_MISSION_TEASER_MORE.to_string(),
        icon: FastTravelMissionIcon::More,
    });
    out
}

/// Computes the exact viewport slice and scrollbar thumb fractions for `rows` keeping
/// `selected_location_index` visible AND anchoring any immediately preceding campaign/DLC
/// `SectionHeader` into view when selecting the first destination of a group (matching
/// `FastTravelStationGFxMovie.ScrollLocationListUp` and `02_real_fast_travel_menu.png`).
pub fn fast_travel_viewport_slice(
    rows: &[FastTravelDisplayRow],
    selected_location_index: usize,
    previous_top: usize,
    visible_rows: usize,
) -> FastTravelViewportSlice {
    let total_rows = rows.len();
    if visible_rows == 0 || total_rows == 0 {
        return FastTravelViewportSlice {
            scroll_top: 0,
            total_rows,
            visible_rows,
            has_more_up: false,
            has_more_down: false,
            selected_display_row: None,
            thumb_start_frac: 0.0,
            thumb_size_frac: 1.0,
        };
    }

    let selected_display_row = rows
        .iter()
        .position(|r| r.location_index() == Some(selected_location_index))
        .or_else(|| rows.iter().position(|r| !r.is_section_header()));

    let max_top = total_rows.saturating_sub(visible_rows);
    let mut top = previous_top.min(max_top);

    if let Some(sel_row) = selected_display_row {
        // Anchor a section header immediately above `sel_row` when scrolling upward (or at top of
        // the list, e.g. `"Borderlands 2"` at row 0 above row 1).
        let header_above = sel_row > 0 && rows[sel_row - 1].is_section_header();
        if sel_row == 1 && header_above {
            top = 0;
        } else if sel_row < top {
            top = if header_above { sel_row - 1 } else { sel_row };
        } else if header_above && sel_row - 1 < top {
            top = sel_row - 1;
        } else if sel_row >= top.saturating_add(visible_rows) {
            top = sel_row.saturating_add(1).saturating_sub(visible_rows);
        }
        top = top.min(max_top);
    }

    let has_more_up = top > 0;
    let has_more_down = top.saturating_add(visible_rows) < total_rows;
    let thumb_size_frac = if total_rows <= visible_rows {
        1.0
    } else {
        (visible_rows as f32 / total_rows as f32).clamp(0.08, 1.0)
    };
    let thumb_start_frac = if max_top == 0 {
        0.0
    } else {
        ((top as f32 / max_top as f32) * (1.0 - thumb_size_frac)).clamp(0.0, 1.0)
    };

    FastTravelViewportSlice {
        scroll_top: top,
        total_rows,
        visible_rows,
        has_more_up,
        has_more_down,
        selected_display_row,
        thumb_start_frac,
        thumb_size_frac,
    }
}

/// Formats the Flash-escaped `$WillowBody` confirm prompt bar shown when awaiting explicit travel
/// confirmation (`UNVERIFIED` host wording).
pub fn format_fast_travel_confirm_prompt_html(prompt: &FastTravelConfirmPrompt) -> String {
    let text = format!(
        "TRAVEL TO {}?   [Enter] Confirm   [Escape] Cancel",
        prompt.display_name
    );
    format!(
        "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"#FFD100\">{}</font></p>",
        escape_flash_html(&text)
    )
}

/// Formats the universal `#A4E8F3` `SIZE="15"` footer tooltip HTML bar for `teleport.tooltips.tooltips`
/// (`UNVERIFIED` host wording).
pub fn format_fast_travel_tooltip_html(status_note: Option<&str>) -> String {
    let base = "[Enter] Travel   [Escape] Close   [Q] Sort";
    let bar = match status_note.filter(|s| !s.trim().is_empty()) {
        Some(note) => format!("{note}   |   {base}"),
        None => base.to_string(),
    };
    format!(
        "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}</font></p>",
        escape_flash_html(&bar)
    )
}

/// Formats the left-panel list header (`teleport.listPanel.header`) from category & sort mode
/// (`UNVERIFIED` host layout).
pub fn format_fast_travel_list_header(category: &str, sort_mode: FastTravelSortMode) -> String {
    let cat = category.trim();
    if cat.is_empty() {
        sort_mode.header_suffix().to_string()
    } else if sort_mode == FastTravelSortMode::Alphabetical {
        format!("{cat} (A-Z)")
    } else {
        cat.to_string()
    }
}

/// Formats a location row label with an explicit `[CURRENT]` badge when the player is standing in
/// that map (`UNVERIFIED` host wording).
pub fn format_fast_travel_location_label(loc: &FastTravelLocationEntry) -> String {
    if loc.is_current {
        format!("{} [CURRENT]", loc.display_name)
    } else {
        loc.display_name.clone()
    }
}

/// Resolves the highest-priority mission-objective / tracked-waypoint indicator badge for `loc`
/// (`TurnIn` > `InProgressPlot` > `InProgress` > `New` > `More`; `UNVERIFIED`).
pub fn resolve_destination_mission_badge(
    loc: &FastTravelLocationEntry,
) -> Option<FastTravelMissionBadge> {
    let icon_priority = |icon: FastTravelMissionIcon| -> u8 {
        match icon {
            FastTravelMissionIcon::TurnIn => 5,
            FastTravelMissionIcon::InProgressPlot => 4,
            FastTravelMissionIcon::InProgress => 3,
            FastTravelMissionIcon::New => 2,
            FastTravelMissionIcon::More => 1,
            FastTravelMissionIcon::None => 0,
        }
    };
    let best_icon = loc
        .missions
        .iter()
        .map(|m| m.icon)
        .filter(|&icon| icon != FastTravelMissionIcon::None)
        .max_by_key(|&icon| icon_priority(icon));

    if !loc.is_waypoint && best_icon.is_none() {
        return None;
    }
    let icon = best_icon.unwrap_or(FastTravelMissionIcon::InProgressPlot);
    let indicator_tag = match (loc.is_waypoint, icon) {
        (true, FastTravelMissionIcon::TurnIn) => "[TRACKED - TURN IN]",
        (true, _) => "[TRACKED]",
        (false, FastTravelMissionIcon::TurnIn) => "[TURN IN]",
        (false, FastTravelMissionIcon::InProgressPlot | FastTravelMissionIcon::InProgress) => {
            "[MISSION]"
        }
        (false, FastTravelMissionIcon::New) => "[NEW MISSION]",
        (false, FastTravelMissionIcon::More | FastTravelMissionIcon::None) => "[MISSIONS]",
    };
    let color_hex = if loc.is_waypoint && icon != FastTravelMissionIcon::TurnIn {
        0xFFD100
    } else {
        icon.text_color()
    };
    Some(FastTravelMissionBadge {
        icon,
        is_tracked_waypoint: loc.is_waypoint,
        mission_count: loc.missions.len(),
        indicator_tag,
        color_hex,
    })
}

/// Formats a Fast Travel destination row label combining active-mission indicator badge and
/// [`FastTravelDestinationStatus`] tag (`[CURRENT LOCATION]` / `[LOCKED]`; `UNVERIFIED`).
pub fn format_fast_travel_location_badge_label(
    loc: &FastTravelLocationEntry,
    status: FastTravelDestinationStatus,
) -> String {
    let mut out = loc.display_name.clone();
    if status != FastTravelDestinationStatus::Locked
        && let Some(badge) = resolve_destination_mission_badge(loc)
    {
        out.push(' ');
        out.push_str(badge.indicator_tag);
    }
    out.push_str(status.row_suffix());
    out
}

/// Formats the `#A4E8F3` `SIZE="15"` footer tooltip HTML bar taking destination status
/// (`CurrentLocation`, `Locked`, tracked mission) and optional `status_note` override into account
/// (`UNVERIFIED` host wording).
pub fn format_fast_travel_status_tooltip_html(
    loc: Option<&FastTravelLocationEntry>,
    status: Option<FastTravelDestinationStatus>,
    status_note: Option<&str>,
) -> String {
    if let Some(note) = status_note.filter(|s| !s.trim().is_empty()) {
        return format_fast_travel_tooltip_html(Some(note));
    }
    let derived = match (loc, status) {
        (_, Some(FastTravelDestinationStatus::CurrentLocation)) => {
            Some("CURRENT LOCATION (Self-travel disabled)".to_string())
        }
        (_, Some(FastTravelDestinationStatus::Locked)) => {
            Some("LOCKED (Undiscovered station)".to_string())
        }
        (Some(entry), _) => resolve_destination_mission_badge(entry).and_then(|b| {
            if b.is_tracked_waypoint {
                let first_title = entry
                    .missions
                    .first()
                    .map(|m| m.title.as_str())
                    .unwrap_or("Active Objective");
                Some(format!("{} {first_title}", b.indicator_tag))
            } else {
                None
            }
        }),
        _ => None,
    };
    format_fast_travel_tooltip_html(derived.as_deref())
}

/// Formats the left-panel list header for a [`FastTravelSliceSortMode`] (`UNVERIFIED` host wording).
pub fn format_fast_travel_list_header_for_slice(
    category: &str,
    sort: FastTravelSliceSortMode,
) -> String {
    let cat = category.trim();
    if cat.is_empty() {
        sort.header_suffix().to_string()
    } else {
        format!("{cat} ({})", sort.label())
    }
}

/// Computes the top scroll index for a list of `row_count` items with `visible_rows` slots keeping
/// `selected` visible (`UNVERIFIED`).
pub fn fast_travel_scroll_top(
    row_count: usize,
    selected: usize,
    previous_top: usize,
    visible_rows: usize,
) -> usize {
    if visible_rows == 0 || row_count == 0 {
        return 0;
    }
    let max_top = row_count.saturating_sub(visible_rows);
    let mut top = previous_top.min(max_top);
    let sel = selected.min(row_count.saturating_sub(1));
    if sel < top {
        top = sel;
    } else if sel >= top.saturating_add(visible_rows) {
        top = sel.saturating_add(1).saturating_sub(visible_rows);
    }
    top
}

fn hash_fast_travel_state(state: &FastTravelMenuState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, &[u8::from(state.open)]);
    mix(&mut h, &(state.selected as u64).to_le_bytes());
    mix(
        &mut h,
        &[match state.sort_mode {
            FastTravelSortMode::GameOrder => 0,
            FastTravelSortMode::Alphabetical => 1,
        }],
    );
    mix(&mut h, state.category_header.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, &(state.locations.len() as u64).to_le_bytes());
    for loc in &state.locations {
        mix(&mut h, loc.id.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.display_name.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.outpost_name.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.category.as_bytes());
        mix(&mut h, &[u8::from(loc.is_current), u8::from(loc.is_waypoint)]);
        mix(&mut h, &(loc.missions.len() as u64).to_le_bytes());
        for m in &loc.missions {
            mix(&mut h, m.title.as_bytes());
            mix(&mut h, &[m.icon.swf_index() as u8]);
        }
    }
    if let Some(ref note) = state.status_note {
        mix(&mut h, &[1]);
        mix(&mut h, note.as_bytes());
    } else {
        mix(&mut h, &[0]);
    }
    h
}

fn hash_location_catalog(state: &FastTravelMenuState, include_headers: bool) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, &[u8::from(include_headers)]);
    mix(&mut h, state.category_header.as_bytes());
    mix(&mut h, &[0xfc]);
    mix(&mut h, &(state.locations.len() as u64).to_le_bytes());
    for loc in &state.locations {
        mix(&mut h, loc.id.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.display_name.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.outpost_name.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.category.as_bytes());
        mix(&mut h, &[u8::from(loc.is_current), u8::from(loc.is_waypoint)]);
        mix(&mut h, &(loc.missions.len() as u64).to_le_bytes());
        for m in &loc.missions {
            mix(&mut h, m.title.as_bytes());
            mix(&mut h, &[m.icon.swf_index() as u8]);
        }
    }
    h
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedRowState {
    visible: bool,
    is_header: bool,
    alpha_pct_hundredths: u16,
    disabled: bool,
    text_color: u32,
    is_current: bool,
    is_waypoint: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CachedPinState {
    visible: bool,
    disabled: bool,
    selected: bool,
    is_current: bool,
    is_waypoint: bool,
}

// ------------------------------------------------------------------------------------------------ Bl2FastTravelMovieDriver

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native
/// `UI_FastTravelStation.FastTravelStation` menu running inside [`RuffleMoviePlayer`].
pub struct Bl2FastTravelMovieDriver {
    movie: MovieHandle,
    booted: bool,
    boot_report: FastTravelBootReport,
    boot_diagnostics: FastTravelBootDiagnostics,
    tilt: Menu3dTilt,
    scroll_top: usize,
    hovered: Option<FastTravelClickTarget>,
    hit_rects: Vec<FastTravelHitRect>,
    /// Visible row slot (`0..FAST_TRAVEL_VISIBLE_ROWS`) for each `LocationRow` entry in
    /// [`Self::hit_rects`], so `hit_test` always resolves live display rows even after a sort
    /// toggle or list shrink before the next `sync_state`.
    hit_row_slots: Vec<Option<usize>>,
    dlc_section_headers_override: Option<bool>,
    confirm_prompt: Option<FastTravelConfirmPrompt>,
    last_catalog_hash: Option<u64>,
    last_sort_mode: Option<FastTravelSortMode>,
    last_state_hash: Option<u64>,
    last_open: Option<bool>,
    intro_tweens_settled: bool,
    clip_presence_cache: BTreeMap<String, bool>,
    last_header_label: Option<String>,
    last_tooltip_html: Option<String>,
    last_selected_map_outpost: Option<String>,
    last_waypoint_map_outpost: Option<String>,
    last_pushed_scroll_pos: Option<usize>,
    last_pushed_selected_display: Option<usize>,
    last_pushed_more_up: Option<bool>,
    last_pushed_more_down: Option<bool>,
    last_pushed_training_visible: Option<bool>,
    last_pushed_rows: Vec<Option<CachedRowState>>,
    last_pushed_missions_visible: Option<bool>,
    last_pushed_missions_key: Option<Vec<(String, u8)>>,
    last_pushed_pins: BTreeMap<String, CachedPinState>,
    locked_location_ids: BTreeSet<String>,
    warp_banner: FastTravelWarpBannerState,
    slice_sort_mode: Option<FastTravelSliceSortMode>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2FastTravelMovieDriver {
    /// Creates a new driver bound to a loaded `UI_FastTravelStation/FastTravelStation.swf`
    /// [`MovieHandle`].
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            boot_report: FastTravelBootReport::default(),
            boot_diagnostics: FastTravelBootDiagnostics::default(),
            tilt: Menu3dTilt::from_movie_pose(
                DEFAULT_FAST_TRAVEL_Y_ROTATION_DEG,
                FAST_TRAVEL_STAGE_WIDTH * 0.5,
                FAST_TRAVEL_STAGE_HEIGHT * 0.5,
            ),
            scroll_top: 0,
            hovered: None,
            hit_rects: Vec::new(),
            hit_row_slots: Vec::new(),
            dlc_section_headers_override: None,
            confirm_prompt: None,
            last_catalog_hash: None,
            last_sort_mode: None,
            last_state_hash: None,
            last_open: None,
            intro_tweens_settled: false,
            clip_presence_cache: BTreeMap::new(),
            last_header_label: None,
            last_tooltip_html: None,
            last_selected_map_outpost: None,
            last_waypoint_map_outpost: None,
            last_pushed_scroll_pos: None,
            last_pushed_selected_display: None,
            last_pushed_more_up: None,
            last_pushed_more_down: None,
            last_pushed_training_visible: None,
            last_pushed_rows: vec![None; FAST_TRAVEL_VISIBLE_ROWS],
            last_pushed_missions_visible: None,
            last_pushed_missions_key: None,
            last_pushed_pins: BTreeMap::new(),
            locked_location_ids: BTreeSet::new(),
            warp_banner: FastTravelWarpBannerState::idle(),
            slice_sort_mode: None,
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] driven by this Fast Travel driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once [`Self::boot`] has succeeded.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Clip availability detected during [`Self::boot`].
    pub const fn boot_report(&self) -> FastTravelBootReport {
        self.boot_report
    }

    /// Structured boot diagnostics and fallback telemetry (`UNVERIFIED` host budget).
    pub fn boot_diagnostics(&self) -> &FastTravelBootDiagnostics {
        &self.boot_diagnostics
    }

    /// True when Fast Travel has entered structured fallback UI mode (timeout or missing clip).
    pub const fn is_fallback_active(&self) -> bool {
        self.boot_diagnostics.fallback_active
    }

    /// Transitions the driver into structured fallback UI mode and populates fallback list/sort/
    /// close hitboxes so keyboard, gamepad, and pointer navigation across all stations stay live.
    pub fn enter_fallback_mode(
        &mut self,
        state: FastTravelBootState,
        reason: impl Into<String>,
        menu_state: &FastTravelMenuState,
    ) {
        let resolved_state = if state.is_fallback() {
            state
        } else {
            FastTravelBootState::FallbackTimeout
        };
        let reason_str = reason.into();
        self.boot_diagnostics.state = resolved_state;
        self.boot_diagnostics.fallback_active = true;
        self.boot_diagnostics.fallback_reason = Some(if reason_str.trim().is_empty() {
            "fast travel entered fallback UI without explicit reason".to_string()
        } else {
            reason_str
        });
        self.populate_fallback_hit_rects(menu_state);
    }

    /// Rebuilds deterministic fallback hitboxes (`FALLBACK_LIST_*`, `FALLBACK_SORT_RECT`,
    /// `FALLBACK_CLOSE_RECT`) without querying AVM1 so navigation works cleanly when SWF clips are
    /// absent or timed out.
    pub fn populate_fallback_hit_rects(&mut self, state: &FastTravelMenuState) {
        self.hit_rects.clear();
        self.hit_row_slots.clear();
        if !state.open {
            return;
        }
        let include_headers =
            should_emit_dlc_section_headers(state, self.dlc_section_headers_override);
        let display_rows = build_fast_travel_display_rows(state, include_headers);
        let max_scroll = display_rows.len().saturating_sub(FAST_TRAVEL_VISIBLE_ROWS);
        self.scroll_top = self.scroll_top.min(max_scroll);
        let end = self
            .scroll_top
            .saturating_add(FAST_TRAVEL_VISIBLE_ROWS)
            .min(display_rows.len());
        for (slot, disp_idx) in (self.scroll_top..end).enumerate() {
            let Some(loc_idx) = display_rows.get(disp_idx).and_then(|r| r.location_index()) else {
                continue;
            };
            let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
            self.hit_rects.push(FastTravelHitRect {
                target: FastTravelClickTarget::LocationRow(loc_idx),
                screen_rect: [
                    FALLBACK_LIST_X0,
                    y0,
                    FALLBACK_LIST_X1,
                    y0 + FALLBACK_LIST_ROW_HEIGHT,
                ],
            });
            self.hit_row_slots.push(Some(slot));
        }
        self.hit_rects.push(FastTravelHitRect {
            target: FastTravelClickTarget::SortButton,
            screen_rect: FALLBACK_SORT_RECT,
        });
        self.hit_row_slots.push(None);
        self.hit_rects.push(FastTravelHitRect {
            target: FastTravelClickTarget::CloseButton,
            screen_rect: FALLBACK_CLOSE_RECT,
        });
        self.hit_row_slots.push(None);
    }

    /// Runs [`Self::boot`] and enters structured fallback UI mode (with populated fallback
    /// hitboxes) instead of propagating an error if the boot budget expires.
    pub fn boot_or_fallback(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FastTravelMenuState,
    ) -> FastTravelBootReport {
        if self.booted || self.boot_diagnostics.fallback_active {
            if self.boot_diagnostics.fallback_active {
                self.populate_fallback_hit_rects(state);
            }
            return self.boot_report;
        }
        match self.boot(player) {
            Ok(report) => {
                if self.boot_diagnostics.fallback_active {
                    self.populate_fallback_hit_rects(state);
                }
                report
            }
            Err(err) => {
                let fallback_state = if self.boot_diagnostics.state.is_fallback() {
                    self.boot_diagnostics.state
                } else {
                    FastTravelBootState::FallbackTimeout
                };
                self.enter_fallback_mode(fallback_state, err.to_string(), state);
                self.boot_report
            }
        }
    }

    /// Resets boot flags, diagnostics, hitboxes, scroll/selection caches, and pending confirmation
    /// state cleanly when reopening Fast Travel or traveling to a new map.
    pub fn reset_for_reopen(&mut self) {
        self.booted = false;
        self.boot_report = FastTravelBootReport::default();
        self.boot_diagnostics = FastTravelBootDiagnostics::default();
        self.scroll_top = 0;
        self.hovered = None;
        self.hit_rects.clear();
        self.hit_row_slots.clear();
        self.confirm_prompt = None;
        self.last_catalog_hash = None;
        self.last_sort_mode = None;
        self.last_state_hash = None;
        self.last_open = None;
        self.intro_tweens_settled = false;
        self.clip_presence_cache.clear();
        self.settle_frames_remaining = 0;
        self.last_frames_stepped = 0;
        self.reset_granular_push_caches();
    }

    /// Current stage-space 3D perspective tilt (`teleport._yrotation`, default `6.0 deg`).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// True while booting or settling before returning to 0-render idle caching.
    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// Currently projected `950x665` stage-space hitboxes.
    pub fn hit_rects(&self) -> &[FastTravelHitRect] {
        &self.hit_rects
    }

    /// Most recently hovered interactive target from [`Self::pointer_move`].
    pub const fn hovered_target(&self) -> Option<FastTravelClickTarget> {
        self.hovered
    }

    /// Current warp-countdown / cancel banner state (`UNVERIFIED` host UI state).
    pub fn warp_banner(&self) -> &FastTravelWarpBannerState {
        &self.warp_banner
    }

    /// Updates the active warp-countdown / cancel banner state, forcing a diff sync if its banner
    /// text changed (`UNVERIFIED`).
    pub fn set_warp_banner(&mut self, banner: FastTravelWarpBannerState) {
        if self.warp_banner != banner {
            self.warp_banner = banner;
            self.last_state_hash = None;
        }
    }

    /// Advances the active warp countdown by `dt_seconds` (safe against `NaN`/`±Inf`/negative `dt`).
    /// Returns `true` when the countdown finishes and transitions to `ReadyToWarp`.
    pub fn tick_warp_banner(&mut self, dt_seconds: f32) -> bool {
        let prev_text = self.warp_banner.banner_text();
        let ready = self.warp_banner.tick(dt_seconds);
        if self.warp_banner.banner_text() != prev_text {
            self.last_state_hash = None;
        }
        ready
    }

    /// Cancels an active warp countdown and surfaces the cancel banner on next sync (`UNVERIFIED`).
    pub fn cancel_warp_banner(&mut self) -> bool {
        let cancelled = self.warp_banner.cancel();
        if cancelled {
            self.last_state_hash = None;
        }
        cancelled
    }

    /// Optional active 4-mode [`FastTravelSliceSortMode`] tracked on this driver (`UNVERIFIED`).
    pub const fn slice_sort_mode(&self) -> Option<FastTravelSliceSortMode> {
        self.slice_sort_mode
    }

    /// Sets the active 4-mode [`FastTravelSliceSortMode`] (`UNVERIFIED`).
    pub fn set_slice_sort_mode(&mut self, mode: Option<FastTravelSliceSortMode>) {
        if self.slice_sort_mode != mode {
            self.slice_sort_mode = mode;
            self.last_state_hash = None;
        }
    }

    /// Cycles the driver's [`FastTravelSliceSortMode`] deterministically through all 4 modes
    /// (`StoryOrder -> SanctuaryFirst -> Alphabetical -> DiscoveredFirst -> StoryOrder`).
    pub fn cycle_slice_sort_mode(&mut self) -> FastTravelSliceSortMode {
        let next = self
            .slice_sort_mode
            .map_or(FastTravelSliceSortMode::StoryOrder, FastTravelSliceSortMode::next);
        self.slice_sort_mode = Some(next);
        self.last_state_hash = None;
        next
    }

    /// Replaces the set of locked/undiscovered location IDs that display a dimmed `"LOCKED"`
    /// badge and cannot be activated by pointer click. Invalidates the diff cache ONLY when the
    /// set actually changes (zero idle churn; `UNVERIFIED`).
    pub fn set_locked_location_ids(&mut self, ids: BTreeSet<String>) {
        if self.locked_location_ids != ids {
            self.locked_location_ids = ids;
            self.last_state_hash = None;
        }
    }

    /// Currently locked/undiscovered location IDs tracked by this driver (`UNVERIFIED`).
    pub fn locked_location_ids(&self) -> &BTreeSet<String> {
        &self.locked_location_ids
    }

    /// True when `location_id` is currently marked locked/undiscovered on this driver.
    pub fn is_location_locked(&self, location_id: &str) -> bool {
        self.locked_location_ids.contains(location_id)
    }

    /// Resolves the [`FastTravelDestinationStatus`] badge for `loc` under this driver's lock set
    /// (`UNVERIFIED`).
    pub fn destination_status_for(&self, loc: &FastTravelLocationEntry) -> FastTravelDestinationStatus {
        let locked = self.is_location_locked(&loc.id);
        loc.destination_status(!locked, false)
    }

    /// Overrides whether `GameOrder` list rendering interleaves non-selectable cyan campaign/DLC
    /// section headers (`Some(true)` always on, `Some(false)` always off, `None` automatic).
    /// Invalidates the diff cache only when changed (0 idle churn).
    pub fn set_dlc_section_headers(&mut self, enabled: Option<bool>) {
        if self.dlc_section_headers_override != enabled {
            self.dlc_section_headers_override = enabled;
            self.last_state_hash = None;
        }
    }

    /// Current DLC section-header override (`None` = automatic BL2 detection).
    pub const fn dlc_section_headers(&self) -> Option<bool> {
        self.dlc_section_headers_override
    }

    /// Currently active travel confirmation prompt awaiting `[Enter]` confirm or `[Escape]` cancel.
    pub fn confirm_prompt(&self) -> Option<&FastTravelConfirmPrompt> {
        self.confirm_prompt.as_ref()
    }

    /// Arms a travel confirmation prompt for `state.selected`, refusing `CurrentLocation` and
    /// `Locked` destinations cleanly. Invalidates the diff cache only when the prompt changes.
    pub fn request_confirm_selected(
        &mut self,
        state: &FastTravelMenuState,
    ) -> Result<&FastTravelConfirmPrompt, FastTravelTravelRefusal> {
        let idx = if state.locations.is_empty() {
            return Err(FastTravelTravelRefusal::Locked);
        } else {
            state.selected.min(state.locations.len() - 1)
        };
        let Some(loc) = state.locations.get(idx) else {
            return Err(FastTravelTravelRefusal::Locked);
        };
        match self.destination_status_for(loc) {
            FastTravelDestinationStatus::CurrentLocation => {
                Err(FastTravelTravelRefusal::CurrentLocation)
            }
            FastTravelDestinationStatus::Locked => Err(FastTravelTravelRefusal::Locked),
            FastTravelDestinationStatus::Discovered => {
                let next = FastTravelConfirmPrompt {
                    location_index: idx,
                    location_id: loc.id.clone(),
                    display_name: loc.display_name.clone(),
                    outpost_name: loc.outpost_name.clone(),
                };
                if self.confirm_prompt.as_ref() != Some(&next) {
                    self.last_state_hash = None;
                    return Ok(self.confirm_prompt.insert(next));
                }
                Ok(self.confirm_prompt.get_or_insert(next))
            }
        }
    }

    /// Confirms the armed travel prompt (re-validating against current lock and current-location
    /// state) and returns [`FastTravelAction::Travel`], clearing the prompt cleanly.
    pub fn confirm_pending_travel(
        &mut self,
        state: &FastTravelMenuState,
    ) -> Option<FastTravelAction> {
        let pending = self.confirm_prompt.take()?;
        self.last_state_hash = None;
        let loc = state.locations.get(pending.location_index)?;
        if loc.id != pending.location_id
            || self.destination_status_for(loc) != FastTravelDestinationStatus::Discovered
        {
            return None;
        }
        Some(FastTravelAction::Travel {
            location_index: pending.location_index,
            location_id: loc.id.clone(),
            outpost_name: loc.outpost_name.clone(),
            display_name: loc.display_name.clone(),
        })
    }

    /// Cancels any active travel confirmation prompt, returning `true` if one was cleared.
    pub fn cancel_confirm_prompt(&mut self) -> bool {
        if self.confirm_prompt.take().is_some() {
            self.last_state_hash = None;
            true
        } else {
            false
        }
    }

    /// Computes the live viewport slice (`scroll_top`, `moreUp`/`moreDown`, scrollbar thumb) for
    /// `state` using this driver's active DLC section-header mode and current `scroll_top`.
    pub fn scroll_viewport_slice(&self, state: &FastTravelMenuState) -> FastTravelViewportSlice {
        let include_headers =
            should_emit_dlc_section_headers(state, self.dlc_section_headers_override);
        let rows = build_fast_travel_display_rows(state, include_headers);
        let sel_idx = if state.locations.is_empty() {
            0
        } else {
            state.selected.min(state.locations.len() - 1)
        };
        fast_travel_viewport_slice(&rows, sel_idx, self.scroll_top, FAST_TRAVEL_VISIBLE_ROWS)
    }

    /// Advances selection by `delta_rows` (`+1` down, `-1` up) through visible display rows,
    /// skipping non-selectable campaign/DLC section headers and locked stations while keeping
    /// `scroll_top` anchored (matching `FastTravelStationGFxMovie.ScrollLocationListUp` / `Down`).
    /// Returns `true` if `state.selected` or `scroll_top` changed.
    pub fn scroll_by(&mut self, delta_rows: i32, state: &mut FastTravelMenuState) -> bool {
        if !state.open || state.locations.is_empty() || delta_rows == 0 {
            return false;
        }
        let include_headers =
            should_emit_dlc_section_headers(state, self.dlc_section_headers_override);
        let rows = build_fast_travel_display_rows(state, include_headers);
        let selectable: Vec<usize> = rows
            .iter()
            .filter_map(|r| {
                let loc_idx = r.location_index()?;
                let loc = state.locations.get(loc_idx)?;
                (!self.is_location_locked(&loc.id)).then_some(loc_idx)
            })
            .collect();
        if selectable.is_empty() {
            return false;
        }
        let prev_selected = state.selected;
        let prev_scroll = self.scroll_top;
        let cur_pos = selectable
            .iter()
            .position(|&i| i == state.selected)
            .unwrap_or(0) as i64;
        // Clamp (not wrap) on wheel scroll, matching real BL2 `ScrollLocationListUp`/`Down`.
        let next_pos = (cur_pos + i64::from(delta_rows))
            .clamp(0, (selectable.len() as i64) - 1) as usize;
        if let Some(&next_idx) = selectable.get(next_pos) {
            state.selected = next_idx;
        }
        let slice = fast_travel_viewport_slice(
            &rows,
            state.selected,
            self.scroll_top,
            FAST_TRAVEL_VISIBLE_ROWS,
        );
        self.scroll_top = slice.scroll_top;
        if state.selected != prev_selected {
            self.confirm_prompt = None;
        }
        state.selected != prev_selected || self.scroll_top != prev_scroll
    }

    /// Boots `FastTravelStation.swf` safely within [`FAST_TRAVEL_PREWARM_FRAMES`], jumps to the
    /// `"teleport"` frame (frame 3), forces all CLIK intro tweens to completion via
    /// `tweenEnd(true)` so release builds never freeze mid-tween, softens `ring`, hides
    /// `listPanel.training`, and probes all clips gracefully without panicking if optional clips
    /// are absent in synthetic mocks.
    pub fn boot(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<FastTravelBootReport, MovieError> {
        if self.booted {
            return Ok(self.boot_report);
        }
        self.boot_diagnostics = FastTravelBootDiagnostics::default();

        let mut loaded_ok = false;
        for _ in 0..FAST_TRAVEL_PREWARM_FRAMES {
            self.boot_diagnostics.ticks_elapsed =
                self.boot_diagnostics.ticks_elapsed.saturating_add(1);
            let total = self.get_number(player, "_totalframes")?;
            let loaded = self.get_number(player, "_framesloaded")?;
            if total.is_finite() && total > 0.0 && loaded.is_finite() && loaded >= total {
                loaded_ok = true;
                break;
            }
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        if !loaded_ok {
            let reason =
                "FastTravelStation movie did not finish loading frames within boot budget"
                    .to_string();
            self.boot_diagnostics.state = FastTravelBootState::FallbackTimeout;
            self.boot_diagnostics.frames_loaded_ok = false;
            self.boot_diagnostics.fallback_active = true;
            self.boot_diagnostics.fallback_reason = Some(reason.clone());
            return Err(MovieError::Backend(reason));
        }
        self.boot_diagnostics.frames_loaded_ok = true;

        // Advance to frame `"teleport"` (frame 3 in real `FastTravelStation.swf`).
        let total = self.get_number(player, "_totalframes")?;
        if total.is_finite() && total >= 3.0 {
            let _ = self.invoke_raw(
                player,
                "gotoAndStop",
                &[AsValue::String("teleport".to_string())],
            );
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
            if !self.clip_exists(player, "teleport")? {
                let _ = self.invoke_raw(player, "gotoAndStop", &[AsValue::Number(3.0)]);
                let _ = player.advance(self.movie, 1.0 / 24.0)?;
            }
        }

        let has_teleport = self.clip_exists(player, "teleport")?;
        let has_list_panel = has_teleport && self.clip_exists(player, "teleport.listPanel")?;
        let has_location_missions =
            has_teleport && self.clip_exists(player, "teleport.locationMissions")?;
        let has_maps = has_teleport && self.clip_exists(player, "teleport.maps")?;
        let has_tooltips = has_teleport
            && (self.clip_exists(player, "teleport.tooltips.tooltips")?
                || self.clip_exists(player, "teleport.tooltips")?);
        let has_close_button =
            has_teleport && self.clip_exists(player, "teleport.pcCloseButton")?;
        let has_sort_button =
            has_list_panel && self.clip_exists(player, "teleport.listPanel.pcSortButton")?;

        if !has_teleport {
            self.boot_diagnostics.record_missing_clip("teleport");
        } else {
            if !has_list_panel {
                self.boot_diagnostics
                    .record_missing_clip("teleport.listPanel");
            }
            if !has_location_missions {
                self.boot_diagnostics
                    .record_missing_clip("teleport.locationMissions");
            }
            if !has_maps {
                self.boot_diagnostics.record_missing_clip("teleport.maps");
            }
            if !has_tooltips {
                self.boot_diagnostics
                    .record_missing_clip("teleport.tooltips");
            }
            if !has_close_button {
                self.boot_diagnostics
                    .record_missing_clip("teleport.pcCloseButton");
            }
            if has_list_panel && !has_sort_button {
                self.boot_diagnostics
                    .record_missing_clip("teleport.listPanel.pcSortButton");
            }
        }

        if self.clip_exists(player, "ring")? {
            let _ = self.set_number(player, "ring._alpha", FAST_TRAVEL_RING_ALPHA);
        }
        if has_list_panel && self.clip_exists(player, "teleport.listPanel.training")? {
            let _ = self.set_bool(player, "teleport.listPanel.training._visible", false);
        }
        if has_teleport {
            self.finish_intro_tweens(player)?;
            // Scale and shift `teleport` slightly left so the Pandora map clears 3rd-person Maya
            // standing in profile on the right (`02_real_fast_travel_menu.png`; UNVERIFIED).
            let cur_x = self.get_number(player, "teleport._x")?;
            let cur_y = self.get_number(player, "teleport._y")?;
            if cur_x.is_finite() && cur_y.is_finite() {
                let _ = self.set_number(player, "teleport._xscale", FAST_TRAVEL_TELEPORT_SCALE_PCT);
                let _ = self.set_number(player, "teleport._yscale", FAST_TRAVEL_TELEPORT_SCALE_PCT);
                let _ = self.set_number(player, "teleport._x", cur_x + FAST_TRAVEL_TELEPORT_SHIFT_X);
                let _ = self.set_number(player, "teleport._y", cur_y + FAST_TRAVEL_TELEPORT_SHIFT_Y);
            }
            // Initialize header labels only when empty or unresolved `$<StringAliasMap:...>`
            // placeholders remain, preserving any `.int` localization already resolved into the SWF.
            if self.clip_exists(player, "teleport.fastTravelTab")?
                && self.needs_placeholder_fallback(player, "teleport.fastTravelTab.text")?
            {
                let _ = self.set_string(player, "teleport.fastTravelTab.text", "FAST TRAVEL");
            }
            if has_location_missions
                && self.clip_exists(player, "teleport.locationMissions.headerText")?
                && self.needs_placeholder_fallback(
                    player,
                    "teleport.locationMissions.headerText.text",
                )?
            {
                let _ = self.set_string(
                    player,
                    "teleport.locationMissions.headerText.text",
                    "WHILE YOU'RE THERE...",
                );
            }
            self.boot_diagnostics.state = FastTravelBootState::SwfReady;
            self.boot_diagnostics.fallback_active = false;
            self.boot_diagnostics.fallback_reason = None;
        } else {
            self.boot_diagnostics.state = FastTravelBootState::FallbackMissingClip;
            self.boot_diagnostics.fallback_active = true;
            self.boot_diagnostics.fallback_reason = Some(
                "FastTravelStation movie missing root clip teleport; active fallback UI renderer"
                    .to_string(),
            );
        }

        self.boot_report = FastTravelBootReport {
            has_teleport,
            has_list_panel,
            has_location_missions,
            has_maps,
            has_tooltips,
            has_close_button,
            has_sort_button,
        };
        self.update_3d_tilt(player)?;
        self.intro_tweens_settled = true;
        self.booted = true;
        self.settle_frames_remaining = FAST_TRAVEL_SETTLE_FRAMES;
        self.last_frames_stepped = player.frames_stepped(self.movie).unwrap_or(0);
        Ok(self.boot_report)
    }

    /// Diff-pushes `state` into the booted `UI_FastTravelStation.FastTravelStation` movie.
    ///
    /// Returns `Ok(true)` when state changed and was pushed into AVM1, or `Ok(false)` when
    /// skipped via diff-caching (issuing **0 AVM1 calls** once settled).
    pub fn sync_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FastTravelMenuState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            if self.boot_diagnostics.fallback_active {
                self.populate_fallback_hit_rects(state);
                return Ok(false);
            }
            self.boot(player)?;
        }

        let mut state_hash = hash_fast_travel_state(state);
        if let Some(banner) = self.warp_banner.banner_text() {
            for &b in banner.as_bytes() {
                state_hash ^= u64::from(b);
                state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        if let Some(mode) = self.slice_sort_mode {
            let tag = match mode {
                FastTravelSliceSortMode::StoryOrder => 11u8,
                FastTravelSliceSortMode::SanctuaryFirst => 12u8,
                FastTravelSliceSortMode::Alphabetical => 13u8,
                FastTravelSliceSortMode::DiscoveredFirst => 14u8,
            };
            state_hash ^= u64::from(tag);
            state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        state_hash ^= self.locked_location_ids.len() as u64;
        state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
        for locked_id in &self.locked_location_ids {
            for &b in locked_id.as_bytes() {
                state_hash ^= u64::from(b);
                state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            state_hash ^= 0xfdu64;
            state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let header_override_tag = match self.dlc_section_headers_override {
            None => 0u8,
            Some(false) => 1u8,
            Some(true) => 2u8,
        };
        state_hash ^= u64::from(header_override_tag);
        state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
        if let Some(ref confirm) = self.confirm_prompt {
            state_hash ^= 0x55u64;
            state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
            for &b in confirm.location_id.as_bytes() {
                state_hash ^= u64::from(b);
                state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            for &b in confirm.display_name.as_bytes() {
                state_hash ^= u64::from(b);
                state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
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
                    if self.boot_report.has_teleport {
                        self.finish_intro_tweens(player)?;
                    }
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets(player, state)?;
                }
            }
            return Ok(false);
        }

        self.sync_state_inner(player, state)?;
        self.last_state_hash = Some(state_hash);
        self.settle_frames_remaining = FAST_TRAVEL_SETTLE_FRAMES;
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player, state)?;
        Ok(true)
    }

    /// Hit-tests normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` without
    /// mutating `state`.
    pub fn hit_test(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &FastTravelMenuState,
    ) -> Option<FastTravelClickTarget> {
        if !state.open
            || !norm_x.is_finite()
            || !norm_y.is_finite()
            || !(0.0..=1.0).contains(&norm_x)
            || !(0.0..=1.0).contains(&norm_y)
        {
            return None;
        }
        let stage_x = norm_x * (FAST_TRAVEL_STAGE_WIDTH as f32);
        let stage_y = norm_y * (FAST_TRAVEL_STAGE_HEIGHT as f32);

        if !self.hit_rects.is_empty() {
            let include_headers =
                should_emit_dlc_section_headers(state, self.dlc_section_headers_override);
            let display_rows = build_fast_travel_display_rows(state, include_headers);
            for (i, hit) in self.hit_rects.iter().enumerate().rev() {
                if !point_in_rect(stage_x, stage_y, hit.screen_rect) {
                    continue;
                }
                match hit.target {
                    FastTravelClickTarget::LocationRow(cached_idx) => {
                        let resolved = self
                            .hit_row_slots
                            .get(i)
                            .and_then(|s| *s)
                            .map_or(Some(cached_idx), |slot| {
                                display_rows
                                    .get(self.scroll_top.saturating_add(slot))
                                    .and_then(FastTravelDisplayRow::location_index)
                            });
                        if let Some(loc_idx) = resolved
                            && loc_idx < state.locations.len()
                        {
                            return Some(FastTravelClickTarget::LocationRow(loc_idx));
                        }
                    }
                    FastTravelClickTarget::MapPin(loc_idx) => {
                        if loc_idx < state.locations.len() {
                            return Some(FastTravelClickTarget::MapPin(loc_idx));
                        }
                    }
                    other => return Some(other),
                }
            }
            return None;
        }

        // Fallback deterministic stage rects when queried before first sync.
        if point_in_rect(stage_x, stage_y, FALLBACK_CLOSE_RECT) {
            return Some(FastTravelClickTarget::CloseButton);
        }
        if point_in_rect(stage_x, stage_y, FALLBACK_SORT_RECT) {
            return Some(FastTravelClickTarget::SortButton);
        }
        let include_headers =
            should_emit_dlc_section_headers(state, self.dlc_section_headers_override);
        let display_rows = build_fast_travel_display_rows(state, include_headers);
        let visible = display_rows.len().min(FAST_TRAVEL_VISIBLE_ROWS);
        for (slot, row) in display_rows.iter().take(visible).enumerate() {
            let Some(loc_idx) = row.location_index() else {
                continue;
            };
            let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
            let rect = [
                FALLBACK_LIST_X0,
                y0,
                FALLBACK_LIST_X1,
                y0 + FALLBACK_LIST_ROW_HEIGHT,
            ];
            if point_in_rect(stage_x, stage_y, rect) {
                return Some(FastTravelClickTarget::LocationRow(loc_idx));
            }
        }
        None
    }

    /// Updates mouse hover state for normalized viewport coordinates `(norm_x, norm_y)` in
    /// `[0.0, 1.0]`. Hovering a location row or Pandora world-map pin moves `state.selected` to
    /// that location so the yellow highlight bar and mission summary follow the cursor.
    pub fn pointer_move(
        &mut self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FastTravelMenuState,
    ) -> Option<FastTravelClickTarget> {
        let target = self.hit_test(norm_x, norm_y, state);
        self.hovered = target;
        match target {
            Some(FastTravelClickTarget::LocationRow(idx))
            | Some(FastTravelClickTarget::MapPin(idx))
                if idx < state.locations.len() =>
            {
                if state.selected != idx {
                    state.selected = idx;
                    if self.confirm_prompt.is_some() {
                        self.confirm_prompt = None;
                        self.last_state_hash = None;
                    }
                }
            }
            _ => {}
        }
        target
    }

    /// Handles a mouse click at normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]`.
    pub fn pointer_click(
        &mut self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FastTravelMenuState,
    ) -> Option<FastTravelAction> {
        let target = self.hit_test(norm_x, norm_y, state)?;
        self.hovered = Some(target);
        match target {
            FastTravelClickTarget::LocationRow(idx) | FastTravelClickTarget::MapPin(idx) => {
                let Some(loc) = state.locations.get(idx) else {
                    return None;
                };
                if self.is_location_locked(&loc.id) {
                    return None;
                }
                self.confirm_prompt = None;
                state.selected = idx;
                state.activate_selected()
            }
            FastTravelClickTarget::SortButton => {
                self.confirm_prompt = None;
                let next = state.toggle_sort();
                Some(FastTravelAction::ToggleSort(next))
            }
            FastTravelClickTarget::CloseButton => {
                self.confirm_prompt = None;
                state.open = false;
                Some(FastTravelAction::Close)
            }
        }
    }

    // -------------------------------------------------------------------------------------------- internal sync

    fn reset_granular_push_caches(&mut self) {
        self.last_header_label = None;
        self.last_tooltip_html = None;
        self.last_selected_map_outpost = None;
        self.last_waypoint_map_outpost = None;
        self.last_pushed_scroll_pos = None;
        self.last_pushed_selected_display = None;
        self.last_pushed_more_up = None;
        self.last_pushed_more_down = None;
        self.last_pushed_training_visible = None;
        self.last_pushed_rows.fill(None);
        self.last_pushed_missions_visible = None;
        self.last_pushed_missions_key = None;
        self.last_pushed_pins.clear();
    }

    fn sync_state_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FastTravelMenuState,
    ) -> Result<(), MovieError> {
        let reopened = self.last_open != Some(state.open);
        if reopened {
            if self.boot_report.has_teleport {
                let _ = self.set_bool(player, "teleport._visible", state.open);
            }
            if self.clip_exists_cached(player, "ring")? {
                let _ = self.set_bool(player, "ring._visible", state.open);
            }
            self.last_open = Some(state.open);
            if state.open {
                self.intro_tweens_settled = false;
                self.reset_granular_push_caches();
            } else {
                self.confirm_prompt = None;
            }
        }
        if !state.open {
            return Ok(());
        }

        // Force CLIK intro tweens to end on boot / reopen so panels never freeze transparent in release.
        if self.boot_report.has_teleport && !self.intro_tweens_settled {
            self.finish_intro_tweens(player)?;
            self.intro_tweens_settled = true;
        }

        let selected_idx = if state.locations.is_empty() {
            0
        } else {
            state.selected.min(state.locations.len() - 1)
        };
        // Clear stale confirm prompt if selection moved elsewhere.
        if self
            .confirm_prompt
            .as_ref()
            .is_some_and(|p| p.location_index != selected_idx)
        {
            self.confirm_prompt = None;
        }

        // Determine whether GameOrder uses real BL2 campaign/DLC section headers (`"Borderlands 2"`,
        // DLC packs) and build both the GameOrder catalog rows and the active display rows.
        let mut game_state_view = state.clone();
        game_state_view.sort_mode = FastTravelSortMode::GameOrder;
        let game_include_headers =
            should_emit_dlc_section_headers(&game_state_view, self.dlc_section_headers_override);
        let game_rows = build_fast_travel_display_rows(&game_state_view, game_include_headers);
        let active_rows = if state.sort_mode == FastTravelSortMode::GameOrder {
            game_rows.clone()
        } else {
            build_fast_travel_display_rows(state, game_include_headers)
        };

        let current_game_row = game_rows
            .iter()
            .position(|r| matches!(r, FastTravelDisplayRow::Location { is_current: true, .. }))
            .map_or(-1.0, |i| i as f64);
        let waypoint_game_row = game_rows
            .iter()
            .position(|r| matches!(r, FastTravelDisplayRow::Location { is_waypoint: true, .. }))
            .map_or(-1.0, |i| i as f64);

        // 1. Push full location catalog + alphabetical index arrays + cached missions when the
        //    catalog changed (mirrors `FastTravelStationGFxMovie.HandleOpen` +
        //    `UpdateLocationDisplayNamesAlphabetical`).
        let catalog_hash = hash_location_catalog(state, game_include_headers);
        if self.last_catalog_hash != Some(catalog_hash) && self.boot_report.has_teleport {
            let display_names: Vec<AsValue> = game_rows
                .iter()
                .map(|r| AsValue::String(r.text().to_string()))
                .collect();
            let outpost_names: Vec<AsValue> = game_rows
                .iter()
                .map(|r| AsValue::String(r.outpost_blob().to_string()))
                .collect();
            let _ = self.invoke_raw(
                player,
                "teleport.setLocationData",
                &[
                    AsValue::Array(display_names),
                    AsValue::Array(outpost_names),
                    AsValue::Number(current_game_row),
                    AsValue::Number(waypoint_game_row),
                ],
            );

            // Push header-free alphabetical array matching exact non-header strings in
            // `locationDisplayNames` so `FastTravelClip.getSortModeCorrectLocationIndex` resolves
            // `locationDisplayNames.indexOf(locationDisplayNamesAlphabetical[idx])` accurately.
            let mut alpha_state_view = state.clone();
            alpha_state_view.sort_mode = FastTravelSortMode::Alphabetical;
            let alpha_rows =
                build_fast_travel_display_rows(&alpha_state_view, game_include_headers);
            let alpha_names: Vec<AsValue> = alpha_rows
                .iter()
                .map(|r| AsValue::String(r.text().to_string()))
                .collect();
            let alpha_cur = alpha_rows
                .iter()
                .position(|r| matches!(r, FastTravelDisplayRow::Location { is_current: true, .. }))
                .map_or(-1.0, |i| i as f64);
            let alpha_wp = alpha_rows
                .iter()
                .position(|r| matches!(r, FastTravelDisplayRow::Location { is_waypoint: true, .. }))
                .map_or(-1.0, |i| i as f64);
            let _ = self.set_array(player, "teleport.locationDisplayNamesAlphabetical", alpha_names);
            let _ = self.set_number(player, "teleport.currentLocationIndexAlphabetical", alpha_cur);
            let _ = self.set_number(
                player,
                "teleport.currentWaypointLocationIndexAlphabetical",
                alpha_wp,
            );

            for (row_idx, row) in game_rows.iter().enumerate() {
                let Some(loc_idx) = row.location_index() else {
                    continue;
                };
                let Some(loc) = state.locations.get(loc_idx) else {
                    continue;
                };
                let formatted = format_location_missions_for_panel(&loc.missions);
                let mission_names: Vec<AsValue> = formatted
                    .iter()
                    .map(|m| AsValue::String(m.title.clone()))
                    .collect();
                let mission_types: Vec<AsValue> = formatted
                    .iter()
                    .map(|m| AsValue::Number(m.icon.swf_index()))
                    .collect();
                let _ = self.invoke_raw(
                    player,
                    "teleport.cacheLocationMissionData",
                    &[
                        AsValue::Number(row_idx as f64),
                        AsValue::Array(mission_names),
                        AsValue::Array(mission_types),
                    ],
                );
            }

            self.last_catalog_hash = Some(catalog_hash);
            self.last_sort_mode = None;
            self.reset_granular_push_caches();

            // Hide undiscovered base Pandora map blobs not present in the active catalog so only
            // discovered destinations appear on the world map (`02_real_fast_travel_menu.png`).
            if self.boot_report.has_maps {
                let active_blobs: BTreeSet<String> = state
                    .locations
                    .iter()
                    .map(|l| resolve_map_blob_name(&l.outpost_name, &l.id).to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
                for &blob in BASE_PANDORA_MAP_BLOBS {
                    if active_blobs.contains(&blob.to_ascii_lowercase()) {
                        continue;
                    }
                    let pin_path = format!("teleport.maps.{blob}");
                    if self.clip_exists_cached(player, &pin_path)? {
                        let hidden_state = CachedPinState {
                            visible: false,
                            disabled: true,
                            selected: false,
                            is_current: false,
                            is_waypoint: false,
                        };
                        let _ = self.set_bool(player, &format!("{pin_path}._visible"), false);
                        let _ = self.set_bool(player, &format!("{pin_path}.disabled"), true);
                        let _ = self.set_bool(player, &format!("{pin_path}.selected"), false);
                        self.last_pushed_pins.insert(pin_path, hidden_state);
                    }
                }
            }
        }

        // 2. Sync sort mode & authentic BL2 `LOCATIONS` header (`<font size="26">LOCATIONS</font>`
        //    or `<font size="26">LOCATIONS</font> <font size="16">(Alphabetical)</font>`).
        let header_html = format_fast_travel_list_header_html(state.sort_mode);
        if self.last_sort_mode != Some(state.sort_mode) && self.boot_report.has_teleport {
            let _ = self.invoke_raw(
                player,
                "teleport.setSortMode",
                &[
                    AsValue::Number(state.sort_mode.swf_code()),
                    AsValue::String(header_html.to_string()),
                ],
            );
            self.last_sort_mode = Some(state.sort_mode);
            self.last_header_label = None;
            self.last_pushed_rows.fill(None);
            self.last_pushed_scroll_pos = None;
            self.last_pushed_selected_display = None;
            self.last_pushed_more_up = None;
            self.last_pushed_more_down = None;
        }
        if self.boot_report.has_list_panel
            && self.last_header_label.as_deref() != Some(header_html)
            && self.clip_exists_cached(player, "teleport.listPanel.header")?
        {
            let _ = self.set_html_text(player, "teleport.listPanel.header", header_html);
            self.last_header_label = Some(header_html.to_string());
        }

        // 3. Sync `LocationListPanel` selection, header-anchored viewport slice, scroll arrows,
        //    and per-row `sel1..sel13` states with granular diff skipping.
        if self.boot_report.has_list_panel {
            let slice = fast_travel_viewport_slice(
                &active_rows,
                selected_idx,
                self.scroll_top,
                FAST_TRAVEL_VISIBLE_ROWS,
            );
            self.scroll_top = slice.scroll_top;
            if self.last_pushed_scroll_pos != Some(self.scroll_top) {
                let _ = self.set_number(
                    player,
                    "teleport.listPanel.scrollPosition",
                    self.scroll_top as f64,
                );
                self.last_pushed_scroll_pos = Some(self.scroll_top);
            }
            if let Some(disp_sel) = slice.selected_display_row
                && self.last_pushed_selected_display != Some(disp_sel)
            {
                let _ = self.set_number(
                    player,
                    "teleport.listPanel.selectedIndex",
                    disp_sel as f64,
                );
                self.last_pushed_selected_display = Some(disp_sel);
            }
            if self.last_pushed_training_visible != Some(false)
                && self.clip_exists_cached(player, "teleport.listPanel.training")?
            {
                let _ = self.set_bool(player, "teleport.listPanel.training._visible", false);
                self.last_pushed_training_visible = Some(false);
            }
            if self.last_pushed_more_up != Some(slice.has_more_up)
                && self.clip_exists_cached(player, "teleport.listPanel.moreUp")?
            {
                let _ = self.set_bool(
                    player,
                    "teleport.listPanel.moreUp._visible",
                    slice.has_more_up,
                );
                self.last_pushed_more_up = Some(slice.has_more_up);
            }
            if self.last_pushed_more_down != Some(slice.has_more_down)
                && self.clip_exists_cached(player, "teleport.listPanel.moreDown")?
            {
                let _ = self.set_bool(
                    player,
                    "teleport.listPanel.moreDown._visible",
                    slice.has_more_down,
                );
                self.last_pushed_more_down = Some(slice.has_more_down);
            }

            // Reinforce `sel1..sel13` disabled headers (`0x51AAD6`), ice-white destinations
            // (`0xDFFBFF`), current-location diamonds, active-mission badges, and locked alpha,
            // pushing AVM1 calls ONLY for slots whose cached state actually changed.
            for slot in 0..FAST_TRAVEL_VISIBLE_ROWS {
                let sel_clip = format!("teleport.listPanel.sel{}", slot + 1);
                if !self.clip_exists_cached(player, &sel_clip)? {
                    continue;
                }
                let disp_idx = self.scroll_top + slot;
                let desired = match active_rows.get(disp_idx) {
                    Some(FastTravelDisplayRow::SectionHeader { .. }) => CachedRowState {
                        visible: true,
                        is_header: true,
                        alpha_pct_hundredths: 10000,
                        disabled: true,
                        text_color: FAST_TRAVEL_SECTION_HEADER_COLOR,
                        is_current: false,
                        is_waypoint: false,
                    },
                    Some(FastTravelDisplayRow::Location {
                        location_index,
                        is_waypoint,
                        ..
                    }) => {
                        if let Some(loc) = state.locations.get(*location_index) {
                            let status = self.destination_status_for(loc);
                            let alpha_h = (status.row_alpha() * 100.0).round() as u16;
                            CachedRowState {
                                visible: true,
                                is_header: false,
                                alpha_pct_hundredths: alpha_h,
                                disabled: status == FastTravelDestinationStatus::Locked,
                                text_color: FAST_TRAVEL_LOCATION_ROW_COLOR,
                                is_current: status == FastTravelDestinationStatus::CurrentLocation,
                                is_waypoint: status != FastTravelDestinationStatus::Locked
                                    && *is_waypoint,
                            }
                        } else {
                            CachedRowState {
                                visible: false,
                                is_header: false,
                                alpha_pct_hundredths: 10000,
                                disabled: false,
                                text_color: FAST_TRAVEL_LOCATION_ROW_COLOR,
                                is_current: false,
                                is_waypoint: false,
                            }
                        }
                    }
                    None => CachedRowState {
                        visible: false,
                        is_header: false,
                        alpha_pct_hundredths: 10000,
                        disabled: false,
                        text_color: FAST_TRAVEL_LOCATION_ROW_COLOR,
                        is_current: false,
                        is_waypoint: false,
                    },
                };

                if self.last_pushed_rows.get(slot).and_then(Option::as_ref) == Some(&desired) {
                    continue;
                }

                let _ = self.set_bool(player, &format!("{sel_clip}._visible"), desired.visible);
                if desired.visible {
                    let _ = self.set_number(
                        player,
                        &format!("{sel_clip}._alpha"),
                        f64::from(desired.alpha_pct_hundredths) / 100.0,
                    );
                    let _ = self.set_bool(player, &format!("{sel_clip}.disabled"), desired.disabled);
                    let tf_path = format!("{sel_clip}.textField");
                    if self.clip_exists_cached(player, &tf_path)? {
                        let _ = self.set_number(
                            player,
                            &format!("{tf_path}.textColor"),
                            f64::from(desired.text_color),
                        );
                    }
                }
                let _ = self.invoke_raw(
                    player,
                    &format!("{sel_clip}.markAsCurrentLocation"),
                    &[AsValue::Bool(desired.is_current)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{sel_clip}.markAsCurrentWaypoint"),
                    &[AsValue::Bool(desired.is_waypoint)],
                );
                if let Some(slot_cache) = self.last_pushed_rows.get_mut(slot) {
                    *slot_cache = Some(desired);
                }
            }
        }

        // 4. Sync bottom-left `WHILE YOU'RE THERE...` panel (`teleport.locationMissions`) with
        //    real BL2 mission priority ordering, 4th-slot `"And Much More!"` overflow teaser, and
        //    diff-skipping when the formatted mission panel is unchanged.
        if self.boot_report.has_location_missions {
            let selected_loc = state.locations.get(selected_idx);
            let raw_missions = selected_loc.map_or(&[][..], |l| l.missions.as_slice());
            let formatted_missions = format_location_missions_for_panel(raw_missions);
            let has_missions = !formatted_missions.is_empty();
            let missions_key: Vec<(String, u8)> = formatted_missions
                .iter()
                .map(|m| (m.title.clone(), m.icon.swf_index() as u8))
                .collect();

            if self.last_pushed_missions_visible != Some(has_missions) {
                let _ = self.set_bool(player, "teleport.locationMissions._visible", has_missions);
                self.last_pushed_missions_visible = Some(has_missions);
            }
            if has_missions && self.last_pushed_missions_key.as_ref() != Some(&missions_key) {
                if self.clip_exists_cached(player, "teleport.locationMissions.headerText")?
                    && self.needs_placeholder_fallback(
                        player,
                        "teleport.locationMissions.headerText.text",
                    )?
                {
                    let _ = self.set_string(
                        player,
                        "teleport.locationMissions.headerText.text",
                        "WHILE YOU'RE THERE...",
                    );
                }
                for slot in 0..FAST_TRAVEL_MAX_MISSION_LINES {
                    let line_clip = format!("teleport.locationMissions.line{}", slot + 1);
                    let icon_clip = format!("teleport.locationMissions.missionIcon{}", slot + 1);
                    if let Some(m) = formatted_missions.get(slot) {
                        if self.clip_exists_cached(player, &line_clip)? {
                            let _ = self.set_bool(player, &format!("{line_clip}._visible"), true);
                            let _ = self.set_string(player, &format!("{line_clip}.text"), &m.title);
                            let _ = self.set_number(
                                player,
                                &format!("{line_clip}.textColor"),
                                f64::from(m.icon.text_color()),
                            );
                        }
                        if self.clip_exists_cached(player, &icon_clip)? {
                            let _ = self.set_bool(player, &format!("{icon_clip}._visible"), true);
                            let _ = self.invoke_raw(
                                player,
                                &format!("{icon_clip}.gotoAndStop"),
                                &[AsValue::String(m.icon.frame_label().to_string())],
                            );
                        }
                    } else {
                        if self.clip_exists_cached(player, &line_clip)? {
                            let _ = self.set_bool(player, &format!("{line_clip}._visible"), false);
                            let _ = self.set_string(player, &format!("{line_clip}.text"), "");
                        }
                        if self.clip_exists_cached(player, &icon_clip)? {
                            let _ = self.invoke_raw(
                                player,
                                &format!("{icon_clip}.gotoAndStop"),
                                &[AsValue::String("none".to_string())],
                            );
                        }
                    }
                }
                let _ = self.invoke_raw(
                    player,
                    "teleport.locationMissions.bkgd.tweenEnd",
                    &[AsValue::Bool(true)],
                );
                self.last_pushed_missions_key = Some(missions_key);
            } else if !has_missions {
                self.last_pushed_missions_key = Some(Vec::new());
            }
        }

        // 5. Sync right-hand Pandora world map (`teleport.maps`) pins & selected highlight using
        //    resolved `MapLocationBlob` names and per-pin dirty caching. Aggregate multiple
        //    destinations sharing the same map blob (e.g. `Sanctuary_P` and `SanctuaryAir_P` both
        //    map to `"Sanctuary"`) so a later non-selected alias never clobbers the active pin.
        if self.boot_report.has_maps {
            let mut desired_by_blob: BTreeMap<String, CachedPinState> = BTreeMap::new();
            for (loc_idx, loc) in state.locations.iter().enumerate() {
                let blob = resolve_map_blob_name(&loc.outpost_name, &loc.id);
                if blob.is_empty() {
                    continue;
                }
                let status = self.destination_status_for(loc);
                let is_locked = status == FastTravelDestinationStatus::Locked;
                let entry_state = CachedPinState {
                    visible: true,
                    disabled: is_locked,
                    selected: loc_idx == selected_idx && !is_locked,
                    is_current: status == FastTravelDestinationStatus::CurrentLocation,
                    is_waypoint: !is_locked && loc.is_waypoint,
                };
                desired_by_blob
                    .entry(blob)
                    .and_modify(|acc| {
                        acc.visible = true;
                        acc.disabled &= entry_state.disabled;
                        acc.selected |= entry_state.selected;
                        acc.is_current |= entry_state.is_current;
                        acc.is_waypoint |= entry_state.is_waypoint;
                    })
                    .or_insert(entry_state);
            }
            // Hide base Pandora pins that are not present in `state.locations` (matches
            // `02_real_fast_travel_menu.png` showing only discovered/listed locations).
            for &base_blob in BASE_PANDORA_MAP_BLOBS {
                desired_by_blob
                    .entry(base_blob.to_string())
                    .or_insert(CachedPinState {
                        visible: false,
                        disabled: true,
                        selected: false,
                        is_current: false,
                        is_waypoint: false,
                    });
            }

            for (blob, desired) in desired_by_blob {
                let pin_path = format!("teleport.maps.{blob}");
                if self.clip_exists_cached(player, &pin_path)? {
                    if self.last_pushed_pins.get(&pin_path) != Some(&desired) {
                        let _ = self.set_bool(player, &format!("{pin_path}._visible"), desired.visible);
                        let _ = self.set_bool(player, &format!("{pin_path}.toggle"), true);
                        let _ = self.set_bool(player, &format!("{pin_path}.disabled"), desired.disabled);
                        let _ = self.set_bool(player, &format!("{pin_path}.selected"), desired.selected);
                        // Drive `MapLocationBlob`'s button state frame directly alongside CLIK
                        // `.selected` because `MapLocations.registerMapLocationBlob` is not called
                        // via `ExternalInterface`, leaving `mapBlobButtonGroup` unbound (`02_real_fast_travel_menu.png`).
                        let pin_frame = if desired.disabled {
                            "Disabled"
                        } else if desired.selected {
                            "selected_up"
                        } else {
                            "Up"
                        };
                        let _ = self.invoke_raw(
                            player,
                            &format!("{pin_path}.gotoAndStop"),
                            &[AsValue::String(pin_frame.to_string())],
                        );
                        let _ = self.invoke_raw(
                            player,
                            &format!("{pin_path}.markAsCurrentLocation"),
                            &[AsValue::Bool(desired.is_current)],
                        );
                        let _ = self.invoke_raw(
                            player,
                            &format!("{pin_path}.markAsCurrentWaypoint"),
                            &[AsValue::Bool(desired.is_waypoint)],
                        );
                        let marker_clip = format!("{pin_path}.currentLocationAndWaypoint");
                        if self.clip_exists_cached(player, &marker_clip)? {
                            let show_marker = desired.visible && (desired.is_current || desired.is_waypoint);
                            let _ = self.set_bool(
                                player,
                                &format!("{marker_clip}._visible"),
                                show_marker,
                            );
                            let _ = self.set_bool(
                                player,
                                &format!("{marker_clip}.currentLocation._visible"),
                                desired.visible && desired.is_current,
                            );
                            let _ = self.set_bool(
                                player,
                                &format!("{marker_clip}.currentWaypoint._visible"),
                                desired.visible && desired.is_waypoint,
                            );
                        }
                        self.last_pushed_pins.insert(pin_path, desired);
                    }
                }
            }
            if let Some(sel_loc) = state.locations.get(selected_idx) {
                let sel_blob = resolve_map_blob_name(&sel_loc.outpost_name, &sel_loc.id);
                if !sel_blob.is_empty()
                    && self.last_selected_map_outpost.as_deref() != Some(sel_blob.as_str())
                {
                    let _ = self.invoke_raw(
                        player,
                        "teleport.maps.setSelectedMapLocation",
                        &[AsValue::String(sel_blob.clone())],
                    );
                    self.last_selected_map_outpost = Some(sel_blob);
                }
            }
            if let Some(wp_loc) = state.locations.iter().find(|l| l.is_waypoint) {
                let wp_blob = resolve_map_blob_name(&wp_loc.outpost_name, &wp_loc.id);
                if !wp_blob.is_empty()
                    && self.last_waypoint_map_outpost.as_deref() != Some(wp_blob.as_str())
                {
                    let _ = self.invoke_raw(
                        player,
                        "teleport.maps.setCurrentWaypointLocation",
                        &[AsValue::String(wp_blob.clone())],
                    );
                    self.last_waypoint_map_outpost = Some(wp_blob);
                }
            }
        }

        // 6. Universal `#A4E8F3` `SIZE="15"` footer tooltip bar (`teleport.tooltips.tooltips`),
        //    prioritizing active warp-countdown / cancel banner, then status_note, then active
        //    confirm prompt, then CurrentLocation / Locked / tracked-mission badge context.
        if self.boot_report.has_tooltips {
            let banner_text = self.warp_banner.banner_text();
            let effective_note = banner_text.as_deref().or(state.status_note.as_deref());
            let selected_loc = state.locations.get(selected_idx);
            let selected_status = selected_loc.map(|l| self.destination_status_for(l));
            let tip_html = if effective_note.is_some() {
                format_fast_travel_status_tooltip_html(selected_loc, selected_status, effective_note)
            } else if let Some(ref confirm) = self.confirm_prompt {
                format_fast_travel_confirm_prompt_html(confirm)
            } else if selected_status == Some(FastTravelDestinationStatus::CurrentLocation) {
                // Live BL2 (`02_real_fast_travel_menu.png`) shows the clean standard footer
                // `[Enter] Travel  [Escape] Close  [Q] Sort` when highlighting the current station
                // rather than prepending a host self-travel debug note.
                format_fast_travel_tooltip_html(None)
            } else {
                format_fast_travel_status_tooltip_html(selected_loc, selected_status, None)
            };
            if self.last_tooltip_html.as_deref() != Some(tip_html.as_str()) {
                if self.clip_exists_cached(player, "teleport.tooltips.tooltips")? {
                    let _ = self.set_html_text(player, "teleport.tooltips.tooltips", &tip_html);
                } else {
                    let _ = self.set_html_text(player, "teleport.tooltips", &tip_html);
                }
                self.last_tooltip_html = Some(tip_html);
            }
        }

        Ok(())
    }

    /// Forces all CLIK `Tween` instances on `FastTravelStation.swf`'s `"teleport"` frame to end
    /// immediately (`tweenEnd(true)`) and guarantees panels sit at full opacity (`_alpha = 100`)
    /// so release builds never freeze mid-tween (`UNVERIFIED` Ruffle workaround).
    fn finish_intro_tweens(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        for clip in [
            "teleport",
            "teleport.listPanel",
            "teleport.locationMissions",
            "teleport.locationMissions.bkgd",
            "teleport.maps",
            "teleport.tooltips",
        ] {
            if self.clip_exists(player, clip)? {
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.tweenEnd"),
                    &[AsValue::Bool(true)],
                );
                let alpha = self.get_number(player, &format!("{clip}._alpha"))?;
                if alpha.is_finite() && alpha < 99.0 {
                    let _ = self.set_number(player, &format!("{clip}._alpha"), 100.0);
                }
            }
        }
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let yrot = if self.boot_report.has_teleport {
            self.get_number(player, "teleport._yrotation")?
        } else {
            f64::NAN
        };
        let ox = if self.boot_report.has_teleport {
            self.get_number(player, "teleport._x")?
        } else {
            f64::NAN
        };
        let oy = if self.boot_report.has_teleport {
            self.get_number(player, "teleport._y")?
        } else {
            f64::NAN
        };
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_FAST_TRAVEL_Y_ROTATION_DEG
        };
        let x = if ox.is_finite() && ox.abs() > 0.01 {
            ox
        } else {
            FAST_TRAVEL_STAGE_WIDTH * 0.5
        };
        let y = if oy.is_finite() && oy.abs() > 0.01 {
            oy
        } else {
            FAST_TRAVEL_STAGE_HEIGHT * 0.5
        };
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    fn refresh_hit_targets(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FastTravelMenuState,
    ) -> Result<(), MovieError> {
        self.hit_rects.clear();
        self.hit_row_slots.clear();
        if !state.open {
            return Ok(());
        }

        // 1. Visible location rows (`sel1..sel13`), skipping non-selectable section headers.
        let include_headers =
            should_emit_dlc_section_headers(state, self.dlc_section_headers_override);
        let display_rows = build_fast_travel_display_rows(state, include_headers);
        let end = self
            .scroll_top
            .saturating_add(FAST_TRAVEL_VISIBLE_ROWS)
            .min(display_rows.len());
        let mut pushed_live_rows = false;
        if self.boot_report.has_list_panel {
            for (slot, disp_idx) in (self.scroll_top..end).enumerate() {
                let Some(loc_idx) = display_rows.get(disp_idx).and_then(|r| r.location_index())
                else {
                    continue;
                };
                let sel_clip = format!("teleport.listPanel.sel{}", slot + 1);
                if let Some(b) = self.read_bounds_root(player, &sel_clip)?
                    && b.width() > 12.0
                    && b.height() > 6.0
                {
                    let rect = self.tilt.project_rect_f32(b);
                    self.hit_rects.push(FastTravelHitRect {
                        target: FastTravelClickTarget::LocationRow(loc_idx),
                        screen_rect: rect,
                    });
                    self.hit_row_slots.push(Some(slot));
                    pushed_live_rows = true;
                }
            }
        }
        if !pushed_live_rows {
            for (slot, disp_idx) in (self.scroll_top..end).enumerate() {
                let Some(loc_idx) = display_rows.get(disp_idx).and_then(|r| r.location_index())
                else {
                    continue;
                };
                let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
                self.hit_rects.push(FastTravelHitRect {
                    target: FastTravelClickTarget::LocationRow(loc_idx),
                    screen_rect: [
                        FALLBACK_LIST_X0,
                        y0,
                        FALLBACK_LIST_X1,
                        y0 + FALLBACK_LIST_ROW_HEIGHT,
                    ],
                });
                self.hit_row_slots.push(Some(slot));
            }
        }

        // 2. Pandora world-map pins (`teleport.maps.<resolved_blob>`).
        if self.boot_report.has_maps {
            for (loc_idx, loc) in state.locations.iter().enumerate() {
                let blob = resolve_map_blob_name(&loc.outpost_name, &loc.id);
                if blob.is_empty() {
                    continue;
                }
                let pin_path = format!("teleport.maps.{blob}");
                if let Some(b) = self.read_bounds_root(player, &pin_path)?
                    && b.width() > 4.0
                    && b.height() > 4.0
                {
                    let rect = self.tilt.project_rect_f32(b);
                    self.hit_rects.push(FastTravelHitRect {
                        target: FastTravelClickTarget::MapPin(loc_idx),
                        screen_rect: rect,
                    });
                    self.hit_row_slots.push(None);
                }
            }
        }

        // 3. Sort button (`teleport.listPanel.pcSortButton`).
        let sort_rect = if self.boot_report.has_sort_button
            && let Some(b) = self.read_bounds_root(player, "teleport.listPanel.pcSortButton")?
            && b.width() > 4.0
            && b.height() > 4.0
        {
            self.tilt.project_rect_f32(b)
        } else {
            FALLBACK_SORT_RECT
        };
        self.hit_rects.push(FastTravelHitRect {
            target: FastTravelClickTarget::SortButton,
            screen_rect: sort_rect,
        });
        self.hit_row_slots.push(None);

        // 4. Close button (`teleport.pcCloseButton`).
        let close_rect = if self.boot_report.has_close_button
            && let Some(b) = self.read_bounds_root(player, "teleport.pcCloseButton")?
            && b.width() > 4.0
            && b.height() > 4.0
        {
            self.tilt.project_rect_f32(b)
        } else {
            FALLBACK_CLOSE_RECT
        };
        self.hit_rects.push(FastTravelHitRect {
            target: FastTravelClickTarget::CloseButton,
            screen_rect: close_rect,
        });
        self.hit_row_slots.push(None);

        Ok(())
    }

    // -------------------------------------------------------------------------------------------- AVM1 helpers

    fn needs_placeholder_fallback(
        &mut self,
        player: &mut RuffleMoviePlayer,
        text_path: &str,
    ) -> Result<bool, MovieError> {
        let cur = player.get_variable(self.movie, text_path)?;
        self.avm_calls_total += 1;
        let needs_fallback = match cur {
            AsValue::String(s) => s.trim().is_empty() || s.contains("$<"),
            _ => true,
        };
        if needs_fallback {
            self.boot_diagnostics.record_placeholder_fallback(text_path);
        }
        Ok(needs_fallback)
    }

    fn clip_exists_cached(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
        if let Some(&exists) = self.clip_presence_cache.get(path) {
            return Ok(exists);
        }
        let exists = self.clip_exists(player, path)?;
        self.clip_presence_cache.insert(path.to_string(), exists);
        Ok(exists)
    }

    fn clip_exists(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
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

    fn set_array(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        values: Vec<AsValue>,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Array(values))?;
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

    /// Clean-room synthetic mock SWF mirroring `UI_FastTravelStation.FastTravelStation` (`950x665`,
    /// 3 frames, `ring`, `teleport`, `listPanel`, `sel1..sel4`, `locationMissions`, `maps`,
    /// `tooltips.tooltips`, `pcCloseButton`) (AGENTS.md rule 9 — zero game payloads).
    fn build_synthetic_fast_travel_swf(include_panels: bool) -> Vec<u8> {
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
        init_child(&mut asm, &[], "ring");
        init_child(&mut asm, &[], "teleport");
        set_num(&mut asm, &["teleport"], "_yrotation", 6);
        set_num(&mut asm, &["teleport"], "_x", 475);
        set_num(&mut asm, &["teleport"], "_y", 332);
        set_num(&mut asm, &["teleport"], "_alpha", 100);
        init_child(&mut asm, &["teleport"], "fastTravelTab");
        init_child(&mut asm, &["teleport"], "tooltips");
        init_child(&mut asm, &["teleport", "tooltips"], "tooltips");
        init_child(&mut asm, &["teleport"], "pcCloseButton");

        define_recorder(
            &mut asm,
            &["teleport"],
            "tweenEnd",
            &["jump"],
            &[("rec_tween_ended", "jump")],
        );
        define_recorder(
            &mut asm,
            &["teleport"],
            "setLocationData",
            &["names", "outposts", "cur", "wp"],
            &[("rec_cur_idx", "cur"), ("rec_wp_idx", "wp")],
        );
        define_recorder(
            &mut asm,
            &["teleport"],
            "setSortMode",
            &["mode", "hdr"],
            &[("rec_sort_mode", "mode"), ("rec_sort_hdr", "hdr")],
        );
        define_recorder(
            &mut asm,
            &["teleport"],
            "cacheLocationMissionData",
            &["idx", "mnames", "mtypes"],
            &[("rec_last_mission_loc", "idx")],
        );

        if include_panels {
            init_child(&mut asm, &["teleport"], "listPanel");
            set_num(&mut asm, &["teleport", "listPanel"], "_alpha", 0);
            init_child(&mut asm, &["teleport", "listPanel"], "header");
            init_child(&mut asm, &["teleport", "listPanel"], "training");
            init_child(&mut asm, &["teleport", "listPanel"], "moreUp");
            init_child(&mut asm, &["teleport", "listPanel"], "moreDown");
            init_child(&mut asm, &["teleport", "listPanel"], "pcSortButton");
            define_recorder(
                &mut asm,
                &["teleport", "listPanel"],
                "tweenEnd",
                &["jump"],
                &[("rec_list_tween_ended", "jump")],
            );
            for slot in 1..=4 {
                let sname = format!("sel{slot}");
                init_child(&mut asm, &["teleport", "listPanel"], &sname);
                define_recorder(
                    &mut asm,
                    &["teleport", "listPanel", &sname],
                    "markAsCurrentLocation",
                    &["v"],
                    &[],
                );
                define_recorder(
                    &mut asm,
                    &["teleport", "listPanel", &sname],
                    "markAsCurrentWaypoint",
                    &["v"],
                    &[],
                );
            }

            init_child(&mut asm, &["teleport"], "locationMissions");
            init_child(&mut asm, &["teleport", "locationMissions"], "headerText");
            init_child(&mut asm, &["teleport", "locationMissions"], "bkgd");
            define_recorder(
                &mut asm,
                &["teleport", "locationMissions", "bkgd"],
                "tweenEnd",
                &["jump"],
                &[],
            );
            for slot in 1..=4 {
                let l = format!("line{slot}");
                let i = format!("missionIcon{slot}");
                init_child(&mut asm, &["teleport", "locationMissions"], &l);
                init_child(&mut asm, &["teleport", "locationMissions"], &i);
                define_recorder(
                    &mut asm,
                    &["teleport", "locationMissions", &i],
                    "gotoAndStop",
                    &["lbl"],
                    &[],
                );
            }

            init_child(&mut asm, &["teleport"], "maps");
            define_recorder(
                &mut asm,
                &["teleport", "maps"],
                "setSelectedMapLocation",
                &["outpost"],
                &[("rec_selected_map", "outpost")],
            );
            define_recorder(
                &mut asm,
                &["teleport", "maps"],
                "setCurrentWaypointLocation",
                &["outpost"],
                &[("rec_wp_map", "outpost")],
            );
            for pin in ["SynthAlpha", "SynthBeta", "SynthHub"] {
                init_child(&mut asm, &["teleport", "maps"], pin);
                define_recorder(
                    &mut asm,
                    &["teleport", "maps", pin],
                    "markAsCurrentLocation",
                    &["v"],
                    &[],
                );
                define_recorder(
                    &mut asm,
                    &["teleport", "maps", pin],
                    "markAsCurrentWaypoint",
                    &["v"],
                    &[],
                );
            }
        }

        asm.push(OP_STOP);
        asm.push(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(950.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(665.0),
            },
            frame_rate: Fixed8::from_f32(24.0),
            num_frames: 3,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&asm),
            Tag::ShowFrame,
            Tag::ShowFrame,
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic fast travel SWF must serialize");
        out
    }

    fn sample_menu_state() -> FastTravelMenuState {
        FastTravelMenuState {
            open: true,
            selected: 0,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Synth Campaign".to_string(),
            locations: vec![
                FastTravelLocationEntry {
                    id: "loc_alpha".to_string(),
                    display_name: "Outpost Zebra".to_string(),
                    outpost_name: "SynthAlpha".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: false,
                    is_waypoint: true,
                    missions: vec![FastTravelMissionEntry {
                        title: "Calibrate Relay <01>".to_string(),
                        icon: FastTravelMissionIcon::InProgressPlot,
                    }],
                },
                FastTravelLocationEntry {
                    id: "loc_beta".to_string(),
                    display_name: "Canyon Alpha".to_string(),
                    outpost_name: "SynthBeta".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "loc_hub".to_string(),
                    display_name: "Central Hub".to_string(),
                    outpost_name: "SynthHub".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: true,
                    is_waypoint: false,
                    missions: vec![FastTravelMissionEntry {
                        title: "Turn In Report".to_string(),
                        icon: FastTravelMissionIcon::TurnIn,
                    }],
                },
            ],
            status_note: None,
        }
    }

    #[test]
    fn fast_travel_state_selection_wrap_sort_and_activation() {
        let mut state = sample_menu_state();
        assert_eq!(state.selected, 0);
        assert_eq!(
            state.activate_selected(),
            Some(FastTravelAction::Travel {
                location_index: 0,
                location_id: "loc_alpha".to_string(),
                outpost_name: "SynthAlpha".to_string(),
                display_name: "Outpost Zebra".to_string(),
            })
        );

        // Wrap backwards 0 -> 2 (current location -> AlreadyHere).
        state.move_selection(-1);
        assert_eq!(state.selected, 2);
        assert_eq!(
            state.activate_selected(),
            Some(FastTravelAction::AlreadyHere {
                location_index: 2,
                location_id: "loc_hub".to_string(),
            })
        );

        // Toggle sort -> alphabetical orders Canyon Alpha (1), Central Hub (2), Outpost Zebra (0).
        assert_eq!(state.toggle_sort(), FastTravelSortMode::Alphabetical);
        assert_eq!(state.display_order_indices(), vec![1, 2, 0]);
        // `selected` is currently 2 (middle of [1, 2, 0]); stepping +1 must go to 0, then wrap to 1.
        state.move_selection(1);
        assert_eq!(state.selected, 0);
        state.move_selection(1);
        assert_eq!(state.selected, 1);
        // Stepping -1 from 1 wraps backwards to 0 in alphabetical order.
        state.move_selection(-1);
        assert_eq!(state.selected, 0);

        // Empty list stays safe.
        state.locations.clear();
        state.move_selection(1);
        assert_eq!(state.selected, 0);
        assert_eq!(state.activate_selected(), None);
    }

    #[test]
    fn synthetic_fast_travel_driver_boots_ends_tweens_syncs_and_diff_skips() {
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/FastTravelStation.swf",
                swf,
            ))
            .expect("load synthetic fast travel SWF");

        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("fast travel boot");
        assert!(driver.is_booted());
        assert!(report.has_teleport);
        assert!(report.has_list_panel);
        assert!(report.has_location_missions);
        assert!(report.has_maps);
        assert!(report.has_tooltips);
        assert!(report.has_close_button);
        assert!(report.has_sort_button);

        // Intro tweens must be ended immediately & alpha restored to 100.
        assert_eq!(
            player.get_variable(handle, "rec_tween_ended").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_list_tween_ended").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel._alpha")
                .unwrap(),
            AsValue::Number(100.0)
        );
        assert!((driver.menu_tilt().y_rotation_deg - 6.0).abs() < 0.01);

        let mut state = sample_menu_state();
        assert!(driver.sync_state(&mut player, &state).unwrap());

        assert_eq!(
            player.get_variable(handle, "rec_cur_idx").unwrap(),
            AsValue::Number(2.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_wp_idx").unwrap(),
            AsValue::Number(0.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_selected_map").unwrap(),
            AsValue::String("SynthAlpha".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.locationMissions.line1.text")
                .unwrap(),
            AsValue::String("Calibrate Relay <01>".to_string())
        );
        match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("#A4E8F3"), "got {s}");
                assert!(s.contains("[Enter] Travel"), "got {s}");
                assert!(s.contains("[Escape] Close"), "got {s}");
                assert!(s.contains("[Q] Sort"), "got {s}");
            }
            other => panic!("expected tooltip htmlText, got {other:?}"),
        }

        // Settle and verify 0 AVM1 calls while idle.
        for _ in 0..usize::from(FAST_TRAVEL_SETTLE_FRAMES) + 2 {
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
            "idle settled fast travel driver must issue 0 AVM1 calls"
        );

        // Selection change pushes updated map pin & hides missions for empty-mission location.
        state.move_selection(1);
        assert!(driver.sync_state(&mut player, &state).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_selected_map").unwrap(),
            AsValue::String("SynthBeta".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.locationMissions._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn pointer_move_and_click_hit_rows_sort_close_and_reject_oob() {
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/FastTravelStation.swf",
                swf,
            ))
            .expect("load synthetic fast travel SWF");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        let mut state = sample_menu_state();
        driver.sync_state(&mut player, &state).unwrap();

        // Hover row 1 -> updates `state.selected = 1`.
        let row1_x = (0.5 * (FALLBACK_LIST_X0 + FALLBACK_LIST_X1)) / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let row1_y = (FALLBACK_LIST_Y0 + FALLBACK_LIST_ROW_PITCH + 0.5 * FALLBACK_LIST_ROW_HEIGHT)
            / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.pointer_move(row1_x, row1_y, &mut state),
            Some(FastTravelClickTarget::LocationRow(1))
        );
        assert_eq!(state.selected, 1);

        // Click row 1 -> returns Travel action for loc_beta.
        assert_eq!(
            driver.pointer_click(row1_x, row1_y, &mut state),
            Some(FastTravelAction::Travel {
                location_index: 1,
                location_id: "loc_beta".to_string(),
                outpost_name: "SynthBeta".to_string(),
                display_name: "Canyon Alpha".to_string(),
            })
        );

        // Click sort button -> toggles Alphabetical.
        let sort_x =
            (0.5 * (FALLBACK_SORT_RECT[0] + FALLBACK_SORT_RECT[2])) / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let sort_y =
            (0.5 * (FALLBACK_SORT_RECT[1] + FALLBACK_SORT_RECT[3])) / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.pointer_click(sort_x, sort_y, &mut state),
            Some(FastTravelAction::ToggleSort(FastTravelSortMode::Alphabetical))
        );
        assert_eq!(state.sort_mode, FastTravelSortMode::Alphabetical);

        // Click close button -> closes menu and returns Close.
        let close_x = (0.5 * (FALLBACK_CLOSE_RECT[0] + FALLBACK_CLOSE_RECT[2]))
            / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let close_y = (0.5 * (FALLBACK_CLOSE_RECT[1] + FALLBACK_CLOSE_RECT[3]))
            / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.pointer_click(close_x, close_y, &mut state),
            Some(FastTravelAction::Close)
        );
        assert!(!state.open);

        // Closed menu & non-finite coords return None.
        assert_eq!(driver.pointer_click(row1_x, row1_y, &mut state), None);
        assert_eq!(driver.pointer_move(f32::NAN, 0.5, &mut state), None);
    }

    #[test]
    fn fast_travel_driver_handles_partial_mock_gracefully() {
        let swf = build_synthetic_fast_travel_swf(false);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/Partial.swf",
                swf,
            ))
            .expect("load partial SWF");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("partial SWF must boot");
        assert!(report.has_teleport);
        assert!(!report.has_list_panel);
        assert!(!report.has_maps);
        let state = sample_menu_state();
        assert!(driver.sync_state(&mut player, &state).unwrap());
    }

    #[test]
    fn multi_map_zone_metadata_browse_sorting_search_and_biome_grouping() {
        use crate::fast_travel_station::resolve_travel_map_package;

        let sanctuary_dest =
            resolve_travel_map_package("GD_FastTravelStations.Sanctuary", "Sanctuary", None)
                .expect("Sanctuary must resolve");
        let glacial_dest =
            resolve_travel_map_package("GD_FastTravelStations.WindshearWaste", "Glacial_P", None)
                .expect("Glacial_P must resolve");
        let dust_dest =
            resolve_travel_map_package("GD_FastTravelStations.Interlude", "Interlude_P", None)
                .expect("Interlude_P must resolve");
        let dam_dest =
            resolve_travel_map_package("GD_FastTravelStations.Dam", "Dam_P", None)
                .expect("Dam_P must resolve");

        let sanctuary_entry = FastTravelLocationEntry::from_installed_destination(&sanctuary_dest)
            .with_current(true)
            .with_missions(vec![FastTravelMissionEntry {
                title: "Synth Turn-In".to_string(),
                icon: FastTravelMissionIcon::TurnIn,
            }]);
        let glacial_entry = FastTravelLocationEntry::from_installed_destination(&glacial_dest);
        let dust_entry = FastTravelLocationEntry::from_installed_destination(&dust_dest)
            .with_waypoint(true)
            .with_missions(vec![
                FastTravelMissionEntry {
                    title: "Synth Objective A".to_string(),
                    icon: FastTravelMissionIcon::InProgress,
                },
                FastTravelMissionEntry {
                    title: "Synth Objective B".to_string(),
                    icon: FastTravelMissionIcon::New,
                },
            ]);
        let dam_entry = FastTravelLocationEntry::from_installed_destination(&dam_dest);

        // Verify active-location badge, biome metadata, and subtitles.
        assert!(sanctuary_entry.is_current_map());
        assert_eq!(sanctuary_entry.active_location_badge(), Some("CURRENT LOCATION"));
        assert_eq!(sanctuary_entry.biome(), MapBiomeKind::SanctuaryHub);
        assert!(sanctuary_entry.zone_subtitle().contains("Safe Hub"));
        assert!(sanctuary_entry.zone_subtitle().contains("CURRENT LOCATION"));

        assert!(!dust_entry.is_current_map());
        assert_eq!(dust_entry.active_location_badge(), None);
        assert_eq!(dust_entry.biome(), MapBiomeKind::AridBadlands);
        assert!(dust_entry.zone_subtitle().contains("Arid Badlands"));
        assert!(dust_entry.zone_subtitle().contains("Lv."));

        // Deliberately unsorted initial order: [The Dust (0), Bloodshot Stronghold (1), Sanctuary (2), Windshear Waste (3)].
        let mut state = FastTravelMenuState {
            open: true,
            selected: 2,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Pandora".to_string(),
            locations: vec![dust_entry, dam_entry, sanctuary_entry, glacial_entry],
            status_note: None,
        };

        // Selected destination profile & current-map guard.
        let sel_profile = state
            .selected_destination_profile()
            .expect("selected Sanctuary profile");
        assert_eq!(sel_profile.map_stem, "Sanctuary_P");
        assert_eq!(sel_profile.biome, MapBiomeKind::SanctuaryHub);
        assert!(sel_profile.is_safe_hub);
        assert!(state.is_selected_current_map());
        assert_eq!(
            state.current_location().map(|l| l.outpost_name.as_str()),
            Some("Sanctuary_P")
        );
        assert!(
            state
                .selected_zone_subtitle()
                .is_some_and(|s| s.contains("CURRENT LOCATION"))
        );

        // Browse sort cycling covers StoryOrder -> Alphabetical -> ActiveMissions -> StoryOrder.
        let s0 = FastTravelBrowseSort::StoryOrder;
        let s1 = s0.next();
        let s2 = s1.next();
        let s3 = s2.next();
        assert_eq!(s1, FastTravelBrowseSort::Alphabetical);
        assert_eq!(s2, FastTravelBrowseSort::ActiveMissions);
        assert_eq!(s3, FastTravelBrowseSort::StoryOrder);

        // StoryOrder: Glacial (3) -> Sanctuary (2) -> Dam (1) -> Interlude (0).
        assert_eq!(
            state.display_order_indices_for(FastTravelBrowseSort::StoryOrder),
            vec![3, 2, 1, 0]
        );
        // ActiveMissions: Sanctuary (2, TurnIn) -> The Dust (0, 2 missions) -> Glacial (3, story 10) -> Dam (1, story 80).
        assert_eq!(
            state.display_order_indices_for(FastTravelBrowseSort::ActiveMissions),
            vec![2, 0, 3, 1]
        );

        // apply_browse_sort reorders in-place while keeping `selected` anchored on Sanctuary.
        state.apply_browse_sort(FastTravelBrowseSort::StoryOrder);
        assert_eq!(
            state.selected_location().map(|l| l.outpost_name.as_str()),
            Some("Sanctuary_P")
        );
        assert_eq!(state.selected, 1);
        assert_eq!(state.sort_mode, FastTravelSortMode::GameOrder);

        // cycle_sort_mode toggles Scaleform sort mode cleanly.
        assert_eq!(state.cycle_sort_mode(), FastTravelSortMode::Alphabetical);
        assert_eq!(state.cycle_sort_mode(), FastTravelSortMode::GameOrder);

        // Search matches by biome label, display name, or outpost name (case-insensitive).
        let arid = state.search_indices("arid badlands");
        assert_eq!(arid.len(), 1);
        assert_eq!(state.locations[arid[0]].outpost_name, "Interlude_P");
        assert_eq!(state.search_indices("   ").len(), 4);
        assert!(state.search_indices("no_such_zone_xyz").is_empty());

        // Biome grouping is deterministic and partitions all 4 entries.
        let groups_a = state.group_indices_by_biome();
        let groups_b = state.group_indices_by_biome();
        assert_eq!(groups_a, groups_b);
        let total_grouped: usize = groups_a.iter().map(|(_, v)| v.len()).sum();
        assert_eq!(total_grouped, 4);
    }

    #[test]
    fn fast_travel_menu_empty_single_entry_and_current_map_guard_behavior() {
        // 1. Empty list: every query and mutation stays safe and panic-free.
        let mut empty = FastTravelMenuState {
            open: true,
            selected: 99,
            ..FastTravelMenuState::default()
        };
        assert_eq!(empty.cycle_sort_mode(), FastTravelSortMode::Alphabetical);
        assert_eq!(empty.selected, 0);
        assert!(empty.selected_location().is_none());
        assert!(empty.selected_destination_profile().is_none());
        assert!(empty.selected_zone_subtitle().is_none());
        assert!(empty.current_location().is_none());
        assert!(!empty.is_selected_current_map());
        assert_eq!(empty.activate_selected(), None);
        assert!(empty.display_order_indices().is_empty());
        assert!(empty.display_order_indices_for(FastTravelBrowseSort::ActiveMissions).is_empty());
        assert!(empty.search_indices("Sanctuary").is_empty());
        assert!(empty.group_indices_by_biome().is_empty());
        empty.apply_browse_sort(FastTravelBrowseSort::StoryOrder);
        assert_eq!(empty.selected, 0);

        // 2. Single-entry current map: selection stays at 0 and activation guards with AlreadyHere.
        let mut single_current = FastTravelMenuState {
            open: true,
            selected: 7, // intentionally out-of-bounds to verify clamping
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Hub".to_string(),
            locations: vec![FastTravelLocationEntry {
                id: "Sanctuary".to_string(),
                display_name: "Sanctuary".to_string(),
                outpost_name: "Sanctuary_P".to_string(),
                category: "Hub".to_string(),
                is_current: true,
                is_waypoint: false,
                missions: Vec::new(),
            }],
            status_note: None,
        };
        assert!(single_current.is_selected_current_map());
        assert_eq!(
            single_current
                .selected_destination_profile()
                .map(|p| p.map_stem),
            Some("Sanctuary_P".to_string())
        );
        assert_eq!(
            single_current.activate_selected(),
            Some(FastTravelAction::AlreadyHere {
                location_index: 0,
                location_id: "Sanctuary".to_string(),
            })
        );
        single_current.move_selection(1);
        assert_eq!(single_current.selected, 0);
        single_current.move_selection(-1);
        assert_eq!(single_current.selected, 0);
        single_current.cycle_sort_mode();
        assert_eq!(single_current.selected, 0);

        // 3. Single-entry remote map: activation emits Travel cleanly.
        let single_remote = FastTravelMenuState {
            open: true,
            selected: 0,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Frontier".to_string(),
            locations: vec![FastTravelLocationEntry {
                id: "SouthernShelf".to_string(),
                display_name: "Southern Shelf".to_string(),
                outpost_name: "SouthernShelf_P".to_string(),
                category: "Frontier".to_string(),
                is_current: false,
                is_waypoint: false,
                missions: Vec::new(),
            }],
            status_note: None,
        };
        assert!(!single_remote.is_selected_current_map());
        assert_eq!(
            single_remote.activate_selected(),
            Some(FastTravelAction::Travel {
                location_index: 0,
                location_id: "SouthernShelf".to_string(),
                outpost_name: "SouthernShelf_P".to_string(),
                display_name: "Southern Shelf".to_string(),
            })
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Sanctuary_P.upk and runs headless Ruffle"]
    fn real_install_fast_travel_movie_boots_and_syncs_headless() {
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
        let map_upk = game_root
            .join("WillowGame")
            .join("CookedPCConsole")
            .join("Sanctuary_P.upk");

        let bundle = ow_assets::swf_movie::prepare_fast_travel_swf_bundle(&game_root, &map_upk)
            .expect("prepare_fast_travel_swf_bundle");
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new(
                    "UI_FastTravelStation/FastTravelStation.swf",
                    bundle.fast_travel_swf,
                ),
                bundle.virtual_assets,
            )
            .expect("load real FastTravelStation.swf");

        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("real fast travel boot");
        assert!(report.has_teleport, "expected teleport clip");
        assert!(report.has_list_panel, "expected teleport.listPanel clip");
        assert!(
            report.has_location_missions,
            "expected teleport.locationMissions clip"
        );
        assert!(report.has_maps, "expected teleport.maps clip");
        assert!(report.has_tooltips, "expected teleport.tooltips clip");

        let state = FastTravelMenuState {
            open: true,
            selected: 1,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Synth Campaign".to_string(),
            locations: vec![
                FastTravelLocationEntry {
                    id: "dest_0".to_string(),
                    display_name: "Zone Alpha".to_string(),
                    outpost_name: "GlacialIgloo".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "dest_1".to_string(),
                    display_name: "Zone Hub".to_string(),
                    outpost_name: "Sanctuary".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: true,
                    is_waypoint: true,
                    missions: vec![FastTravelMissionEntry {
                        title: "Synthetic Objective".to_string(),
                        icon: FastTravelMissionIcon::InProgress,
                    }],
                },
            ],
            status_note: None,
        };
        assert!(driver.sync_state(&mut player, &state).unwrap());
        assert!(!driver.hit_rects().is_empty(), "expected projected hit rects");

        // Verify settle reaches 0 AVM1 calls and the selected Sanctuary pin holds frame 20
        // (`selected_up`) with its `currentLocation` marker visible.
        for _ in 0..usize::from(FAST_TRAVEL_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver.sync_state(&mut player, &state).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        assert_eq!(
            player
                .get_variable(handle, "teleport.maps.Sanctuary._currentframe")
                .unwrap(),
            AsValue::Number(20.0)
        );
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "teleport.maps.Sanctuary.currentLocationAndWaypoint.currentLocation._visible"
                )
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.maps.Ash._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn vertical_slice_stations_sort_modes_filtering_and_warp_countdown_banner() {
        // 1. Build vertical-slice stations (Glacial_P, SouthernShelf_P, Ice_P, Sanctuary_P)
        //    plus a runtime-supplied cooked station row and a send-only / undiscovered station.
        let cooked_extra = InstalledTravelDestination {
            station_id: "DustOutpost".to_string(),
            display_name: "Synth Dust Station".to_string(),
            map_package_name: "Grass_P".to_string(),
            upk_path: None,
            is_current_map: false,
            installed: true,
        };
        let mut stations = build_vertical_slice_stations(
            "Sanctuary_P",
            &["Glacial_P", "SouthernShelf_P", "Sanctuary_P", "Grass_P"],
            &[cooked_extra],
        );
        // Also confirm a hidden/send-only Glacial_P anchor (`FastTravelStation_2`) never shadows
        // `GlacialIgloo` and an extra `FastTravelMachine_Hidden` row is marked `send_only`.
        let hidden_glacial = InstalledTravelDestination {
            station_id: "TheWorld.PersistentLevel.FastTravelStation_2".to_string(),
            display_name: "Hidden Spawn".to_string(),
            map_package_name: "Glacial_P".to_string(),
            upk_path: None,
            is_current_map: false,
            installed: true,
        };
        let real_glacial = InstalledTravelDestination {
            station_id: "GlacialIgloo".to_string(),
            display_name: "Claptrap's Place".to_string(),
            map_package_name: "Glacial_P".to_string(),
            upk_path: None,
            is_current_map: false,
            installed: true,
        };
        let extra_hidden = InstalledTravelDestination {
            station_id: "FastTravelMachine_Hidden".to_string(),
            display_name: "Secret Anchor".to_string(),
            map_package_name: "HiddenAnchor_P".to_string(),
            upk_path: None,
            is_current_map: false,
            installed: true,
        };
        let filtered = build_vertical_slice_stations(
            "Sanctuary_P",
            &["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"],
            &[hidden_glacial, real_glacial, extra_hidden],
        );
        assert_eq!(filtered[0].entry.id, "GlacialIgloo");
        assert_eq!(filtered[0].entry.display_name, "Claptrap's Place");
        let hidden_idx = filtered
            .iter()
            .position(|s| s.entry.id == "FastTravelMachine_Hidden")
            .unwrap();
        assert!(filtered[hidden_idx].send_only);
        assert_eq!(filter_travelable_stations(&filtered).len(), 4);
        // Glacial_P, SouthernShelf_P, Ice_P (undiscovered!), Sanctuary_P, Grass_P.
        assert_eq!(stations.len(), 5);
        assert!(stations.iter().any(|s| s.entry.outpost_name == "Glacial_P" && s.discovered));
        assert!(stations.iter().any(|s| s.entry.outpost_name == "SouthernShelf_P" && s.discovered));
        assert!(stations.iter().any(|s| s.entry.outpost_name == "Ice_P" && !s.discovered));
        assert!(stations.iter().any(|s| s.entry.outpost_name == "Sanctuary_P" && s.entry.is_current));
        assert!(stations.iter().any(|s| s.entry.outpost_name == "Grass_P" && s.discovered));

        // Mark Grass_P as send-only and verify filtering removes both undiscovered (Ice_P) and send-only.
        stations[4].send_only = true;
        let travelable = filter_travelable_stations(&stations);
        assert_eq!(travelable.len(), 3);
        assert!(!travelable.contains(&2)); // Ice_P undiscovered
        assert!(!travelable.contains(&4)); // Grass_P send-only

        // 2. Deterministic 4-mode cycle.
        let m0 = FastTravelSliceSortMode::StoryOrder;
        let m1 = m0.next();
        let m2 = m1.next();
        let m3 = m2.next();
        assert_eq!(m1, FastTravelSliceSortMode::SanctuaryFirst);
        assert_eq!(m2, FastTravelSliceSortMode::Alphabetical);
        assert_eq!(m3, FastTravelSliceSortMode::DiscoveredFirst);
        assert_eq!(m3.next(), FastTravelSliceSortMode::StoryOrder);

        // SanctuaryFirst places Sanctuary at index 0.
        let sanc_first = sort_station_indices(&stations, FastTravelSliceSortMode::SanctuaryFirst, false, false);
        assert!(stations[sanc_first[0]].is_sanctuary());

        // Alphabetical sorts Liar's Berg -> Sanctuary -> Windshear Waste.
        let alpha = sort_station_indices(&stations, FastTravelSliceSortMode::Alphabetical, false, false);
        let alpha_names: Vec<&str> = alpha
            .iter()
            .map(|&i| stations[i].entry.display_name.as_str())
            .collect();
        assert_eq!(alpha_names, vec!["Liar's Berg", "Sanctuary", "Windshear Waste"]);

        // Menu state constructed from stations preserves current-location badge & selection.
        let mut menu = fast_travel_menu_state_from_stations(
            &stations,
            FastTravelSliceSortMode::SanctuaryFirst,
            true,
            None,
        );
        assert_eq!(menu.locations.len(), 3);
        assert!(menu.is_selected_current_map());
        assert_eq!(
            format_fast_travel_location_label(menu.selected_location().unwrap()),
            "Sanctuary [CURRENT]"
        );

        // In-place slice sort keeps selected destination anchored.
        menu.apply_slice_sort(FastTravelSliceSortMode::Alphabetical);
        assert!(menu.is_selected_current_map());
        assert_eq!(menu.selected_location().unwrap().display_name, "Sanctuary");

        // 3. Warp countdown & cancel banner (NaN / Inf / negative dt safe).
        assert!(
            FastTravelWarpBannerState::begin_from_location(menu.selected_location().unwrap(), 3.0)
                .is_none(),
            "cannot warp to current location"
        );
        let remote = menu.locations.iter().find(|l| !l.is_current).unwrap().clone();
        let mut banner = FastTravelWarpBannerState::begin_from_location(&remote, f32::NAN)
            .expect("remote destination starts countdown with default duration");
        assert!(banner.is_active());
        assert!(!banner.tick(f32::NAN));
        assert!(!banner.tick(f32::INFINITY));
        assert!(!banner.tick(-5.0));
        assert_eq!(banner.progress_fraction(), 0.0);
        assert!(banner.banner_text().unwrap().contains("3s"));
        assert!(banner.banner_html().unwrap().contains("#FFD100"));

        // Tick midway and cancel.
        assert!(!banner.tick(1.5));
        assert!(banner.progress_fraction() > 0.4 && banner.progress_fraction() < 0.6);
        assert!(banner.cancel());
        assert!(!banner.is_active());
        assert!(banner.banner_text().unwrap().contains("CANCELLED"));

        // Fresh countdown ticks to ReadyToWarp.
        let mut banner2 = FastTravelWarpBannerState::begin_from_location(&remote, 2.0).unwrap();
        assert!(!banner2.tick(1.0));
        assert!(banner2.tick(1.5));
        assert!(banner2.is_ready());
        assert_eq!(banner2.progress_fraction(), 1.0);
        assert!(banner2.banner_text().unwrap().contains("ENGAGING FAST TRAVEL"));

        // Headless Ruffle driver surfaces the active warp countdown banner cleanly in tooltips.
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_FastTravelStation/WarpBanner.swf", swf))
            .expect("load synthetic fast travel swf");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        driver.set_warp_banner(FastTravelWarpBannerState::begin_from_location(&remote, 3.0).unwrap());
        assert!(driver.sync_state(&mut player, &menu).unwrap());
        let tip = match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected tooltip html string, got {other:?}"),
        };
        assert!(tip.contains("TRAVELING TO") && tip.contains("3s"));
        assert!(driver.cancel_warp_banner());
        assert!(driver.sync_state(&mut player, &menu).unwrap());
        let cancelled_tip = match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected cancelled tooltip html string, got {other:?}"),
        };
        assert!(cancelled_tip.contains("CANCELLED"));
    }

    #[test]
    fn fast_travel_destination_status_badges_guards_mission_indicators_chapter_grouping_and_zero_churn() {
        // 1. Build synthetic station list covering CurrentLocation, Discovered (with tracked mission),
        //    Locked (undiscovered), and SendOnly stations across multiple chapters.
        let mut stations = build_vertical_slice_stations(
            "Sanctuary_P",
            &["Glacial_P", "SouthernShelf_P", "Sanctuary_P"],
            &[],
        );
        // stations[0]=Glacial_P (Discovered), [1]=SouthernShelf_P (Discovered),
        // [2]=Ice_P (Locked/undiscovered), [3]=Sanctuary_P (CurrentLocation).
        stations[1].entry.is_waypoint = true;
        stations[1].entry.missions = vec![
            FastTravelMissionEntry {
                title: "Synth Side Job".to_string(),
                icon: FastTravelMissionIcon::New,
            },
            FastTravelMissionEntry {
                title: "Synth Main Objective".to_string(),
                icon: FastTravelMissionIcon::InProgressPlot,
            },
        ];
        stations[0].entry.missions = vec![FastTravelMissionEntry {
            title: "Synth Ready Report".to_string(),
            icon: FastTravelMissionIcon::TurnIn,
        }];
        let mut send_only_station = FastTravelStationMeta::new(FastTravelLocationEntry {
            id: "SynthOneWay".to_string(),
            display_name: "One-Way Outpost".to_string(),
            outpost_name: "Dam_P".to_string(),
            category: "Industrial".to_string(),
            is_current: false,
            is_waypoint: false,
            missions: Vec::new(),
        })
        .with_discovered(true)
        .with_send_only(true);
        send_only_station.discovery_order = 9;
        stations.push(send_only_station);

        // Status badges & selection guards.
        assert_eq!(stations[0].destination_status(), FastTravelDestinationStatus::Discovered);
        assert!(stations[0].destination_status().is_travel_selectable());
        assert_eq!(stations[1].destination_status(), FastTravelDestinationStatus::Discovered);
        assert_eq!(stations[2].destination_status(), FastTravelDestinationStatus::Locked);
        assert!(stations[2].destination_status().is_disabled());
        assert_eq!(stations[2].destination_status().badge_tag(), "LOCKED");
        assert_eq!(stations[3].destination_status(), FastTravelDestinationStatus::CurrentLocation);
        assert!(stations[3].destination_status().is_disabled());
        assert_eq!(stations[3].destination_status().badge_tag(), "CURRENT LOCATION");
        assert_eq!(stations[4].destination_status(), FastTravelDestinationStatus::Locked);

        assert_eq!(
            activate_station_guarded(&stations, 3),
            Err(FastTravelTravelRefusal::CurrentLocation)
        );
        assert_eq!(
            activate_station_guarded(&stations, 2),
            Err(FastTravelTravelRefusal::Locked)
        );
        assert_eq!(
            activate_station_guarded(&stations, 4),
            Err(FastTravelTravelRefusal::SendOnly)
        );
        assert!(matches!(
            activate_station_guarded(&stations, 1),
            Ok(FastTravelAction::Travel { location_index: 1, .. })
        ));

        // Keyboard navigation skipping locked entries visits only [0, 1, 3].
        assert_eq!(move_selection_skipping_locked(&stations, 1, 1), Some(3));
        assert_eq!(move_selection_skipping_locked(&stations, 3, 1), Some(0));
        assert_eq!(move_selection_skipping_locked(&stations, 0, -1), Some(3));

        // 2. Active-mission objective indicator badges & row label formatting.
        let tracked_badge = resolve_destination_mission_badge(&stations[1].entry)
            .expect("tracked destination must produce mission badge");
        assert!(tracked_badge.is_tracked_waypoint);
        assert_eq!(tracked_badge.icon, FastTravelMissionIcon::InProgressPlot);
        assert_eq!(tracked_badge.indicator_tag, "[TRACKED]");
        assert_eq!(tracked_badge.mission_count, 2);

        let turnin_badge = resolve_destination_mission_badge(&stations[0].entry)
            .expect("turn-in destination must produce mission badge");
        assert!(!turnin_badge.is_tracked_waypoint);
        assert_eq!(turnin_badge.icon, FastTravelMissionIcon::TurnIn);
        assert_eq!(turnin_badge.indicator_tag, "[TURN IN]");

        let label_current = format_fast_travel_location_badge_label(
            &stations[3].entry,
            FastTravelDestinationStatus::CurrentLocation,
        );
        assert!(label_current.contains("[CURRENT LOCATION]"));
        let label_locked = format_fast_travel_location_badge_label(
            &stations[2].entry,
            FastTravelDestinationStatus::Locked,
        );
        assert!(label_locked.contains("[LOCKED]"));
        let label_tracked = format_fast_travel_location_badge_label(
            &stations[1].entry,
            FastTravelDestinationStatus::Discovered,
        );
        assert!(label_tracked.contains("[TRACKED]"));
        assert!(!label_tracked.contains("[LOCKED]"));

        // 3. Deterministic chapter grouping across Prologue, Sanctuary/ThreeHorns, and MidPandora.
        let chapter_groups = group_stations_by_chapter(&stations, true);
        assert_eq!(chapter_groups.len(), 3);
        assert_eq!(chapter_groups[0].chapter, FastTravelChapter::PrologueFrozenFrontier);
        assert_eq!(chapter_groups[0].location_indices, vec![0, 1]);
        assert_eq!(chapter_groups[1].chapter, FastTravelChapter::SanctuaryAndThreeHorns);
        assert_eq!(chapter_groups[1].location_indices, vec![2, 3]);
        assert_eq!(chapter_groups[2].chapter, FastTravelChapter::MidPandoraCampaign);
        assert_eq!(chapter_groups[2].location_indices, vec![4]);

        let unlocked_chapters = group_stations_by_chapter(&stations, false);
        assert_eq!(unlocked_chapters.len(), 2);
        assert_eq!(unlocked_chapters[1].location_indices, vec![3]);

        // 4. Headless Ruffle driver enforces locked badges, refuses click on locked rows, surfaces
        //    CURRENT LOCATION / LOCKED / TRACKED tooltips, and achieves strictly 0 idle AVM1 churn.
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/LockedBadges.swf",
                swf,
            ))
            .expect("load synthetic fast travel swf");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);

        let mut state = sample_menu_state();
        // Lock `loc_beta` (index 1, outpost "SynthBeta").
        let mut locked = BTreeSet::new();
        locked.insert("loc_beta".to_string());
        driver.set_locked_location_ids(locked);
        assert!(driver.is_location_locked("loc_beta"));
        assert_eq!(
            driver.destination_status_for(&state.locations[1]),
            FastTravelDestinationStatus::Locked
        );
        assert_eq!(
            driver.destination_status_for(&state.locations[2]),
            FastTravelDestinationStatus::CurrentLocation
        );

        assert!(driver.sync_state(&mut player, &state).unwrap());
        // Row 2 (`sel2`, loc_beta) is dimmed to locked alpha and its map pin is disabled!
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel.sel2._alpha")
                .unwrap(),
            AsValue::Number(FAST_TRAVEL_LOCKED_ROW_ALPHA)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.maps.SynthBeta.disabled")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.maps.SynthAlpha.disabled")
                .unwrap(),
            AsValue::Bool(false)
        );
        // Tracked waypoint (selected index 0 = loc_alpha) surfaces [TRACKED] in tooltips!
        match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains("[TRACKED]"), "expected [TRACKED] in tooltip: {s}"),
            other => panic!("expected tooltip html string, got {other:?}"),
        }

        // Clicking locked row 1 (`loc_beta`) is refused cleanly (`None`).
        let row1_x = (0.5 * (FALLBACK_LIST_X0 + FALLBACK_LIST_X1)) / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let row1_y = (FALLBACK_LIST_Y0 + FALLBACK_LIST_ROW_PITCH + 0.5 * FALLBACK_LIST_ROW_HEIGHT)
            / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.pointer_click(row1_x, row1_y, &mut state),
            None,
            "clicking a locked Fast Travel station must be refused"
        );

        // Selecting CurrentLocation (index 2) keeps the clean live-BL2 footer bar
        // (`02_real_fast_travel_menu.png`) without prepending a host self-travel debug note.
        state.selected = 2;
        assert!(driver.sync_state(&mut player, &state).unwrap());
        match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(
                    s.contains("[Enter] Travel")
                        && s.contains("[Escape] Close")
                        && s.contains("[Q] Sort")
                        && !s.contains("Self-travel disabled"),
                    "expected clean BL2 Fast Travel footer tooltip, got: {s}"
                );
            }
            other => panic!("expected tooltip html string, got {other:?}"),
        }

        // Step settle frames and confirm strictly 0 AVM1 calls on idle unchanged ticks!
        for _ in 0..usize::from(FAST_TRAVEL_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver.sync_state(&mut player, &state).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let settled_calls = driver.avm_calls_total();
        for _ in 0..8 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &state).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "settled Fast Travel driver must issue 0 AVM1 calls on unchanged frames"
        );

        // Menu state built with locked helper retains locked IDs and chapter groups deterministically.
        let (menu_with_locked, locked_set) = fast_travel_menu_state_from_stations_with_locked(
            &stations,
            FastTravelSliceSortMode::StoryOrder,
            true,
            None,
        );
        assert_eq!(menu_with_locked.locations.len(), 5);
        assert!(locked_set.contains("ThreeHornsDivide"));
        assert!(locked_set.contains("SynthOneWay"));
        assert_eq!(menu_with_locked.group_indices_by_chapter().len(), 3);
    }

    #[test]
    fn p5_05_real_game_dlc_grouping_header_html_mission_teaser_scroll_confirm_and_zero_churn() {
        // 1. Authentic BL2 header HTML (`02_real_fast_travel_menu.png` + `Default__FastTravelStationGFxMovie`).
        assert_eq!(
            format_fast_travel_list_header_html(FastTravelSortMode::GameOrder),
            "<font size=\"26\">LOCATIONS</font>"
        );
        assert_eq!(
            format_fast_travel_list_header_html(FastTravelSortMode::Alphabetical),
            "<font size=\"26\">LOCATIONS</font> <font size=\"16\">(Alphabetical)</font>"
        );

        // 2. MapLocationBlob clip name resolution maps cooked stems/aliases while keeping synthetic pins verbatim.
        assert_eq!(resolve_map_blob_name("Glacial_P", "GlacialIntro"), "GlacialIgloo");
        assert_eq!(
            resolve_map_blob_name("SouthernShelf_P", "SouthernShelf"),
            "SouthernShelfTown"
        );
        assert_eq!(resolve_map_blob_name("Ice_P", "ThreeHornsDivide"), "IceEast");
        assert_eq!(resolve_map_blob_name("Sanctuary_P", "Sanctuary"), "Sanctuary");
        assert_eq!(resolve_map_blob_name("SynthAlpha", "loc_alpha"), "SynthAlpha");

        // 3. DLC section classification & grouping (`Borderlands 2` first, then DLC / synthetic expansion).
        assert_eq!(
            canonical_dlc_section_label("Borderlands 2", "Orchid_OasisTown_P"),
            "Captain Scarlett and her Pirate's Booty"
        );
        assert_eq!(
            canonical_dlc_section_label("Glacial Snow", "SouthernShelf_P"),
            "Borderlands 2"
        );
        assert_eq!(
            canonical_dlc_section_label("Synth Expansion", "SynthDelta"),
            "Synth Expansion"
        );

        // Build multi-section synthetic menu (base + expansion + 5 missions to test overflow teaser).
        let mut state = FastTravelMenuState {
            open: true,
            selected: 1,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Borderlands 2".to_string(),
            locations: vec![
                FastTravelLocationEntry {
                    id: "dlc_zone".to_string(),
                    display_name: "Synth Cove".to_string(),
                    outpost_name: "Orchid_Synth_P".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "base_one".to_string(),
                    display_name: "Zone Alpha".to_string(),
                    outpost_name: "SynthAlpha".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: true,
                    missions: vec![
                        FastTravelMissionEntry {
                            title: "(undiscovered)".to_string(),
                            icon: FastTravelMissionIcon::New,
                        },
                        FastTravelMissionEntry {
                            title: "Plot Objective".to_string(),
                            icon: FastTravelMissionIcon::InProgressPlot,
                        },
                        FastTravelMissionEntry {
                            title: "Ready Report".to_string(),
                            icon: FastTravelMissionIcon::TurnIn,
                        },
                        FastTravelMissionEntry {
                            title: "Side Bounty".to_string(),
                            icon: FastTravelMissionIcon::InProgress,
                        },
                        FastTravelMissionEntry {
                            title: "Extra Job".to_string(),
                            icon: FastTravelMissionIcon::New,
                        },
                    ],
                },
                FastTravelLocationEntry {
                    id: "base_hub".to_string(),
                    display_name: "Zone Hub".to_string(),
                    outpost_name: "SynthHub".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: true,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
            ],
            status_note: None,
        };

        assert!(should_emit_dlc_section_headers(&state, None));
        let rows = build_fast_travel_display_rows(&state, true);
        // Expected order: Header("Borderlands 2"), "  Zone Alpha", "  Zone Hub", Header("Captain Scarlett..."), "  Synth Cove".
        assert_eq!(rows.len(), 5);
        assert!(rows[0].is_section_header());
        assert_eq!(rows[0].text(), "Borderlands 2");
        assert_eq!(rows[0].text_color(), FAST_TRAVEL_SECTION_HEADER_COLOR);
        assert_eq!(rows[1].text(), "  Zone Alpha");
        assert_eq!(rows[1].location_index(), Some(1));
        assert_eq!(rows[1].text_color(), FAST_TRAVEL_LOCATION_ROW_COLOR);
        assert_eq!(rows[2].text(), "  Zone Hub");
        assert_eq!(rows[2].location_index(), Some(2));
        assert!(rows[3].is_section_header());
        assert_eq!(rows[3].text(), "Captain Scarlett and her Pirate's Booty");
        assert_eq!(rows[4].text(), "  Synth Cove");
        assert_eq!(rows[4].location_index(), Some(0));

        // 4. Mission panel ordering & 4th-slot `"And Much More!"` overflow teaser.
        let panel_missions = format_location_missions_for_panel(&state.locations[1].missions);
        assert_eq!(panel_missions.len(), 4);
        assert_eq!(panel_missions[0].icon, FastTravelMissionIcon::TurnIn);
        assert_eq!(panel_missions[1].icon, FastTravelMissionIcon::InProgressPlot);
        assert_eq!(panel_missions[2].icon, FastTravelMissionIcon::InProgress);
        assert_eq!(panel_missions[3].icon, FastTravelMissionIcon::More);
        assert_eq!(panel_missions[3].title, FAST_TRAVEL_MISSION_TEASER_MORE);

        // 5. Viewport slicing anchors section headers & computes finite scrollbar thumb metrics.
        let slice_top = fast_travel_viewport_slice(&rows, 1, 2, 3);
        assert_eq!(
            slice_top.scroll_top, 0,
            "selecting first item below top header must anchor scroll_top = 0 so header stays visible"
        );
        assert!(!slice_top.has_more_up);
        assert!(slice_top.has_more_down);
        assert!(slice_top.thumb_size_frac > 0.0 && slice_top.thumb_size_frac < 1.0);
        assert!(slice_top.thumb_start_frac.is_finite());

        let slice_bottom = fast_travel_viewport_slice(&rows, 0, 0, 3);
        assert_eq!(slice_bottom.scroll_top, 2);
        assert!(slice_bottom.has_more_up);
        assert!(!slice_bottom.has_more_down);

        // 6. Headless Ruffle sync verifies headers, disabled flags, alphabetical arrays, confirm
        //    prompt, non-clickable headers, wheel scrolling, and 0 idle AVM1 churn!
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/P5Parity.swf",
                swf,
            ))
            .expect("load synthetic fast travel SWF");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        assert!(driver.sync_state(&mut player, &state).unwrap());

        // `sel1` is the disabled `"Borderlands 2"` section header; `sel2` is `"  Zone Alpha"` (waypoint);
        // `sel3` is `"  Zone Hub"` (current location).
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel.sel1.disabled")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel.sel2.disabled")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_cur_idx").unwrap(),
            AsValue::Number(2.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_wp_idx").unwrap(),
            AsValue::Number(1.0)
        );
        // Alphabetical indices exclude section headers: ["  Synth Cove" (0), "  Zone Alpha" (1, wp), "  Zone Hub" (2, cur)].
        assert_eq!(
            player
                .get_variable(handle, "teleport.currentLocationIndexAlphabetical")
                .unwrap(),
            AsValue::Number(2.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.currentWaypointLocationIndexAlphabetical")
                .unwrap(),
            AsValue::Number(1.0)
        );
        // Header HTML uses authentic `<font size="26">LOCATIONS</font>`.
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel.header.htmlText")
                .unwrap(),
            AsValue::String(FAST_TRAVEL_LIST_HEADER_GAME_HTML.to_string())
        );
        // Mission line 4 shows `"And Much More!"`.
        assert_eq!(
            player
                .get_variable(handle, "teleport.locationMissions.line4.text")
                .unwrap(),
            AsValue::String(FAST_TRAVEL_MISSION_TEASER_MORE.to_string())
        );

        // Clicking section header slot 0 returns None (non-clickable!).
        let hdr_x = (0.5 * (FALLBACK_LIST_X0 + FALLBACK_LIST_X1)) / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let hdr_y = (FALLBACK_LIST_Y0 + 0.5 * FALLBACK_LIST_ROW_HEIGHT) / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(driver.hit_test(hdr_x, hdr_y, &state), None);
        // Clicking slot 1 hits `base_one` (`LocationRow(1)`).
        let row1_y = (FALLBACK_LIST_Y0 + FALLBACK_LIST_ROW_PITCH + 0.5 * FALLBACK_LIST_ROW_HEIGHT)
            / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.hit_test(hdr_x, row1_y, &state),
            Some(FastTravelClickTarget::LocationRow(1))
        );

        // Confirm prompt workflow: refuses CurrentLocation, arms for Discovered, renders gold prompt, confirms cleanly.
        state.selected = 2;
        assert_eq!(
            driver.request_confirm_selected(&state),
            Err(FastTravelTravelRefusal::CurrentLocation)
        );
        state.selected = 1;
        let armed = driver
            .request_confirm_selected(&state)
            .expect("discovered remote destination must arm confirm prompt");
        assert_eq!(armed.display_name, "Zone Alpha");
        assert!(driver.sync_state(&mut player, &state).unwrap());
        match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("TRAVEL TO Zone Alpha?"), "expected confirm prompt: {s}");
                assert!(s.contains("[Enter] Confirm"), "expected confirm key: {s}");
            }
            other => panic!("expected confirm prompt htmlText, got {other:?}"),
        }
        assert_eq!(
            driver.confirm_pending_travel(&state),
            Some(FastTravelAction::Travel {
                location_index: 1,
                location_id: "base_one".to_string(),
                outpost_name: "SynthAlpha".to_string(),
                display_name: "Zone Alpha".to_string(),
            })
        );
        assert!(driver.confirm_prompt().is_none());

        // Wheel scroll skips headers cleanly.
        assert!(driver.scroll_by(1, &mut state));
        assert_eq!(state.selected, 2);
        assert!(driver.scroll_by(1, &mut state));
        assert_eq!(state.selected, 0);
        assert!(!driver.scroll_by(1, &mut state), "wheel scroll clamps at list end");

        // Switch to Alphabetical -> header updates to `(Alphabetical)` and section headers flatten out.
        state.toggle_sort();
        assert!(driver.sync_state(&mut player, &state).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel.header.htmlText")
                .unwrap(),
            AsValue::String(FAST_TRAVEL_LIST_HEADER_ALPHA_HTML.to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel.sel1.disabled")
                .unwrap(),
            AsValue::Bool(false)
        );

        // Settle and verify strictly 0 AVM1 calls while idle!
        for _ in 0..usize::from(FAST_TRAVEL_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver.sync_state(&mut player, &state).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let settled_calls = driver.avm_calls_total();
        for _ in 0..10 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &state).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "idle settled Fast Travel driver must issue strictly 0 AVM1 calls"
        );
    }

    #[test]
    fn duplicate_map_blob_aliases_aggregate_selected_and_current_without_clobber() {
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/DuplicateBlob.swf",
                swf,
            ))
            .expect("load synthetic fast travel swf");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);

        let state = FastTravelMenuState {
            open: true,
            selected: 0,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Synth".to_string(),
            locations: vec![
                FastTravelLocationEntry {
                    id: "loc_hub_a".to_string(),
                    display_name: "Zone Hub".to_string(),
                    outpost_name: "SynthHub".to_string(),
                    category: "Synth".to_string(),
                    is_current: true,
                    is_waypoint: true,
                    missions: Vec::new(),
                },
                // Second destination resolving to the exact same map blob ("SynthHub"), neither
                // selected nor current: must NOT clobber the selected/current pin state.
                FastTravelLocationEntry {
                    id: "loc_hub_b".to_string(),
                    display_name: "Zone Hub (Air)".to_string(),
                    outpost_name: "SynthHub".to_string(),
                    category: "Synth".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
            ],
            status_note: None,
        };

        assert!(driver.sync_state(&mut player, &state).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "teleport.maps.SynthHub.selected")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            driver.last_pushed_pins.get("teleport.maps.SynthHub"),
            Some(&CachedPinState {
                visible: true,
                disabled: false,
                selected: true,
                is_current: true,
                is_waypoint: true,
            })
        );
    }
}
